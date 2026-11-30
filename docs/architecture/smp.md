# SMP: multi-core execution, migration, and work-stealing

How Nitrox runs threads on more than one CPU: the per-core substrate, the exact
boot-to-userspace sequence, how a thread moves between cores (context switch,
placement, work-stealing, migration), the invariants that keep it correct, and a
**postmortem of every bug** the SMP bring-up hit — what it was, how it was found,
and the fix.

This is the runtime-mechanics companion to [scheduler.md](scheduler.md), which is
the scheduling *policy* contract (classes, vruntime fairness, the slice plan).
Where scheduler.md says *what the scheduler decides*, this doc says *how a thread
physically gets onto, off of, and between cores without corrupting state*. Read
scheduler.md first for the policy; read this for the SMP machinery and the war
stories. Anchors are `file:function` (line numbers drift; symbol names are
stable).

Status: implemented; **bring-up failure corrected 2026-08-19** — a CPU we intended to run and
could not bring up now fails the boot rather than parking (§4, and the adopt-index paragraph
above it); only cores beyond `MAX_CPUS` are parked. §8 last corrected 2026-08-14 (a parked CPU
must leave the online set, why the identity guard on that is the load-bearing half, and what
placement, stealing and the ack protocol each do about a core that has gone). The SMP bring-up verification
below dates from 2026-07-01, when the
boot leaf was still `eshell`; the system now boots through the login chain to `nxsh` on
`-smp 4` with **user threads distributing across all cores and migrating via
work-stealing**, verified at the time as 0 failures over 150 KVM boot-loops plus a
scripted `eshell` interaction stress. Cross-CPU **wake** delivery is now explicit: a
**reschedule IPI** (§6) pokes a core when a thread is placed on it from another
core, so a woken thread on an idle core runs immediately instead of waiting for
that core's next tick (added 2026-07-20 to fix a concurrent-block-I/O hang — see
the decision log). Per-`AddressSpace` `active_cpus` (shootdown targeting) and a
preemptive cross-CPU *deschedule* IPI (forcing a **running** remote thread off,
vs. just resuming an idle one) remain deferred until a multi-threaded user
process exercises them.

---

## Part 1 — How it works

### 1. The two per-CPU substrates

Per-CPU state lives in two layers, split by the arch boundary:

- **Arch `CpuLocal`** (`arch/x86_64/`) — the machine's own per-core state: the
  per-CPU **GDT/TSS** (so each core has its own `RSP0` and IST stacks), the
  **syscall-entry scratch** (`rsp_scratch` / `kstack_top`) reached through
  `IA32_KERNEL_GS_BASE` via `swapgs`, and the per-core **LAPIC timer**. Each core
  loads its own on bring-up.
- **Neutral `SchedState`** (`sched.rs`) — the scheduler's per-core state: this
  core's **`current`** thread, its **`idle`** thread (`idle` / `idle_addr`), its
  **`ready` runqueue**, its **`reap`** list, and its `min_vruntime` floor. These
  are `[_; MAX_CPUS]` arrays indexed by a **dense CPU index**, all under the one
  global `SCHED` lock (`IrqSpinLock<SchedState>`, the rank-1 kernel lock).

`MAX_CPUS = 8` sizes the arrays and the CPU bitmasks. QEMU is exercised with
`-smp 4`.

Neutral code never reads an APIC id, an MSR, or `gs:` directly. It reads the dense index
under a **pin** (`arch::percpu`): a `CpuPin` that an `IrqsOff`, an `IrqSpinLockGuard`, a
`PreemptOff` or the scheduler's held state lends, under which the thread cannot change core.
`CpuIndex::current(pin)` reads the index, so neutral code cannot read it where nothing keeps
the thread on the core it names: the raw read is arch-internal. `SchedState::me()` reads it
under `SCHED`. A shared value per core is a
`cpu_local!` (the preemption depth, the deferred reschedule, the ending flag, the lock
tracker's ranks), reached by `with(pin, f)`, or by `remote(cpu, f)` for another core's, and a
host test thread has a set of its own. The arch layer's own arrays (the GDTs, TSSes and IST
stacks, the syscall blocks) are `PerCpu`s, reached by raw slot alone. Debug builds check a
pin's claim, interrupts masked or preemption off, as the index is read; and `switch_into`
refuses a live `IrqsOff`, as masked interrupts keep no thread on its core across a switch.
`leave_online` alone reads the index unpinned, through `Smp::bound_index`, on a core about to
halt (§ 8). That keeps the
"which core am I" mechanism swappable behind `crate::arch` (x86 uses `RDTSCP`; an aarch64
port would use `MPIDR_EL1`/`TPIDR_EL1`).

### 2. The dense CPU index (identity)

