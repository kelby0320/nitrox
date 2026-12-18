# Nitrox Implementation Plan — Phase 9 — The browser

Part of the [Nitrox Implementation Plan index](implementation-plan.md), which holds the
current status, the full phase list, and the cross-cutting workstreams. This phase is
**complete**; as a plan, nothing below describes current behaviour.

**Status: agreed 2026-08-25; detailed 2026-12-14, on `main` at #506's merge (`6940a3a8`): eight
parts, A–H, a PR each, G a stretch; Part A detailed 2026-12-14, built 2026-12-14; Part B detailed
2026-12-15, built 2026-12-15; Part C detailed 2026-12-15, built 2026-12-15; Part D detailed
2026-12-16, built 2026-12-16; Part E detailed 2026-12-16, built 2026-12-16; Part F done
2026-12-17; Part G detailed 2026-12-17, built 2026-12-17; Part H's Miri run triaged 2026-12-18;
the Definition of Done checked 2026-12-18 — Phase 9 complete.**

---

## Phase 9: The browser

**Goal:** the second north star — a web browser running on Nitrox.

**Agreed 2026-08-25 as "Phase 7"** and renumbered (decision log, 2026-09-10).

**It is a capstone, which is to say it is an integration test with a user interface.** A
browser exercises networking, TLS, threads, floating point and SIMD, graphics, fonts, memory
pressure and `std` simultaneously, which is why it was chosen as the thing to aim at: it is
hard to pass by accident. Everything it needs is built by Phases 5–8, and this phase is where
that claim gets tested.

### The calls (2026-12-14, the maintainer's)

1. **The engine is Blitz**, DioxusLabs' HTML and CSS engine, at 0.3.0-beta.6 (2026-11-27), dual
   MIT and Apache-2.0; beta.7 since Part D's detail, the maintainer's call of 2026-12-16. It
   parses with `html5ever`, styles with **Stylo**, the style engine Firefox and Servo run, lays out
   with **Taffy** (block, flex, grid) and **Parley** (text), and paints on the CPU with
   **`vello_cpu`**. It is the strategy of 2026-07-20 kept, pure-Rust crates in place
   of a port of Servo, with its line moved up: that plan reused `html5ever`, `cssparser` and
   `selectors` and wrote the cascade, layout, text and painting itself, which is most of an
   engine. Blitz builds on those same three.
   - **Servo** is an embeddable crate since 0.1.0 (2026-04), but still runs SpiderMonkey, which is
     C++, and paints through WebRender, which wants a GPU. **Ladybird** is C++ and **NetSurf** C:
     each would need the POSIX C shim first.
   - **Our program is our own**: Blitz's browser is a Dioxus application on winit and tokio. Ours
     is a `libui` window around Blitz's document, with our network, our input and our clipboard.
2. **JavaScript is a stretch goal, the last part (G)**, through Blitz's own Boa layer,
   `blitz-vibey-script`, with a switch to turn it off. The phase is complete without it. Boa
   0.22 is an interpreter, about 94–96 % of test262 by its releases: the gain is lightly
   scripted pages, not applications, and a page whose script stops at an interface we lack can
   render worse than with scripts off.
3. **A `std` program reaches our native crates beside `std`.** `libkern`'s `mem*` exports go
   behind a feature a port's copy leaves off, and `std::os::nitrox` gives the namespace and raw
   handles, so a port links `libsurface` and `libui` as a native program does. The browser's
   toolbar is `libui`; its page is a `libui` custom node, as `nxterm`'s grid is. Any port may
   then open a window.
4. **Memory objects stay committed and at most 16 MiB; a `std` program's heap is lazy, in its
   own anonymous mappings; per-process memory limits stay deferred.** Chosen over lazy memory
   objects with commit rules, once the review of this plan showed what assumes a committed
   object: a DPC copying into a read's buffer, a DMA list built from a buffer's frames, the
   compositor reading a client's buffer, and init, which handles a refused allocation. An
   anonymous mapping is private and lazy already, so its laziness reaches only the program that
   owns it, and a `std` program aborts on a refused allocation anyway. Lazy memory objects stay
   deferred, with the commit points the review named (§ *Deferred*).
5. **Readiness is one general call, for any waitable, one-shot**: a handle a server arms posts a
   notification carrying the server's key when it is next signalled, and is armed again by the
   server once it has drained it. netstack is its first user (Part B).

### Where things stand

Measured on `main` at `6940a3a8`, by reading the source:
- **A program image is at most 4 MiB less a page** (`MAX_IMAGE_BYTES`, `kernel/src/mm/elf.rs`):
  `sys_process_spawn` copies the image's `MemoryObject` into one contiguous `KVec`, and a buddy
  block is 4 MiB. libos reads the file into a `MemoryObject` first (`read_image`,
  `libos/src/process.rs`), itself capped at 16 MiB and one read at `MAX_USER_COPY_SIZE`, 16 MiB.
  A spawn holds the image about four times: page cache, memory object, `KVec`, segments.
- **A program's segments are at most 16 MiB** (`MAX_LOAD_BYTES`), every page allocated and zeroed
  eagerly under the address-space lock, then copied in. Only the 8 MiB main stack is lazy. No text
  is shared: B4a, shared read-only text, was deferred in Phase 4 with measured triggers.
- **Memory objects are eager and at most 16 MiB** (`MemoryObject::MAX_SIZE`), a guard the process
  memory model's deferral calls "a DoS guard, not a designed ceiling". Anonymous mappings are
  lazy, at most 256 MiB each (`ANONYMOUS_MAX`), with no bound on their count.
- **`libheap` takes every byte from eager memory objects**: 64 KiB arenas for sizes to 2 KiB, a
  memory object of its own for each larger allocation, refused past 16 MiB (`MEMOBJ_MAX_SIZE`),
  which `std` turns into an abort. Arenas are never given back. A 150 MB heap would be about
  2,400 objects and mappings, and the free-range search is linear.
- **Nothing says how much memory is free**: the buddy keeps no count, and `/proc` has no memory
  table. The gates' machines have 256 MiB (`tools/xtask/src/qemu.rs`). A process out of frames
  faults, and a `std` program crashes.
- **netstack serves 20 sockets, machine-wide** (`MAX_SOCKETS`, `netstack/src/main.rs`): its
  32-handle `sys_wait` (`MAX_WAIT_HANDLES`) less its endpoints, control channel, subscription and
  two operations for each of 4 NICs. The width cannot pass 49 without larger kernel stacks: the
  wait keeps arrays of it on a 16 KiB stack (`kernel/src/object/thread.rs`). `std` has no `poll`,
  and a nonblocking call costs 5 ms, so a program with many sockets runs a thread for each.
- **The notification queue is the natural base**: one per process, 64 records, with
  `KIND_NOTIFICATIONS_DROPPED` on overflow; only the kernel posts to it today
  ([`notifications.md`](../architecture/notifications.md)). An IPC channel already wakes its
  receivers at an empty-to-non-empty edge.
- **A `std` program cannot open a window.** `std` keeps the namespace handle private
  (`pal/nitrox/start.rs`'s `ROOT`) and `std::os::nitrox` holds only `random`. A port that links
  `libsurface` fails with duplicate `memcpy`, `memset`, `memcmp` and `memmove`: `std`'s own copy
  of `libkern` exports them too (built, 2026-12-14).
- **A window is shared memory and one damage rectangle a commit**
  ([`rsproto-surface-ops.md`](../spec/rsproto-surface-ops.md)): `XRGB8888`, its bytes B, G, R, X;
  `Release` the only pacing; one arrow cursor; keys as evdev codes, text from
  `libinput::keymap`, US and ASCII alone; a vertical wheel, three buttons.
- **The fonts are DejaVu Sans, Sans Bold and Sans Mono**, 1.8 MB in `/system/fonts`. No serif, no
  italic, no CJK, no emoji. `libdraw` decodes PNG alone, and shapes no text.
- **`/applications` entries come from the coreutils package alone** (`GRAPHICAL_APPLICATIONS`,
  `tools/xtask/src/image.rs`), so a port cannot be launched from the desktop. `Desktop::Open`
  takes absolute paths alone.
- **The live stick's root image is capped at 64 MiB** (`LIVE_ROOT_MAX_MIB`), UEFI reading it whole;
  the release root stages 21 MB today, leaving about 26 MiB.

### What the spike measured (2026-12-14)

Built in the scratchpad, not the repository, for `x86_64-unknown-nitrox` with our toolchain, as
`cargo xtask ports` builds: Blitz's DOM, HTML, paint and traits crates and
`anyrender_vello_cpu`, rendering a page to a picture with DejaVu handed to Parley.
- **It builds with one patch**: Stylo names a thread-handle type for Unix, Windows and wasm32
  alone (`global_style_data.rs`), and a Nitrox arm is wasm32's, a handle that joins nothing.
- **9,973,168 bytes** at `release-small`, 1.8 MB of them the embedded fonts, against `rg`'s
  3.4 MB: past the spawn limit, inside the live stick's room. **214 crates** for the target.
- **With `blitz-vibey-script`, 15,454,008 bytes and 295 crates**, Boa's among them. It builds with
  one more patch: its `file:` arm calls `Url::to_file_path`, which `url` offers Unix and Windows
  alone.
- **On Linux, the same code renders the test page correctly**: flex, grid, a table, shadows and
  rounded corners, bold, synthesised italic and monospace, in 10 ms and a 25 MB peak. With
  scripts, its script ran, wrote a line and added a list item, in 39 ms and 41 MB.
- **A port links `libsurface` beside `std` once `libkern`'s `mem*` are behind a feature**, at
  `release` and at `release-small`, where the duplicate also broke link-time optimisation.

---

## Part A — Programs and heaps past their limits

A loader that reads the image where it lies, and a heap for `std` programs on lazy memory. Memory
objects stay committed and at most 16 MiB (call 4); the process memory model's deferral keeps its
parts. Kernel, `libos`, `libheap`, `std`'s allocator.

**Detailed 2026-12-14**, on `main` at #507's merge (`31b1b3db`). One PR, its sub-parts in the
order below, so the gate's peaks can be read when the loader and the heap land. Where it departs
from the phase's outline: a process's peak is its own (A.1), not a machine-wide low-water mark,
which a reset shared by every reader would spoil; a segment's pages past its file bytes are lazy
(A.2); the lazy heap's size classes reach 64 KiB, and an anonymous mapping's unmap is never
refused for memory (A.3).

### A.1 What memory is used

- **The buddy counts its free frames**, kept in step by `alloc` and `free` under the lock it already
  takes.
- **`/proc/memory`**, a leaf bound beside `/proc/cpus`, with the same rights: `total=` and `free=`,
  in bytes, a snapshot in a memory object as `/proc/cpus`'s is.
- **A process's own frames, and their peak**: the frames its anonymous mappings and loaded
  segments hold, not the memory objects or files it maps, and the most it has held. The address
  space keeps the count, where it knows a page's backing: up as an anonymous page is installed (a
  fault, the loader, `map_vma`), down as one is taken back (`unmap_covering`, `free_vma_pages`,
  `rollback_partial_map`), never for an object's or a file's page. `UserTables::unmap` serves
  every backing, so it cannot. `/proc/self/status` gains `resident=` and `peak=`, in bytes, after
  `pid=` and `tid=`; its two readers, `std`'s `getpid` and the test harness, parse by key.
- **Both are the root's**, as `/proc/self/status` is today: boot-probe's copy of the root reaches
  them. An application's namespace binds `/proc/cpus` as a snapshot taken when its session is
  built, and neither of these; how `nxweb` says its peak is Part E's.
- **A boot-probe line in `test-qemu`** prints `/proc/memory` at its end, and the gates' machines
  are measured against it before D and E size theirs. Nothing matches on the line.
- **Tests**: the free count across allocations and frees of each order, and across a coalesce; a
  process's count across an anonymous map, a fault, an unmap and its drop, unchanged across an
  object's and a file's map and unmap and a refused `map_vma`'s rollback, and its peak kept after
  a free; `/proc/memory`'s and `/proc/self/status`'s text.

### A.2 Spawn without the copy

- **The loader reads its image through an interface**, a length and a bounded read at an offset,
  which a slice and a memory object each provide: `sys_process_spawn` passes the image object, and
  the kernel's start of init its initramfs slice. The header and the program headers are read
  once into locals, so every field a bound depends on is read once: a spawner writing its image
  during the load changes only what its child runs. A memory object is read through `copy_out`, a
  word at a time, as a racing writer needs.
- **Spawn still takes a memory object alone**, which libos reads a file into first, so no spawn
  waits on a device (decision log, 2026-11-13). Only the `KVec` goes. Its refusals stay: an image
  not a memory object, and a borrowed one over a device's aperture, `InvalidArgument`, as the
  loader's read would reach frames the kernel may only map; and one past 16 MiB, `TooLarge`, the
  only bound on an object the kernel made itself (`/initramfs`'s, `/dev/log`'s), which
  `sys_memory_create`'s cap never saw. Their tests move with them.
- **Each segment is reserved lazily**, as the stack is, and **only its pages with file bytes are
  made at load**: a frame each, zeroed, its share of the file read into it through a page-sized
  bounce, then installed. The space is one no CPU has loaded, which the loader holds `&mut`, so it
  takes no lock. A segment's pages past its file bytes (its `.bss`) are zeroed on first touch, as
  anonymous memory is.
- **The pages made at load are bounded by the image**: the loader runs, as every system call does,
  with interrupts masked, and segments may name overlapping file ranges, so it counts the file
  pages it makes across segments and refuses past the image's pages and one more a segment,
  `TooLarge`. A 16 MiB image makes at most about 4,100 pages, whatever its program headers say.
