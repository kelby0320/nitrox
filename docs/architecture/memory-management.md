# Memory management

**Status:** Implemented — buddy + slab allocators, VMA/address-space management and user
access primitives under `kernel/src/mm/`. Verified 2026-08-11; anonymous user mappings,
demand-paged, since 2026-12-03; an image loaded through its frames, each segment lazy past its file
bytes, since 2026-12-14.

Three layers, each owning a single concern:

| Layer  | Code                                  | Owns                                   |
|--------|---------------------------------------|----------------------------------------|
| Buddy  | `kernel/src/mm/buddy.rs`              | Physical page frames                   |
| Slab   | `kernel/src/mm/slab.rs`               | Sub-page kernel-object allocation      |
| VMM    | `kernel/src/mm/vmm.rs`                | Per-process address spaces, VMAs       |

The boot facade in `kernel/src/mm/heap.rs` glues layers 1 and 2: it owns
the single global `BuddyAllocator` and exposes `buddy_alloc`, the `unsafe`
`buddy_free` and `hhdm_offset` within `mm`. Every other owner of frames holds
a [`Frame` or `FrameBlock`](#frame-contents), freed as it drops. The slab calls into
this facade through a small `BuddyPager` trait, `mm`'s alone as the facade's
functions are, so tests can inject a local buddy without touching the global
statics.

These three are the core, but the full picture spans more: the
[arch paging layer](#arch-paging-layer) (the hardware MMU primitive), the
[`AddressSpace`](#addressspace) owner that pairs a VMA tree with a page-table
root, the [`MemoryObject`](#memoryobject) kernel object that owns user-mappable
memory, and the handle/syscall surface that lets userspace ask for it. The
next section traces how they fit together end to end; the rest of the document
details each layer in turn.

Phase 1 implements all of the above. Still ahead within the VMM: lazy
on-fault allocation (needs a real `#PF` handler), `mprotect`-style
split / merge, and copy-on-write.

## How an allocation flows (overview)

Two distinct paths share the same foundation. Keep them separate in your head:

- **Kernel-internal allocation** — `KBox` / `KVec` / `KString` → `slab`
  ([kmalloc/kfree](#slab-allocator)) → `buddy`. For kernel data structures.
- **User memory** — `sys_memory_create` → `MemoryObject` → `buddy` (frames),
  then `sys_memory_map` → `AddressSpace` → arch paging → user PTEs. This is the
  path below.

```
                 ┌─────────────────────────────────────────────┐
   ring 3        │  userspace:  sys_memory_create / _map / _unmap│
                 └───────────────────────┬─────────────────────┘
 ── syscall ─────────────────────────────┼───────────────────────
                 ┌───────────────────────▼─────────────────────┐
   dispatch      │  syscall/table.rs  (handlers)                │
                 └──┬───────────────┬──────────────────┬───────┘
            ┌───────▼──────┐ ┌──────▼───────┐  ┌───────▼────────┐
  objects   │ handle table │ │  scheduler   │  │ kernel objects │
            │  handle/     │ │  sched.rs    │  │ object/        │
            │ h→obj,rights,│ │ current_*()  │  │ MemoryObject,  │
            │  owner_pid   │ │              │  │ Process,Thread │
            └──────────────┘ └──────────────┘  └───────┬────────┘
                                                        │ owns frames
            ┌───────────────────────────────────────────▼─────────┐
  VMM       │  AddressSpace = VmaTree (what's mapped) + PML4 root   │
            │  mm/addr_space.rs                                     │
            └───────────┬───────────────────────────┬──────────────┘
                        │ bookkeeping               │ hardware
            ┌───────────▼──────────┐   ┌────────────▼──────────────┐
            │  VmaTree / Vma       │   │  arch paging (ArchPaging)  │
            │  mm/vmm.rs           │   │  map_page / unmap_page /…  │
            └──────────────────────┘   └────────────┬──────────────┘
            ┌──────────────────────┐   ┌────────────▼──────────────┐
  base      │  slab: kmalloc/kfree │──▶│  buddy: buddy_alloc/free   │
            │  mm/slab.rs          │   │  mm/buddy.rs  (PhysAddr)   │
            └──────────────────────┘   └────────────┬──────────────┘
              HHDM (phys+offset ⇒ kernel-virtual view of any frame)
            ┌───────────────────────────────────────▼──────────────┐
            │  Physical RAM (from Limine's memory map)               │
            └───────────────────────────────────────────────────────┘
```

**Where `MemoryObject` fits.** It is the *owner* of user-mappable physical
memory, sitting as a kernel object between the buddy allocator and the address
space. It pulls frames straight from the buddy (zeroed `Frame`s), is
reference-counted and reachable by a handle, and — crucially — *owns* those
frames. Mapping it installs PTEs that point at its frames; unmap removes the
PTEs but never frees them. That is the difference from an anonymous `map_vma`
mapping, whose frames belong to the *mapping* (one mapping = its own memory):
a `MemoryObject`'s frames belong to the *object*, so mapping it twice aliases
the same physical memory — the property that makes it shareable. See
[MemoryObject](#memoryobject).

**Trace — `sys_memory_create(size, 0)`:** validate flags/size →
`MemoryObject::try_new` (`Frame::alloc_zeroed()` × N pages, kept in a
slab-backed `KVec<Frame>`; refcount 1) → `handle table install(pid,
ObjectRef::new(obj), full_rights)` → return the handle to userspace.

**Trace — `sys_memory_map(h, 0, size, rights, offset)`:** resolve the caller's
`AddressSpace` (`sched::current_process`) → handle-table `lookup` (checks owner
+ that the handle carries the requested `MAP_*` rights; pins the object) →
`AddressSpace::map_object` places the range under the same hold as its insert —
the lowest free one in the "anywhere" window with a page left unmapped below it
and below the next mapping above — then installs a PTE per page pointing at
`obj.frames()[first + i]`, `first` the offset's page, and records a VMA backed by
`Backing::Object`, holding a `Ref<MemoryObject>` → `flush_tlb_all` (the AS is active) → return the base address.
A subsequent user dereference is pure MMU: the process PML4 walk hits the
installed PTE, no kernel involvement.

**Trace — teardown:** `sys_memory_unmap(addr)` removes the VMA + PTEs (frames
untouched) and drops the VMA's reference; `sys_handle_close` (or process
exit) drops the handle's. When the last reference goes, `dispatch_destroy` drops
the object, and an owned object's every `Frame` goes back to the buddy as it drops.

**Boot order** (`kernel/src/main.rs`): Limine memory map → buddy + slab
(`init_memory`) → kernel-half paging template (`paging_init`, inherited by
every new `AddressSpace`) → global handle table → first userspace process.

## Buddy allocator

Single allocator over every Limine `Usable` region above 1 MiB. The
boot path skips frames below 1 MiB wholesale — legacy DMA, the BIOS
data area, and the AP bring-up trampoline live there.

- **Block size:** `PAGE_SIZE << order`, where `order ∈ 0..=MAX_ORDER`.
  `MAX_ORDER = 10`, giving 4 KiB to 4 MiB blocks.
- **Free lists:** per-order, intrusive — the first 8 bytes of each free
  frame hold the next-free pointer, accessed through the higher-half
  direct map.
- **Coalescing:** a bitmap carved out of physical memory at init time
  tracks buddy-pair occupancy. XOR-on-each-free naturally merges
  adjacent halves into the next order up.
- **Alignment:** the bit-index formula assumes `base_frame` aligns with
  the natural buddy-pair structure at every order, so `base_frame` is
  rounded down to a `2^(MAX_ORDER+1)`-frame boundary. The frames below
  the real usable range become "phantoms" with bitmap bits but never
  enter the free lists — at most ~2047 frames (8 MiB) of bookkeeping
  overhead, paid once.

Out of scope today: DMA / Normal zone split; per-NUMA arenas; reservation
of contiguous-DMA pools. Each is filed in `docs/rationale/deferred-decisions.md`.

## Slab allocator

SLUB-inspired single-lock-per-cache slab. See [why-slub-not-buddy-only](../rationale/why-slub-not-buddy-only.md)
for the rationale and rejected alternatives.

- **Slab geometry:** every slab is exactly one 4 KiB page from the
  buddy allocator. The `SlabDescriptor` header sits at byte 0; objects
  occupy `[obj_offset, SLAB_SIZE)`, where `obj_offset` is the header
  size rounded up to the cache's alignment.
- **Embedded freelist:** free slots store the next-free pointer in
  their own first 8 bytes. The cache's `partial` list head points to
  the first slab with free slots; allocation pops from that slab's
  freelist; freeing pushes back to the head (LIFO).
- **O(1) free:** given any object pointer `p`, the descriptor is at
  `(p as usize) & SLAB_MASK`. The `owner` field of the descriptor
  identifies the cache; `kfree` derefs it and calls `cache.free(ptr)`.
- **Two intrusive lists per cache:** `partial` (slabs with at least
  one free slot) and `full` (no free slots). A slab moves between
  lists when its first slot is taken (partial → full) or its last
  slot is returned (full → partial).
- **kmalloc size buckets:** seven caches at 32, 64, 128, 256, 512,
  1024, 2048 bytes. `kmalloc(size, align)` rounds `size.max(align)`
  up to the smallest bucket that fits.

### Objs per slab (32-byte `SlabDescriptor`)

| Bucket | `obj_offset` | `objs_per_slab` |
|--------|--------------|-----------------|
| 32     | 32           | 127             |
| 64     | 64           | 63              |
| 128    | 128          | 31              |
| 256    | 256          | 15              |
| 512    | 512          | 7               |
| 1024   | 1024         | 3               |
| 2048   | 2048         | 1               |

If `SlabDescriptor` grows past 32 bytes the 32-byte bucket loses one
slot. The `init` assertion catches `objs_per_slab < 1`.

### Large allocations

Requests larger than 2048 bytes bypass the size buckets and route
directly to the buddy via `large_alloc`. The trick: a stub
`SlabDescriptor` still lives at byte 0 of the returned buddy block,
but its `owner` field is `null` — that's the sentinel that tells
`kfree` to route the free through `large_free` rather than into a
size-class cache.

- The stub descriptor's `obj_size` stores the full buddy block size in
  bytes; `large_free` recovers the buddy order via
  `BuddyAllocator::order_for_size(obj_size)`.
- The user pointer sits at offset `align_up(sizeof::<SlabDescriptor>(),
  align)` past the header. As long as `align ≤ SLAB_SIZE`, the user
  pointer remains within the first page of the block, so the
  `ptr & SLAB_MASK` recovery trick still lands on the descriptor.
- Alignments greater than `SLAB_SIZE` are rejected by `kmalloc`
  (returns null). DMA buffers in Phase 2 will need a real answer.

## Heap facade

The single owner of the buddy allocator. Three responsibilities:

1. Hold the static `SpinLock<Option<BuddyAllocator>>` and the
   `AtomicU64` HHDM offset, both populated by `init_buddy` during boot.
2. Expose `buddy_alloc` and the `unsafe` `buddy_free` within `mm`, to
   `Frame`, `FrameBlock` and the slab, and `hhdm_offset` to everyone.
3. Provide the `BuddyPager` trait, and `HeapBuddy`, its production
   implementation, both `mm`'s alone, so the slab can be tested against a
   local buddy in `#[cfg(test)]` builds without touching the production
   statics.

Under Miri each block `buddy_alloc` hands out is a host allocation of its own, zeroed and
aligned to its size, so a frame used after its free, freed twice or overrun is one Miri reports;
the buddy's own tests keep its coalescing on their local allocator.

## Frame contents

[`mm/frame.rs`](../../kernel/src/mm/frame.rs) is how the kernel owns frames and reaches their
bytes through the HHDM:

- **`Frame`**: one frame of RAM, freed as it drops; not `Copy`, so it is freed once, at the order
  it was taken, and nothing safe frees it otherwise. `alloc_zeroed` takes one as a mapping, a page
  table or a cache page starts; `alloc`, unzeroed, one a read fills whole. A page table that maps
  one takes it by `into_pte`, as an `AddressSpace` does its root and a `VmapFrames` its frames,
  so no view reaches a frame the kernel reaches another way. An unmap takes an anonymous page's
  back by the `unsafe` `from_pte`, freeing it after its shootdown; the root and a vmap range's
  frames come back the same way as their owner drops. `Frame` is a transparent `PhysAddr`, so an
  owner's list lends a device its addresses (`Frame::addrs`). **`FrameBlock`** is `2^order`
  contiguous frames, freed together: a `DmaBuffer`'s. Under host tests a countdown fails a thread's
  takes from the `n`th on (`fail_frames_after`), so each owner's rollback is driven at every index,
  and a thread's frames taken and freed are counted, so a test weighs one against the other.
- **`FrameView`**: one frame its owner lends for a borrow, with `read`, `write`, `fill` and
  `copy_from`, each stopping an access past the frame's end. **Every access is an aligned 8-byte
  atomic, never a reference**, and a write of part of a word merges by compare-and-swap: a user
  mapping or another CPU may write the frame meanwhile, and a `&[u8]` over such bytes, a
  non-atomic copy, or atomics of two sizes over one word race. Relaxed loads and stores are plain
  moves on x86_64. Owners lend views: `MemoryObject::page` (with `copy_in` and `copy_out` over
  it), a `FileObject`'s cache pages, and a fresh `Frame`'s own, which the ELF loader fills with a
  segment's file bytes before `AddressSpace::install_page` maps it. The RAM disk, whose copies stand in for a device's, reaches an I/O
  request's frames through views too.
- **`hhdm`**: the address of memory no owner lends, which its caller reaches in its own `unsafe`:
  ACPI's tables, the page tables, a DMA buffer's memory. The slab reaches its own pages through
  its `BuddyPager`.

## Initialisation order

1. Limine writes responses into our request statics, then jumps to `_start`.
2. `kernel_main` checks the base-revision marker.
3. `init_memory` reads `MEMMAP_REQUEST.response` and `HHDM_REQUEST.response`,
   then calls `heap::init_buddy(memmap, hhdm_offset)` followed by `slab::slab_init()`.
4. From here on `kmalloc` / `kfree` work, and with them the fallible
   `libkern` containers (`KBox`, `KVec`, `KString`).

Calling `kmalloc` / `kfree` before `slab_init` panics with a clear
message — there is no silent "not ready" mode.

The kernel registers no `#[global_allocator]` and does not use the
`alloc` crate: every `alloc` type aborts on allocation failure, which
the kernel cannot tolerate. `KBox` / `KVec` / `KString` call `kmalloc` /
`kfree` directly and surface exhaustion as `AllocError`. See the
decision log entry of 2026-05-20.

## Arch paging layer

The VMM (layer 3) does not touch hardware page tables directly — it goes
through `ArchPaging`, the kernel's first cross-architecture trait
(`kernel/src/arch/paging.rs`). The trait abstracts the operations whose
implementation genuinely differs between x86_64 and aarch64; the active
architecture's implementation is re-exported as `arch::Paging`.

- **Surface:** `map_page`, `unmap_page` and `set_page_table`, all
  `unsafe`, and `flush_tlb_page` and `flush_tlb_all`, safe: an invalidation
  only makes the CPU walk the tables again, and the reload writes back the
  root it read, a thread's root never changing. `map_page` /
  `unmap_page` install and remove a 4 KiB leaf and allocate intermediate
  tables from the buddy on demand; neither flushes the TLB, so the
  caller batches one flush over many changes. `unmap_page` returns the
  freed `PhysAddr` for the VMM to reclaim.
- **Permissions:** the arch-neutral `PageFlags` (writable, user,
  no-execute, global, cache attributes) is translated to page-table-entry
  bits by each architecture's implementation.
- **x86_64:** `kernel/src/arch/x86_64/paging.rs` — 4-level (48-bit)
  paging, 4 KiB leaves only. `translate` additionally understands 2 MiB
  and 1 GiB pages so it is correct against the bootloader's live tables.
  The kernel enables `EFER.NXE` at boot so `NO_EXECUTE` is usable.

**The tables are owned** ([`mm/page_tables.rs`](../../kernel/src/mm/page_tables.rs)), and a
root is a bare address only where a CPU loads it, which stays `unsafe`: `set_page_table`'s caller
keeps the root live while it is loaded. So do the five diagnostic walks of whatever root a CPU has
loaded. `translate` and `attribute_index` are safe on either type, as no table under a root is
freed while its owner lives.

- **`KernelTables`** is the boot root, adopted once at boot: `adopt` links the vmap's window
  into it, then captures the kernel half for every address space, so the window is always in
  the capture. The scheduler loads it for a thread with no address space. Its kernel half is edited
  from many CPUs under no lock, so `map` and `unmap` take `&self`, and stay `unsafe`: the caller
  answers for the address and the frame. A map under no top-level table is refused (`Unshared`).
- **`UserTables`** is an address space's own root, behind its lock, edited through `&mut self`
  and freed as it drops, after the space's VMAs. `map_owned` takes a `Frame` and hands it back
  with an error; it is safe, as it maps write-back, below `USER_MAP_END`, never global. `map`, for a
  frame an object or a file keeps, stays `unsafe`: the caller keeps the frame live until its
  mapping is shot down. `unmap` is safe and gives back the address; the address space takes an
  anonymous page's frame back by `Frame::from_pte`, by the VMA's kind, after the shootdown. An
  address at or past `USER_MAP_END` is refused (`NotUser`): no address space's tables edit what
  all share, or map the top user page. Anonymous and file pages are mapped write-back; only an
  object's mapping takes another caching, its object's.

Page tables are reached through the higher-half direct map: a table at
physical `p` is addressed at `frame::hhdm(p)`, `p + hhdm_offset()`. Out of scope today:
reclaiming intermediate tables on unmap, range TLB flush, and cross-CPU
shootdown — all filed in `docs/rationale/deferred-decisions.md`.

## VMA tree

[`mm/vmm.rs`](../../kernel/src/mm/vmm.rs) holds the leaf data types
(`VAddrRange`, `Protection`, `Backing`, `Vma`) and `VmaTree` — an
intrusive red-black tree of `Vma`s, keyed on `range.start`.

- **Intrusive linkage.** The `RbLink` (parent / left / right / colour)
  lives as a private field on `Vma`. The tree
  owns the boxed VMAs through `KBox<Vma>`: insert takes a box, remove
  returns one. Slab-backed allocation matches Linux's `vm_area_cachep`
  — every VMA goes through `kmalloc`, no per-address-space arena. The
  arena alternative was considered and rejected; see the decision log
  entry of 2026-05-27.
- **No interval augmentation.** A maximum end kept per subtree, for
  stabbing queries that prune whole branches, went unread: every query
  is O(log n) on the start key alone, as the VMAs never overlap.
- **`Protection` is narrower than `arch::paging::PageFlags`.** A VMA
  carries WRITE / EXEC / USER only; `GLOBAL` and cache-attribute bits
  are per-PTE policy decided at install time, not a property of the
  address range. The VMM will translate `Protection` into `PageFlags`
  when it actually populates a leaf. `Protection::empty()` is the safe
  default (kernel-only, read-only, non-executable), the inverse of
  `PageFlags::empty()`'s hardware-friendly default.
- **Queries.** `find_covering(addr)` for point lookup, `iter()` for
  full in-order traversal, `find_first_overlapping(range)` for the
  leftmost overlapping VMA, and `iter_overlapping(range)` for the
  contiguous overlap run. Iterators advance through parent pointers
  for the in-order successor — no allocation, no recursion.
- **Operations.** `insert` rejects any overlap with an existing VMA
  and returns the box back to the caller. `remove_covering(addr)`
  unlinks the VMA containing `addr` and returns the box. Both
  fixups follow CLRS, iterative throughout (parent pointers make
  recursion unnecessary; see the 2026-05-27 deviation note).
- **Send / Sync.** `Vma` is non-`Send` / non-`Sync` because the link
  field holds `NonNull` pointers. That's intentional: a `Vma` in a
  tree is bound to its address-space lock. The `AddressSpace` will
  carry the `unsafe impl Send` when it lands, with a SAFETY comment
  pointing at the lock.

## AddressSpace

[`mm/addr_space.rs`](../../kernel/src/mm/addr_space.rs) pairs the VMA
tree with a top-level page-table root under a single
`SpinLock<Inner>` (rank 4 per
[kernel/docs/lock-ordering.md](../../kernel/docs/lock-ordering.md)).
It is the bridge between the VMM's bookkeeping (the tree) and the
hardware MMU's actual translations (the page tables): `map_vma`
updates both under one hold. `unmap_covering` takes a VMA's pages down with the lock let go for
each shootdown, and the VMA stays in the tree, marked **unmapping**, until after the last: nothing is
placed over its range while a CPU may still hold a translation into it, and a fault, a file fill or a
second unmap there is refused as if it were gone. Only then is it removed and handed back, for the
caller to drop outside every lock, as it may hold its object's last reference. An anonymous
mapping's frames are freed **in batches of a fixed array** of 64, each after its shootdown, so an
unmap takes no allocation and is never refused for memory: a list of every present page, reserved
first, was refused when memory was short, leaving freed memory mapped. `map_object`'s rollback holds
its range the same way while it is shot down, before its object comes back. `map_vma` and `install_page` take `&mut self`: only a space no CPU has loaded, the
ELF loader's, is filled eagerly, so neither takes the lock, and a rollback frees without a
shootdown.

- **Construction.** `new()` makes its `UserTables`: a fresh 4 KiB PML4 frame
  from the buddy, every entry zeroed, then
  `ArchPaging::inherit_kernel_mappings` to populate the kernel half
  from a boot-captured template (see
  [Kernel-half PML4 sharing](#kernel-half-pml4-sharing) below). The
  resulting AS is loadable: switching `CR3` to its root preserves
  every higher-half mapping the running kernel relies on (its own
  code, the kernel stack, the HHDM, the framebuffer).
- **`map_vma(KBox<Vma>)`.** Validates the range (canonical, within
  `[0, USER_MAP_END)`: **the top page of the user half is never mapped**,
  by this or any other mapping call, since a `syscall` in its last bytes
  returns to a non-canonical address that Intel's `sysretq` faults on in
  ring 0), pre-checks tree overlap, then walks the
  range one page at a time: allocate a frame, zero it through the
  HHDM, install the PTE via `UserTables::map_owned`. On failure
  mid-walk, the partial install is rolled back (every installed PTE
  uninstalled, every allocated frame freed) and the box returned to
  the caller with a `MapError`. The whole sequence runs under the AS
  lock so the tree and the page tables can never disagree about
  what's mapped.
- **`map_object(range, prot, Ref<MemoryObject>)`.** The sibling path for a
  `MemoryObject` (see below). It allocates and zeroes **nothing** — it
  installs PTEs pointing at the object's own, pre-allocated frames and
  records a VMA whose `Backing::Object` holds the reference. The
  reference (the only fallible thing before it is consumed is the VMA
  box, allocated before the lock) is handed back in the error tuple on
  any failure. `map_file` takes a `Ref<FileObject>` the same way: a VMA's
  backing is typed, so neither can be handed the other's kind. Mapping the same object at two ranges installs PTEs to the
  same frames, so the two mappings alias.
- **Eager *or* lazy anonymous allocation.** `map_vma` allocates one
  frame per page at map time; **`map_vma_lazy` reserves the range with
  no frames** and lets the page-fault handler back each page on first
  touch. `fault_in(addr, access)` looks up the covering VMA, checks the
  attempted access against its protection, and for a `Backing::Anonymous`
  page allocates + zeroes one frame, installs the leaf PTE, and flushes the
  stale not-present TLB entry (the faulting AS is live in the MMU). The ELF
  loader reserves user stacks and its segments lazily, and makes only a
  segment's pages that hold file bytes. **A user mapping of no object**,
  `sys_memory_map` of the null handle, is lazy anonymous memory placed as any
  other (`map_anonymous`): every `std` thread's stack is one. It is bounded
  at `ANONYMOUS_MAX`, 256 MiB, as its unmap walks each of its pages with
  interrupts masked, as a syscall runs. A first touch no frame can be found
  for is refused as a touch no mapping covers. `Backing::File { file, first }`
  is the page-cache backing, from the file's page `first`: `fault_in` only
  signals it, and the fault path pages the file in outside the AS lock
  (`file_backing`, `map_file_page`). `map_file_page` installs the page only if
  the mapping still puts it there, as an unmap and a map may have moved it
  during the fill; otherwise the access retries against what is there now.
- **Frame ownership depends on the backing kind.**
  `UserTables::unmap` returns the `PhysAddr` it cleared;
  `unmap_covering` and `Drop` branch on `Vma.backing`: for
  `Backing::Anonymous` the frame was owned by the mapping, and is
  taken back as a `Frame` (`from_pte`) and freed as it drops, an unmap's after its shootdown;
  for `Backing::Object` the frame is owned by
  the `MemoryObject` (kept alive by the reference the backing holds) and is
  **not** freed — the object frees its frames when its last reference drops.
  `Backing::File`'s are the page cache's, and not freed either.
- **`Drop` drains the tree leftmost-first**, uninstalls every PTE,
  frees every leaf frame, then the `UserTables` drop frees the PML4. Intermediate
  page-table frames (PDPT / PD / PT) leak per the deferred decision
  documented for `ArchPaging::unmap_page` — for a single Phase 1 AS
  the cost is negligible.
- **TLB flushing is the caller's job.** The `AddressSpace` methods
  install/uninstall PTEs but issue no TLB invalidation or other
  privileged instruction (which keeps them host-testable against a real
  PML4 via `translate`). A caller that mutates the **active** address
  space — the memory syscalls, which operate on the current process's AS
  — flushes afterward (`sys_memory_map`/`unmap` call `Paging::
  flush_tlb_all()` once on success; single-CPU Phase 1). Range flushes
  and cross-CPU shootdown are deferred to SMP (Phase 3).

## MemoryObject

A `MemoryObject` (`kernel/src/object/memory_object.rs`) is the kernel object
behind `sys_memory_create`: anonymous, zero-filled memory a process can map.
Unlike an anonymous `Vma` (whose frames are owned by the mapping), a
`MemoryObject` **owns its physical frames** — a `KVec<Frame>`, one per
page, allocated and zeroed at creation and freed as it drops; a borrowed aperture is a base and
a page count, which nothing frees. `map_object`
points a process's PTEs at those frames and keeps the object alive for the
mapping's lifetime via the reference in the `Vma`'s backing. This is what makes the
object shareable: two mappings (eventually, in two processes) of the same
object address the same physical memory, and the frames outlive any individual
mapping. The kernel reaches the bytes itself through `copy_in` and `copy_out`, over the
object's [frame views](#frame-contents), as a mapping may write them meanwhile; a borrowed
aperture's frames it only maps. Phase 1 is eager and anonymous-only; copy-on-write and file-backing
are later work.

Because creation is eager, `sys_memory_create` caps object size at
`MemoryObject::MAX_SIZE` (16 MiB) — a denial-of-service guard against one
syscall committing all of physical RAM in an unpreemptable allocate-and-zero
loop, **not** a designed ceiling. The cap goes away once backing is
demand-paged (reserve cheaply, fault frames in on first touch) and per-process
memory quotas exist — the same way Linux (`mmap`/`memfd`) and Windows (section
objects) avoid any per-allocation byte limit. See
`docs/rationale/deferred-decisions.md` § "Lazy (demand-paged) MemoryObject
backing".

## Kernel-half PML4 sharing

Every process address space shares the boot kernel's higher-half
mappings — kernel code, kernel stack, HHDM, framebuffer, future
kernel-vmap allocations. Without that sharing, switching `CR3` to a
process AS would unmap the executing kernel and triple-fault.

The mechanism is template-and-copy:

1. **Boot capture.** At boot, `KernelTables::adopt` takes Limine's live
   PML4 (via `arch::active_root`) as the kernel's tables, and, once
   kvmap's window is linked,
   [`init_kernel_template`](../../kernel/src/arch/x86_64/paging.rs) copies
   entries 256..512 — the canonical kernel-half — into a static
   `SpinLock<Option<[u64; 256]>>`. Must run after `init_memory` (the
   HHDM is required to reach the PML4 frame) and before any
   `AddressSpace::new`.
2. **AS inheritance.** `UserTables::new`, for `AddressSpace::new`,
   allocates a fresh PML4, zeros it, then calls
   `ArchPaging::inherit_kernel_mappings(root)`. On x86_64 this
   copies the template's 256 entries into the new PML4's kernel
   half. The user half (entries 0..256) stays zero.
3. **Shared intermediate tables.** The copied entries are PML4
   slots, which point at PDPTs — and through those at PDs and
   PTs. All address spaces hold the *same* `PhysAddr` values in
   their kernel-half PML4 slots, so they reach the *same*
   intermediate tables. Modifications at the leaf level (a future
   kernel-vmap allocation, for instance) become visible to every
   AS without a cross-AS update step or a TLB shootdown of any
   kind beyond the local invalidation.

The rule that follows: **PML4 entries for the kernel half are
immutable post-boot**, and `map_page` holds it, linking none
(`MapError::Unshared`). The intermediate tables they point at can
grow leaves freely; the top-level entries cannot change without
visiting every AS to update its template-copy. Linux preallocates
intermediate tables for the kernel-vmap region for the same
reason; we will do the same when the vmap allocator lands (the
next sub-item).

On a future aarch64 port, `inherit_kernel_mappings` is a no-op:
the TTBR0/TTBR1 split makes the kernel half live in a separate
translation register that process address spaces don't manage.
The arch-neutral caller (`UserTables::new`) is unchanged.

## Kernel vmap and per-thread kernel stacks

Kernel-half regions allocated post-boot — kernel stacks today, future
per-CPU data and driver MMIO — live in the kernel vmap region
(`0xFFFF_C000_0000_0000..0xFFFF_D000_0000_0000`, 16 TiB per the
[architecture overview](overview.md)). Two pieces split the work:

[`mm/kvmap.rs`](../../kernel/src/mm/kvmap.rs) owns the vmap's **window**:
the first 512 GiB of the region, the part whose PDPT `KernelTables::adopt`
links at boot, from `mm::kvmap::window`, **before** it captures the
template. The
[shared-kernel-half rule](#kernel-half-pml4-sharing) does the rest: the
captured template includes the PDPT pointer, every future AS inherits it,
and later leaf edits change the shared sub-tree every AS sees. kvmap hands
out VA only inside the window, so no mapping ever needs a PDPT of its own,
which would be linked into one root alone. It edits the tables through
`KernelTables`, never which root happens to be loaded or a caller's:
Limine's PML4, which is never freed, as the buddy takes only usable memory.

Its VA comes from a cursor over the window, and from ranges given back:

- **A [`VmapFrames<N>`](../../kernel/src/mm/kvmap.rs)** is `N` frames of
  the kernel's own mapped above some unmapped guard pages. Dropping it
  clears the mapping, shoots it down on every CPU, frees the frames and
  gives its VA back, for the next range of its size. Each reusable range
  carries a node allocated with it, so giving it back allocates nothing
  under the vmap's lock.
- **Device mappings** (`map_mmio`, `map_device`) are permanent: their VA
  is never given back. `unmap_device` clears one and shoots it down.
  `map_mmio` returns an **`Mmio`** (`mm/mmio.rs`), a window of registers:
  each read and write, a byte, a halfword or a dword at the register's own
  width, is naturally aligned and held to it, and `sub`
  checks a window inside it as it is made, so an offset a device supplies
  is held to its window once, at bring-up.
- **An `MmioWindow`** is one page repointed at device frames in turn (the
  PCI scan's), and each repoint shoots down the page's old translation and
  lends the new frame's registers until the next.

[`mm/kstack.rs`](../../kernel/src/mm/kstack.rs) builds each thread's
kernel stack as a `VmapFrames` of `KERNEL_STACK_PAGES` above one guard
page: 16 KiB writable / NX / kernel-only, the guard deliberately left
absent so a stack-overflow write page-faults rather than silently
corrupting whatever sits below. A stack walks no root of its own, so it
may outlive the address space it was made under, and a freed stack's VA
is reused by the next.

`VMAP` sits at lock rank 6d alongside the allocator leaves.

## ELF loader

[`mm/elf.rs`](../../kernel/src/mm/elf.rs) populates a fresh
`AddressSpace` from a static ELF64 binary.
`load_elf(asp, image) -> Result<EntryInfo, ElfLoadError>` reads its image through `Image`, a
length and a bounded read, which a slice (the kernel's start of init, from the initramfs) and a
memory object (a spawn's, read a word at a time, as its spawner may write it) each provide. It
parses the header (hand-rolled `repr(C)`-free reader; no external crates), each header and program
header read once into a local, so every field a bound depends on is read once. For each `PT_LOAD`
segment it reserves a lazy anonymous VMA covering `[align_down(p_vaddr), align_up(p_vaddr +
p_memsz))`, then makes each page that holds file bytes: a zeroed frame, its share of `p_offset..
p_offset + p_filesz` read in through a page's bounce, installed by `install_page`. The `.bss` past
the file bytes is zeroed on first touch, as anonymous memory is. The VMA is in the tree before its
first page, so a load refused part way frees every page as the space drops.
**What it refuses**: an entry point outside the user half (entering it
would fault in the kernel); segments claiming more than `ANONYMOUS_MAX` (256 MiB) in all, a lazy
mapping's bound; more than 64 `PT_LOAD`s; and file bytes filling more pages than the image holds
and one a segment, as the loader runs with interrupts masked, as a system call does, and segments
may name one file range many times. A header whose offsets run off the image is `Truncated`, never
an overflow. After segments, an initial **8 MiB** stack VMA is installed at the
host architecture's `arch::abi::DEFAULT_USER_STACK_TOP` (on x86_64,
`0x7FFF_FFFF_0000`); the returned [`EntryInfo`] carries the entry
point and stack top for whatever launches the user thread later.

**8 MiB costs address space, not memory.** The stack VMA is mapped
lazily (`map_vma_lazy`), so pages materialise on first touch and a
process using 12 KiB of it backs three. It matches Linux's
`RLIMIT_STACK` default, and it is the *initial thread's* stack only —
`sys_thread_create` requires the caller to allocate and map its own.

**A 1 MiB guard gap sits below it**, `[USER_STACK_GUARD_BOTTOM,
USER_STACK_BOTTOM)`, in which nothing may be mapped. Without it the
"anywhere" mmap window ended at exactly the stack's lowest address,
so running off the bottom of the stack wrote into whatever was mapped
there — silently, which is what makes a stack overrun expensive to
diagnose rather than merely a crash. Two things enforce it: `MMAP_MAX`
stops the `hint == 0` search below the gap, and `sys_memory_map`
refuses a **hinted** range that intersects it (`MMAP_MAX` bounds only
the search). Every other stack, a thread's that libos maps, is guarded
by the page an "anywhere" mapping leaves unmapped below itself and below
the mapping above it. 256 pages rather than one because Linux's guard was a
single page until Stack Clash (CVE-2017-1000364) showed a large frame
can step over one.

The loader itself is architecture-neutral: it lives outside
`kernel/src/arch/` and consults [`arch::abi`](../../kernel/src/arch/x86_64/abi.rs)
for the three values that vary across machines — the expected
`e_machine`, the user-half upper bound, and the default stack
placement. An aarch64 port supplies its own `abi.rs`; this file is
unchanged.

- **Static binaries only.** `ET_DYN` is rejected pending PIE
  base-address randomization. `PT_INTERP` is rejected: dynamic
  linking is a userspace concern matching the universal
  kernel/userspace boundary used by Linux (`binfmt_elf` →
  `ld.so`), Windows (kernel loader → NTDLL), and macOS (kernel
  Mach-O → `dyld`). A future Nitrox `ld.so` equivalent will live
  in userspace and use normal syscalls to map shared libraries.
- **`p_vaddr % PAGE == p_offset % PAGE`** is enforced (the ELF spec
  requires it); without it the file bytes couldn't be laid into the
  VMA contiguously through HHDM.
- **Protection mapping.** `PF_X` → `Protection::EXEC`, `PF_W` →
  `Protection::WRITE`. Every loaded segment gets `Protection::USER`.
  `PF_R` is implicit: every architecture Nitrox targets makes a
  present mapping readable.
- **No argv / envp / auxv on the stack.** Nitrox passes argv / env
  as typed structural values; the handoff format belongs to "first
  userspace process" where the userspace runtime defines it. The
  stack VMA today is just writable, zero-initialised, demand-paged
  memory at a known address.
- **No partial-load rollback.** A segment failure mid-load leaves
  the address space in a partial state; the caller drops it,
  which `AddressSpace::Drop` cleans up.

## Locking

Both allocator locks sit at rank 6 (see [kernel/docs/lock-ordering.md](../../kernel/docs/lock-ordering.md)):

- 6a — `SlabCache`'s `state: SpinLock<SlabCacheState>` (one per cache)
- 6b — `BUDDY: SpinLock<Option<BuddyAllocator>>`

Slab `grow_locked` holds 6a while calling `buddy_alloc` (rank 6b).
That nesting is allowed because the buddy never recurses into the slab.
The opposite direction (taking a slab cache lock while holding the
buddy lock) is forbidden and would be caught at design review.

The current `SpinLock` (`kernel/src/libkern/spinlock.rs`) is a plain
test-and-set primitive with no IRQ masking. Phase 1 runs with
interrupts disabled, so the lock is sound today. The IDT slice will
introduce an `IrqSpinLock` variant for locks that must mask interrupts;
allocator locks are likely candidates.

## User memory access

The user-memory-access subsystem is the single sanctioned interface
for the kernel to read or write user memory. It is split in two:
[`mm/user_access.rs`](../../kernel/src/mm/user_access.rs) holds the
arch-neutral types, validation, and public API;
[`arch/x86_64/user_access.rs`](../../kernel/src/arch/x86_64/user_access.rs)
holds the inline-asm raw copies and the `.user_access_table` entry
emission. The exact contract — pointer types, copy primitive
signatures, exception table format, SMAP/SMEP discipline — lives in
[`docs/spec/user-memory-access.md`](../spec/user-memory-access.md);
this section sketches how the subsystem fits into the wider memory
management story.

- **Opaque pointer types.** `UserPtr<T>` / `UserMutPtr<T>` wrap a
  validated user-half virtual address. There is no `Deref`, no
  public `as_ptr`, and the raw `u64` is crate-private. Construction
  rejects addresses in the kernel half (`addr >= USER_VIRT_END`) and
  misalignments for `T`. Everything outside this module that needs
  to touch user memory does so through the seven copy primitives
  and the one word load.
- **Seven copy primitives.** `copy_from_user<T: Pod>`,
  `copy_to_user<T: Pod>` (`T` plain data: no padding, every bit
  pattern a value), `copy_slice_from_user`,
  `copy_slice_to_user`, `copy_array_from_user` and
  `copy_array_to_user` (a run of plain data, through the slice
  variants), `copy_cstr_from_user`. All return
  `Result<_, UserAccessError>`. The slice variants use `rep movsb`
  under `stac` / `clac`; the cstr variant uses a byte-at-a-time
  `lodsb` / `stosb` loop, also under SMAP discipline.
- **One word load**, `load_user_word`, the only access made with a lock
  held: `sys_wait` reads the word a thread waits on under the scheduler's.
- **Exception table.** Each primitive's inline asm registers
  a `(fault_pc, recovery_pc, serve)` entry in the `.user_access_table`
  rodata section (bracketed by linker symbols). The `#PF` handler
  ([`arch::idt::pf_dispatch`](../../kernel/src/arch/x86_64/idt.rs))
  consults the table on every fault: on a match whose address is a
  user one (`CR2` below `USER_VIRT_END`; a fault on the kernel side
  is a kernel bug) it patches the saved
  RIP to the recovery PC and `iretq`s — unless the page is not present
  and can be served with nothing to wait for (an anonymous page zeroed, a
  file's resident page mapped), when the copy resumes; the word load's
  entry is never served. The recovery code closes the
  SMAP window and signals failure to the Rust wrapper. On a table
  miss the handler branches on the fault: a **not-present ring-3**
  fault is offered to `Process::page_in`, and by it to
  `AddressSpace::fault_in`, for demand paging
  (success retries the instruction); a fault that cannot be served —
  no covering VMA, a protection violation, or a non-user fault — is
  fatal (a ring-3 fault becomes a `SegFault` notification + suspend;
  a kernel fault dumps and stops the machine).
- **User-access protections enabled at boot.**
  [`ArchCpu::init_protections`](../../kernel/src/arch/x86_64/cpu.rs)
  runs in `paging_init` and on each AP. On x86_64 it enables NX,
  write protection (`CR0.WP`), SMEP and SMAP (panicking if SMEP or
  SMAP is absent), and clears `CR4.FSGSBASE`; a future aarch64 port will
  use the same entry point to configure PAN / PXN. Phase 1
  hard-requires the protections — the dev loop runs QEMU with
  `-cpu qemu64,+smap,+smep` so TCG exposes them.

## Phase 1 limitations

- No per-CPU caching in the slab. The single global lock per cache is
  cheap on a single CPU and will be the natural target of the per-CPU
  optimisation when SMP arrives.
- No empty-slab reclamation. Once a slab is grown, the cache holds
  onto it.
- No alignment greater than `SLAB_SIZE`.
- No DMA / Normal zone split in the buddy (see TODO in `buddy.rs`).
- No allocator-rank-checker in debug builds (still on the to-do list
  in CLAUDE.md).
- The kernel vmap hands out VA only in its window, the first 512 GiB
  of the 16 TiB region. Growing it means linking more PDPTs into the
  live PML4 *before* the `init_kernel_template` snapshot, at boot
  (`WINDOW_PDPTS`): the immutable-post-boot rule for kernel-half PML4
  entries makes late additions impossible without visiting every AS.
- The vmap reuses a range only for a request of the same size, and
  ranges given back never coalesce. Only kernel stacks give VA back in
  production, so the cursor grows with the most stacks alive at once.
- ELF loader handles **static** binaries only: `ET_DYN` (PIE) and
  `PT_INTERP` (dynamic linking) are rejected. PIE needs base
  randomization; dynamic linking needs a userspace `ld.so`
  equivalent. Both arrive later.
- ELF loader does **not** set up argv / envp / auxv on the stack
  yet — the handoff format is defined by the userspace runtime and
  belongs to the "first userspace process" milestone.