The dense index is a small, contiguous logical id `0..N` — the array subscript for
all per-CPU state. **It must be unique per core and stable for the core's
lifetime**, or two cores share `current[i]`/`idle[i]` and corrupt each other. It
is established as follows (`arch/x86_64/smp.rs`):

- The x86 mechanism is **`RDTSCP`**, which returns `IA32_TSC_AUX` in `ecx`. Each
  core programs its own dense index into `IA32_TSC_AUX` once at bring-up; every
  later read is a single cheap `RDTSCP` (`CpuIndex::current`, through the arch's raw
  `current_cpu`). `IA32_TSC_AUX` resets to 0, so an unbound core reads dense 0, the BSP's.
- Indices are assigned by **hardware APIC id**, *unique by construction*. The BSP binds
  its own index, 0, to its APIC id first thing (`Smp::adopt_boot_index`), then, before
  launching each AP, fills the `DENSE_TO_APIC[]` map: `bind_cpu_identity(idx, ap_apic)`
  (`main.rs:bring_up_aps`). A binding of an index or an APIC id already bound is refused.
  Each AP then **adopts its own** index: `adopt_dense_index()` reads its hardware
  APIC id (`CPUID.01H:EBX[31:24]`), finds the matching `DENSE_TO_APIC[]` slot, and
  `wrmsr(IA32_TSC_AUX, that_index)`. A core whose APIC id was never bound **parks**
  rather than guessing an index that could collide — and since 2026-08-19 that also
  **fails the boot**: the core prints why (raw bytes, not `kprintln!` — with no identity
  it would index the BSP's per-CPU slots) and halts, and the BSP's 5 s wait deadline
  panics the machine. A CPU we intended to run and could not bring up is fatal; only
  cores beyond `MAX_CPUS` are parked and tolerated. See `docs/decision-log.md`,
  2026-08-19.

> **Why not hand the index to the AP?** An earlier scheme passed the index through
> Limine's `extra_argument` and leaned on the TSC_AUX reset-default for the BSP.
> That was racy — a core could run with a colliding index and share another's
> GDT/TSS/scheduler slots. Deriving from the hardware APIC id removed the race
> (Bug 2 below). The **placement** of the BSP's own adoption also matters
> — see Bug 5.

### 3. Boot to userspace, across cores

The BSP runs `kernel_main` (`main.rs`) as the **boot thread** — a real schedulable
thread that *adopts* the `_start` context (`Thread::try_new_boot`, tid 0, no
`KernelStack` of its own). The relevant ordering:

1. **BSP identity, first thing** — `arch::Smp::adopt_boot_index()` binds index 0 to the
   BSP's APIC id and sets its `IA32_TSC_AUX` to 0; its GDT/TSS/IDT and syscall entry are
   armed next, under a pin `IrqsOff::observed()` lends, as `gdt::init` finds its slot by the
   index. **This runs before anything reads the index and before any AP is online** —
   critical: it must execute while the boot thread is still pinned to the BSP (Bug 5).
2. **Single-core init** — serial, paging, initramfs, IRQ routing, entropy, device/IO
   self-tests, drivers, the console.
3. **Scheduler up (single-core)** — `sched::init` builds `SchedState`, the BSP's
   `current` (the boot thread) and `idle` thread; demo kernel threads prove the
   context switch, classes, and vruntime while still single-core.
4. **AP bring-up** — `bring_up_aps` (`main.rs`) binds the identity map, then
   releases each parked AP by storing `ap_entry` into its Limine `goto_address`.
   Each AP runs `ap_entry` → `adopt_dense_index()` (or **fails the boot**) → `ap_cpu_init`
   (its GDT/TSS/IDT, x2APIC, its LAPIC timer) → `ap_init` (`sched/spawn.rs`: its own
   `current` (a transient AP boot thread) + `idle` thread + `ready`/`reap`
   reserves, sets its `cpu_online` bit and the lock-free `ONLINE_MASK`). `ap_init` is
   called from `ap_entry`, and the AP reports itself online **only once it returns
   `Ok`** — counting it earlier meant a failed allocation left the BSP counting a CPU
   that never joined. Its failure is fatal too. The AP's
   boot thread then `exit_thread`s, switching the AP into its idle loop; the AP
   runs `idle_body` (`reap_pending(); idle_halt();`, where `idle_halt` is `sti;
   hlt`) until the timer or a reschedule IPI gives it work. After this point **any
   online CPU may pick up runnable work**.
5. **First userspace** — `run_first_userspace` (`main.rs`) loads the init ELF
   (`ImageId::Init`), builds its address space, creates `Process` pid 1, and
   `sched::spawn_user`s init's first thread — which `place_thread` puts on the
   **least-loaded** core (§6), so userspace starts on an AP as readily as the BSP.
   init mounts the ext4 fs-server, reads `/system/current-generation`, and spawns
   `eshell`; those are more user threads, likewise distributed.
6. **Boot thread retires** — the BSP boot thread calls
   `sched::exit_thread` (`main.rs`). It must *not* fall through to `_start`'s
   `halt_loop` (which `cli`s and would freeze preemption); `exit_thread` switches
   to the idle thread, which `hlt`s with interrupts enabled so the tick keeps
   driving the scheduler. The boot thread is parked in `reap` and reclaimed by the
   next `reap_pending`.

### 4. The context switch — `switch_into`

Every voluntary or involuntary switch funnels through **`switch_away(guard, prev,
park)`** (`sched.rs`): a yield or a tick (`Park::Ready`), a blocking wait
(`Blocked`), a fault (`Suspended`), an exit (`Exited`) and the reaper's park
(`Reaper`). `prev` is an `Outgoing`, which only taking this CPU's `current` makes.
**Under the held `SCHED` guard** it picks the next thread (else the idle thread),
prepares the switch (`Switch::prepare`), gives `prev` the state its `Park` names
and puts it on that list (`park`), sets the incoming thread `Running` and installs
it as `current`, and calls `switch_into`. In order, the preparation:

1. Waits out the incoming thread's `on_cpu` guard and reads its saved RSP
   (`Thread::parked_sp`, which answers `None` while the guard is raised), its
   **page-table root** (`resolve_root` → the process's CR3, or the boot root for
   kernel threads), its `kstack_top` and its **TLS base**.
2. Records `last_cpu = me()` on the incoming thread (for cache-warm wakeups).
3. **Raises the outgoing thread's `on_cpu` guard** (`Thread::raise_on_cpu`) — while
   still holding `SCHED` (§7, invariant I2) — and takes the addresses of its saved-RSP
   slot, guard byte and FP area. That parked context is written after the lock is
   released, so nothing reaches it by reference.

Then `switch_into`:

4. **Arms the incoming thread's kernel-entry state on this core**
   (`arm_kernel_stack`), under the `SCHED` guard, its pin: sets **TSS.RSP0**
   (`Cpu::set_kernel_stack`) and the **syscall entry stack** to the incoming thread's
   `kstack_top`, and re-asserts this core's **`KERNEL_GS_BASE`**
   (`arm_user_entry_cpu_base`). Nothing reads them before a ring-3 entry, after the switch.
   This is what makes migration safe (§5). Beside it, still under the guard, the incoming
   thread's **TLS base** is loaded (`arch::load_tls_base`: `FS_BASE`), 0 for one that has set
   none. It is loaded on **every** switch, the same base again included: ring 3 changes `FS_BASE`
   by loading a selector into `FS`, so nothing remembered stands for the register.
5. **Releases `SCHED`** but keeps interrupts masked (`release_keeping_irqs_masked`).
6. **Loads CR3** (`Paging::set_page_table(next_root)`) — before the stack swap, so
   a dying thread leaves CR3 on the incoming root before its own address space is
   torn down.
7. **`context_switch(out_sp_slot, next_sp, out_on_cpu)`**, `out_sp_slot` the outgoing
   thread's own saved-SP slot — the arch asm
   (`arch/x86_64/context.rs`): pushes the six callee-saved registers onto the
   outgoing stack, `mov [rdi], rsp` **commits** the outgoing thread's resume RSP,
   then `mov byte [rdx], 0` **clears its `on_cpu` guard** (only now is its parked
   context valid to resume elsewhere — the commit store precedes the clear store,
   and x86-TSO keeps that order visible to other cores), then `mov rsp, rsi` swaps
   to the incoming stack, pops its callee-saved registers, and `ret`s into either
   the incoming thread's `context_switch` caller (a resuming thread) or
   `thread_trampoline` (a never-run thread).
8. On resume, restores this thread's saved interrupt state.

**First run — `thread_trampoline` → `thread_enter`.** A never-run thread's
fabricated frame `ret`s into `thread_trampoline` (`context.rs`): `sti` (it did not
arrive via an `iretq` that would restore IF), then `call thread_enter`
(`sched.rs`). `thread_enter` reads the current thread under `SCHED`; if it is a
**user** thread it points TSS.RSP0 + the syscall stack at this thread's kernel
stack and re-arms `KERNEL_GS_BASE` (`arm_kernel_stack`), still under `SCHED`, whose
guard lends the setters their pin. It then `enter_user`s to ring 3 (seeding
`rdi/rsi/rdx/rcx` with the spawn hand-off — notification channel, root namespace,
etc.). A **kernel** thread runs its body then `exit_thread`s.

### 5. Cross-CPU migration — what must be re-armed, and where

A thread migrates when it runs on a different core than last time (via placement,
wake, or a steal). Everything a thread needs that is **per-core** must be
re-pointed at *this* core's copy / *this* thread's resources on the way in. All of
it happens on **every** switch-in, so migration needs no special path:

| Per-core / per-thread state | Where re-armed | Consequence if stale |
|---|---|---|
| **CR3** (address space) | `switch_into` step 6, every switch | user thread faults on its own code/data |
| **TSS.RSP0** (ring3→ring0 trap stack) | `arm_kernel_stack`, every switch (+ `thread_enter` at first descent) | a trap/IRQ from ring 3 pushes onto the wrong core's stack → `#DF` |
| **Syscall entry stack** | `arm_kernel_stack`, every switch | first `syscall` after migration lands on a stale stack |
| **`KERNEL_GS_BASE`** | `arm_kernel_stack` (`arm_user_entry_cpu_base`) | `swapgs` in the syscall stub reads the wrong core's block |
| **TLS base (`FS_BASE`)** | `release_for_switch`, every switch, and `sys_thread_set_tls` | a thread reads another's thread-locals |
| **Syscall MSRs (`EFER.SCE`, `STAR`/`LSTAR`)** | re-armed at each ring-3 **descent** (`arm_user_entry_cpu_base`, cheap `rdmsr(EFER)` gate) | first `syscall` `#UD`s (Bug 1) |
| **Dense index (`TSC_AUX`)** | set once at bring-up, never per-thread: the BSP's first thing in `kernel_main`, before anything reads it | see Bugs 2 & 5 |

The principle: **a thread carries no per-core assumptions across a switch** — the
switch re-establishes them from the incoming thread + the running core. This is
why enabling user-thread migration was ultimately a two-line change (§6): the
machinery was already correct once the hazards below were fixed.

### 6. Placement and work-stealing

- **Placement** (`place_thread`, `sched/placement.rs`): a newly spawned thread — user or
  kernel — goes on the **least-loaded** affinity-permitted core (`pick_target_cpu`),
  so userspace uses the APs from the start. A **woken** thread re-homes to its
  `last_cpu` when permitted (`pick_wake_cpu`), else the least-loaded core —
  cache-warm, avoiding needless migration.
- **Reschedule IPI** (`place_thread` → `arch::send_reschedule_ipi`, vector `0x41`;
  handler `sched::on_reschedule_ipi`): when a thread lands on a core **other than**
  the one doing the placing, that core is poked so it runs the newcomer promptly.
  The handler resumes an **idle** core into the scheduler (a busy TimeShared thread
  is left to its quantum — the newcomer is already enqueued and will be picked or
  stolen in turn). This is what makes a cross-core wake *land*: without it, delivery
  depended on the target core's next periodic tick, which is not a dependable wake
  for a core halted in `hlt`. The idle loop parks with `sti; hlt` (`Cpu::idle_halt`)
  so it is always wakeable by that IPI (or the timer), whatever its inbound IF state.
- **Pick** (`pick_next`): this core's own `ready` queue first (`dequeue_front`, an
  O(n) class-aware scan: RealTime by priority, else TimeShared by min-vruntime),
  else **steal** from the busiest peer.
