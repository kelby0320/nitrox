# Kernel lock ordering

This document records the rank ordering for every long-lived lock in the
Nitrox kernel. Acquisition must follow the order from rank 1 down to
rank 7; taking a lock at rank N while holding any lock at rank M < N
inverts the order and risks deadlock. The kernel's CLAUDE.md references
this document; the architecture overview alludes to the ranking but does
not enumerate it.

**Debug builds now track acquisition order and panic on violations**
(`kernel/src/libkern/lockrank.rs`, Slice D4). Every lock declares its rank at
construction — `SpinLock::new(LockRank::Buddy, …)` — and a per-CPU held-rank stack
checks each acquire. Release builds compile the whole thing away. Code review is no
longer the only line of defence, which matters because it already missed three
deadlocks (F1, F2, F12 — decision log 2026-07-21), each found by hand or by
bisecting a boot loop that hung one time in three.

**The order binds acquisitions that wait, not `try_lock`** (since 2026-09-14). A deadlock
is a cycle of threads each waiting for a lock another holds; a `try_lock` takes a free
lock or gives up, so it is never an edge of that cycle. The tracker still *records* a
`try_lock` hold, so anything later waited for underneath it is checked — the deadlock it
could be half of is reported at that wait. The shootdown lock's no-other-lock contract
binds both kinds. This is what lets the panic and fault paths tee into `KLOG` and the
framebuffer console from under any lock: checked, a panic raised while holding a `Leaf`
lock printed a lock-order violation about its own tee instead of its message. See
`kernel/src/libkern/lockrank.rs` § Only an acquisition that waits is ordered.

The rank is a **mandatory** constructor argument rather than an optional
annotation: a lock with no declared position is a lock nobody has reasoned about.
Requiring it is what surfaced the six live locks that were missing from the table
below entirely (`KLOG`, the TLB-shootdown serialiser, `DEVICES`, `PARTITIONS`,
`CONSOLE`, and the AHCI port lock).

## Ranks (top to bottom acquisition)

| Rank | Lock                                         | Status                                   |
|------|----------------------------------------------|------------------------------------------|
| 1    | Scheduler runqueue (`SCHED`, **`IrqSpinLock`**)| live as of Phase 1 slice 9 (scheduler) |
| 2    | Wait queue                                   | reserved (Phase 1 folds wait/timer state into rank 1 — see § Wait queues) |
| 3    | Handle-table segment allocation              | live as of Phase 1 slice 7 (handle table)|
| 4    | Kernel-object internal locks (`AddressSpace`, `Namespace`, the `FileObject` page cache)| live as of Phase 1 slice 5 (item 3); `Namespace` binding store added Phase 2 slice 1; the page cache with slice 8. Never nested in either order; also taken from the `#PF` handler — see § The AddressSpace lock and the page-fault handler |
| 5    | IPC channel                                  | reserved (Phase 1 folds endpoint state into rank 1 — see § Wait queues) |
| 5 (`Registry`) | Registries that **allocate while held**: the device registry (`DEVICES`) and its driver outcomes (`OUTCOMES`, never held with it), the GPT partition table (`PARTITIONS`), and each userspace server's **file cache** (`UserspaceServerReg::files`) | `DEVICES` and `PARTITIONS` live as of Phase 2 — ranked here rather than as leaves because they push into a `KVec` while held, so they must sit above the allocators. The file cache as of administration Part C.1: a `FileObject`'s closing takes it, and releases it, before the object drops, never inside it, and no object reference is ever dropped under it, since the last one would re-enter it |
| 6a   | Slab cache lock (per `SlabCache`)            | live as of Phase 1 slice 2 (slab)        |
| 6b   | Buddy allocator (single global `BUDDY`)      | live as of Phase 1 slice 2 (slab)        |
| 6c   | Kernel-half PML4 template (`KERNEL_TEMPLATE`)| live as of Phase 1 slice 5 (item 5)      |
| 6d   | Kernel vmap (`VMAP`)                         | live as of Phase 1 slice 5 (item 6)      |
| 7    | Serial port (`SERIAL`, **`IrqSpinLock`**)    | live as of Phase 1 slice 4 (diagnostics) |
| 7.5  | Kernel log ring (`KLOG`, **`IrqSpinLock`**)  | live as of Phase 2; **below `SERIAL`** — it is teed from inside the serial `write_str`, so `SERIAL` is held when it is taken. (Its `try_lock` is for a different hazard: re-entry from a fault that strikes mid-push.) |
| 7.6  | Framebuffer console (`fbcon::CONSOLE`, **`IrqSpinLock`**) | live as of Phase 5 Part B; **below `KLOG`** — teed from the same `write_str` (and from `sys_kprint`) with `SERIAL` held, after `KLOG` is released. Taken with a bounded `try_lock` for the fault path's sake, and a CPU already inside it returns at once rather than waiting for itself — see `kernel/src/fbcon/mod.rs` § Locking |
| leaf | DPC queue (`DPC_QUEUE`, **`IrqSpinLock`**)   | live as of Phase 2 (DPC); see § The DPC queue lock |
| leaf | Entropy pool/CSPRNG (`ENTROPY`, **`IrqSpinLock`**)| live as of Phase 2 (entropy); see § The entropy lock |
| 8    | TLB-shootdown serialiser (`tlb::LOCK`)       | live as of Phase 4 Part B. Held with interrupts *enabled* (the F1 fix), so interrupt work runs beneath it — which is ordinary now that the tracker scopes interrupts (§ Interrupt context restarts the order) and no longer needs the exemption it carried when it first landed. It additionally has a contract the rank cannot express — **no other lock held when taken** — which is asserted separately in debug builds |
| leaf | Console input buffer (`CONSOLE`, **`IrqSpinLock`**)| live as of Phase 2; filled from the COM1 receive IRQ |
| leaf | AHCI port lock (`AhciDisk::state`, per-port, **`IrqSpinLock`**)| live as of Phase 2. Slot 0's command in flight, its issue time, the fault and give-up state, and the commands queued behind it; taken by the ISR, a submit, the drain DPC, the watch thread and the boot poll, each releasing it before completing an IRP or queuing a DPC |
| leaf | Completed-IRP reclaim list (`RECLAIM`, **`IrqSpinLock`**)| live as of Phase 4 (2026-08-06). Pushed from the block layer's `finish` at the interrupt-dispatch tail and drained by `reap_pending` in thread context: an idle CPU's, or the reaper's, which the push that brings it to `RECLAIM_WAKE_AT` wakes; both sides take it with nothing else held, and the drain releases it *before* dropping, because a drop reaches the allocator. It exists because freeing the box in the DPC deadlocked against a same-CPU allocator holder |
| leaf | Completed-IRP list (`io::irp::DONE`, **`IrqSpinLock`**) | live as of 2026-10-29. Pushed by `io::irp::complete` from a driver's ISR, DPC or refusal, and taken whole by the one completion DPC, each with nothing else held: the DPC queue's lock is taken only after it is released |
| leaf | IOAPIC registers (`ioapic::IOAPIC`, **`IrqSpinLock`**) | live as of 2026-10-30. Every register access selects (IOREGSEL) and reads or writes (IOWIN) under one hold, as does a whole redirection entry, so neither a second CPU nor an ISR can land between a select and its window. Held for MMIO alone |
| leaf | The RTC (`clock::RTC`, a `SpinLock` holding the one `arch::Rtc`) | live as of 2026-10-30 (`clock::SETTING` before it). Held by the boot's read of the wall clock and by `clock::set` across its write and read-back, so two sets cannot leave the clock and the chip disagreeing, and no CMOS select lands between another's and its data. Port I/O alone; never from an interrupt |

