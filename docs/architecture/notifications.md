# Notifications

**Status:** Implemented — `NotificationChannel`
(`kernel/src/object/notification_channel.rs`). See `docs/spec/notification-format.md` for
the wire contract. Verified 2026-08-05.

Nitrox has no Unix signals (see `docs/rationale/why-no-signals.md`). Async
events — hardware faults, child exits, IPC peer-close, resource changes — are
delivered as structured **`Notification`** values into a per-process **bounded
queue**, the `NotificationChannel`. A process drains it with `sys_notif_recv`,
and the channel is `sys_wait`-able (it signals when its queue goes empty →
non-empty), so notifications compose with timers and any other waitable in a
single `sys_wait`.

The wire format is fixed at 64 bytes (a `u32` discriminant + a 60-byte
little-endian body); see `docs/spec/notification-format.md` for the variant
layouts and the `Unknown`-fallback forward-compatibility rule.

## NotificationChannel

- One per process (a kernel object, `KObjectType::NotificationChannel`).
- A bounded FIFO queue (default 64 entries) plus a drop counter, in kernel
  memory — a copy model, not shared memory.
- Waitable: enqueueing into an empty queue wakes any `sys_wait`ers, exactly like
  a `Timer` firing (the kernel reuses the same wait-queue machinery).
- **Overflow / eviction:** when the queue is full, any notification but a
  `Ready` evicts the oldest `Ready`, which its watcher recovers by looking at
  everything, so a `Ready` flood loses no exit or fault. Failing one, an
  **exception** (the `0x0100` category) evicts the oldest *non-exception* entry
  so fault information is never lost under pressure; any other notification is
  dropped and a counter increments. **An eviction counts as a drop too.** The
  next `sys_notif_recv` returns a synthetic `NotificationsDropped { count }`
  before further entries.

## Readiness: a server watching its handles

A server with more clients than a wait has slots (`MAX_WAIT_HANDLES`) **watches** each client's
handle (`sys_handle_watch`): when its object is next signalled, the kernel posts `Ready { key }` to
the server's queue, and the server waits on the queue beside its fixed handles. A watch is
one-shot: the server drains the handle, then watches it again, and a watch on what is already
signalled posts at once.

- **It lives in its object's wait queue**, beside the threads waiting there. Every signal of every
  waitable kind takes that queue in the scheduler's one wake loop, under `SCHED`, which posts the
  watch's `Ready`; nothing is allocated. **Spent is not ended**: the post marks the watch spent and
  it keeps its reference to the queue, as the loop runs in the tick and DPCs, where no reference
  may be let go.
- **It ends with its handle.** A handle's table entry marks it watched; every way a handle leaves
  the table (a close, a move's commit, the exit's sweep) reads and clears the mark under the
  table's lock, and the `Closed` it makes takes the watch out under `SCHED` as it drops, letting the
  queue's reference go after. A watch marks the entry, naming the handle's generation, under the
  table's lock and only if it still holds the object; it lets that lock go before taking `SCHED`,
  where no plain lock is taken, and installs only while a read without the lock still finds its
  mark. So a close falls before the whole watch, which it then refuses, or after it, which it ends.
- **One watch an object**, which no other holder takes: a watch through another handle is
  `AlreadyExists` while the object's watch stands unspent, and replaces it once spent.
- **A drop means "look at everything"**: a server meeting `NotificationsDropped` drains every handle
  it watches, then watches each again. The test kernel (`test-harness`) drops every 16th `Ready` a
  queue is posted, so that path runs in every gate.
- All channel state lives under the single rank-1 scheduler lock for Phase 1
  (single-CPU); see `kernel/docs/lock-ordering.md`.

## Exception delivery (suspend + supervised resume/terminate)

When a thread faults in ring 3 (page fault, invalid opcode, divide error, …),
the kernel — instead of halting — builds the matching `Notification`
(`SegFault` / `IllegalInsn` / `DivideByZero`, carrying the faulting thread id
and address), enqueues it on the faulting process's `NotificationChannel`, wakes
the channel's waiters, and **suspends the faulting thread** (a new `Suspended`
scheduler state; its `ExceptionFrame` stays preserved on its kernel stack). The
kernel stays alive. A kernel-mode fault is still fatal (it dumps and halts).

A **supervisor** — a sibling thread holding the faulter's `Thread` handle (from
`sys_thread_create`) — then decides the outcome:

- `sys_thread_get_registers(thread, out)` reads the registers the suspended
  thread faulted with, copied from its exception frame as it suspended, for
  diagnosis.
- `sys_exception_resume(thread, disposition, code)` either **resumes** it
  (disposition `0`: the thread re-enters the faulting instruction — meaningful
  once the supervisor has repaired the fault's cause) or **terminates** it
  (disposition `2`, exiting with `code`).

Mechanically, suspend is just a context-switch away from the faulting thread
(like blocking in `sys_wait`); the `ExceptionFrame` the entry stub built survives
on the frozen kernel stack, and a resume returns up through the dispatcher to the
stub, which `iretq`s the (possibly retried) frame. The uniform stub epilogue
makes *every* user-fault vector suspendable, not just `#PF`.

**Deferred to Phase 2** (the debugger extras): the `ResumeSkip` /
`ModifyAndResume` dispositions, the 30 s auto-terminate timeout, and the debugger
exception-channel priority chain.

## Status (this slice)

- **Implemented:** `NotificationChannel`, the `Notification` value type +
  exception variants, `sys_notif_recv`, `sys_wait` over a channel, the overflow
  / exception-priority-eviction policy, `sys_handle_watch`'s `Ready`, and **suspend + supervised
  resume/terminate** exception delivery (`sys_thread_get_registers` /
  `sys_exception_resume`, dispositions Resume + Terminate).
- **`ChildExited`:** `sys_process_exit` / `sys_thread_exit` deliver
  `ChildExited { pid, status }` to the parent's notification channel (the
  `parent_notif` recorded on the child `Process` at spawn), at exit time so a
  parent blocked in `sys_wait` wakes promptly. The process's **last** thread out
  fires it: `sys_thread_exit` from that thread, or, after a `sys_process_exit`,
  whichever of the siblings it set on their way to end leaves last, with the
  status `sys_process_exit` recorded. A process ends itself `Normal` or
  `Crashed` (`sys_process_exit`'s kind): a `std` program does the second on a
  panic or an abort, `CRASH_ABORTED` its code, and when its runtime thread hears
  one of its threads faulted, the exception's kind its code. A page fault, a run
  into a stack's guard among them, is a `SegFault`: nothing sends `StackOverflow`. **A parent
  pairs a child with its end by its pid**, which the child's handle states in `HandleInfo.id`
  (since 2026-12-04), as `std::process` does for each `Child`.
- **Deferred to Phase 2:** `PeerClosed` is produced (IPC slice); the debugger
  extras (`ResumeSkip` / `ModifyAndResume`, the 30 s auto-terminate timeout, the
  debugger exception-channel priority chain) and per-process queue-capacity
  tuning via spawn flags remain. Their variant discriminants are defined now
  (the ABI), without producers.
- **Demo:** the `parent` process (PID 1) acts as the supervisor — it
  `sys_thread_create`s a worker thread that deliberately faults, receives the
  `SegFault` on its notification channel, reads the worker's registers, prints
  the faulting `rip`, and terminates the worker via `sys_exception_resume`.