- **Work-stealing** (`steal_one` / `stealable_to`): an otherwise-idle core takes
  one runnable thread from the busiest other core's `ready` queue. A thread is
  stealable to core `me` if its **affinity** includes `me` **and** its **`on_cpu`
  guard is clear** (I2). User and kernel threads alike are stealable.
- **Affinity**: a per-thread `cpu_mask`, set when the thread is made
  (`ThreadArgs::cpu_affinity`); placement and stealing honour it.

### 7. The invariants that keep it correct

These are the load-bearing rules. Every bug in Part 2 was a violation of one.

- **I1 — the running thread *is* `current[me()]`.** The whole scheduler
  assumes the code executing on a core equals that core's `current` slot. Violated
  transitively by Bugs 4 and 5 (a double-run, and a core with the wrong dense
  index), which is why both manifested as "the wrong thread got reaped."
- **I2 — the `on_cpu` guard: a switched-out thread is not resumable until its
  context is committed.** Set under `SCHED` before the switch releases the lock;
  cleared by `context_switch` *after* it commits `saved_sp`. Stealers skip guarded
  threads. Without it, the window between "enqueue `prev` into `ready` + release
  `SCHED`" and "`context_switch` writes `saved_sp`" lets another core steal `prev`
  and resume it from a **stale `saved_sp`** — a double-run (Bug 4). Modeled on
  Linux's `task_struct::on_cpu` + `smp_cond_load_acquire(&p->on_cpu)`. The saved
  stack pointer is read only through `Thread::parked_sp`, which answers `None` while
  the guard is raised, so a read under `SCHED` never meets the switch's write.