**Why the leaves are the bottom of the order, not "held alone".** They take nothing
while held, so ranking them last costs nothing and reads more simply than a separate
"leaf" category with its own rule.

## Interrupt context restarts the order

**The acquisition order restarts at every interrupt entry.** A plain `SpinLock` is held
with interrupts *enabled* — only preemption is disabled (F12) — so a timer tick or an IPI
routinely lands on a thread holding, say, `BUDDY` or the handle table, and the handler
goes on to take `SCHED`, the *top* rank. That is not an inversion: the handler releases
everything it takes before the interrupted section resumes, so the two nestings never
interleave and neither can wait on the other.

So the rank order applies **within one interrupt scope**, not across a whole CPU. The
tracker gives each handler a fresh view of the held-rank stack (`enter_interrupt`, in
`kernel/src/libkern/lockrank.rs`) and checks it in full against its own acquisitions; the
interrupted context's holds stay recorded and stay enforced once it resumes.

Consequences worth knowing when adding a lock:

- **An interrupt-side lock needs no special rank.** Rank it where it belongs among the
  locks it actually nests with. It does not have to sit below everything a handler might
  interrupt, because it is never checked against them.
- **A handler must release everything it takes.** It is checked: an interrupt scope that
  closes at a different depth than it opened panics rather than corrupting the stack.
- **Every interrupt entry must open a scope.** Missing one produces phantom inversions
  from that vector, not a clean failure — so it is not left to memory. Dispatchers are
  defined by the `irq_dispatcher!` macro (`kernel/src/arch/x86_64/idt.rs`), which opens the
  scope itself, and `cargo xtask check-irq-scope` fails the build if an entry stub
  dispatches anywhere else.
- **A `syscall` is not an interrupt.** The order *begins* at a ring-3 entry rather than
  restarting, so no scope is opened; instead the entry asserts the held set is empty, which
  is the one boundary where that is known to be true and therefore the cheapest place to
  catch a leaked acquire.

The first version of this tracker did not model interrupt context — it put the
interrupt-side locks at the bottom of one flat order and expected that to cover it. It does
not, because `SCHED` is at the top and an interrupt handler is exactly the thing that takes
it under anything; the result panicked about one boot in three and was withdrawn. See the
decision log, 2026-07-29.

A lock an interrupt handler or a DPC takes must be an [`IrqSpinLock`] (it masks interrupts while
held); others may be plain `SpinLock`s. The table marks the `IrqSpinLock`s it lists, and
not every driver's leaf is listed (xHCI's, PS/2's, the module disks', the framebuffer aperture's).
See § Interrupt semantics for why these need it.

A lock at a lower rank may not be taken while a lock at a higher rank is
held. Locks at the same rank are independent — they may not be nested in
either order.

(An earlier revision of this document promised "one exception, called out below"
and never named one; both places it discusses nesting say *never* nested. The
tracker enforces the rule without an exception, so if a legitimate one exists it
will surface as a panic naming both ranks rather than as a claim nobody can check.)

## Scheduler runqueue lock is dropped before every context switch