- **The limits**: an image as large as a memory object, 16 MiB (`SPAWN_IMAGE_MAX` follows, in both
  `libkern`s, libos's check and `cargo xtask ports`' checks); `PT_LOAD`s claiming at most 256 MiB
  in all (`MAX_LOAD_BYTES`, the loader's own, no longer `MemoryObject::MAX_SIZE`), the bound a lazy
  anonymous mapping has, for its teardown's walk; and the file pages above. xtask's
  `refused_by_loader` mirrors each.
- **No copy beyond the image object**: the page cache, the object libos reads the file into, and
  the segments' frames.
- **The spawn report's "image materialise"** becomes the loader's reading, its bytes the file
  bytes it read. No gate matches on it.
- **`TODO(spawn-image-kvec)` resolved**, its deferral entry marked so.
- **Tests**, on a memory-object image and on a slice:
  - a segment whose file bytes cross the object's frames, each byte where its offset puts it;
  - a segment's `.bss` pages not present after the load, faulting in zero, and its last file page's
    tail zero;
  - a segment past the image refused `Truncated`; `PT_LOAD`s past 256 MiB refused `TooLarge`, and a
    200 MiB `.bss` taken, at no cost, as it is lazy;
  - segments naming one file range many times refused `TooLarge` past the image's pages, and an
    image shaped as the link script makes one, its headers inside its text, taken;
  - an image not a memory object, and a borrowed one, refused, and one past 16 MiB;
  - **every step failing in turn**: each frame and each allocation of a load refused once
    (`fail_frames_after`), and the space dropped, every frame taken given back
    (`frames_taken_by_this_thread`, `frames_freed_by_this_thread`);
  - the program headers read once: a table changed after its read moves no bound.

### A.3 A `std` program's heap on lazy memory

- **A source an engine is generic over gives its own sizes**: the arena's, the size classes' top and
  the largest mapping. The committed source keeps today's: 64 KiB arenas, classes to 2 KiB,
  16 MiB.
- **`libheap` gains a lazy source**, `AnonymousSource`: arenas and large allocations from anonymous
  mappings (`sys_memory_map` with no object), private and lazy already, released by
  `sys_memory_unmap`. Its sizes: 1 MiB arenas, classes to 64 KiB, so only an allocation past
  64 KiB takes a mapping of its own, and a mapping's 256 MiB.
- **Unmapping anonymous memory takes no allocation.** `sys_memory_unmap` reserves a list of every
  present page's frame first, to free them after the shootdown, and refuses `OutOfMemory` when it
  cannot, leaving the mapping. A freed 64 MiB buffer would then stay resident when memory is
  shortest, and `libheap`'s `unmap` drops the refusal. The kernel unmaps an anonymous mapping in
  batches of a fixed array instead, each batch shot down before its frames are freed, so an unmap
  is never refused for memory. A thread stack's unmap gains the same.
- **`LazyHeap`**, the lazy engine's `GlobalAlloc`, beside `Heap`. `std`'s allocator
  (`tools/std/library/std/src/sys/alloc/nitrox.rs`) forwards to it; every native program keeps
  `Heap`.
- **A large zeroed allocation is not written**: a fresh mapping is zero, so `alloc_zeroed` skips
  the fill for one, and `vec![0; n]` costs what it touches. A small one, from a reused slot, is
  filled.
- **A large allocation grows in place**: a lazy one's mapping is twice its size, rounded to a page,
  at most 256 MiB, which costs address space alone. A `realloc` stays put only while the old size
  and the new are both past the classes' top and the new fits the mapping, and a shrink only while
  the new size is at least half the mapping, as a mapping cannot be unmapped in part and its
  pages would stay. Every other `realloc` allocates, copies and frees, so `dealloc`, which picks
  its path from the size it is given, always meets an allocation of its own kind.
- **The invariants**: no self-reentrancy, for both; out of memory a null for the committed source,
  as `libheap.md` and `libheap`'s rules require, and for the lazy source a null only when a mapping
  cannot be had, the out of memory a fault at first touch in the program that touched.
  [`libheap.md`](../architecture/libheap.md) and `userspace/libheap/CLAUDE.md` say which source
  keeps which.
- **Tests**, on the host, for both engines, kept fit for Miri's model, which runs at the phase's end
  (Part H), not in this part: a class's boundaries at 2 KiB and 64 KiB; a large allocation's cap at
  each source's mapping; `alloc_zeroed` zero for a large and a reused small one; `realloc` in place
  within the mapping, moved and copied past it, and **a shrink across the classes' top, then a
  free and an aligned allocation of that class**, which an in-place shrink would hand a misaligned
  slot; a shrink below half the mapping moved; free and reuse across both. The kernel's batched
  unmap: a mapping of many batches, every frame freed after its batch's shootdown, with the
  kernel heap's allocations refused throughout.

### The gate

- **`std-big`**, a test port boot-probe runs in `test-qemu`, its steps in this order:
  1. a 6 MiB table of position-dependent words in its image, each checked: the image past 4 MiB,
     and every page where it belongs;
  2. a 32 MiB `.bss`, its first, last and a middle page read zero and written: segments past
     16 MiB;
  3. a 64 MiB vector, filled and checked: an allocation past the committed 16 MiB; then grown by
     half within its mapping, its address unchanged, and dropped, `resident=` falling by at least
     60 MiB;
  4. a 128 MiB `vec![0; n]`, read at a few places, with `peak=` read before and after: the second at
     most 4 MiB past the first. Made eagerly, or with its zeros written, it raises the peak by
     128 MiB, as the 64 MiB vector was dropped first.
- **The sizes are fixed against `/proc/memory`'s free on the gate's machine** (A.1), for each
  control as for the gate: a control must fail at its own line, not by running the machine out of
  memory. The 128 MiB step's control needs 128 MiB free beside the rest.
- **Controls**, each failing a line: the 4 MiB image limit put back; the segment limit tied to the
  object cap again; `std` on `Heap`; `alloc_zeroed` filling a large allocation; a segment's `.bss`
  made at load; the loader copying a page one off; `realloc` always moving; an unmap not counted
  down.

### What changes in the docs

- [`syscall-abi.md`](../spec/syscall-abi.md)'s spawn paragraph: the image read through its frames,
  16 MiB, the segments 256 MiB, the file pages made at load bounded by the image, a `.bss` zeroed on
  first touch; and `sys_memory_unmap`, never refused for memory.
- [`memory-management.md`](../architecture/memory-management.md) (the loader, the batched unmap),
  [`libheap.md`](../architecture/libheap.md), [`toolchain.md`](../architecture/toolchain.md) and
  [`userspace-build.md`](../conventions/userspace-build.md) (the limits a port meets),
  `userspace/libheap/CLAUDE.md`, and the deferral.
- **`/proc`'s**: [`service-manager.md`](../architecture/service-manager.md), whose
  `/proc/self/status` carries pid and tid only, and
  [`namespace-and-resource-servers.md`](../architecture/namespace-and-resource-servers.md)'s list of
  the kernel's `/proc` leaves.

**Built 2026-12-14**, each sub-part a commit, its tests each held by a control that fails it, the
gate by eight boots. Where it departs:
- **The gates' machine, measured** (A.1): 173 MiB managed of its 256, and 110 MiB free at the end
  of `test-qemu`. Parts D and E size their gates against it.
- **At most 64 `PT_LOAD`s** (A.2). "The image's pages and one a segment" alone grew its allowance
  with every segment, so many one-page segments naming one file page could still make 256 MiB at
  load.
- **A spawn is faster**: `test-qemu`'s 225 spawns take 455 ms, from 650, reading 49.3 MB of file
  bytes where 61.1 MB of images were copied. The load is still most of a spawn, a word at a time,
  as a racing writer needs.
- **An unmap's batch is 64 frames** (A.3), 1 KiB of stack, as an `Option<Frame>` is 16 bytes.
- **An unmapping VMA holds its range until its last shootdown.** The unmap lets its lock go for each
  batch's shootdown; with the VMA out of the tree first, as built, a map placed in that gap went over
  pages not yet cleared, and the walk then freed the new mapping's frames (the review of #509). The
  VMA now stays in the tree, marked, refusing a fault, a file fill and a second unmap, and leaves
  after the last shootdown; `map_object`'s rollback holds its range the same way.
- **`libheap`'s raw system calls rise from 5 to 7**, the lazy source's map and unmap, in a commit
  of their own, as `raw-syscalls.toml` asks.
- **The kernel heap has no failure hook**, so a load's sweep refuses its frames; its two heap
  allocations, the bounce and a VMA's box, each precede that segment's frames.
- **The gate's sizes are the plan's halved** against what was free: a 40 MiB vector and a 64 MiB
  zeroed one, so a control fails at its own line, not by running out. `std-big`'s image is
  6,492,176 bytes, its `.bss` 32 MiB. On `test-qemu`'s machine: 6 MiB resident at its start, 40 MiB
  given back on the drop.
- **The zeroed vector's cost is read by `resident=` while it lives**, at most 1 MiB. Read by
  `peak=`, as built, it was weighed against a peak the 40 MiB vector had already raised, and a
  32 MiB fill passed (the review of #509); that fill now reads 32,776 KiB, and fails.
- **Two of the gate's controls first missed**: `std` moved to `Heap` for `alloc` alone, which
  `alloc_zeroed` passed around; and a page read one off in every program, which timed the boot
  out. Moved whole, and narrowed to a segment past 4 MiB, each fails `std-big`'s line.

---

## Part B — Waits past the wait width

`TODO(server-fanout)`'s readiness mechanism (call 5), for netstack first. Kernel, ABI, `libkern`,
`libos`, `libnet`, netstack.

**Detailed 2026-12-15**, on `main` at #509's merge (`3bc8924a`), read from the wait, the wake loop,
the notification queue, the handle table, netstack's loop and `libnet`'s open. One PR, its
sub-parts in the order below. Where it departs from the phase's outline:
- **The call is a watch**, `sys_handle_watch`: a timer's "arm" is its deadline already
  (`timer_arm`), and two arms in one scheduler would be read for each other.
- **A watch lives in its object's wait queue**, one an object, and watching the object through
  another handle moves it there.
- **A direct bind is not a way out**: it clones the reference and leaves the caller's handle, and
  so its watch (`sys_ns_bind`).
- **The drop path runs by a rule of the test kernel's**, every 16th readiness record dropped, not
  by a smaller queue: a test image whose every queue was cut would drop the `ChildExited` records
  `std` and `service-mgr` read, and neither handles a drop.
- **netstack's socket count is 128**, against what a socket costs the kernel as well as netstack.

### B.1 A watch

- **`sys_handle_watch(handle, key)`**, number 31, on a handle with `WAIT` to an object a wait takes:
  an IPC channel's end, a pending operation, a timer, a thread, an interrupt. When the object is
  next signalled, or at once if it is already, the kernel posts `Ready { key }` to the caller's
  queue, and the watch is spent: it keeps its slot, its key and its reference until it is watched
  again or ends. The server watches again once it has drained the handle. A watch
  on what is already signalled posts at once, so a message landing between the drain and the
  watch is not lost.
- **Refused**: a notification channel, `Unsupported`, as a watch on one's own queue posts into
  what it watches; every kind `sys_wait` refuses, as it does.
- **`KIND_READY`, `0x0402`**, in the resource range: the key a `u64` at offset 8. The ABI hash
  moves, by a system call and a kind.
- **A watch lives in its object's wait queue**, beside the threads waiting there.
  - Every signal path drains that queue under `SCHED` into the one wake loop, `wake_all`: a
    channel's send at its empty-to-non-empty edge and its peer's close (`sched/ipc.rs`), a pending
    operation's completion, a timer's firing, a thread's end, an interrupt.
  - The loop posts a watch's record there, so no kind needs code of its own, and posting
    allocates nothing: a queue's records are reserved. A post into a full queue counts a drop.
  - A timer fires from the deadline heap whether a thread waits on it or not, so a watched timer
    fires.
- **One watch an object.** Watching through the same handle again replaces the key and never posts
  twice. Watching through another handle, which only a shared object allows, moves the watch
  there, so a handle sent and watched by its receiver takes the watch, however the sender's close
  races it. A server owns what it watches: netstack's sockets are each a channel end only it
  holds.
- **A watch holds a reference to its process's queue**, so a post never reaches a queue that has
  gone. A waitable object grows by the watch's slot, about 32 bytes.
- **Spent is not ended.** The post runs in the wake loop under `SCHED`, from the tick, a DPC or an
  exit's switch, where no reference may be let go, so it only marks the watch spent. A watch and
  its reference end only in a system call: its handle leaving, or another handle's watch moving
  it, each taking it out under `SCHED` and letting the reference go after. An object destroyed with
  a watch still in its queue lets the reference go with the queue.
- **A watch belongs to its handle.**
  - Every way a handle leaves the table passes through `HandleTable::close` or the exit's sweep: a
    close, a move by a send or a spawn's grant (each a `Claim` committed), and the exit.
  - Their `Closed`, dropped outside the table's lock as it must be, ends the watch that is the
    handle's.
  - A handle's entry marks it watched, in its spare word, so only the close of a watched handle
    takes `SCHED`: every I/O's pending operation is closed, and none is watched.
  - **A watch and a close are ordered by the table's lock.** A watch takes `SCHED`, then the
    table's lock, the ranking's order; finds its handle's entry still holding the object at the
    generation its lookup read; marks it; installs the watch; and lets both go. A close nulls the
    entry under that lock and reads its mark there. Either the watch finds the entry gone, refused
    `InvalidHandle` with nothing installed, or the close finds the mark, and its `Closed` takes
    `SCHED` to end the watch. A lookup takes no lock, so without the order a watch looked up before
    a close could install after it, for a handle gone.
  - A duplicate is not watched, and a direct bind leaves the handle, and its watch.
- **A key a server reuses carries a generation**, so a `Ready` queued for a handle since closed is
  known stale: netstack's keys are a slot and its generation.
- **An eviction counts as a drop.** A fault's record evicts the oldest other record from a full
  queue, counting nothing (`notification_channel.rs`); it counts a drop now, so an evicted `Ready`
  is never lost unseen.
- **A dropped notification means "look at everything"**: a server meeting
  `KIND_NOTIFICATIONS_DROPPED`, which the queue hands out before its records, drains every handle
  it watches, then watches each again. Watching again without draining first would post a `Ready`
  for each handle still signalled, and overflow the queue again.
- **`libkern` and `libos`**: `SYS_HANDLE_WATCH` and `KIND_READY` beside the kernel's
  (`abi-sync-check`); `Handle::watch(key)` on a waitable handle; `Notice::Ready(key)` and
  `Notice::Dropped(count)` in libos's decoding, which reads both `Other` today.
- **A port does not watch**: `std`'s runtime thread passes over a kind it does not know
  (`pal/nitrox/start.rs`). A port that needs readiness waits for `std` to route it.
- **Tests**, on the host:
  - a watch posted at a signal of each kind, and at once on an object already signalled;
  - spent after one post; a key replaced with no second post; a watch moved by another handle;
  - a watched timer fired from the deadline heap, and a watched interrupt signalled, the queue's
    reference kept through each post;
  - ended by a close, a send's move, a spawn's grant and the exit's sweep, and kept through a bind
    and a duplicate, each with its queue's reference released;
  - a close run by a test hook between a watch's lookup and its install: the watch refused, nothing
    installed; a watch installed before a close, ended by it;
  - a `Ready` into a full queue counted dropped; an eviction counted; a `Ready` the test rule drops
    into an empty queue waking a thread waiting on it;
  - a notification channel refused.

### B.2 netstack on its queue

- **netstack waits on its fixed handles and its queue**: its endpoint, control channel,
  subscription, each NIC's read and write, its session endpoint and its notification queue, 13 at
  most, inside the width.
  - Each socket's channel is watched when made, keyed by its slot and the slot's generation, and
    again after its requests are taken.
  - A `Ready` marks its socket asked, as a fired wait does today; a stale key is passed over; a drop
    marks every socket asked.
  - Its queue was never read before, and every other kind is passed over, as before.
  - The wire protocol, `libnet`'s interface and `std` do not change (Phase 8 Part C's note).
- **Its socket count is set by memory**: 128 channels (`MAX_SOCKETS`, no longer derived from the
  width).
  - An open TCP socket costs about 200 KiB. Its channel's two receive rings are in the kernel, eight
    4,224-byte slots each, 33,792 bytes, which take an order-4 block, 64 KiB. Its two 32 KiB buffers
    are each a 36 KiB memory object in netstack's committed heap, whose size classes stop at 2 KiB.
  - 128 open take 25 MiB. A closing TCP socket, its channel gone, keeps its 72 KiB up to 10 s, and
    those past 128 are aborted: 9 MiB more. Every kind pays the rings: boot-probe's cap check holds
    128 ping sockets, 16 MiB. The gates' machine has 110 MiB free (Part A).
  - 128 hold the gate's hundred and a browser's few connections a host.
- **An open retries the kernel's refusal of its lookup.**
  - The kernel holds 8 forwarded lookups an endpoint (`US_PENDING_MAX`) and completes a ninth with
    `WouldBlock`. Nothing retries it today, and `std` reads it `ErrorKind::WouldBlock`.
  - `libnet`'s open retries that status until the caller's deadline, waiting 1 ms and doubling to
    16 ms. netstack answers an open in the pass that reads it, so a hundred opens at once wait their
    turn rather than fail.
  - **netstack's refusal at its socket cap is not retried**: it answers the lookup with a channel
    whose outcome is `WouldBlock` with `NET_ERR_TOO_MANY`, which the cap check reads.
- **A name lookup retries for at most 12 s.** netstack holds six names at once and refuses a seventh
  with the bare `WouldBlock` the kernel gives a ninth forwarded lookup (`dns/mod.rs`'s `HELD_MAX`),
  so the two cannot be told apart. Both pass, as a held name ends within 6 s: `libnet`'s name
  lookup, which takes no deadline, retries either as an open does, and past 12 s fails
  `WouldBlock`, as it does at once today.
- **netstack logs the first drop it meets**, once, after looking at every socket, for the gate.
- **Other servers bounded by the width keep it** until their own trigger: the filesystems, the
  logging service, tty, clipboard, profile, the view broker, the device and storage managers
  (`deferred-decisions.md`). `TODO(server-fanout)` stays for them; its entry says how netstack
  moved.
- **Tests**:
  - netstack's dispatch, factored to take a notification: a `Ready`'s key marking its socket, a
    stale generation passed over, a drop marking all;
  - `libnet`'s open and name lookup against libos's mock, which gains a lookup refused a given
    number of times: an open past two refusals; one refused past its deadline, `TimedOut`;
    netstack's `TOO_MANY` answer returned, not retried; a name past two refusals, and one refused
    for 12 s, `WouldBlock`.
  - The mock's sleep on no handles runs its clock to its deadline, as its word wait does: it passes
    1 ms a wait whatever the wait's length, so a 12 s bound would take 12,000 waits, past the
    mock's 10,000.

### The gate

- **`std-net` opens 100 connections to the host's echo server at once**, from as many threads,
  which a barrier releases together: each sends its own 4 KiB and reads them back.
  - On the gates' machine, netstack's 20 sockets would refuse the 21st, and without the retry,
    opens past the 8th in flight would fail.
  - The host's echo server takes a thread a connection (`net_peers.rs`); the machine's 512 threads
    hold the hundred.
- **The drop path runs in every gate run**: the test kernel (`test-harness`) counts every 16th
  `Ready` a queue is posted dropped rather than queued.
  - The rule drops in `enqueue`, after the queue's edge is read, as an overflow does, so a drop into
    an empty queue signals it and wakes its waiter.
  - It logs its first drop, a line of its own, as real overflow can drop a `Ready` without it.
  - netstack meets a drop whenever it has watched sockets, and `test-qemu` requires both lines, the
    kernel's and netstack's.
- **boot-probe watches**, in every test-image gate, with no child of its own running, whose
  `ChildExited` a drop in its queue could take:
  - 80 channel ends, each with a message, watched: 64 `Ready`s behind a `NotificationsDropped` of
    16, each a key of the 80 and none twice, the test kernel's rule among the drops;
  - each drained and watched again, nothing more posted;
  - a watch whose handle was closed, and one whose handle was sent, posting nothing when its object
    is signalled. Each object is reached through another handle, watched through it with a key of
    its own after the close or the send, and that key's `Ready` is the only one: the signal came,
    and only the live watch posted;
  - a timer watched, and its `Ready` at its deadline.
- **boot-probe's cap check** holds 128 sockets and has the 129th refused `NET_ERR_TOO_MANY`
  (`sockets.rs`'s `CAP`).
- **Controls**, each failing a line:
  - netstack never watching again: the 100 connections stall;
  - netstack passing over a drop: its line is missing, and the connection whose `Ready` was dropped
    stalls, as its channel, never drained, meets no second empty-to-non-empty edge;
  - the test kernel's rule removed: the kernel's line is missing;
  - a watch left after its handle closed: boot-probe's watches;
  - the open's retry removed: connections past the 8th fail;
  - 20 sockets again: the 21st refused;
  - an eviction not counted, and the rule's drop leaving an empty queue unsignalled: host tests, as
    no gate makes a fault into a full queue.

### What changes in the docs

- [`syscall-abi.md`](../spec/syscall-abi.md): `sys_handle_watch` and its refusals; the wait
  width's note, which names what is still bounded by it.
- [`notification-format.md`](../spec/notification-format.md): `Ready`, and an eviction counted
  as a drop. Its `TermRequest = 0x0300` is the code's `TerminateRequested`, `0x0202`, corrected.
- [`handle-encoding.md`](../spec/handle-encoding.md)'s entry layout, whose `_pad2` becomes the
  watched mark.
- [`rsproto-net-ops.md`](../spec/rsproto-net-ops.md): a name refused for the six held is retried by
  `libnet`, for 12 s.
- [`notifications.md`](../architecture/notifications.md) (a server's readiness),
  [`handle-system.md`](../architecture/handle-system.md) (a watch ends with its handle),
  [`networking.md`](../architecture/networking.md) (netstack's loop, its count, the retries),
  and the deferral.

**Built 2026-12-15**, each sub-part a commit, its host tests each held by a control that fails it
(eleven in the kernel, four in `libnet`), the gate by six controls over five boots. Where it
departs:
- **A watch is named by its handle alone**: the handle table is one for the machine, and a
  handle's generation makes it unique over time, so `Closed` grows by a word, with no pid beside it.
- **The kernel's line is said at the next receive after the rule's first drop**: the rule runs
  under `SCHED`, where a `kprintln` would take the serial lock under rank 1.
- **The rule runs in CI's host tests too**, switched on by a test for its thread, so its place in
  `enqueue`, after the edge, is held there and not only by a boot.
- **`abi-sync-check` holds the notification kinds**, which no family held before `KIND_READY` was
  written in both `libkern`s.
- **libos's mock**: a sleep on no handles runs its clock to its deadline, as a word's wait does; a
  server's lookups refused a given number of times; each watch kept, with no `Ready` of its own.
- **80 posts give 64 `Ready`s behind a drop of 16 with the rule or without it**: the rule takes
  five of the sixteen and the overflow eleven.
- **boot-probe's absences were first shown beside a watch through another handle**, which moves a
  watch a close left behind, so the control of that close passed. The object is now shown
  signalled by a wait on its other handle, with nothing posted, before the live watch is made.
- **netstack met a real overflow without the rule**, in its control's boot: its line came without
  the kernel's, which is why the rule says one of its own.
- **`kernel/src/sched`'s `unsafe` rises from 24 blocks to 25**: the wake loop's read of a watch's
  queue through the pointer its `Ready` carries.
- **A watch marks its handle before `SCHED`, not under it**: the table's lock is plain, and a plain
  lock taken under `SCHED` deadlocks against a tick on the CPU of its holder. The mark names the
  handle's generation and is read under `SCHED` without the lock. Debug builds now assert that no
  plain lock is taken under `SCHED`.
- **A watch through another handle is refused while the object's watch stands unspent**, not
  moved: a move let any holder of a shared object take another's watch unseen.
- **A full queue gives up its oldest `Ready` for any other kind**: a queue of `Ready`s dropped an
  arriving `ChildExited`, which nothing recovers.

---

## Part C — A window for a `std` program

`libkern`, `std`'s patch, `libos`, xtask.

**Detailed 2026-12-15**, on `main` at #511's merge (`6083863b`), read from `libkern`'s `mem`, our
`std`'s start and `os` module, `libos`'s handles, `libsurface`'s and `libui`'s windows, the ports'
build, the image's packages, the profile server's projection and the test image's gates. One PR,
its sub-parts in the order below. Where it departs from the phase's outline:
- **The feature removes, and a port turns it on**: `beside-std`. Cargo unifies a crate's features
  across a build, and `libui` and `libsurface` take `libkern` with its defaults, so a feature
  native programs turn on could not be left off a port's copy. A feature that removes is
  non-additive, which Cargo's convention advises against; here only a port may name it, and a
  check holds that no native crate does.
- **`std::os::nitrox` gives the namespace alone**: a window, a font and every other service are
  reached through it. A `File`'s or a `TcpStream`'s handle stays `std`'s, as nothing in this phase
  needs one.
- **The gate is `check-terminal`'s**, not `check-input`'s: a port is run from a shell, as a person
  runs one, and `check-terminal` has the shell. `check-input`'s windows are the test image's
  services, whose order and focus its phases depend on.
- **A launcher entry needs only the build**: the profile server already merges every package's
  `applications/` at `/applications` ([`desktop-entry.md`](../spec/desktop-entry.md)), and only the
  image's staging writes one package's. No gate logs in to a test image, so a host test holds it,
  and `nxweb`'s entry in Part E is the first a gate lists.

### C.1 Native crates beside `std`

- **`libkern`'s `beside-std` feature leaves out its `mem*`**: `memcpy`, `memmove`, `memset` and
  `memcmp`, which `std`'s copy, built with `rustc-dep-of-std`, provides. A port names it on its own
  `libkern` dependency, and Cargo's unification turns it on for every crate in the port's build that
  reaches `libkern`.
  - **No native crate may name it**: a program built without `libkern`'s `mem*` links
    `compiler_builtins`' weak ones, which this target misplaces (`libkern/src/mem.rs`; decision log,
    2026-06-23, Phase 2 slice 4's Part 3), and would fail at its first copy, not at its link.
  - **Every port that reaches `libkern` must name it**, not one alone: `cargo xtask ports` builds
    the workspace whole, and Cargo unifies features across its members, so one port naming it
    would cover another's omission.
  - **A host test in xtask holds both**, reading each manifest's dependency entries on `libkern`:
    one under `userspace/` naming `beside-std` fails it, and so does a port reaching `libkern`
    without naming it. `libkern`'s own `[features]`, which defines it, is not a dependency entry.
  - Without it a port fails its link, on the four symbols defined twice, as the spike found.
  - **CI lints `libkern` without it too**: its userspace clippy runs with `--all-features`, which
    compiles out `mem.rs`, the four functions every native program links. A run of `libkern` with
    no features joins it, as the kernel has one for its own code a feature compiles out.
- **`std::os::nitrox::namespace::root()`**, in a new file of our `std` beside `random`, marked
  stable as `random` is: the raw handle of the namespace the program resolves names in, held by
  `std` for the program's life (`pal/nitrox/start.rs`'s `ROOT`), or `None` if it was handed none.
  Its right is `LOOKUP`, as `libos::boot` reads a native program's.
  - **A port borrows it**:
    `unsafe { Ref::<Namespace, NsReadOnly>::from_raw(RawHandle(raw), Rights::LOOKUP) }`. The
    `unsafe` is the port's, and its argument is `std`'s documented promise that the handle stays
    open. Never a `Handle`, which would close it on drop.
  - **`None` reaches no spawned port**: a spawn given no namespace hands the child its parent's
    root (`libos::Spawn::namespace`). The window opening through it holds the `Some` and its
    `LOOKUP`, as a root without that right fails the first lookup.
- **Two copies of `libkern` and `libos` in one program**: `std`'s, in the toolchain's library, and
  the port's, from `userspace/` by path.
  - **Their types are distinct**: a handle passes between them only as a raw value, as above.
  - **What each holds statically, checked**:
    - `libos`'s `UNWATCHED`, the count of polls that left an `Op` unregistered. Each copy has its
      own, read only by its own `block_on`, so neither sees the other's.
    - `libkern`'s `CLOSED`, which is test-only.
    - `librsproto`, `libdraw`, `libinput`, `libsurface` and `libui` hold none.
    - **A host test holds it**: it reads the seven crates' sources and fails a non-test `static`
      holding state, an atomic, a cell, a lock or a `static mut`, past `libos`'s `UNWATCHED`.
  - **The runtime stays `std`'s**: its thread owns the notification queue, and the heap is `std`'s.
    The port's crates reach `libheap`'s `LazyHeap` in `std`'s copy through `alloc`, as the global
    allocator.
- **What a port's build gains**:
  - `libkern`, `libos`, `librsproto`, `libdraw`, `libinput`, `libsurface` and `libui`, by path.
  - `libdraw`'s eight crates, at the versions `userspace/Cargo.lock` holds, whose licences
    `assets/licenses` already carries:
    - `ab_glyph` 0.2.32, `ab_glyph_rasterizer` 0.1.10, `owned_ttf_parser` 0.25.1, `ttf-parser`
      0.25.1 and `libm` 0.2.16;
    - `miniz_oxide` 0.9.1 and `adler2` 2.0.1, its inflate;
    - `core_maths` 0.1.1, `ttf-parser`'s floats without `std`.
  - **`ports/Cargo.lock` gains them, pinned by `cargo update --precise`** to userspace's versions,
    as a fresh resolve takes the newest published (`ab_glyph` 0.2.33, `owned_ttf_parser` 0.25.3).
    Userspace's lock is untouched.
  - **The two copies' names stay apart**: Cargo passes the port's as `--extern`s by path, which
    rustc takes over the sysroot's, where `std`'s are, as the spike built.
  - `ports::CRATES` gains those eight. **Its check leaves out the crates from `userspace/`**, by their
    manifest's path, which today it would count as linked from outside the workspace. It keeps
    `third_party/`'s, `getrandom` and `ureq`, which are path sources too but whose licences ship
    (`shipped_crates`). A host test of the filter runs over a tree that holds both.
- **The rules change with it**: `userspace/CLAUDE.md`'s *What `std` stands on* gains how a port
  takes our crates, and `libkern/CLAUDE.md` gains the feature and who may name it.

### C.2 A port on the desktop

- **Each launcher entry is staged in the package that ships its program**, not in the coreutils
  package alone (`rootfs.rs`).
  - `GRAPHICAL_APPLICATIONS` stays the one list. **It is checked against every package the build
    defines, in every mode**: system, coreutils, ripgrep, fetch and test. An entry no package ships
    fails every build, as one the coreutils package lacks does today, so dropping `nxedit` from the
    release still fails it.
  - **Each entry is staged into its package if this mode stages that package**, so a release build
    skips `std-window`'s along with the test package.
  - **The rule moves out of `rootfs.rs`'s inline loop** into two functions, which the build and its
    host test both call: the entries a package carries, given its programs, and an entry no
    package ships.
  - `package_bytes` already hashes each package's entries, by its programs, so a package's store
    path moves with them.
  - The release root keeps its three entries in the coreutils package. The test package's entry is
    inside its own store directory, which only a test root has and `check-images` allows.
- **`std-window`**, a test port, a member of the ports workspace and of `TEST_PORTS`, its entry in
  the test package as "Port Window".
  - **It opens a `libui` window** through the namespace `std` gives: a title bar with its close
    button, a swatch, and a button.
  - **It says where they are**: its window's origin, from the compositor's `Configure`, and the
    screen rectangles of its swatch, its button and its close button, each on a line of its own.
  - **A click on the button** turns the swatch green and prints `std-window: clicked`.
  - **A key** turns the swatch blue and prints the key's code.
  - **The close button** ends the program, after it prints `std-window: closed`, with exit status
    `0`.
  - Its lines go to its stdout, the terminal it was run from, whose grid `nxterm` logs to serial.

### The gate

- **`check-terminal`, at its end, runs `std-window` from the shell**:
  - It takes a screendump before the launch and keeps it.
  - It reads the program's rectangles. In the kept screendump, the swatch's centre must be none of
    the swatch's three colours: grey `0x808080`, green `0x00A000` and blue `0x0000C0`. The test
    desktop's teal is `0x13525D`, and the terminal's colours are its theme's. So a window that never
    drew, or a sample at the wrong place, cannot pass.
  - It samples the swatch's centre: grey, the window drawn.
  - It clicks the button: `clicked`, and the swatch green.
  - It types `k`: the key's line, and the swatch blue.
  - It clicks the close button: `closed`, the shell's prompt again, and the swatch's pixel none of
    the three.
  - **Each sample polls screendumps** until its colour comes, or 10 s pass, as `check-display`'s
    `settle_and_capture` does. The program prints as it handles an event, before its frame is
    composited, and a closed window leaves the screen on the compositor's turn.
- **xtask's host tests**:
  - A package's entries are those whose programs it ships: a port's is staged in its own package,
    and an entry no package ships fails the build.
  - A dependency on `libkern` under `userspace/` names no `beside-std`, and every port's does.
  - The seven crates hold no state in statics past `UNWATCHED`.
  - The licence check's filter leaves out `userspace/`'s crates and keeps `third_party/`'s.
- **Controls**, each failing a line:
  - `beside-std` dropped from `std-window`'s manifest: the port's link fails, on duplicate `mem*`;
  - the window never committed: the grey sample;
  - the click not routed to the button: `clicked`;
  - the key not routed: its line;
  - the close button doing nothing: `closed`;
  - the entries staged in the coreutils package alone: the host test;
  - a native crate naming `beside-std`, or `std-window` not naming it: the host test;
  - an atomic `static` added to `libui`: the statics' host test;
  - the filter by path source alone, dropping `ureq`: its host test;
  - an `unsafe` with no `SAFETY` comment in `mem.rs`: the new clippy run.

### What changes in the docs

- [`toolchain.md`](../architecture/toolchain.md): the `os` row gains `namespace::root`, and a
  section says how a port takes our crates: the feature, the two copies, the borrowed root.
- [`desktop-entry.md`](../spec/desktop-entry.md): the build stages each package's own entries.
- [`qemu-integration-tests.md`](../conventions/qemu-integration-tests.md): `check-terminal`'s
  paragraph gains the port run at its end.
- `userspace/CLAUDE.md` and `userspace/libkern/CLAUDE.md`, as above.

**Built 2026-12-15**, one commit, its host tests and the gate each held by a control that fails
it. Where it departs:
- **`std` reaches its root through `crate::sys::start`**: `os/` is outside `sys`, whose `pal` is
  private, and `sys` re-exports the platform layer.
- **`std`'s copies are built by `-Z build-std`**, in a resolve of their own, not taken from a
  sysroot: the ports build that way, so a port's `beside-std` never reaches them.
- **`owned_ttf_parser` 0.25.1 is yanked on crates.io.** Both locks hold it, as userspace's did
  before, and Cargo builds a yanked version a lockfile names; a move to 0.25.3 is the native
  programs' change as much as the ports'.
- **`std-window` is 346 KB**, and its step runs at the gate's end, in the second window's new tab,
  so no earlier step meets its window.
- **The swatch's first-sample control draws it `0x818080`**, one off grey, rather than committing
  nothing: a window that commits nothing never prints its targets, and its first colour is what the
  sample reads.

---

## Part D — Blitz on Nitrox

The engine, built for the target and run there. `ports/`, `third_party/`, the fonts, xtask.

**Detailed 2026-12-16**, on `main` at #513's merge (`dcb74294`). It was read from:
- Blitz 0.3.0-beta.6's source, and beta.7's manifests as crates.io publishes them;
- `anyrender_vello_cpu`, `vello_cpu` and `fearless_simd`;
- Stylo's thread handles, and `compiler_builtins`' maths;
- the ports' build, and the image's fonts, licences and live root;
- `test-qemu`, and CI's caches;
- the spike of 2026-12-14, run on the guest for the first time.

One PR, its sub-parts in the order below. Where it departs from the phase's outline:
- **Blitz 0.3.0-beta.7, not beta.6**, the maintainer's call (2026-12-16): beta.7 was published on
  2026-12-09. It takes:
  - Stylo 0.25, Parley 0.14, and `anyrender` 0.16 with `anyrender_vello_cpu` 0.20 and `vello_cpu`
    0.5;
  - Rust 1.96, which our nightly, 1.99, passes.

  The measurements below are beta.6's. **The build runs the spike on beta.7 first**, fetching its
  crates, and states what moved before anything is committed.
- **The render is pinned to AVX2 by a patch of ours to `anyrender_vello_cpu`**, which is vendored.
  Neither 0.19 nor 0.20 lets a caller choose `vello_cpu`'s SIMD level, which it detects when it
  runs. Our kernel enables x87, SSE and AVX in `XCR0` (`arch/x86_64/fpu.rs`), not AVX-512, so a
  gate's host with AVX-512 and its guest would otherwise pick different levels.
- **The peak is the process's own**: `/proc/self/status`'s `peak=`, which Part A built, not
  `/proc/memory`'s low-water mark. The process's peak is what the render costs; the machine's moves
  with everything else running.
- **Fourteen crates are MPL-2.0**, which the dependency bar did not name. They are accepted by name,
  each with a note beside its licence saying where its source is (the maintainer's call,
  2026-12-16).
- **The test live image gets a ceiling of its own, 80 MiB**, the maintainer's call (2026-12-16),
  made again after the review once its cost was measured.
  - **The live root is a RAM disk**, held in the guest's memory for the whole session
    ([`boot-flow.md`](../architecture/boot-flow.md)), so each MiB of root is a MiB the kernel
    cannot manage.
  - **On the 256 MiB gate machine**, `check-copy` passed with the test live root at 50, 64 and 80
    MiB, and `check-storage` at 80. The review's run at about 100 MiB left 26 MiB free, and the
    copy failed. At 128 MiB the machine printed nothing in 400 s.
  - **D brings the test live root to about 65 MiB.** That is today's 33.0 MB staged, plus the port
    (about 10 MB), the faces (2.9 MB) and the licences (about 1.8 MB), and the 18 MiB the build
    adds for slack and the partition table. E's `nxweb` would bring it to about 75 MiB, and E
    measures again before adding it.
  - **The release stick keeps 64 MiB.** Its root is 39 MiB today, from 21.2 MB staged, and about
    43 MiB after D. If `nxweb` is about `blitz-render`'s 10 MB plus `fetch`'s 2.2 MB, E brings it
    to about 55 MiB. That is an estimate, not a measurement.
  - **The build puts the test ceiling beside `LIVE_ROOT_MAX_MIB`**, its reason the machine's
    memory, and corrects that constant's comment, which says the release root stages about 8 MiB.

### What the detail pass measured (2026-12-16)

The spike was rebuilt with today's toolchain at `release-small` and run in `test-qemu`, from a
boot-probe step kept in the scratchpad, not the repository:
- **It renders on Nitrox**:
  - it exits with 0;
  - parse takes under 1 ms, style and layout 1 ms, and paint 14 ms (6 ms on the Linux host);
  - its peak is 21.6 MB, and 19.2 MB is resident at its end.
- **Its pixels are Linux's, byte for byte, at the same level**: AVX2 on both. The FNV-1a hash of the
  1024×768 buffer:
  - `d2ebce8aabcd9fe3` on both for the spike's page;
  - `4c3b1f4c125b7d39` on both once the page gained a rotation, a skew, `color-mix`, and linear,
    radial and conic gradients in Oklab and OKLCH. Each of these is drawn.

  On Nitrox, `sinf`, `powf` and their kin come from `compiler_builtins`' port of `libm`, where
  Linux takes glibc's; these pages met no difference.
- **Blitz styles on the calling thread by default** (`StyleThreading::Sequential`), so Stylo's pool
  is never started.
- **The census of beta.6's 213 crates** for the target, beside the spike's own:
  - **By licence**: 154 MIT or Apache-2.0, or a choice of the two; 22 Unicode-3.0, ICU4X's; 14
    MPL-2.0; the other 23 BSD, Zlib, 0BSD or Unlicense, alone or offered beside MIT and Apache-2.0.
  - **24 have a build script**, each generating Rust: Stylo's properties, ICU's data, `libm`'s
    configuration and the like. None compiles C.
  - **18 of its registry crates publish no licence file**, and the five it took by path publish
    none either. Beta.7 makes it 24 (D.1).

### D.1 The crates

- **Blitz's published crates, pinned with `=0.3.0-beta.7`**: `blitz-dom`, `blitz-html`,
  `blitz-paint` and `blitz-traits`. With them, at the versions beta.7 takes:
  - `anyrender` and `anyrender_vello_cpu`;
  - `parley`, for the `FontContext` a port builds;
  - `peniko`;
  - `fearless_simd`, for the level.
- **Their features**:
  - `blitz-dom` without its defaults, with `svg`, `woff` and `floats`. Real pages need floats, which
    Blitz leaves off.
  - `blitz-paint` without its defaults, with `svg`.
  - Off:
    - `system-fonts`: Parley's `fontique` finds none here, and a port hands it its own;
    - `accessibility`, and `custom-widget`, which needs it;
    - `text-transform-icu`, leaving `std`'s case mapping;
    - `file-input`, `complex-scripts`, `writing-mode` and `parallel-construct`;
    - `scrollbars`, which is E's question.
- **Stylo 0.25, vendored in `third_party/stylo`** as crates.io published it, with one change in its
  patch list:
  - **The change**: in `global_style_data.rs`, a target that is not Unix, Windows or wasm32 takes
    wasm32's `DummyThreadHandle`, a handle that joins nothing.
  - Its four `cfg` arms are 0.24's, which the spike patched; docs.rs's source of 0.25.0 has them
    unchanged.
  - The only thread it would join is in Stylo's pool, which sequential styling never starts.
  - Stylo 0.24 is 323 files and 5.9 MB; 0.25 is counted by the build.
- **`anyrender_vello_cpu` 0.20, vendored in `third_party/anyrender_vello_cpu`**, with one change:
  `VelloCpuImageRenderer::with_settings(width, height, settings)`, which hands
  `vello_cpu::RenderSettings` to its painter's `RenderContext`.
  - **The painter keeps the settings for every painter it makes.** `pattern_pixmap` draws a
    pattern's tile in a painter of its own, made with `VelloCpuScenePainter::new` and so the
    detected level. An SVG `<pattern>` would otherwise escape the pin on a host with AVX-512.
  - **`resize` already keeps them in 0.20**, through `reset_with`; 0.19 rebuilt with
    `RenderContext::new`.
  - **`vello_common`'s pixel conversions also detect their own level**: premultiply, unpremultiply
    and RGBA to RGB. They are integer arithmetic, so the result is the same at every level, and
    they stay unpatched.
  - 0.20's source is 1,493 lines; the change is about thirty.
- **Both are named in `ports/Cargo.toml`'s `[patch.crates-io]`**, as `getrandom` and `ureq` are.
  Upstream's rule for Stylo and `anyrender` is that fixes go there; ours stay ours, as Phase 7's and
  8's did.
- **The MPL-2.0 crates, by name**:
  - Stylo's six: `stylo`, `stylo_atoms`, `stylo_derive`, `stylo_dom`, `stylo_static_prefs` and
    `stylo_traits`;
  - `cssparser`, `cssparser-macros` and `selectors`;
  - `app_units`, `dtoa-short`, `to_shmem`, `to_shmem_derive` and `uluru`.

  `stylo_taffy` offers MPL-2.0 or MIT or Apache-2.0, and we take MIT.
  - **`userspace/CLAUDE.md`'s licence line names them**, and Unicode-3.0, which is permissive.
  - **Each one's directory in `assets/licenses` holds a `SOURCE` note**, which ships at
    `/system/licenses` beside its text, as MPL-2.0's §3.2 asks of a binary. It names either:
    - its crates.io page at its version; or
    - for `stylo`, `third_party/stylo` in this repository, with its patch.
  - **A host test holds it**: it fails a licence text naming the Mozilla Public License in any
    other crate's directory, and one of the fourteen's without its note. A further MPL crate is a
    new decision.
- **The licence texts**:
  - **`cargo xtask licences`**, new, copies each crate's `LICENSE*`, `COPYING*` and `NOTICE*`
    from Cargo's registry into `assets/licenses/<crate>/`.
    - **It covers every crate `shipped_crates` names**, not only those with no directory: it
      writes a crate's files whose registry text differs from ours, so a bump that changes a
      licence is caught.
    - **It writes a crate's directory whole or not at all**, built beside it and renamed into
      place, so an interrupted run leaves no half-copied directory that `dependency_licences`
      would accept.
    - It lists the crates that publish no licence file, whose texts a person adds.
    - The check stays `dependency_licences`'s.
  - **A `SOURCE` note names its crate's version**, and the host test fails a note whose version
    is not the one `ports::CRATES` holds, so a bump of an MPL crate fails until its note moves.
  - **The 24 that publish none at beta.7** take their texts from their repositories at the
    published version, as each one's `repository` names. They are counted from beta.7's published
    archives:
    - Stylo's six;
    - Blitz's four, `blitz-dom`, `blitz-html`, `blitz-paint` and `blitz-traits`, with
      `stylo_taffy`. The spike took them by path from a checkout, so its census did not count them;
    - `parley_web`, new at beta.7;
    - `taffy`;
    - `anyrender`, `anyrender_svg` and `anyrender_vello_cpu`;
    - `selectors`, `app_units`, `to_shmem` and `to_shmem_derive`;
    - `wuff`, `void`, `debug_timer` and `image_filters_types`.
  - Beta.6's registry crates hold 339 licence files, 1.7 MB.
  - **They ship in every image from D**: `shipped_crates` takes `ports::CRATES` whole, test ports'
    crates among them. E's `nxweb` ships them in the release, and holding them back a part would
    need a second list.
- **`ports::CRATES` gains them**, about 240 entries, and moves to a file of its own,
  `tools/xtask/src/ports/crates.rs`. `ports/Cargo.lock` gains about 215 packages; `userspace/`'s
  lock is untouched.
- **`blitz-render` is built at `release-small`**: 10 MB at beta.6, under spawn's 16 MiB.
  - **It is not in `SMALL`**: `cmd_shipped` builds every member of `SMALL`, and every release
    build runs `cmd_shipped`.
  - **A list of its own, the test ports built at `release-small`**, is built by `cmd_ports`
    alone, where the other test ports are.
  - **`build_small` takes the list it builds**, and `userspace_bin_path` resolves both lists to
    the same directory.

### D.2 Fonts

- **Seven faces join `assets/fonts`, so that every bold a page asks for is a face of its own.**
  Blitz never draws a synthesised bold: `blitz-paint` applies a synthesis's skew, but not its
  embolden, and its `font-embolden` feature is macOS-style stem darkening, not a bold.
  - **The four the outline named**: DejaVu Serif, Serif Bold, Sans Oblique and Sans Mono Oblique.
    With those alone, `fontique` matches bold italic sans to Sans Oblique, at regular weight, where
    today it takes Sans Bold, skewed. Bold mono draws regular too.
  - **Three more, the maintainer's call (2026-12-16)**: Sans Bold Oblique, Sans Mono Bold and Sans
    Mono Bold Oblique.
  - **Serif italic stays synthesised**, a skew of Serif or Serif Bold, which Blitz draws.
  - **They are 2,863,252 bytes**, from DejaVu 2.37 as Ubuntu packages it, at 2.37-8:
    - Serif and Serif Bold from `fonts-dejavu-core`, which also holds Sans and Sans Bold;
    - Sans Oblique and Sans Bold Oblique from `fonts-dejavu-extra`;
    - the three Mono faces from `fonts-dejavu-mono`, which also holds Sans Mono.

    `DejaVuSans.ttf` in `assets/fonts` is the core package's, byte for byte. Nothing is fetched.
  - `LICENSE-DejaVu.txt` covers them all, and its header, which names `fonts-dejavu-core`, gains
    the other two packages.
- **`/system/fonts` stages every `.ttf` in `assets/fonts`**, not the theme's faces alone, so the
  faces a page may use are by construction the ones the host renders with. The theme names two of
  them, as before. Terminus's `.psf` is the console's and stays out.
- **A port reads the collection at start**, not compiled in:
  - it registers each `.ttf` in the directory it is given, **in name order**, with `fontique`'s
    `Collection::register_fonts`, system fonts off;
  - `fontique` groups faces by family name, so DejaVu Sans gains its obliques, and DejaVu Sans Mono
    its bold and obliques.
- **The generic families map by family name**:
  - `serif` is DejaVu Serif;
  - `monospace` is DejaVu Sans Mono;
  - `sans-serif`, `system-ui` and the rest are DejaVu Sans.

### D.3 A page rendered in a gate

- **`blitz-render`, a test port**: `blitz-render [--simd avx2] FONTS PAGE OUT`.
  - **Its arguments**:
    - `PAGE` is a file, or `-` for its own page, compiled in;
    - `OUT` is a PPM to write, or `-` for none;
    - `--simd avx2` or `--simd sse4.2` narrows the detected level (`Level::as_avx2`,
      `Level::as_sse4_2`), and is refused where the CPU lacks it; without it, the detected level is
      used.
  - **It refuses what would render nothing**: a fonts directory with no face in it, and a buffer
    of fewer than 256 distinct colours. Anti-aliased text and gradients make thousands, so a blank
    page, or one drawn without fonts on both sides, fails instead of agreeing with itself.
  - **It renders** a viewport of 1024×768 at scale 1 in the light scheme, on white: the document is
    parsed, resolved, and painted by `blitz-paint` into `anyrender_vello_cpu`'s buffer, its
    renderer made `with_settings` at the level.
  - **It prints three lines on stdout**:
    - `blitz-render: pixels <hash>`: FNV-1a over the buffer;
    - `blitz-render: bands <hash per 64 rows>`, so a difference says where it is;
    - `blitz-render: took parse <ms>, style and layout <ms>, paint <ms>; peak <bytes>; simd
      <level>`. The peak comes from `/proc/self/status` where there is one.
- **Its page** has:
  - blocks and inline text in serif, sans and mono, bold and italic;
  - a float, a flex row, a grid and a table;
  - borders, rounded corners and shadows;
  - linear, radial and conic gradients in Oklab and OKLCH;
  - a rotation, a skew and opacity;
  - an inline SVG, and `color-mix`.

  That is the spike's page and its additions, with the float and the SVG.
- **In `test-qemu`, boot-probe runs it** as a stage: `/bin/blitz-render --simd avx2 /system/fonts -
  -`. It requires an exit with 0 and the three lines, which it prints; its own verdict is that the
  page rendered.
- **xtask compares**:
  - **Before the boot**, it builds `blitz-render` for the host, at the same profile with our
    toolchain, and runs `blitz-render --simd avx2 assets/fonts - -`.
  - **After the boot**, the guest's `pixels` line must be the host's. On a mismatch, it names the
    bands that differ.
  - **It fails, never skips**:
    - a host whose CPU has no AVX2, saying so;
    - a host render that exits with anything but 0;
    - a guest that prints no `pixels` line.
  - **The guest has AVX2 in every gate**: `-cpu host` under KVM, and `-cpu max` under TCG, which
    QEMU's 7.2 and later emulate with AVX2. The kernel enables AVX wherever CPUID offers it.
- **If D.3's page meets a difference that is not a bug**, a last bit apart between the two
  `libm`s, the bands say where. The build then either takes the cause out of the page, or gives
  the comparison a tolerance, per channel and per pixel count, and says which.
- **The time and the peak are printed, not held**: E sizes from them.
- **CI**:
  - `ports/target` joins both caches. Their keys already hash `ports/`'s lock and manifests.
  - The harness group saves its host build of `blitz-render` under a key of its own.
  - The build measures what Blitz adds to `cargo xtask ports` on CI's four cores: here, the spike
    took 3 minutes for the target and 3 for the host, at 16 threads.
- **xtask's host tests**:
  - a licence text naming the Mozilla Public License only in the fourteen's directories, each with
    its `SOURCE`;
  - `/system/fonts` staging every face in `assets/fonts`;
  - `blitz-render`'s bands line parsed, and a differing band named.
- **Controls**, each failing a line:
  - the guest's buffer with one pixel changed: the hash, and the one band;
  - an empty page, or no faces, on both sides: `blitz-render`'s refusal;
  - a face left out of `/system/fonts`: the hash;
  - Stylo's arm removed: the port's build;
  - `blitz-render` exiting with 1: boot-probe's verdict;
  - an MPL text in another crate's directory, or a `SOURCE` note missing: the host test.
- **And a measurement**: the guest at `--simd sse4.2` against the host at AVX2, which says whether
  the pin carries weight on this page. The review's probe found it does on some scenes: a rotated
  clip over translucent OKLCH gradients hashed differently at AVX2 and at SSE4.2.

### What changes in the docs

- [`toolchain.md`](../architecture/toolchain.md): a section on the engine:
  - its crates, features and two patches;
  - the level pin;
  - how a port reads its fonts.
- [`theme-toml-schema.md`](../spec/theme-toml-schema.md): `/system/fonts` holds every face the
  build ships, two of which the theme names.
- [`qemu-integration-tests.md`](../conventions/qemu-integration-tests.md): `test-qemu`'s paragraph
  gains the page, rendered and compared.
- `userspace/CLAUDE.md`: the licence line.
- `third_party/stylo/PATCHES.md` and `third_party/anyrender_vello_cpu/PATCHES.md`.

**Built 2026-12-16**, in five commits: Stylo and `anyrender_vello_cpu` as crates.io published
them, each one's change, and the part itself. Its host tests and the gate are each held by a
control that fails them. Where it departs:
- **The spike ran on beta.7 first**, as planned. Its page renders on the guest as on the host,
  `402cfbb9af0b32f9`, in 9 ms of paint and a 21.9 MB peak. From beta.6, only the gradients' band
  moved, alike on both sides. Its 44 new crates, 13.7 MB, were fetched with the maintainer's leave.
- **`blitz-render` is 8.5 MB**, as it reads its faces rather than compiling them in. It is in a
  list of its own, `ports::SMALL_TEST`.
- **The levels draw four pixels of its page apart**, each one step in one channel, in its text. The
  guest at SSE4.2 renders `724aac85ff68da50`, the host's own SSE4.2 picture, against AVX2's
  `eeb139d78056c240`, so the pin carries weight.
- **The pattern painter's settings change nothing on any page tried**: pattern tiles of rotated,
  translucent gradients drew alike at both levels. That part of the patch is held by reading.
- **On the guest** it parses in 62 to 73 ms, most of it reading 4.7 MB of faces through the
  filesystem server, styles and lays out in 2 ms, paints in 10, and peaks at 24.3 MB.
- **The licences**: `cargo xtask licences` wrote 161 crates' texts, and left the 72 already there
  unchanged, which is its first check. The 24 that publish none took theirs by hand:
  - Blitz's checkout for its eleven, `anyrender`'s three and `image_filters_types` among them, whose
    files GitHub's hashes show are the same;
  - `cssparser`'s MPL text for the ten MPL crates that ship none;
  - three downloaded with the maintainer's leave: `taffy`'s, `wuff`'s and `void`'s.

  `/system/licenses` holds 256 crates' texts, in every image.
- **`LICENSE-DejaVu.txt` is unchanged**: the three DejaVu packages ship the same copyright file,
  byte for byte, so it covers the new faces as it is.
- **The Stylo patch is safe on firmer ground than the detail said.** `PlatformThreadHandle` is only
  what `get_thread_handles` reports of the pool's threads, which nothing calls. The pool joins its
  threads through `std`'s handles, so styling in parallel would be safe too.
- **A live image sizes its roots by blocks, not bytes**: each file rounded up to whole 4 KiB
  blocks, and a block for each directory. The test live image's `install-root.img`, sized by bytes
  and 4 MiB more, ran out of blocks under 185 more licence directories of small files. The release
  live root is 46 MiB and the test live root 65 MiB, as predicted.

---

## Part E — The browser

`nxweb`, a port: a window, a page, the network, navigation. Two libraries beside it in `ports/`,
boot-probe, xtask.

**Detailed 2026-12-16**, on `main` at #515's merge (`72ba5e42`). It was read from:
- Blitz 0.3.0-beta.7's traits and document: its providers, events, scrolling, forms and resource
  handlers. Its own shell and browser, at beta.6, for how an embedder drives a document;
- `fetch`, and `ureq` 3.6's redirects, statuses, body limits and compression;
- `libui`'s windows, custom node, text field and scrollbar; `libsurface`'s events and waits;
  `nxterm` and `std-window`;
- the clipboard, the image's packages and launcher entries, and an application's namespace;
- `test-qemu`'s host peers, and boot-probe's check of `fetch`;
- `openssl s_server -HTTP`, tried here.

One PR, its sub-parts in the order below; the two libraries are built first, each one's move a
commit of its own. Where it departs from the phase's outline:
- **E adds no crate.**
  - `ureq`'s `gzip` takes the `flate2` the build has, with the same backend.
  - PNG, JPEG, GIF and WebP decode already: `blitz-paint`'s `svg` turns on `image`'s four
    decoders, through `anyrender_svg`.
  - `data-url`, `form_urlencoded` and `keyboard-types` are linked already.
  - **No brotli**: `ureq` 3.6 takes `brotli-decompressor` 5, where the build has 6.4 for WOFF2. A
    server sends gzip to a client that offers nothing else.
  - **Cookies are a jar of ours**, held for the window's life, the maintainer's call (2026-12-16).
    `ureq`'s `cookies` feature would bring `cookie_store` 0.22 and nine more crates, seven of them
    linked. Neither has a public-suffix list.
- **Two libraries, as a helper with two consumers belongs below both**: the rule
  `userspace/CLAUDE.md` § *Crate layering* gives its own crates, applied to the ports.
  - **`libhttps`**: `fetch`'s agent, trust, CPU check and words for a failure, moved there. It
    follows redirects itself, and keeps each hop's cookies in a jar when given one. It also holds
    the address rule: no scheme means HTTPS. `fetch` and `nxweb` take it.
  - **`libpage`**: Blitz as these ports configure it, from `blitz-render`. It reads the faces and
    names the generic families, narrows the SIMD level, and paints a document into an RGBA buffer,
    with its hash and bands. It also serves `file:` and `data:` resources. `blitz-render` and
    `nxweb` take it.
- **The scrollbar is the desktop's**: `libui`'s, beside the page and always shown, the maintainer's
  call (2026-12-16). Blitz's own `scrollbars` stay off. They are overlay bars that fade on a timer,
  which a gate comparing pixels would have to wait out. A page's inner scroll boxes scroll by the
  wheel without a bar.
- **The gate is one of its own, `check-web`, and boot-probe runs `nxweb` there**, not a shell:
  - the test image's `nxterm` runs as a service in the root's namespace, which binds no
    `/system/tls` (the maintainer's call, 2026-12-13), so `nxweb` run from it would refuse the
    gate's certificate;
  - boot-probe runs it as it runs `fetch`: in a copy of the root with `/system/tls` bound as a
    session binds it. It relays `nxweb`'s lines to the serial port.
- **The form posts over plain HTTP**, the maintainer's call (2026-12-16).
  - The page, its stylesheet, its images, a redirect and three cookies come over HTTPS from
    `openssl s_server -HTTP`. That serves files holding whole responses, headers ours, one
    connection after another: eight at once were served here. It answers a `POST` with nothing.
  - The form posts to a small HTTP server of xtask's at the same name, which records what it
    received.
- **`libhttps` follows redirects itself**, with `ureq`'s following off, so that a redirect's
  `Set-Cookie` is kept, and each hop is held to the rule for `file:`. `ureq` drops the `Cookie`
  header at every hop, and follows no 307 or 308 after a `POST`.

### E.1 The window

- **`nxweb [--simd avx2|sse4.2] [--report] [URL]`**, a port at `release-small`, in `ports::SMALL`
  beside `fetch`, so in every image.
  - **About 11 MB**, an estimate: `blitz-render`'s 8.5 MB, `fetch`'s TLS and HTTP, and `libui`. A
    spawn takes 16 MiB.
  - **With no URL it opens `about:blank`**, with the address field holding the keyboard.
  - **`--simd`** pins the level as `blitz-render`'s does. Without it, the level is the one detected.
  - **`--report` prints, for the gate**:
    - where its page and its toolbar's buttons are on the screen;
    - each page it shows, once settled: its URL, how long it took, its pixels' hash and its bands.
- **A `libui` window, which draws its own frame**, as `nxterm`'s does: the title bar with its
  buttons, a toolbar, and the page.
  - **The toolbar**: back, forward, reload (stop while a page loads), and the address field, a
    `libui` text field.
  - **The page is a custom node**, painted from `vello_cpu`'s buffer, red and blue swapped into
    `XRGB8888`. Its rectangle is the damage whenever it is painted again.
  - **The window opens at 1024×640**, or at what the compositor configures. A `Configure` resizes
    it, and the page is laid out again at its new size.
- **The window's loop waits on two handles**: the compositor's channel, and a channel of its own,
  which the fetching threads and Blitz's callbacks ring.
  - A ring is an empty message sent without blocking. A full ring is one already waiting; any
    other refusal, such as the window's end closed after Ctrl+W, is let go.
  - **The loop takes every ring before it looks at anything else**: it empties its own channel,
    then drains the navigations queued, Blitz's messages and the compositor's events. A ring sent
    after the channel was emptied waits at the next wait, so no answer waits for input.
  - While Blitz animates, or has a time to be woken at (`needs_wakeup_at`), the wait has a
    deadline: 16 ms, or that time.
  - Every queued event is handled before a frame is drawn: the document is resolved, painted and
    presented once.
- **Scrolling**:
  - **The wheel** is Blitz's wheel event, three lines a detent, so a page's own scroll boxes scroll
    before the page does.
  - **The keys** scroll while no text field in the page holds the keyboard:
    - the arrows by 40 pixels;
    - Page Up, Page Down and Space by the page's height less 40, and never by less than 40;
    - Home and End to the ends.
  - **`libui`'s scrollbar** stands beside the page, its `ScrollState` in pixels: the document's
    height against the page's. A drag, or a click on its track, scrolls the page.
  - There is no horizontal bar: Left and Right scroll a wide page.

### E.2 Input into the page

- **The pointer**, inside the page's rectangle, is Blitz's pointer events:
  - moved, pressed and released, with the left, right and middle buttons;
  - its coordinates less the page's origin, with the scroll added for the page's coordinates;
  - leaving the page is a `PointerLeave`.
- **The keys**: each evdev code becomes `keyboard-types`' `Code` and `Key`, either a named key or
  the character `libinput::keymap` gives, with the modifiers, repeats and releases. Text is US
  ASCII, as the keymap's is.
- **The keyboard goes to the toolbar or to the page**, whichever was clicked last. Ctrl+L gives it
  to the address field. The window's own keys:
  - Alt+Left and Alt+Right go back and forward;
  - F5 and Ctrl+R reload;
  - Escape stops a load, or puts the address back;
  - Ctrl+W closes the window.
- **Forms are Blitz's**: text fields, check boxes, radio buttons, buttons, and submission, which
  reaches `nxweb` as a navigation.
  - **`nxweb` encodes a `POST`'s body** as the form's `enctype` says: URL-encoded,
    `multipart/form-data` with a boundary of its own, or `text/plain`.
  - File fields stay off, as Blitz's `file-input` feature is.
- **The clipboard** is `/dev/clipboard`, as `nxterm`'s is:
  - Blitz copies a selection or a field's text through it;
  - a paste reaches the field as Blitz's `Paste` event, on the loop's next turn;
  - the address field pastes too.
- **The cursor stays the arrow**: `nxweb` does not ask Blitz for a cursor (§ *Deferred*).

### E.3 The network

- **Blitz's `NetProvider` is `nxweb`'s**. It hands each of a page's resources to six threads, so at
  most six are fetched at once, from one host or from all.
  - **Every request it is given ends in its handler's `bytes` or `error`, once.** Blitz holds a
    page's layout until each stylesheet in its `<head>` is answered (`pending_critical_resources`),
    and a handler dropped unanswered would hold it for good. `bytes` takes a body with a status of
    200 to 299. Any other status, a refusal, a body past its limit and an abort go to `error`, as
    Blitz's own provider sends them.
  - **A thread fetches through `libhttps`** and hands the body to Blitz's handler, which parses a
    stylesheet or decodes an image there, off the window's thread. Only then does the thread count
    its fetch done, and ring the window: the handler's own ring comes before that, so the window
    could take it and still find the fetch running.
  - **An abort is seen between reads.** A request whose document has gone, by a navigation or Stop,
    is not started; one under way ends at its next read, of at most 64 KiB, in `error`. A server
    that sends nothing for 30 seconds ends a read anyway.
  - **A navigation's own fetch has a thread of its own**, so a page does not queue behind the
    resources of the one it replaces, which are aborted.
  - **An image is measured before Blitz decodes it**: the thread reads its size from its header with
    `image`'s reader, and one past 16 megapixels, 64 MiB decoded, goes to `error`. `image`'s own
    limit, which Blitz decodes under, is 512 MiB.
  - **`data:` and `file:` are `libpage`'s**. A `file:` URL is a path in `nxweb`'s namespace. It is
    read for a `file:` page, or when typed, and refused for a page from the network.
- **`libhttps`'s request**:
  - **`ureq`, as `fetch` takes it**: rustls on graviola, Mozilla's roots and `/system/tls`, and the
    caller's limit on a step without progress: `fetch`'s `--timeout`, and 30 seconds for `nxweb`.
  - **Redirects**: twenty at most for `nxweb`, and ten for `fetch`, as its manual says. A 301, 302
    or 303 turns a `POST` into a `GET`; a 307 or 308 keeps it.
    - **A redirect's body is dropped unread**, with its connection, so a body cut short cannot fail
      the hop. `fetch`'s `a_redirect_whose_body_a_reset_cuts_is_followed` moves with it and holds
      that.
    - **`ureq`'s second change, in `third_party/ureq`, is reverted**: it kept a redirect's body,
      read to be thrown away, from failing at a reset, in `ureq`'s own following, which nothing of
      ours reaches once `libhttps` follows.
  - **A body is read in pieces of at most 64 KiB, to the caller's limit**, the caller's abort asked
    between pieces. `nxweb`'s limit is 16 MiB a body, so its seven threads hold at most 112 MiB of
    bodies at once.
  - **What the caller chooses**, so that moving `fetch` changes nothing it does:
    - `fetch` keeps a status of 400 or more a failure, asks for no compression, and names itself
      as it does today, as its manual says. Its tests that hold these move with it.
    - `nxweb` offers gzip, which `ureq` undoes, takes a status of 400 or more as an answer, and is
      asked as `nxweb/0.1 (Nitrox)`, with `Accept` and `Accept-Language` set.
- **The cookies**, held in memory for the window's life:
  - **Taken from every response's `Set-Cookie`**, a redirect's among them: the name and value,
    `Path`, `Domain`, `Secure`, `Max-Age` and `Expires`. An expired one removes its cookie.
  - **A `Domain` is refused** unless it is the host, or a parent of the host with a dot inside it;
    on a host that is an IP address, unless it is that address (RFC 6265 § 5.1.3). Without a
    public-suffix list, the parent may still be a suffix such as `co.uk` (§ *Deferred*).
  - **Sent as one `Cookie` header**, by RFC 6265's rules for domain and path, a `Secure` cookie over
    HTTPS alone.
- **A cache in memory**:
  - it holds a `GET`'s answer with status 200, by URL, unless the answer says `no-store`;
  - with the `POST` answers the history keeps, it holds at most 32 MiB of bodies, the oldest
    leaving first;
  - back, forward and a page's resources take from it, and a reload does not.
- **What `nxweb` holds in all is bounded only by the machine**: each body, image and cache is
  bounded, and the documents and decoded images a page keeps are not. Per-process memory limits
  are deferred, with `nxweb` the first program they would hold (§ *Deferred*).
- **A document is a page, text or an image**:
  - `text/html`, or no type at all, is parsed as UTF-8. A page in another charset is read lossily
    (§ *Deferred*).
  - `text/plain` is shown in a `pre`, and an image in an `img`.
  - Anything else is an error page saying what was answered: there are no downloads.
- **What a fetch refuses is said** on an error page of ours, in `libhttps`'s words, which are
  `fetch`'s: a name not found, a certificate refused with what was trusted, a timeout, a connection
  refused, a body past its limit.
  - A page answered with a status of 400 or more shows the server's body, as browsers do; one with
    no body is said. A resource with any status but 200 to 299 is its handler's `error`, above.
- **The CPU's features are asked once**, as `fetch` asks them, for graviola. On a CPU without them,
  any HTTPS URL shows an error page saying so.

### E.4 Navigation

- **A navigation is a request**: from a link, a form, the address field, back, forward or reload.
  - **Blitz's `NavigationProvider` queues it** and rings the window. The loop starts it, aborting
    the one before.
  - A link to a fragment of the same page scrolls, as Blitz already does. A page loaded with a
    fragment scrolls to it once laid out.
- **When the answer arrives**, the window's thread takes it only if its navigation is still the one
  under way; an answer to one aborted or replaced is dropped there, so an older page is never built
  over a newer one. The document is built from it, with its final URL as the base and with the
  providers, the faces and the viewport. The page before is dropped.
- **The history is the window's**: each entry holds its request and its scroll.
  - **A navigation enters it when its page, or its error page, is built**, not when it starts, and
    then drops the entries ahead of the current one. Stop before the answer leaves the history and
    the page as they were.
  - Back and forward make an entry's request again, through the cache.
  - **A `POST` is never sent again but by its form.** Its answer is kept in its entry, counted in
    the cache's 32 MiB. Back or forward to it, or a reload of it, shows that answer again. One the
    cache has let go shows a page of ours saying so.
  - The scroll is put back once the page is laid out, before it counts as settled.
- **A page has settled** once no fetch of its document is running, Blitz has nothing queued or
  pending, its scroll has been put back, and a frame has been presented since. `--report` prints it
  then, so the frame it hashes is the one on the screen.
- **The address field**: Enter navigates.
  - `about:`, `data:` and `file:` URLs are taken as typed.
  - Anything else follows `libhttps`'s rule, as `fetch` takes it: no scheme means HTTPS, and a
    scheme is recognised only before `://`.
  - The field shows the page's URL again once a navigation starts.
- **The page's title is the window's**, for its title bar and the compositor. A page with no title
  is called by its host. `about:blank` is an empty page.

### E.5 On the desktop

- **A package of its own, `nxweb`**, beside `fetch`'s, in the system profile.
  - Its launcher entry, *Web Browser*, joins `GRAPHICAL_APPLICATIONS`, and is staged in the package
    as Part C made it.
- **`nxweb URL` from a shell** opens a window, as `std-window` does.
- **`nxweb(1)`** joins the manual.
- **`check-login` counts the release's launcher entries**: its `STAGED_APPLICATIONS`
  (`gates/logout.rs`) goes from 3 to 4. The desktop shell's line naming four is the first gate to
  see `nxweb`'s entry, as Part C left it to E.
- **The live images**: after D, the release root is 46 MiB and the test root 65 MiB. `nxweb` would
  bring them to about 57 and 76 MiB, under their 64 and 80. The build measures both.

### The gate

`check-web`, a gate of its own: the test image, booted with one NIC and a display at the gates'
size. In CI it runs in the `harness` group, beside `test-qemu`, whose host build of `blitz-render`
it shares.
- **The host serves a site** of xtask's making, in `tools/build-cache/web/`:
  - **Over HTTPS**, from `openssl s_server -HTTP` on port 47447, with the test authority's leaf for
    `https.nitrox.test`. Each file is a whole response:
    - `index.html`: a stylesheet, a PNG that xtask encodes, a JPEG, a link, and below the fold a
      form. It sets two cookies, `gate` and `held`, `held` alone `Secure`;
    - `style.css`, sent gzipped, which places the link and the form's field at fixed places. xtask
      compresses it with `flate2`, already in the tools' lock through `png`;
    - `next`, a 302 to `second.html`, setting a third cookie, `hop`;
    - `second.html`, taller than the page, showing the JPEG again.
  - **The JPEG is a small file in the repository**, made once, as xtask encodes no JPEG. It is an
    input: the expected pixels are still computed from it.
  - **Over HTTP, xtask's own server**, at `https.nitrox.test:47448`. It takes the form's `POST`,
    records its method, type, body and `Cookie` header, and answers with a page. `tls_peers`' ports
    are 47443 to 47446.
  - `test-qemu`'s DNS server answers the name.
- **boot-probe** sees the web gate's NIC, by an address of its own. It runs `nxweb --simd avx2
  --report` on the site's index, in a copy of the root with `/system/tls` bound, and prints its
  lines. Its verdict is that `nxweb` exited with 0.
- **The host's render is the guest's page by construction**: `blitz-render`, at AVX2, renders the
  site's files at the size `nxweb` reports for its page, the scrollbar beside it not counted, and
  at the scroll it reports. Its faces are `assets/fonts`, which `/system/fonts` stages whole (D.2).
  So a difference is in the drawing, not in the fonts or the size.
  - **`blitz-render` gains `--size WxH` and `--scroll Y`**, and loads a page's resources from beside
    it through `libpage`'s `file:`.
- **The gate, in order**:
  1. requires `nxweb`'s hash for the index to be the host's render of it, naming the bands that
     differ, and the page's rectangle in a screendump to hold the host's pixels;
  2. clicks the link, which `next` redirects, and compares the second page the same way;
  3. turns the wheel over the second page, and compares it again, at the scroll `nxweb` reports;
  4. clicks Back, and compares the index again, at its top;
  5. clicks an empty spot of the page and presses End, so the form's field is where its fixed
     place less the reported scroll puts it; clicks it, types a word and presses Enter. The host's
     server must have received one `POST` of the word, URL-encoded, with `gate` and `hop` and
     without `held`;
  6. clicks Back, then Forward: the form's answer is shown again, and the host's server has still
     received one `POST`;
  7. presses Ctrl+W; boot-probe's verdict must pass.
- **The pointer leaves the page before each screendump**, and the site has no `:hover` rule, so
  hover changes nothing that is compared.
- **Host tests**, run by `cargo xtask test`, each held by a control that undoes what it tests:
  - `libhttps`, against servers of its own as `fetch`'s tests are: the jar's rules for `Domain`
    (a single label and an IP host among them), `Path`, expiry, and a `Secure` cookie withheld
    over HTTP; redirects, their limit and methods, and a redirect's body dropped unread; the
    address rule; `fetch`'s choices, statuses and no compression; gzip undone; a body's limit, and
    an abort between pieces from a server that sends a byte at a time;
  - `libpage`: `file:` and `data:`;
  - `nxweb`'s, run on the host as `fetch`'s are, the window's start behind `cfg(target_os =
    "nitrox")`:
    - the keys, and the window's own;
    - the three form encodings;
    - the history: an entry entered when its page is built, the entries ahead dropped then, and a
      `POST` sent once, by its form alone;
    - the cache: status 200 alone, `no-store`, the 32 MiB with the oldest out, a reload not taking
      from it, and a `POST`'s answer let go;
    - the scroll steps, never under 40, and the pointer's coordinates with a scroll;
    - six resources fetched at once at most, and a navigation on its own thread, against a server
      that counts its connections;
    - every request answered once, by `bytes` or `error`, an abort and a status of 404 among them;
  - xtask's site, and its reading of the `POST`'s record.
- **Held by no test**: a resize laying the page out again, and the clipboard, as no gate resizes a
  port's window or reads the clipboard between two programs. The build's boots try them by hand.
- **Controls**, each failing the gate:
  - the link not followed, or the redirect not: no second page;
  - the stylesheet not fetched, or its gzip not undone: the hash, in its bands;
  - the PNG or the JPEG not decoded: its bands;
  - the page painted and its damage not committed: the screendump, while the hash passes;
  - the wheel not scrolling, or the scroll left out of the pointer's coordinates: the scrolled
    comparison, or the click missing the field;
  - the history not kept: Back leaves the second page up, and the comparison fails;
  - the field not posted: the host's record;
  - the jar off, a redirect's cookie dropped, or a `Secure` cookie sent over HTTP: the `Cookie`
    header the host received;
  - a `POST`'s answer not kept: a second `POST` on the host.

### What changes in the docs

- **A new architecture doc, [`browser.md`](../architecture/browser.md)**: `nxweb`, its threads and
  waits, its providers, its cache and jar, and its limits.
- [`toolchain.md`](../architecture/toolchain.md) § *Blitz*: `libpage` and `libhttps`.
- [`qemu-integration-tests.md`](../conventions/qemu-integration-tests.md): `check-web`'s paragraph
  and its row; and the root `CLAUDE.md`'s list of commands.
- The manual: `nxweb`'s page, and `fetch`'s if its words move.
- `third_party/ureq/PATCHES.md`: its second change reverted, and why.
- [`overview.md`](../architecture/overview.md), which names the desktop's three applications:
  `nxweb` the fourth.

**Built 2026-12-16**, in eleven commits: the two moves, `libhttps`'s client and jar, `ureq`'s second
change reverted, `libpage`'s painter and file pages, a jar fix, `nxweb`, its package, the gate, and
the docs. Each test is held by a control that undoes what it holds: forty-three on the host, and
fifteen boots of `check-web`. Where it departs:
- **Blitz leaves what is positioned out of how far a page scrolls**: an element placed absolutely
  below the fold cannot be scrolled to. The sites the tests browse keep their form in the flow;
  the gap is deferred (§ *Deferred*).
- **The test image's own windows come first in `check-web`.** `input-testclient` opens an unseen
  window over the whole screen at the first press it reads, and took the wheel the first time the
  gate ran. The gate waits for it to go idle and for `ui-testclient` to pass, as `check-terminal`
  does, then raises `nxweb` by a click on its address field.
- **The window frame's round corner is drawn over the page's bottom left**, as the compositor cuts
  the window there, so the screen comparison leaves out that square, 64 pixels (`libdraw`'s
  `WINDOW_RADIUS`), and says so.
- **A cookie set again keeps its place in the `Cookie` header**, RFC 6265 § 5.3: the jar first moved it
  to the end, which the host test of a form found.
- **`fetch` has gzip built in**, at 2,303,424 bytes, as it is built beside `nxweb`; it still asks for
  none.
- **`nxweb` is 10,784,232 bytes**, and the ports still link 233 crates: E added none.
- **On the guest**, the index settles 255 ms after it is asked for, the second page 48 ms, and each is
  the host's render by hash and on the screen.
- **The live roots** are 56 MiB for the release and 75 MiB for the test image, under their 64 and
  80, against an estimate of 57 and 76.
- **`check-install`'s installer boot has 384 MiB.** Its menu entry has the firmware load the live
  root, the ESP to install and the pristine root before the kernel runs, 133 MiB, and with `nxweb`
  in both roots they no longer fit the gates' 256: the kernel never started. It passed at 288, 320
  and 512; 384 leaves room for Part G. The installed disk, and every other gate, boot in 256.

---

## Part F — On the laptop

The maintainer boots the live stick with a cable in, and `nxweb` opens a real page over HTTPS,
follows a link and goes back: Wikipedia's and Hacker News's, which need no scripts. What it does
not render is written down for later.

**Done 2026-12-17.** Everything on the list held: the network, both sites over HTTPS, links, Back
and Forward, reload, scrolling, Stop, typed addresses, the window resized, and the clipboard both
ways. Two things on Wikipedia's *Operating system* did not show:
- **The sidebar's diagram.** It is a PNG in an image map, in a `figure` MediaWiki styles
  `display: table`, and Blitz 0.3.0-beta.7 drops what a table holds that is not a row group, a row
  or a cell, and every caption. The host's render of the article had lost its eight thumbnails and
  their captions too. **Patched here, the maintainer's call**: `blitz-dom` is vendored with a
  change that wraps such children in the anonymous rows and cells CSS 2.1 § 17.2.1 generates, and
  lays captions out above or below the rows (`third_party/blitz-dom/PATCHES.md`). Upstream's issue
  1430 is the same gap, open with three pull requests; the change goes when one lands.
- **The *Appearance* menu**, which Wikipedia's scripts build and its CSS hides from a browser
  without them: Part G's, if anything's.

Built in four commits: `blitz-dom` as published, the ports taking it, the change with seven host
tests in `libpage`, and the docs. Each of the change's 22 parts, reverted alone, fails a test.
`blitz-render`'s page keeps its hash, `eeb139d78056c240`, as its tables have rows and cells;
`test-qemu` and `check-web` pass under KVM, and `nxweb` is 10,800,616 bytes.

**A second stick**: the pictures drew, but text ran under the floated ones. An image arriving after
the first layout grew its float, and Blitz kept the text beside it laid out around the float as it
was, cached. A second change: an image not yet loaded takes its `width` and `height` as its natural
size, as HTML maps them to an aspect ratio so a page does not move; and an image arriving at another
size, on a page with a float, drops every cached layout. Three host tests, two of them with the
picture served late; each of its four parts, reverted alone, fails one. A third stick, built from
the branch, the maintainer found right.

---

## Part G — JavaScript (stretch)

The phase is complete without it (call 2). If it is not built, it is deferred with its triggers.
- **`blitz-vibey-script` vendored from Blitz's repository** at the commit beta.7 was published
  from (it is unpublished, and untagged), with changes of ours; Boa 0.22's engine and parser and
  its regular-expression engine, `regress`, vendored with changes of ours; 79 more crates and
  4.78 MB.
- **In `nxweb`**: a page's scripts run when scripts are on; external scripts fetched through our
  network; timers driven by the window's loop, without Blitz's timer thread; events through the
  document; `fetch()`, cookies and storage; the console and script errors to the log.
- **A switch**, scripts on or off for the window, and a time limit so a script cannot hold the
  window.
- **The gate**: a page whose content a script builds, and Blitz's Preact TodoMVC example served by
  xtask: a todo typed and listed.
- Controls: scripts off, and the built content is absent; the run-time limit removed, and a
  looping script holds the window.
- **On the laptop**: a lightly scripted real page.

**Detailed 2026-12-17**, on `main` at #518's merge (`71201f67`). It was read from:
- `blitz-vibey-script` at the commit Blitz 0.3.0-beta.7 was published from, and at beta.6's tag,
  which the spike took: its document, runtime, fetcher, clock, timers and module loader;
- Boa 0.22.0's runtime limits, error kinds, call checks and loop opcodes, and its manifests;
- `nxweb`'s browser, input and network, `libhttps`'s jar, `libpage`, and `check-web`.

It was measured in the scratchpad, and the build measures each again before it commits:
- **the script layer from beta.7 builds against Boa 0.22 from crates.io**, once two of Boa's crates
  take ICU 2.4, and runs its own suite there: 60 of 61 tests pass once the three that lay text out
  are given DejaVu, and the last needs ICU's case mapping for Greek, which the ports leave off
  (§ *G.2*). Its Preact TodoMVC tests add, toggle, filter and clear todos;
- **`nxweb` with the runtime linked is 15,576,880 bytes**, 4,776,264 more, at `release-small`, for
  `x86_64-unknown-nitrox`;
- **Wikipedia's *Operating system* and Hacker News's front page render the same with scripts as
  without**, to the pixel, their stylesheets, images and scripts fetched over HTTPS. Hacker News's
  one script runs and changes nothing seen. Wikipedia's first inline script stops at
  `document.cookie`, which the layer lacks; with it, MediaWiki's startup script finds the browser
  short of what it needs and puts back the class it shows a browser without scripts;
- **a deadline in Boa** stops `while (true) {}`, the same in a `try`, a loop calling a looping
  function, `sort` calling back, and a chain of promise jobs, each at the 300 ms it was given, and
  `forEach` calling back at 589 ms, its array's fill first; a loop of a million turns finishes.
  One built-in running long without calling back is not stopped: `new Array(5e7).fill(0)` took
  14 s, and a backtracking regular expression is exponential: `/(a+)+$/` against `a`s and a `!`
  took 1,059 ms at 24 of them past a 300 ms deadline, doubling with each (§ *G.1*'s `regress`);
- **after the review** (#519's): a module with a top-level `await`, stopped by the deadline, ended
  the program at an `.expect` of Boa's; a stopped promise job threw away every job queued beside
  it; a same-origin `fetch()` redirected to another site came back with that site's answer and its
  `HttpOnly` cookie, through `libhttps`; and an error in a script from another origin told
  `window.onerror` the script's own words.

One PR, its sub-parts in the order below. Where it departs from the outline:
- **There is no beta.7 tag.** Blitz's four published crates name the commit they were published
  from, `ac3527439a63` (`.cargo_vcs_info.json`), and the script layer comes from it.
- **Three of Boa's crates vendored, `boa_engine`, `boa_parser` and `regress`**, as crates.io
  published them:
  - **each pins ICU at `~2.3`**, where Parley 0.14 takes 2.4 and Cargo holds one 2.x of a crate.
    Blitz's own workspace takes a fork of Boa at beta.7 for this. Ours moves the two pins, the
    fork being unpublished and a second download;
  - **the engine takes a deadline**, the maintainer's call (2026-12-17), over Boa's own loop
    limit: that one counts a call's loop turns, so a loop calling a looping function multiplies it,
    and a built-in calling back is not counted at all;
  - **the engine ends a module stopped by a limit as a module that threw**, not at an `.expect`;
  - **`regress` reads the deadline too**, the maintainer's call: a backtracking expression is the
    one built-in that holds the window for hours;
  - **Temporal and `boa_runtime`'s own `fetch()` are left out**: Temporal takes ICU's calendar at
    `~2.3`, and the layer registers its own `fetch()`. Boa's other default features, `float16` and
    `xsum`, are kept, as Blitz's build keeps them.
- **79 more crates, not 81**, and 4.78 MB, not 5.5: `nxweb` is 15.58 MB of the 16 MiB a spawn
  takes.
- **`fetch()` is asynchronous and reaches the page's own origin alone**, the maintainer's call. The
  layer's is synchronous, which would hold the window for the network, and checks no origin: with
  the window's cookie jar, a page's script could read another site as the person signed in to it.
- **`document.cookie`, `localStorage` and `sessionStorage` are added**, the maintainer's call:
  Wikipedia's first script stops at the first.
- **Scripts are on by default**, the maintainer's call, as the two sites read on the laptop render
  the same either way.
- **The test live image's ceiling is raised to 88 MiB**, the maintainer's call: its root grows from
  75 MiB to about 81, `nxweb`'s 4.78 MB and the new crates' licences. Those are about 1.39 MB: the
  257 crates shipped take 4.5 MB of licences, 17.6 KB a crate, and 79 more take 79 times that.
  Boa built for size would save 782,328 bytes and run scripts about a third slower, 762 ms for 577
  on a benchmark, and the root would still pass 80. The release root fits, about 62 MiB of its
  64.
- **`blitz-render` runs scripts on the host alone**, for the gate's expected pictures: the guest's
  renders `test-qemu`'s page, which has none, and 4.78 MB more would take the test root to 87.

### G.1 The crates

- **`third_party/blitz-vibey-script`**: Blitz's `packages/blitz-vibey-script` at `ac3527439a63`,
  whole, with Blitz's two licence files from the repository's root, and `examples/preact` beside
  it, which its tests and the gate read. Then our changes, each a commit (§ *G.2*), the first of
  them its manifest:
  - **the workspace's fields written out**, as `cargo package` writes them, the crate being
    unpublished: Blitz's crates pinned with `=`; Boa's without Temporal, one of its three default
    features, `float16` and `xsum` kept; `boa_runtime`'s `url` extension alone;
  - **its `file:` arm**: `Url::to_file_path`, which `url` offers Unix and Windows alone, is the
    URL's path decoded elsewhere, as `libpage`'s `file:` reader takes it.
- **`third_party/boa_engine`, `third_party/boa_parser` and `third_party/regress`**, Boa's 0.22.0
  and `regress` 0.12.0 as crates.io published them, each archive's SHA-256 the one crates.io's
  index gives, as `blitz-dom`'s was, in a `[patch.crates-io]` beside `blitz-dom`'s:
  - **`icu_normalizer` and `icu_properties` at `~2.4`**, a line each;
  - **a deadline in `RuntimeLimits`**, `set_deadline(Option<Instant>)`, and a new
    `RuntimeLimitError::Deadline`, which no script can catch, as Boa's other limits.
    `check_runtime_limits`, which every call runs, and the loop opcode read the clock every
    1,024 steps while a deadline is set: about 40 lines. A `finally` does not run, as with Boa's
    other limits;
  - **a module ended by a limit**: `execute_async` returns its synchronous part's error to its two
    callers, which take it as a module's throw. Its `.expect("async modules cannot directly
    throw")` held for a body's own errors, which reject its promise, and not for a limit, which
    nothing catches: `for (;;) {} await 0;` stopped by the deadline, and `function f() { f(); }
    f(); await 0;` by the recursion limit, each ended the program;
  - **`regress`'s budget**: the backtracking loop reads a deadline every 4,096 backtracks, set by
    Boa from its own before each match, and gives up; Boa then throws its deadline error, as the
    loop opcode does. About 30 lines across the two.
- **79 crates for the target**, all MIT, Apache-2.0, Unlicense, BSD-3-Clause or BSL-1.0 among their
  choices: Boa's nine, `regress`, `float16`, `xsum`, `futures`' nine, `time` and its own,
  `serde_json` and the rest.
  `ports::CRATES` gains them, and `cargo xtask licences` writes their texts.
- **Preact's own licence beside its UMD builds**, 10.29.4 unmodified, which Blitz's example ships
  without one: a small download from Preact's repository at that version, asked for at the build.

### G.2 The script layer, ours

Each a commit on `third_party/blitz-vibey-script`, held by its own test and by `nxweb`'s, and
listed in its patches file, as each vendored crate's are.
- **A deadline the embedder sets**: `set_deadline(Option<Instant>)`. `nxweb` sets one **2 s** ahead
  as each turn of its loop begins, `libpage`'s limit, and every call it makes into the document in
  that turn holds to it: the load, every script of it; each event dispatched, every listener; the
  poll, its due timers and the answers come. A deadline set at each entry would multiply, as Boa's
  loop limit does: a thousand timers due at once, or thirty inline scripts, each with 2 s of its
  own. Once the deadline has passed:
  - **the script running is stopped**, a script error, as any other;
  - **nothing more starts in that turn**: due timers, queued jobs and fetch answers wait for the
    next poll; at the load, the scripts not yet run are not run, each a script error. A turn of the
    window's loop is about 2 s of script at most, and the page goes on.
- **A job executor of the layer's own**: Boa's `SimpleJobExecutor` clears every queue at a job's
  error, so a stop threw away every reaction and `await` queued beside it, Preact's render among
  them: measured, a waiting `async` function and a second `.then` never ran. The layer's reports
  a failing job alone and runs the rest, and once the deadline has passed leaves them queued for
  the next poll. It runs promise jobs and the module loader's async jobs, as Boa's does.
- **No state of the layer's own for a stop to strand**: `geometry.js`'s `allocating` and
  `stylesheets.js`'s `constructing` are set around a constructor and reset in a `finally`, which a
  stop skips; left set, every `DOMRect` and `DOMPoint` the page made after read 0. Each becomes a
  token private to the bootstrap, handed to the constructor as its argument, so nothing is left
  set.
- **An error from another origin's script is muted for the page**: its `error` event and
  `window.onerror` get `Script error.`, with no URL, line, column or error, as browsers give them.
  Boa's messages quote the script's words, so a page could read another site's answer through
  them: measured, `sessionToken_9f8e7d is not defined`. The log keeps the whole message.
- **`fetch()` through a hook of the embedder's**: `ScriptFetcher` gains `fetch_async`, given the
  request and a completion that queues the answer, status, URL, headers and text, on the document
  and rings the embedder. Its default answers at once from `fetch`, as the layer does today.
  - **The page's own origin alone**, scheme, host and port, **at every hop**: the hook is handed
    the origin, and follows a redirect only to it. Another, asked for or redirected to, is refused
    as a network error, a `TypeError`, as a refused CORS request is, and is never sent. Checked at
    the first URL alone, a page's own `/go` redirecting to another site would read it with the
    person's cookies: measured through `libhttps`, the other site's `HttpOnly` session came back.
    `data:` is served; `file:` from a `file:` page alone, as the layer's rule has it.
  - **`GET` and `HEAD`**, bodies as text, as the layer's `fetch()` has them.
  - **`poll` settles what has come**, in the order it came, then drains the promise jobs.
- **`document.cookie` through a hook**: `ScriptCookies`, read and written for the document's URL.
  Without one it reads `""` and drops what is set.
- **`localStorage` and `sessionStorage`**: `Storage` in the bootstrap's JavaScript over two maps the
  embedder hands the document, `with_storage(local, session)`. Keys and values count two bytes a
  UTF-16 unit, as they are held: at most 5 MiB a map, past which a `QuotaExceededError`. A page
  with no origin, `data:` or `about:`, throws a `SecurityError` at either; `file:` pages share one
  origin.
- **Its tests read `examples/preact` beside the crate, and DejaVu from `assets/fonts`**, where
  they would take the system's fonts, which the ports leave off. Its suite runs on the host in CI,
  in the step that runs `libpage`'s. `removed_combining_marks_do_not_consume_the_next_character` is
  skipped by name: it upper-cases Greek by ICU's case mapping, which the ports leave off.
- **Not added**, each a deferral: a script inserted by a script, `XMLHttpRequest`, `fetch()`'s other
  methods and bodies, navigation by `location`, and the history API.

### G.3 Scripts in a page: `libpage` and `blitz-render`

- **`libpage`'s feature `scripts`**: a page built as the layer's document, its timer thread left
  off, its time limit `libpage`'s; its classic scripts fetched before they run. `nxweb` turns it on.
- **`<noscript>` hidden while scripts run**, by a user-agent rule of `libpage`'s given in the
  document's configuration. Blitz hides it under `@media (scripting)`, which Stylo's Servo build
  does not evaluate, so it was laid out beside what the scripts built: measured, 16 pixels tall.
- **`blitz-render --scripts`**, its feature turned on by xtask's host build alone:
  - **the page's scripts run**, served from files as its other resources are, a `fetch()` among
    them. Its timers run on the layer's virtual time, each as it comes due, until none is left
    within a second or a hundred have run;
  - **`--click X,Y` and `--type TEXT`**, `\n` typed as Enter, given to the page as `nxweb` gives
    them, before the picture;
  - **`--where SELECTOR`** says the box of the first element it matches, for the gate's click.
- **The guest's `blitz-render` is built without it**: `test-qemu`'s page has no script.

### G.4 In the browser

- **A page's external scripts are fetched after its HTML**, through the pool and the jar, as its
  other resources are. Its scripts then run in order, and it is shown.
- **The page waits as its navigation**: the navigation stays pending, its answer and document
  held in it, until the scripts have come, and the page shown is left as it is. The toolbar shows
  Stop; Back, Forward, a link or a typed address cancels it, as it cancels any navigation; the
  history entry is made, and the old page's scroll kept, when the new one is shown. **Stop** gives
  up the scripts not come, each a script error, and shows the page without them.
- **A module's import is fetched while the window waits**, no longer than the time its script has
  left: the layer's module loader is synchronous. A module script named by `src` is fetched first,
  as a classic one is.
- **Timers by the window's loop**: the document is polled each turn, which runs those due; the
  loop's deadline takes the next timer's, beside Blitz's own and an animation's.
- **Events through the document**: a press, a key or a wheel reaches the page's listeners before
  Blitz's own handling, which a listener may prevent.
- **`fetch()` on the pool**, with the jar. **`libhttps` follows a redirect only where its caller
  allows**: `send` takes a rule for each hop, and a hop it refuses fails the request unsent.
  `fetch()`'s rule is the page's origin; a page's other requests keep following anywhere.
- **A fetch started before the load event is counted among the page's**, so the page settles once
  they have come; one started after is not, so a page polling the server forever still settles.
  Stop ends them, and a page left drops what comes for it.
- **`document.cookie` from the jar**, which learns `HttpOnly`: it ignores it today. A script reads
  the cookies for the page's URL that are not `HttpOnly` (RFC 6265 § 5.4), and sets one as a
  `Set-Cookie` from that URL would. One that is `HttpOnly` is refused (§ 5.3 step 10), and one
  naming an `HttpOnly` cookie's name, domain and path is refused too, so a script neither replaces
  nor, by setting it expired, deletes one (step 11.2).
- **A script's cookie never pushes an `HttpOnly` one out**: past the jar's 512, it lets go the
  oldest that is not `HttpOnly`, or is refused if all are. Today the oldest of any goes, so 512
  cookies set by a script would push a session out and let the script set its own in its place. A
  server's own `Set-Cookie` lets go the oldest of any, as now.
- **Storage by origin**, two maps for each, held for the window's life as the jar is: at most
  16 MiB in all, the origin used longest ago let go past it. A map's own 5 MiB alone would let 32
  origins hold 320 MiB, past the gates' machines.
- **The log**: the console's lines and each script error, with its script's URL, on `nxweb`'s
  standard error, as `nxweb: console: …` and `nxweb: script: …`, each line cut at 200
  characters.
- **The switch**: a toolbar button, `JS`, drawn pressed while scripts are on. A press switches them
  for the window and loads the page shown again; `--no-scripts` starts with them off.

### The gate

`check-web`, its site grown:
- **`scripted.html`**, its content built by an inline script and by `scripted.js` beside it: a
  `fetch()` of `data.txt`, a stored value read back, and a timer's line 200 ms later.
  - **The picture is the host's render with scripts**, by hash and on the screen, once the timer's
    line is in it.
  - **Its script sets a cookie saying what it read**, `saw=ok` if `document.cookie` holds `gate`
    and not `secret`, an `HttpOnly` cookie the page sets. The form's `POST` carries it, which
    xtask's server records.
  - **Two `fetch()`es its origin forbids**: one of xtask's HTTP server, and one of the page's own
    `away`, a redirect to that server. Each sets a cookie saying it was refused, which the `POST`
    carries; xtask's server, recording every request now, records none but the form's.
  - **`JS` pressed**, the page is the host's render without scripts; pressed again, with them.
- **`looping.html`**, a line and then `while (true) {}`: the page is shown with its line, the
  host's render, `nxweb` says the script ran past its time limit, and Back shows the index.
- **`awaiting.html`**, the same with a module that loops before a top-level `await`: shown, the
  host's render, and `nxweb` lives on.
- **Times are not read**: the gate waits up to 30 s for each picture, as long as a stopped page
  takes under TCG. Host tests hold the deadline without reading a clock either: one set in the
  past stops a script at its next check.
- **The TodoMVC**, `todo/`, opened by its address: the host's render with scripts; then `nitrox`
  typed into its field, which `blitz-render --where` placed, and Enter, and the page is the host's
  render of the same, a todo listed.
- **Controls**, each run once: scripts never run, and `scripted.html` is not the host's render; no
  deadline, and `looping.html` holds the window until the gate gives up; the `.expect` back, and
  `nxweb` ends at `awaiting.html`; the next timer left out of the loop's deadline, and the timer's
  line never comes; `HttpOnly` read, and the `POST` carries `saw=httponly`; `fetch()` checked at
  its first URL alone, and xtask's server records the redirected request.
- **Host tests**, each held by the change named that fails it:
  - the deadline: one for a turn, not each entry (a thousand looping timers due at once, thirty
    looping scripts at a load, two events and a poll in one turn); `regress`'s (`/(a+)+$/`); a
    stopped module, classic script and job (`execute_async`'s `.expect`, Boa's own executor);
  - a stop at each step of building a `DOMRect`, the deadline set in the past so the step it stops
    at is the counter's, and a `DOMRect` read after each (the flag back);
  - `fetch()`: a URL of another origin, and one of the page's that redirects to another (either
    check left out); its answers in the order they came;
  - a muted error from another origin's script, and an unmuted one from the page's (the mute left
    out);
  - the jar: a script's read without `HttpOnly`, its set of one refused, its expired copy of one
    refused, and its 513th cookie letting go one not `HttpOnly` (each rule left out);
  - storage: two origins apart (one map for all), `sessionStorage` apart from `localStorage` (one
    map for both), a map's 5 MiB and the window's 16 MiB (each check left out);
  - `<noscript>` hidden with scripts and shown without, which no picture can hold, the host's render
    taking the same rule (the rule left out);
  - the switch and `--no-scripts` (each ignored); Back during the wait for scripts, which cancels
    it and leaves the history as it was, and Stop during it, which shows the page (the wait outside
    the navigation).
- **The test live root at 88 MiB**: `LIVE_TEST_ROOT_MAX_MIB` and its comment, and `check-copy` and
  `check-storage`, the gates its memory reaches first, booted at the root's new size.

### What changes in the docs

- [`browser.md`](../architecture/browser.md): scripts, their fetches, the limit, the switch, the
  jar's view and storage.
- [`toolchain.md`](../architecture/toolchain.md): the three vendored crates.
- The manual: `nxweb`'s page, its *Here, for now* rewritten, `--no-scripts`.
- [`qemu-integration-tests.md`](../conventions/qemu-integration-tests.md): `check-web`'s paragraph.
- `deferred-decisions.md`: what the layer lacks, each with its trigger.

**Built 2026-12-17**: the crates as published, then each change of ours a commit with its tests,
each test held by a control that fails it, and six boots of `check-web`, each failing at its own
step. Where it departs:
- **The TodoMVC is opened by a link** in the index, as the other pages are, not by its address.
- **A refused read says `saw=wrong`**, not `saw=httponly`: it is also what a missing `gate` says.
- **`nxweb` says its script errors on stdout too under `--report`**, which boot-probe relays, so
  the gate reads the time limit's stop.
- **Found by the gate**, each fixed with a test: `libpage`'s scripted document had no HTML parser,
  so `innerHTML` built nothing on the host; its colour floor, 256, refused the TodoMVC's 234 and is
  64 now, held at its neighbour; and a page could settle before the compositor configured the
  window, so `nxweb` said the page before the window, which the gate reads in order.
- **Found on the way**: the layer's due timers were reordered by a `swap_remove`, and a flag a
  stopped script left set made every `DOMRect` after read 0; each fixed in our copy, with a test.
- **`nxweb` is 15,974,256 bytes**, 803 KB under the 16 MiB a spawn takes, and the ports link 312
  crates.
- **The live roots are 62 MiB for the release and 82 MiB for the test image**, under their 64 and
  88, as estimated; `check-copy` and `check-storage` pass at the test root's size.
- **On the laptop**, the maintainer tried pages' scripts on the image from this branch: they work.

---

## Part H — Miri at the phase's end

As Phase 8's Part G: the kernel and the job's targets the phase changed, under both models,
triaged. The ports, `nxweb` among them, are not in the job: their `unsafe` is their crates'.

**Run 2026-12-18, at `9596b7dd`**, #520's merge: the kernel and all thirty-four of the job's
userspace targets under Stacked Borrows through `cargo xtask miri`, side by side, the kernel in 125
minutes and the thirty-four in 127; and beside them under Tree Borrows the whole kernel, in 215,
and the three userspace targets the phase changed, in 14.
- **The targets the phase changed**, measured from #506's merge, `6940a3a8`: the kernel and three
  of the job's userspace targets, `libkern`, `libheap` and `libos`, each in code. Of those the job
  leaves out, the phase changed `netstack` and `libnet`, and the ports are its own.
- **No undefined behaviour in either model.** Under Stacked Borrows 3,773 tests pass, the kernel's
  1,495 and userspace's 2,278; under Tree Borrows the kernel's 1,495, and `libheap`'s 18,
  `libos`'s 163 and `libkern`'s 36. 25 are ignored with their reasons: the 24 of Phase 8's run, and
  the test its Part G ignored. None was added in the phase.
- **The kernel's integer-to-pointer casts are at 41 sites, as at Phase 8's end**, the same 41 in
  both models, and the phase wrote none of their lines. `libos`'s are Phase 8's, on lines the phase
  did not change.
- **The phase's `unsafe` that a host test reaches ran under both models**: `libheap`'s engine,
  its size classes to 64 KiB, a zeroed allocation left unwritten where its memory is fresh, and a
  large one grown in place or moved, over the tests' lazy source; the kernel's unmap, taking back
  each page's frame in batches and as an address space is dropped; a handle table's `Closed`,
  carrying its object out; and a watch's `Ready` posted to its queue. The rest is the target's:
  `libheap`'s anonymous source and its registration as the global allocator, `libos`'s watch call,
  and the `std` patch.
- **`libnet`, run by name under both models**: its 31 tests pass, and the three `unsafe` blocks the
  phase added, in its tests, are each a mock's handle wrapped, a number and no memory. The job
  leaves it out still, its reason now saying so; it had said `libnet` has no `unsafe`.
- **Not run**, as the job leaves them out: `netstack`, whose library has none; the ports, whose
  tests run Blitz, Stylo, vello, Boa and TLS whole, and whose `unsafe` is their crates', `nxweb`'s
  one borrowing `std`'s namespace; and `test-harness`, a boot's.
- **CI's nightly Miri job passed each of its five runs in the phase**, on `main` from 2026-12-14 to
  2026-12-18.

Part H's condition is met: what Miri reports at the phase's end is triaged.

---

### The parallel track: package management and system administration

**It blocks on nothing and nothing blocks on it**, which is why it is recorded here as an
opportunistic track rather than a phase. Pulled up from the Phase 3 backlog:

- [ ] Package manager daemon (list / add / remove store paths)
- [ ] Generation manifests plus atomic switch and rollback
- [ ] Store GC (mark reachable, sweep unreachable)

The content-addressed store already exists and already projects `/bin`; this is the
administration layer over it, and it becomes worth building the first time installing something
on the laptop is a thing somebody wants to do twice.

### Deferred, with triggers

- **Lazy memory objects, and the 16 MiB object cap lifted**, with the commit points the review of
  this plan found: an I/O submission committing its range in thread context, so no DPC allocates
  and no DMA list meets a page without a frame; a mapping into another process committing the
  object, the mapper refused at map time; native heaps committing what they hand out; and an
  out-of-memory policy beside them, per-process limits or a chosen victim. Trigger: a program
  image or a window buffer past 16 MiB, a 4K screen's among them.
- **Per-process memory limits**: a program starving the machine. `nxweb` is the first they would
  hold: its bodies, images and cache are bounded each, and what a page keeps is not.
- **Copy-on-write data and shared text**: many instances of one program.
- **Cursor shapes** (a hand over a link, an I-beam over text): the compositor's one arrow is met
  first by the browser; a person asking.
- **Text past ASCII, a horizontal wheel, the mouse's back and forward buttons**: the keymap and the
  input drivers.
- **Tabs, bookmarks, history and cookies kept across sessions, downloads**: a person using the
  browser twice.
- **HTTP/2**: `ureq` speaks HTTP/1.1; a page measured slow for it.
- **A page in a charset other than UTF-8**, which `nxweb` reads lossily: a page a person reads in
  one.
- **Brotli**, which `ureq` 3.6 takes at a version the build does not have: a server that compresses
  with nothing else.
- **A public-suffix list**, so a cookie's `Domain` cannot be a suffix such as `co.uk`: cookies kept
  across sessions.
- **Bars for a page's inner scroll boxes**, which scroll by the wheel without one: a person who
  cannot tell that a box scrolls.
- **Zoom, and file fields in a form**: a person asking, or a form a person needs.
- **Positioned content in how far a page scrolls**, which Blitz leaves out: a real page that places
  what it shows that way, met on the laptop.
- **A table's captions as CSS places them**, outside the table's box in the separated borders model,
  with their margins, and the table as wide as a caption's longest word; and a table's own `height`
  as a flex or grid item, which Taffy takes for the whole table where CSS adds the captions to it: a
  page whose caption reads wrong for it.
- **`Desktop::Open` for URLs**, so the shell opens a link in the browser: a second program that
  shows one.
- **The other servers onto readiness**: each one's own trigger in `TODO(server-fanout)`.
- **Readiness for a port**: `std` routing a watch's `Ready` to the thread that asked, as a `poll`
  would: a port with more sockets than it would keep threads for.
- **Two watches on one object**: two servers watching one shared object.

### Definition of Done

- **The browser renders and navigates a real page, over the network, on real hardware** (F).
- **The same in a gate**, against a site on the host, so CI holds everything but the laptop (E).
- **Miri at the phase's end** triaged (H).

### Checked 2026-12-18

On `phase-9/h-miri`, whose code is `main`'s at #520's merge (`9596b7dd`) but for the reason the Miri
job gives for leaving `libnet` out, each item by what holds it: all met.
- **A real page on real hardware**: met 2026-12-17, by the maintainer's hand (F). The live stick on
  the laptop, over its Realtek: Wikipedia's and Hacker News's pages over HTTPS, a link followed,
  Back and Forward, reload, scrolling, Stop, a typed address, the window resized and the clipboard
  both ways; and after Part G, pages' scripts. No gate can hold it.
- **The same in a gate**: met. `check-web` passed under KVM in CI's run on `main` at `9596b7dd`,
  and locally at the same code: `nxweb` over HTTPS from a site on the host, each page the host's
  render by hash and on the screen, a link through a redirect, the wheel and End, Back and Forward,
  a form posted once with its cookies, and Part G's scripted pages, the time limit and Preact's
  TodoMVC.
- **Miri**: triaged, Part H above.

### What Phase 9 does not do

A modern web platform. No workers, no WebGL, no video, no extensions — the goal is a browser
that proves the system, not one anybody would switch to. JavaScript is a stretch (G), not a
promise.