- **I3 — the dense index is unique and stable.** Enforced by APIC-id derivation
  (§2). Any code that writes `IA32_TSC_AUX` must run on the core it is labelling,
  before that core can migrate (Bug 5).
- **I4 — the idle thread is never enqueued into `ready` and never reaped.** It
  lives only in `idle_slot`; the reap sweeps exclude `tid == IDLE_TID`. Its kernel
  stack is live for the core's lifetime; freeing it is a use-after-free (Bug 3, and
  the downstream symptom of Bug 4).
- **I5 — the shared kernel vmap stays TLB-coherent across cores.** Kernel stacks
  live in a vmap region mapped in every address space; unmapping/​freeing one must
  invalidate other cores' TLBs before its frames are freed or its VA is handed out
  again (§8).
- **I6 — a plain-spinlock holder is never descheduled** (added 2026-07-21, review
  F12). Plain `SpinLock` critical sections are no-preemption regions
  (`sched::preempt_disable`, raised by `lock()` itself): spinners — including
  IF-masked syscall contexts that cannot tick, and shootdown initiators waiting
  on acks — always wait on a *running* holder. Violated (before the fix) by the
  idle thread being switched out while holding the shootdown lock mid-reap: idle
  is only re-picked on an otherwise-empty CPU, and the spinners kept every CPU
  busy — a permanent starvation deadlock the exit-storm stress reproduced on
  ~30 % of KVM boots. See `kernel/docs/lock-ordering.md` § Plain spinlocks are
  no-preemption regions.