`SCHED` (`kernel/src/sched.rs`) is the rank-1 runqueue lock, an
[`IrqSpinLock`]. The cardinal rule: **the lock is released before every
`context_switch` and re-acquired fresh on resume — it is never held across
a stack switch.** Every switch, the cooperative `yield_now`, a wait, a fault and
an exit as well as the preemptive `on_timer_tick`, funnels through `switch_away`,
which parks the outgoing thread, installs the next as current, drops the guard,
and only then calls the switch. It takes the plain guard, never a `Deferred`
bag's, so no deferred drop is carried across a switch. Every point a thread
*resumes* at (the instruction after `context_switch`, and `thread_enter` for a
freshly scheduled thread) therefore runs with the lock not held.

If the lock were carried across the switch, the *resumed* thread — which
parked at its own `context_switch` call site, lock-free — would eventually
drop a guard it never acquired, releasing a lock another thread still
believes it holds.

**Interrupts must stay masked across the switch**, though — a timer IRQ that
fired mid-`context_switch` would run the handler (and possibly reschedule) on a
half-swapped stack. The cardinal rule (drop the lock first) and this invariant
(keep IF=0 across the switch) are reconciled by
`IrqSpinLockGuard::release_keeping_irqs_masked`: it releases the lock but
*keeps interrupts masked*, returning the prior interrupt state. The switch core
then runs the `context_switch` with IF=0 and restores the prior state on resume
(the cooperative path), while the preemptive path is already IF=0 from the timer
interrupt gate and restores IF via the `iretq` in the timer-stub epilogue. A
freshly scheduled thread (reached via `thread_trampoline`, not an `iretq`)
`sti`s for itself before running its body.

Two corollaries:

- **No allocation under rank 1.** `init` installs a pre-reserved run
  queue (built outside the lock), and `spawn` does all heavy work
  (`KernelStack::new`, `Thread` allocation, frame fabrication) before the
  brief enqueue lock; the enqueue itself stays within the reserve
  (debug-asserted). This keeps the otherwise-legal rank-1 → rank-6
  descent out of the hot path entirely.
- **Reaping runs outside rank 1.** An exited thread cannot free its own
  kernel stack (it is still running on it), so `exit_thread`/`exit_process`
  park it in its CPU's `reap` list; that CPU's next `reap_pending` (its idle
  loop, or the next exit there) pops the list under the lock and drops the
  threads *after* releasing — `KernelStack`'s `Drop` unmaps and returns frames
  to the buddy (rank 6), which must not happen under rank 1. `reap` is a list
  (not one slot) because several threads can end on one CPU before its next
  drain; the drain still happens off the lock. No thread parks another: a
  process's exit only marks its siblings, and each ends itself on its way back
  to ring 3, its kernel stack unwound.
- **Suspend obeys the block-and-switch discipline.** `suspend_with_fault`
  (the ring-3 exception path) delivers the fault notification + parks the
  thread in `suspended` and context-switches away — all under one `SCHED`
  hold, no allocation (the queue pre-reserved, the waiters inline), through
  the same `switch_away` a wait takes. It records the registers the thread faulted
  with in the `Thread`, under that hold; the supervisor's
  `sys_thread_get_registers` copies them out under `SCHED`, then to user
  memory **outside** it, so a resume racing the copy-out cannot change them.

## The DPC queue lock is a leaf

`DPC_QUEUE` (`kernel/src/dpc.rs`) is an `IrqSpinLock` taken in interrupt context,
but it is a **leaf** — nothing is acquired while it is held, so it imposes no
rank-ordering constraint beyond "acquire no other lock while holding it":

- **`enqueue`** takes the lock, pushes one node pointer (into an inline list of
  fixed capacity — no allocation), and releases. It touches no other subsystem.
- **`run_pending`** takes the lock, takes the whole list by value, **releases the
  lock**, and only *then* runs the handlers. A handler may
  take `SCHED` (to make a thread runnable) or `SERIAL` (to log) — but always
  *after* the queue lock is dropped, so `DPC_QUEUE` never nests with them.

Because it holds nothing, it ranks below every other lock: it is legal to
`enqueue` while holding `SCHED` (rank 1), and the drain re-acquires the
higher-ranked `SCHED` inside a handler only after releasing `DPC_QUEUE`. Like the
per-object waiter lists, the queue is held inline, so `enqueue` never allocates in
interrupt context.

## The entropy lock is a leaf

`ENTROPY` (`kernel/src/entropy.rs`) is an `IrqSpinLock` guarding the pool, the
entropy estimate, and the CSPRNG. Like `DPC_QUEUE` it is a **leaf** — nothing is
acquired while it is held, it never allocates (the pool and CSPRNG state are
fixed-size), and it is taken from two contexts that the `IrqSpinLock`'s IF-masking
makes mutually safe on one CPU:

- **`on_irq_sample`** — interrupt context (the timer tick and device IRQs sample
  cycle-counter jitter). Takes the lock, absorbs one sample, releases.
- **`fill` / `seed_u64`** — syscall/boot context (a CSPRNG draw). Because the lock
  masks interrupts while held, an IRQ cannot re-enter `on_irq_sample` mid-draw and
  deadlock; the draw completes and releases.