### 8. TLB shootdown

`crate::tlb` is the architecture-neutral coordinator; `arch::send_shootdown_ipi`
(vector `0x40`) is the transport. On a kernel-vmap free (a `VmapFrames` drop, which
is every kernel stack's): clear the PTEs, then `shootdown_all()` — broadcast to
**every online core, including the initiator's own** (a self-IPI), each of which
invalidates and acknowledges; spin until all acknowledge — *then* return the frames
to the allocator and the VA to the vmap.

The request window is **IF-robust** (reworked 2026-07-21, review finding F1): the
coordinator saves the caller's interrupt state and runs the whole window — lock
acquisition, IPIs, ack spin — with interrupts *enabled*, restoring after. The
original design assumed callers arrived with IF=1, but shootdowns are reached
from `reap_pending` → a kernel stack's drop in **IF-masked** contexts (syscall bodies
run masked end-to-end; the ring-3 exception path) — and an IF-masked spinner can
never service *another* initiator's shootdown IPI, so two IF=0 initiators
deadlocked (one holding the serialising lock spinning for an ack the other,
spinning on that lock with IRQs masked, could never send). Enabling IF for the
window also means the initiator may be **preempted and resume on another core**
mid-request — which is why the target set is *every* online core rather than
"everyone but me": it is position-independent, so wherever the initiator ends up,
every core that could hold the stale translation invalidates exactly once and the
ack count is exact. Callers must be preemptible kernel contexts holding no
spinlock (never an IRQ handler/DPC — frees, the only initiators, are already
forbidden there).

**Map-side installs are not shot down** (adding a
mapping needs no cross-core invalidation on x86; the vmap PDPT is pre-allocated, and
a reused VA was shot down before it was given back, so no core caches it) —
matching Linux, which shoots down only on unmap / permission-restrict. **The tables
below the PDPT are made on demand, under no lock**, as stacks are mapped: a slot is
linked by compare-and-swap, so two cores mapping stacks in one fresh 2 MiB region
share one table, the loser's going back (`ensure_table`).

Broadcast-to-all is correct but unoptimized; per-`AddressSpace` `active_cpus`
(target only cores holding the root) is deferred (§Deferred).

**A CPU that parks forever must leave the online set first** (`sched::leave_online`, called
from `Cpu::halt_loop`, added 2026-08-13). The ack spin above waits for *every* CPU in
`online_mask`, so one that halts with interrupts disabled while still counted there can never
acknowledge, and the next shootdown — the next large `free` in any process — hangs, taking the
serialising lock with it. This was the second whole-machine shootdown deadlock; the first was
F1 above. It went unnoticed for two milestones because the parked CPU was harmless until
something needed its acknowledgement, and it surfaced as a *terminal* freezing mid-repaint
while freeing a glyph outline.

The clear is **guarded by the CPU's identity**, and that guard matters more than the clear:
the index is read from `IA32_TSC_AUX`, whose reset default is `0`, so a CPU that has not adopted
a dense index is indistinguishable from the BSP. Clearing on its behalf drops the *running*
BSP from the target set — and since a CPU's own TLB is invalidated by the self-IPI described
above, which only goes to CPUs in the mask, that turns a hang into a freed frame still
reachable through a stale translation. **Clearing the wrong bit is worse than not clearing
one**, so the guard errs toward doing nothing. A range check does not substitute: `0` is in
range.

What is *not* cleared is the `SCHED`-guarded `cpu_online[]` — `leave_online` cannot take
`SCHED`, since the faulting CPU may already hold it. **Placement therefore requires both**
(`cpu_accepts_work`, 2026-08-14): a core that parked is never given work, because a thread
queued there is not merely delayed, it never runs. **Work-stealing deliberately requires only
`cpu_online[]`**, so a parked core's queue stays drainable — that is how the threads it was
already holding get rescued, and gating the victim side would strand exactly them. The
asymmetry is intentional in both directions.

The ack protocol itself tolerates a CPU leaving mid-request: the initiator tracks
acknowledgements as a **bitmask** and stops waiting once every outstanding target has left
`online_mask` (2026-08-14, closing the window the 08-13 fix left). That is not a timeout — a
live but slow CPU is still in the mask and is still waited for — and it is sound because the
only way to leave is `leave_online`, immediately before halting forever.

---

### 9. The stop NMI

The third cross-CPU signal, after the reschedule IPI (§6) and the shootdown IPI (§8), and the
only one that is **not** a fixed vector.

`Cpu::stop_the_machine` is the mechanism behind the 2026-08-19 promise that a ring-0 fault
stops the machine (`docs/decision-log.md`). It masks interrupts, sets `idt::STOPPING`, sends an
NMI to every **online** CPU but itself, and halts. Each target takes vector 2, sees `STOPPING`,
and halts without dumping — `exception_dispatch` answers that before the ring test, and
`dump_and_halt` re-checks it, so a stopped CPU cannot print a register dump over the diagnosis
the deciding CPU just wrote.

Three things about it are load-bearing and easy to get wrong:

- **NMI, not a vector.** The CPUs most in need of stopping are the ones spinning on a lock the
  faulting CPU holds, and an `IrqSpinLock` holder spins with interrupts masked. A
  Fixed-delivery IPI reaches every CPU *except* those.