The seeded-latch's wake of any `PendingOperation` waiters (the userspace read
contract) runs on the `PendingOperation` completion path under `SCHED`, **outside**
this lock — so `ENTROPY` never nests with `SCHED`. Concretely, `on_timer_tick`'s
`wake_entropy_seed_waiters` (`sched/timers.rs`) *moves* the queued waiter `ObjectRef`s out
of `ENTROPY` (the entropy subsystem owns them, the IPC-`Block` pattern) before it takes
`SCHED`, signals each, and defers each to a bag made for interrupt context (`Deferred::in_interrupt`),
whose guard **parks the refs in `SchedState::deferred_drops`** for `reap_pending` to
drop later, in thread context with no lock held.

> **History (corrected 2026-07-21, review finding F2).** An earlier revision
> blessed dropping the refs under `SCHED` because "rank 1 → rank 6 is the legal
> direction". That argument covers ordering *cycles* but not the SMP interrupt
> interaction: the allocator locks are **plain** (non-IRQ-masking) spinlocks held
> with IF=1 all over the kernel, while `SCHED` is acquired from the timer IRQ. A
> CPU holding an allocator lock whose tick then spins on `SCHED` (IRQs now
> masked), against a CPU holding `SCHED` whose ref-drop spins on that allocator
> lock, is a cross-CPU deadlock — and a free performed *anywhere in the tick's
> IRQ context* can self-deadlock against an allocator holder the tick interrupted
> on the same CPU. The rule is therefore strict: **nothing that can reach a plain
> spinlock may run under `SCHED` or in IRQ context — neither allocation nor an
> `ObjectRef` drop.** Refs released under `SCHED` wait in a `Deferred` bag until
> it is released, and refs released in IRQ context are moved (never dropped)
> into `deferred_drops` within its reserve. The tail of an
> interrupt taken from ring 3, which interrupted no kernel code, is the exception:
> § *A thread ends itself at an interrupt's return to ring 3*.

## The AddressSpace lock and the page-fault handler

`AddressSpace::fault_in` (`kernel/src/mm/addr_space.rs`) is called from the x86
`#PF` handler (`pf_dispatch`) to demand-fault a not-present ring-3 page. It takes
the rank-4 `AddressSpace` lock — a plain `SpinLock` — from interrupt context.
This is sound:

- The `#PF` gate is an **interrupt gate**, so the handler runs with **IF=0**. No
  other interrupt (timer, device IRQ) can fire and try to take the lock while it
  is held; the handler acquires nothing higher-ranked first (it reaches the AS
  through `current_process()`, which takes rank-1 `SCHED` *briefly and releases
  it* before returning), so rank 4 is the only lock held during the fault-in.
- It is reached for a **ring-3 fault** (`cs & 3 == 3`), and for a **kernel copy of
  user memory** whose page is not yet faulted in. A user thread holds no kernel
  lock, and no copy runs with one held: `lockrank` asserts it at every copy
  (`assert_user_copy_safe`). So the faulting context cannot already own the lock
  the handler is about to take — no self-deadlock. A copy's fault waits for
  nothing: it zeroes an anonymous page or maps a file's resident one, and a file's
  page not resident fails the copy.
- **One access to user memory is made with a lock held**, `SCHED`: `sys_wait`'s load of the
  word a thread waits on (`load_user_word`). Its exception-table entry says it is not
  served, so its fault is recovered before the handler takes any lock: served, it would
  take `SCHED` again, through `current_process()`. The wait lets `SCHED` go, pages the word
  in with nothing held where nothing has to wait (`Process::page_in`, as the handler
  does for a copy), and starts again.

The faulting address space **is live in the MMU**, so `fault_in` flushes the
faulted page's stale not-present TLB entry after installing the PTE (unlike the
eager `map_vma`, which maps into a not-yet-loaded address space and skips the
flush).

## A thread ends itself at an interrupt's return to ring 3

`sched::end_if_ending` runs at the tail of every interrupt and exception taken from
ring 3 (`irq_dispatcher!`), and at the syscall tail. For a thread whose process is
exiting it calls `exit_thread`, whose `reap_pending` frees kernel stacks and
handle-table entries and may start a TLB shootdown: what the rule above forbids in
IRQ context. It is sound there, for the reason the `#PF` fault-in is:

- The interrupt was taken **from ring 3**, so it interrupted no kernel code. This CPU
  holds no lock, plain or otherwise, and preemption is enabled; `end_if_ending`
  asserts both in debug builds. No allocator holder can be waiting under it.
- The body has sent its EOI by then (or, for an exception, has none to send), and it
  runs on the thread's own kernel stack, so the shootdown's interrupt window nests
  nothing unfinished. `exit_thread` never returns to the handler; the dispatcher's
  lock scope, opened at depth 0, is left as the empty one, as on every diverging path.
- The ring-3 exception path did the same before it: a supervisor's `Terminate` makes
  `user_fault` call `exit_thread` from inside `exception_dispatch`.

## The Namespace binding lock

`Namespace` (`kernel/src/object/namespace.rs`) is a syscall-accessed object — its
binding store is touched only by the owning thread's namespace syscalls, never by
the scheduler — so it follows the `AddressSpace` model: a rank-4 `SpinLock<Inner>`,
not the `SchedCell` of scheduler-touched objects (`Timer`, `IpcChannel`), borrowed
only with the token the held `SCHED` keeps. `bind` allocates under the lock (the path
copy and the binding push), which acquires the rank-6 allocator beneath rank 4 — correctly
ordered (rank N held while acquiring rank M > N). The no-allocation rule applies
only to the rank-1 `SCHED` lock. `bind`/`unbind` hand the target `ObjectRef` back
to the caller on every path so it is dropped **outside** the lock (an `ObjectRef`
drop may run a destructor that takes a higher-ranked lock); `resolve` only *clones*
the target (an atomic refcount bump, sound under the lock).