- **Vector 2 runs on IST2.** An IST=0 gate does not switch stacks, and NMI can arrive while RSP
  is still the user stack (`syscall_entry`'s window after `swapgs`), which would `#PF` and then
  `#DF`. So an NMI or #DF taken in ring 3 never suspends or ends the thread, whose context would
  then be parked on the stack the CPU's next one reuses: an NMI that is not a stop notice is
  logged and returned from, and a #DF is fatal.
- **"Online" is narrower than "executing".** A core joins the online set in `sched::ap_init`,
  so one partway through bring-up is not a target. It checks `arch::stopping()` in `ap_entry`
  before making itself schedulable rather than being signalled.

## Part 2 — The bugs: what, how found, fix

Bringing SMP from "APs online, userspace pinned to the BSP" to "userspace migrates
freely" surfaced a family of bugs. They shared a signature — an intermittent
`#DF` / ring-3 segfault when threads ran on APs — and a personality: a **bring-up
timing heisenbug**.

### Methodology (how any of this was findable)

- **KVM reproduces; TCG hides.** The race is sensitive to real hardware timing
  (true concurrency, real MSR/EFER semantics). Under QEMU **TCG** it rarely or
  never fired; under **`-accel kvm`** it fired ~13–33 % of boots. The dev loop is
  TCG, so the whole investigation moved to a KVM boot-loop harness (boot N times,
  grep the serial log for `eshell>` vs `CPU EXCEPTION`/`unhandled ring-3`/`PANIC`).
- **Instrumentation suppresses it.** Because it is a timing race, anything on the
  hot path perturbs it away: logging every context switch, reading `CPUID` (a
  serializing instruction) every switch, or printing on every ring-3 descent all
  drove the failure rate to zero without fixing anything. The rule that worked:
  **never probe the hot path** — record into non-perturbing atomic ring buffers and
  print **only from the fault path**, or gate a probe on the rare buggy condition.
- **The probe toolkit** (all removed after the fix): a per-`KernelStack::Drop`
  **drop-ring** (atomic stores; dumped on fault) to see which stack was freed; a
  `#[track_caller]` marker on the reap path to name the caller that reaped a live
  thread; a per-switch **trace ring** (dense index + thread ids) to reconstruct
  `current` history; and finally a fault-path marker printing `this_cpu()`
  **vs the true hardware APIC id** — the one read that had to be non-perturbing, so
  it fired once, at the fault.

### Bug 1 — syscall MSRs not armed at a ring-3 descent (`#UD`)

**What.** A CPU could reach a ring-3 descent before its bring-up
`init_syscall_entry` was in effect (`EFER.SCE = 0`), so the thread's first
`syscall` raised `#UD`.

**How found.** QEMU `-d cpu_reset` (TCG) dumped CPU state including `EFER` on every
reset and showed the triple-fault reboots correlated with `SCE=0`.

**Fix.** `arm_user_entry_cpu_base` (already re-asserts `KERNEL_GS_BASE` on every
descent for migration) now also **ensures the syscall MSRs are armed** — a cheap
`rdmsr(EFER)` gate on every descent, with the full re-arm only in the
should-never-happen unarmed case, so no steady-state cost.

### Bug 2 — dense-index collision via a handed-off index

**What.** Dense indices were handed to APs via Limine `extra_argument` and relied
on the `TSC_AUX` reset-default for the BSP — racy. A core could run with a
**colliding** index and share another core's GDT/TSS/scheduler slots; loading the
wrong TSS delivered an exception onto a shared `RSP0` → `#DF`.

**How found.** Reasoning from the "wrong TSS / shared per-CPU slot" symptom plus
the observation that the failure was tied to going full-SMP, not to any one thread.

**Fix.** Derive dense indices from the **hardware APIC id**, unique by construction
(`bind_cpu_identity` / `adopt_dense_index`, §2); a core whose APIC id was never
bound **parks** instead of colliding. `extra_argument` is no longer used for
identity.

### Bug 3 — idle-thread reap use-after-free

**What.** The reap sweeps could reclaim a per-core **idle** thread, freeing a
kernel stack that is live for the core's lifetime (I4).

**How found.** A reap-path probe showed an `IDLE_TID` thread being pushed to the
reap list; the drop-ring then showed its stack freed while in use.

**Fix.** Never reap `tid == IDLE_TID`: the process-teardown sweeps
(`reap_matching` / `reap_blocked_matching`) skipped idle threads (they carry
`owner_pid == 0`, so a `pid 0` teardown would otherwise sweep them all). Since
2026-10-25 no thread reaps another at all: a process's exit only marks its
threads, by a process's pid, which an idle thread never has, and each parks
itself.

### Bug 4 — the switch-out race (the big one)

**What.** In `switch_to_next` the outgoing thread `prev` is enqueued into its
core's `ready` queue and `SCHED` is released (inside `switch_into`) **before**
`context_switch` commits `prev`'s `saved_sp`. Another core could `steal_one` `prev`
in that window and resume it from a **stale/uninitialized `saved_sp`** → `prev`
runs on two cores → `current[]` desyncs from the actually-running thread (I1
violated). The end symptom: the boot thread, double-run, reached its `exit_thread`
while its core's `current` had been left pointing at the **idle** thread, so
`cur_slot.take()` returned idle and `finish_exit` **reaped a live idle stack** →
`#DF` on that idle thread's next interrupt (it `hlt`s, an IRQ fires, the frame
push lands on the now-unmapped stack).

**How found.** A KVM boot-loop pinned the failure at ~13 %. The full `#DF` register
dump showed `rip` in `idle_body` and `rsp` in a kernel-vmap stack page that a
fault re-walk found **not present** — a *freed* idle stack. The drop-ring named the
exact freed range as CPU 0's idle stack (cross-referenced against a boot-time
"idle stack top per core" log). A `#[track_caller]` reap marker named the reaper:
the boot thread's `exit_thread` at `main.rs`. A per-switch trace ring then showed
the boot thread **migrating** across cores just before the reap. A clean
"disable work-stealing" experiment dropped the rate to 0/80, confirming the steal
path as the vector (an earlier, contaminated version of that experiment had hit an
unrelated idle-fallback panic and been inconclusive — worth calling out, because it
briefly pointed the wrong way).

**Fix.** The **`on_cpu` guard** (I2): a per-`Thread` `AtomicBool` set under `SCHED`
in `Switch::prepare` before the lock release, and cleared by `context_switch`'s asm
*after* it commits `saved_sp`; `stealable_to` skips guarded threads. x86-TSO orders
the sp-commit store before the flag-clear store, so a stealer that observes the
clear also sees the final `saved_sp` — no explicit fence. This cut the rate 13 % →
~1.7 % (one bug down, one to go).

### Bug 5 — dense-index collision, take two (misplaced `init_this_cpu(0)`)