## The process-exit handle sweep batches across rank 3

When a process's last thread exits, every handle it owned must be closed —
otherwise its entries pin their objects forever, and the visible symptom is
that its end of a pipe never closes so a peer never observes `PeerClosed`
(decision log, 2026-07-24).

The sweep cannot run where the process actually dies, in its last thread's exit:
that thread holds rank-1 `SCHED` and never returns from `finish_exit`, and
releasing an object reference runs a destructor that reaches the rank-6
allocator — and, for an `IpcChannel`, a `Timer` or a `UserspaceServerReg`, a closing
that takes rank-1 `SCHED` first, to wake blocked receivers, take the timer out of the
deadline heap or fail a registration's requests. So:

1. The last thread out only *marks* itself (`Thread::set_process_ended`) under
   `SCHED`, and queues the pid for the reaper thread.
2. `reap_pending` — no `SCHED` held, never in an interrupt that broke into kernel
   code — sees
   the mark on a reaped thread and calls
   `handle::global::close_all_owned_by(pid)`.
3. That sweep unlinks entries **under rank 3** into a fixed-size batch, then
   **releases rank 3** before dropping the batch's references.

Step 3 is the load-bearing part: dropping under rank 3 would take rank 1
(`ipc_endpoint_closing`, `timer_closing`) or rank 4/6 (other destructors) while holding rank 3,
inverting the ranking. `HandleTable::close_owned_batch` therefore returns a
`(count, more_remain)` pair and a resume cursor rather than sweeping the whole
process in one critical section — the same "unlink under the lock, free
outside it" shape as `close`'s `Closed` and
the VMA `unmap_covering` hands back, released after the lock. The drops run inside a
`preempt_disable`/`enable` region for the reason F12 established: a descheduled
holder of an allocator spinlock starves every CPU spinning on it.

## Handle-table segment growth releases rank 3 before rank 6

`HandleTable::grow_one` (`kernel/src/handle/table.rs`) needs to call
the slab/buddy allocators — segments are 256 KiB plus a 16 KiB
scratch shuffle buffer, both routed through `kmalloc` and thence
through the buddy at order 6 and order 2 respectively. Rank 3 cannot
be held across those calls (the rule is rank N may not be held while
acquiring rank M < N is permitted, but acquiring rank 6 while
holding rank 3 inverts the ranking when the allocator wakes up
ranks 6a/6b internally).

The sequence is therefore:

1. Take the rank-3 lock; snapshot the next segment id to grow and
   the PRNG seed to use; release the lock.
2. Without any handle-table lock, call
   `segment::try_alloc_initialised(seed)`, which acquires the slab/
   buddy locks at rank 6.
3. Reacquire the rank-3 lock and either publish the new segment into
   the directory or, on a race, free the spare and return — the
   caller's outer retry loop will observe the racer's segment on
   the next pass.

Phase 1 is single-CPU so step-3 races are impossible; they are
documented because the same mechanism must work under SMP, where two
CPUs may simultaneously decide to grow the same segment id and one
will lose.

## Allocator nesting: slab → buddy is permitted

`SlabCache::grow_locked` holds the cache lock (rank 6a) while calling
`buddy_alloc` (rank 6b). This is the only allocator → allocator nesting
permitted in the kernel.

It is safe because:

- The buddy allocator is a self-contained data structure. It does not
  call into any other kernel subsystem, and in particular does not call
  back into the slab. There is no path from rank 6b back up to rank 6a.
- Phase 1 has no SMP, no preemption, and no interrupts enabled, so
  contention is impossible: at most one CPU is ever inside the slab
  cache at a time, and that same CPU is the only caller into the buddy.

The opposite direction (taking a slab cache lock while holding the
buddy lock) is forbidden. The buddy allocator does not need slab memory
during alloc or free: free-list pointers are stored intrusively in the
free frames themselves, and the coalesce bitmap was allocated once at
buddy init time.

When SMP arrives (Phase 3), the nesting still works because the rank
ordering remains slab → buddy and the lower lock cannot block waiting
for the upper. If a future change makes the buddy depend on the slab,
that closes the cycle and must be rejected at design review.

## The kernel vmap is a leaf

`VMAP` (`kernel/src/mm/kvmap.rs`) is a `SpinLock` holding the vmap's
cursor and the ranges given back. Acquired briefly to hand out or give
back a range; no other lock is taken inside, and nothing allocates or
frees under it: a reusable range's node is allocated before the lock and
an unused spare freed after. Rank 6d keeps it grouped with the other
constant-time leaves; like them, it may be acquired while holding any
lock at rank 1–5.

## Kernel-half PML4 template is a leaf

`KERNEL_TEMPLATE` (`kernel/src/arch/x86_64/paging.rs`) is a
`SpinLock<Option<[u64; 256]>>` holding the kernel-half PML4 entries
captured at boot. It is acquired in exactly two places:

- `init_kernel_template(boot_root)` at boot, in `KernelTables::adopt`, with no other lock held.
- `X86Paging::inherit_kernel_mappings(root)` inside
  `UserTables::new`, for `AddressSpace::new` — at the point of acquisition, the freshly
  allocated PML4 frame is the only AS-related state; `new` has not
  yet wrapped it in its own `SpinLock<Inner>`, so the rank-4
  `AddressSpace` lock is not held.

It nests with nothing and never recurses. Rank 6c keeps it grouped
with the other constant-time leaf-style locks (the allocators);
calling `inherit_kernel_mappings` while holding any lock at rank
1–5 is allowed and expected.

## Paging allocates page-table frames from the buddy

`ArchPaging::map_page` (`kernel/src/arch/x86_64/paging.rs`) takes a
`Frame` from the buddy for each intermediate page table, and drops one that
loses the race to link its slot. The paging
layer holds no lock of its own — the page-table root is passed in by the
caller — so it introduces no new rank and no new nesting. It does
acquire rank 6b transitively: `map_page` must not be called while
holding the rank-7 `SERIAL` lock. The future VMM will call `map_page`
while holding the rank-4 VMA-tree lock, which is correctly ordered (rank
4 is above rank 6b).

## A frame's drop takes the buddy

A `Frame` or `FrameBlock` (`kernel/src/mm/frame.rs`) frees itself as it drops,
taking `BUDDY` (rank 6b), so the rule against allocating under `SCHED` or in an
interrupt binds a frame's drop as it binds a call. Every frame drops in thread
context: an object's or a cache's with its owner, an unmap's after its
shootdown, a failed fill's as `settle` takes its page out of the cache, a page
table that lost its race, and a fault's frame another CPU's map beat or a map
short of tables refused, under the caller's locks, all ranked above 6b. The
`#PF` path drops the last four on its documented exception (§ The AddressSpace
lock and the page-fault handler): a fault's and a table's under the
`AddressSpace` lock, and a failed fill's under the `FileObject` lock, as
`FileObject::fault_in_page` settles it. It drops a whole cache's too, holding
nothing, when an unmap meanwhile left its fault the file's last reference.

## The serial lock is a leaf

`SERIAL` (`kernel/src/arch/x86_64/serial.rs`) guards the COM1 UART. It is
a leaf at rank 7: `write_byte` does nothing but poll an I/O port and emit
a byte — it allocates nothing, calls into no other subsystem, and takes
no other lock. It may therefore be acquired while holding any
higher-ranked lock, and nothing is ever acquired while holding it.

`SERIAL` is an [`IrqSpinLock`]: it masks interrupts while held, so a thread
printing via `kprintln!` cannot be preempted mid-write, and the timer handler
(were it ever to print) could not find the lock held by the context it
interrupted. See § Interrupt semantics.