**What.** `init_this_cpu(0)` — which hard-codes dense index 0 via
`wrmsr(IA32_TSC_AUX, 0)` — lived inside `run_first_userspace()`, **called after
`bring_up_aps()`**. Once APs are online the (now-migratable) boot thread could run
that line **on an AP**, zeroing *that AP's* `TSC_AUX`. The AP's `current_cpu()`
then returned 0, aliasing it onto dense 0 and sharing the BSP's `current[0]` /
`idle[0]` slots (I3 violated) — the same slot-sharing class as Bug 2, reintroduced
purely by call placement.

**How found.** After Bug 4, ~1.7 % still failed with the same idle-reap signature.
The decisive probe was a fault-path marker printing `this_cpu()` **and** the true
hardware APIC id: it read **`cpu=0` but `hw_apic=3`** — the boot thread was
physically on APIC-3 but `this_cpu()` said 0, so APIC-3's `TSC_AUX` had been zeroed
after adoption. A boot-time dump of the `DENSE_TO_APIC` map and each core's
adoption confirmed the map itself was a correct identity — so the corruption had to
be a later `wrmsr`, which led straight to the misplaced `init_this_cpu(0)`.

**Fix.** Move the BSP-identity block to **before `bring_up_aps()`** (and before the
scheduler first reads `current_cpu()`), where the boot thread is still pinned to
the BSP. Each AP still derives its own index from hardware in `adopt_dense_index`.
Result: **0 failures / 150** KVM boots.

### Bug 6 — host-test SIGSEGV from privileged TLB flushes

**What.** `KernelStack::Drop` → `tlb::shootdown_all` → `Paging::flush_tlb_*` runs
privileged `invlpg` / `mov cr3`, which `#GP` (SIGSEGV) under host `cargo test`
(ring 3). `mm::kstack::tests::drop_unmaps_stack_pages` had been crashing the suite
since the TLB-shootdown commit.

**How found.** Running `cargo xtask test` during cleanup; the crash was isolated to
the kstack drop test and traced to the flush primitives.

**Fix.** `flush_tlb_page` / `flush_tlb_all` gain `#[cfg(test)]` no-op stubs
(mirroring `smp.rs`'s `current_cpu` / `init_this_cpu` test stubs) — host tests
exercise the page-table *memory* edits via the HHDM and have no TLB to flush.

### Enabling user-thread migration (the payoff)

With Bugs 1–5 fixed, migrating a running user thread was safe (§5), so enabling it
was minimal: `place_thread` distributes new user threads with `pick_target_cpu`
(instead of pinning to the creating core), and `stealable_to` no longer excludes
user threads (`Thread::is_user` removed as its last consumer). Verified 0/150 KVM
boots with userspace on the APs, plus a 50-boot scripted `eshell` stress
(`help`/`lsblk`/`mounts`/`cat …`) clean — user threads doing console and fs
syscalls while migratable.

---

## Deferred

- **A forcible kill** — a process stopped from outside rather than by its own exit.
  The stopping is built: since 2026-10-25 `exit_process` marks a sibling running as
  another core's `current` and sends that core a reschedule IPI, whose return to
  ring 3 ends it. What is missing is the call, which `TERMINATE` is kept free to gate.
- **Per-`AddressSpace` `active_cpus`** — a bitmask of cores holding the root in CR3,
  maintained at the CR3 load in `switch_into`, so a shootdown targets only those
  cores instead of broadcasting to all online cores. A correctness-neutral
  optimization; broadcast-to-all is already correct.
- **Active migration on an affinity change** — nothing changes a thread's affinity after
  it is made (`thread-affinity`); a change that excluded a thread's current core would not
  forcibly migrate it mid-slice.
- **SMP panic path** (review F8, 2026-07-21) — **half resolved 2026-08-19.** A panicking or
faulting CPU now *does* stop the others: `Cpu::stop_the_machine` sends an **NMI** to every
online CPU and they halt without dumping (NMI rather than a fixed vector because the CPUs most
worth stopping spin on a lock with interrupts masked, where a fixed-vector IPI never lands).
What remains is the other half: the emergency serial writer is unsynchronised, so output can
still interleave with another CPU's locked writes in the window between the fault and the NMIs
landing. See `docs/decision-log.md`, 2026-08-19.

## References

- [scheduler.md](scheduler.md) — scheduling policy (classes, vruntime, slice plan).
- [memory-management.md](memory-management.md) — address spaces, the kernel vmap,
  TLB.
- [boot-flow.md](boot-flow.md) — the boot sequence this doc's §3 slots into.
- Decision log ([../decision-log.md](../decision-log.md)),
  2026-07-01 entries — the SCE / APIC-id fixes, the switch-out race + dense-index
  collision fixes, and user-thread migration.
- Deferred decisions
  ([../rationale/deferred-decisions.md](../rationale/deferred-decisions.md)) —
  TLB-shootdown scope, x2APIC.