The panic handler and the CPU exception handlers do **not** take this
lock. They write through `serial::emergency_writer()`, an unsynchronised
path that drives the UART directly. The lock cannot be force-unlocked,
so a handler that tried to lock `SERIAL` after a fault that struck while
the lock was held would deadlock. **One fault path does take it**: a ring-3 fault that leaves its
thread with no waiter reports it with `kprintln!` from `suspend_with_fault`, under `SCHED` (rank 1,
then 7, in order). A ring-3 fault holds no lock on its CPU, so it cannot find `SERIAL` held by the
context it interrupted. Bypassing the lock is sound only
because Phase 1 is single-CPU: at fault time no other context can be driving
the UART. Under SMP this can garble diagnostics (another CPU's locked writes interleave). Since
2026-08-19 a panicking CPU **does** stop the others — `Cpu::stop_the_machine` broadcasts an NMI
and they halt — so the emergency writer is exclusive once they have stopped; the window between
the fault and the NMIs landing is still shared, which is the remaining half of finding F8
(2026-07-21). See `docs/decision-log.md`, 2026-08-19, and the resolved row in
`docs/rationale/deferred-decisions.md`.

The syscall path (`sys_kprint`) takes only `SERIAL`, at rank 7, and holds
**no** lock across the user-memory copy: `copy_slice_from_user` runs its
SMAP window (`stac`/`clac`) and exception-table fault recovery before the
serial lock is acquired. So a faulting user buffer unwinds to a `KError`
without any lock held, and the serial write that follows is a clean leaf
acquisition.

## Interrupt semantics

As of the **preemptive-scheduling slice** the kernel runs with interrupts
enabled (IF=1) after boot, and the periodic timer IRQ drives the scheduler.
Two lock families coexist:

- **Plain [`SpinLock`]** — does not mask interrupts. Correct for data **never**
  touched from an interrupt handler. The timer handler touches only the
  scheduler and the local-APIC EOI register (and performs no allocation), so a
  timer IRQ that preempts a thread holding any of these never tries to take
  them, and there is no reentrancy: the allocators (6a/6b), the kernel vmap
  (6d), the PML4 template (6c), the `AddressSpace` locks (4), and the
  handle-table segment locks (3) all stay plain `SpinLock`.
- **[`IrqSpinLock`]** — captures the prior interrupt state and `cli`s **before**
  acquiring, restoring it after releasing. Required for data shared between
  thread and IRQ context, as `SCHED` (the timer reschedules) and `SERIAL` (a
  thread may be printing when the timer fires) are. The table marks those it lists.

**Single-CPU deadlock-freedom.** Because an `IrqSpinLock` masks interrupts for
its whole hold window, a thread holding `SCHED`/`SERIAL` cannot be preempted, so
the timer handler can never find one of them already held by the context it
interrupted — the self-deadlock (handler spins on a lock the preempted code
holds) is impossible. **No IRQ nesting:** the timer/spurious gates are interrupt
gates (they clear IF) and the handler never `sti`s, so handler depth is
single-level and kernel-stack growth is bounded (one interrupt frame).

The audit conclusion (only `SCHED` + `SERIAL` need `IrqSpinLock`) holds as long
as the timer handler keeps doing only EOI + reschedule with no allocation; a
future handler that touches another locked subsystem must re-run this audit.
Allocation from any interrupt/DPC context remains forbidden. As of the
wait-queues slice the timer handler also drains the deadline heap and wakes
waiters — all still under `SCHED`, with no allocation (the heap/waiter/blocked
collections are pre-reserved) and one new lock-free call (`arch::Timer::read_ns`,
a TSC read). So the conclusion is unchanged.

**The SMP corollary (2026-07-21 review, F2/F11):** because `SCHED` is acquired
from IRQ context, any plain `SpinLock` transitively acquirable **while holding
`SCHED`** becomes deadlock-bait — the plain lock's ordinary holders run with
IF=1 and can be interrupted into a spin on `SCHED`. Freeing is acquiring: an
`ObjectRef` drop can reach the slab/buddy locks, so the no-allocation rule under
`SCHED` (and in IRQ context) extends to **no `ObjectRef` drops** there. **Debug
builds hold the first half too**: `SpinLock::lock` asserts that its thread holds
no `SCHED`, on every acquire, so a plain lock reached under it fails the first
test or boot that reaches it, not only the rare one where a tick meets its holder.

**Debug builds hold it**: `ObjectRef::drop` asserts that its thread holds no `SCHED`, on
every drop, not only the last, which is the last whenever another CPU lets go first.
Every kernel image is a debug build, so every gate runs it. **A site that lets go of
references under `SCHED` declares a `Deferred<N>`** (`kernel/src/sched/deferred.rs`) and
locks `SCHED` through it: `defer` keeps each in the bag, which the guard borrows, so
the bag drops after the guard releases the lock. `N` is the site's burst, and a full
bag ends the machine, as a full `Reserved` list does (`sched::reserve_exhausted`, the
one place a refused value is forgotten rather than dropped). A bag made for interrupt
context, where nothing may be freed at all, moves what it holds into
`SchedState::deferred_drops` instead, and is no larger than that list's reserve. That bounds
one bag only: the list is shared and drained by `reap_pending` alone, so its room rests on
each such site's lifetime total, the entropy wake's at most half the reserve a boot.

**A list pushed where nothing may allocate — under `SCHED` or an `IrqSpinLock`, or
in interrupt or DPC context — is a `Reserved` or an `ArrayVec`, never a `KVec`**
(`kernel/src/libkern/`; 2026-10-29). `KVec::try_push`
*grows*, so at the reserve boundary it calls `kmalloc`/`kfree` under whatever is
held, and a `debug_assert!(len < capacity)` beside it does not prevent that: the
growth happens first and succeeds, so the assertion never fires. A `Reserved` is
allocated when it is made, outside the lock, and an `ArrayVec` is inline; neither
can grow, and each push hands a value it cannot hold back rather than dropping
it, which matters for the same reason as the rule above: a returned `ObjectRef`
dropped there would reach `SlabCache::free`. A `Reserved` has no `Default`, so no
`mem::take` swaps in a list of no room; drain one by popping into a fixed buffer
(`sched::drain_pending_drops`).

## Wait queues and the deadline heap live under rank 1 (Phase 1)

`sys_wait`, the per-object waiter lists (inside a `Timer`, a
`NotificationChannel`, or an `IpcChannel` endpoint), the `NotificationChannel`
queue + drop counter, each `IpcChannel` endpoint's receive ring + `peer` pointer,
the deadline min-heap, and the blocked-thread parking are all protected by the
**rank-1 `SCHED` lock** for Phase 1 (the rank-5 "IPC channel" slot stays reserved
for the SMP split, like rank 2). On
single-CPU this one-lock domain removes both the rank-2-from-IRQ ordering
question and the wait/wakeup race:

- **No lost wakeup.** `sys_wait` registers the thread on every object's waiter
  list and (for a finite deadline) pushes a heap entry, then blocks — all under
  **one uninterrupted `SCHED` hold** (the `IrqSpinLock` masks interrupts the
  whole time). A waker (the timer-tick fire path) only runs after the thread has
  released `SCHED`, by which point it is already in `blocked` with live
  registrations. A per-thread `wait_phase` CAS (`Waiting→Woken`) dedups multiple
  signals for one multi-handle wait and is the SMP-future backstop.
- **Handle resolution stays sequential.** `sys_wait` resolves handles under the
  rank-3 handle-table lock **first** (releasing it), then takes `SCHED` to
  register + block — never nested, no inversion. **A watch does the same**
  (`sched::watch`): it marks the handle's entry under the rank-3 lock and lets
  it go, then installs under `SCHED` only while a lock-free read finds the mark
  still standing; a close clears the mark under the rank-3 lock before its
  `Closed` takes `SCHED` to end the watch, so it refuses the watch or ends it.

Rank 2 stays **reserved** for the SMP split, where the wait queues and the
deadline heap move to their own rank-2 lock (and `sys_wait`'s register-then-block
becomes a lock-ordered acquire rather than relying on single-CPU atomicity).

The notification paths obey the same discipline: `suspend_with_fault` (the
exception path) takes `SCHED` to enqueue + wake the channel's waiters and park
the faulting thread, all in one hold; on resume it takes `SCHED` again to read
the disposition — separate acquisitions, never nested. `sys_notif_recv` pops one
notification under `SCHED` and copies the 64-byte record to user memory **after**
releasing the lock (never hold the `IrqSpinLock` across a potentially-faulting
user copy).

Process exit obeys the same discipline: the last thread out of a process
(`sched::end_process_if_last`, from `exit_thread` or `exit_process`, which may be a
sibling ending itself after another thread's `sys_process_exit`) delivers
`ChildExited` to the parent's notification channel under `SCHED` (borrowing the
channel pointer via the child `Process`'s `parent_notif`, never dropping an
`ObjectRef` under the lock) **before** parking itself — immediate delivery so a
parent blocked in `sys_wait` wakes, while stack reclamation stays deferred to reap.

A related multi-user-thread invariant (not a lock, but switch-path state): the
per-CPU trap/syscall stack (TSS.RSP0 + the syscall-entry stack) and this CPU's
`KERNEL_GS_BASE` (`arm_user_entry_cpu_base`) are re-armed for the incoming thread by
`arm_kernel_stack`, on **every** switch-in (`switch_into`, through which every switch
passes) and at each thread's first ring-3 descent (`thread_enter`), both under `SCHED`, whose
guard lends the per-CPU writes their pin (`arch::percpu`) — a thread that
blocks mid-syscall is switched away with the entry `swapgs` still in effect, so a
fresh descent must restore it. With a single user thread neither mattered; multiple do.

The IPC paths obey the same discipline. `sys_channel_send` copies the 4096-byte
message **in** from user memory before taking `SCHED`, then pushes into the peer's
ring + wakes its receivers under one hold; `sys_channel_recv` peeks under `SCHED`
(the empty-poll `WouldBlock` path allocates nothing), pops under a second hold,
then copies the message **out** after releasing the lock. **Handle transfer** rides
the same boundary: a transferred handle's `ObjectRef` is **moved** in/out of the
queued message slot under `SCHED` (a `mem::take`, which never touches a refcount —
only `ObjectRef` *Drop* is forbidden under the lock), while the receiver-side
install (`install`) and any error/undelivered-transfer *drop* run **outside**
`SCHED` (the send commits the move by closing the sender's handles after the push;
undelivered transfers release their refs when the ring drops, in destructor
context). An endpoint's **closing** (`KObject::closing`, which `dispatch_destroy` runs when its
last reference goes, before the box is rebuilt) takes `SCHED` to clear the surviving peer's
back-pointer and wake its receivers — sound because endpoint `ObjectRef`s are released only
outside `SCHED` (handle close, the `sys_wait`/lookup references), never under it, so the closing's
acquire can never nest on a held `SCHED`. **A `Timer`'s closing takes it too**, to leave the
deadline heap, and a registration's, to fail its requests, resting on the same rule: no
`ObjectRef` of these kinds is released under `SCHED`. Their `Drop`s take no lock.

## Plain spinlocks are no-preemption regions (2026-07-21, F12)

Every plain [`SpinLock`] critical section runs with **preemption disabled**:
`lock()` raises the per-CPU depth (`sched::preempt_disable`) before the acquire
attempt, and the `PreemptOff` it returns, held in the guard, lowers it after the
release. While the depth is nonzero the tick and reschedule IPI do their bookkeeping
but skip the switch, latching it for the `PreemptOff`'s drop to replay.

**Enforced at runtime since 2026-08-14, in three places.** The invariant used to rest on
review alone: `switch_into` asserts that nothing is switched away with the depth raised (the
voluntary paths — `yield_now` and everything that blocks — which the involuntary ones already
refuse); a `PreemptOff`'s drop saturates rather than wrapping and asserts the depth was not zero;
and the ring-3 syscall boundary asserts the depth is zero on entry, which is where a *leaked*
disable is caught on a thread that never blocks. Debug builds, which is every image `xtask`
produces. See the decision log, 2026-08-14.

The invariant this buys: **a plain-lock holder is never descheduled**, so every
spinner waits on a *running* holder and the wait is bounded by the critical
section. Without it, two deadlock poses were captured live (decision log,
2026-07-21 F12): the **idle thread** descheduled while holding the
TLB-shootdown lock (idle is only re-picked when its CPU is otherwise empty —
but the spinners keep every CPU busy), and an **IF-masked syscall-context
spinner** on a slab lock (it can neither tick to reschedule the descheduled
holder nor ack a TLB shootdown while it waits). `IrqSpinLock` is deliberately
not wrapped — its holders are already unpreemptible (IF-masked), and `SCHED`
*is* the scheduler.

Corollaries: plain-lock critical sections must stay short and must never
block (both were already the rule); and the preempt depth means a long-held
plain lock now also delays preemption on that CPU — another reason to keep
holds bounded.

## Adding a new lock

1. Decide where in the ranking the lock belongs by asking: "what does
   the code path that takes this lock need to do while holding it?"
   - If it touches a higher-ranked subsystem, the lock ranks below
     that subsystem (greater rank number).
   - If only lower-ranked subsystems are touched, the lock ranks above
     them.
2. Update this document and the table above.
3. If the new lock participates in a same-rank nesting that is not
   already documented above, that needs a design discussion before
   coding starts.
