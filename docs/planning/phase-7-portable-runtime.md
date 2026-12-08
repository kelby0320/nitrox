# Nitrox Implementation Plan — Phase 7 — The portable runtime

Part of the [Nitrox Implementation Plan index](implementation-plan.md), which holds the
current status, the full phase list, and the cross-cutting workstreams. This phase is
**complete**; as a plan, nothing below describes current behaviour.

**Status: agreed 2026-08-25; detailed 2026-11-24, on `main` at #470's merge (`7713078f`):
eight parts, A–H, a PR each; A.1 built 2026-11-30, A.2 2026-12-01, A.3 and A.4 2026-12-02, so
Part A is built; B.1 2026-12-02, B.2 and B.3 2026-12-03, so Part B is built; C 2026-12-03; D.1 to D.5
and D.6 2026-12-04, so Part D is built; E 2026-12-04; F 2026-12-07; G deferred 2026-12-07; H's
Miri run triaged 2026-12-07; the Definition of Done checked 2026-12-08 — Phase 7 complete.**

---

## Phase 7: The portable runtime

**Goal:** ordinary Rust programs run on Nitrox, built unmodified from their published source.

**Agreed 2026-08-25 as "Phase 5"** and renumbered when bare metal and USB moved ahead of it
(decision log, 2026-09-10). Its second half, a Nitrox program cross-built and run on Linux, was
dropped at the detail pass (the maintainer's call): porting a Rust program to Nitrox is the more
useful proof.

**Why these are one phase: thread-local storage is the shared prerequisite.** `std::thread`
needs it, and so does `ld.so`, whose dynamically linked programs' thread-locals the loader
resolves. Doing either alone builds most of the other.

### The calls (2026-11-24, the maintainer's)

1. **`std` is patched, in our own toolchain.** The pinned nightly's `library/std/build.rs` gives
   any `target_os` not on its list, `nitrox` among them, `restricted_std`, which makes `std`
   unstable: every crate using it would need `#![feature(restricted_std)]`, so no crate builds
   unmodified and the no-nightly rule breaks. Our toolchain is the pinned nightly with its
   `rust-src` patched: a `sys/pal/nitrox`, `nitrox` on `build.rs`'s list, and Nitrox in the `cfg`
   lists that choose each implementation. The nightly is bumped rarely, so the patch is redone
   rarely. Upstreaming a target, as Motor OS and Hermit did, and injecting the feature by flag were
   the other two ways.
2. **Thread-local storage has a syscall of its own**, `sys_thread_set_tls`.
3. **Locks wait on an address, through `sys_wait`.** `sys_wait` takes a word and its expected
   value beside its handles, and a new `sys_wake` wakes a word's waiters. `std` then runs its own
   futex-based `Mutex`, `Condvar`, `RwLock`, `Once` and thread parker, the code Linux, Hermit and
   Motor OS run; the patch is `cfg` lines and three functions. The other proposal, an event object
   each thread parks on, left `Mutex` and `Condvar` to be written by us: `std` has no parking-based
   ones.
4. **The program is ripgrep** (`rg`, 16.0.0), with tokei as the fallback.
5. **Panics abort.** The target is `panic=abort` already; unwinding is deferred.
6. **`std::process::Command` gives a child a copy of its parent's namespace**, args, env and stdio,
   as the shell gives its stages; a `std::os::nitrox` extension hands it a narrower one.
7. **Dynamic linking is the phase's last part, and may be deferred**: the Definition of done does
   not need it, and the maintainer does not count it critical.
8. **Ported programs speak bytes, and the shell adapts.** Our `std` marks every program it links
   with an ELF note, "stdio: bytes"; a program without it is typed, as every native one is. The
   shell reads the note at launch and puts a small adapter stage at each pipe where the two kinds
   meet. Invalid UTF-8 in a wrapped line is replaced.

### Where things stand

Measured on `main` at `7713078f`:
- **Threads**: `sys_thread_create` takes a 64-byte `ThreadArgs` (36 bytes reserved) and returns a
  `Thread` handle. SMP schedules them, each with its own XSAVE state. A user thread running on
  another CPU is stopped by an IPI when its process exits (2026-10-25, held by boot-probe's
  `exit_with_a_running_sibling_test`); no lock or wait has yet woken one across CPUs. Only
  test-harness makes threads.
  A `Thread` handle cannot be waited on: `sys_wait` takes timers, notification and IPC channels,
  pending operations and interrupt objects.
- **No TLS**: `kernel/src/object/thread.rs` has no `fs_base`. The kernel never uses `FS`; it
  reaches its per-CPU block through `KERNEL_GS_BASE` and `swapgs`, and keeps user `GS_BASE` 0.
- **No wait on an address**, and no kernel object one thread signals for another. Arming a timer
  in the past fires at the next tick (`timer_arm` pushes the deadline heap), up to 10 ms later.
- **The ELF loader** loads static, non-PIE `ET_EXEC` only, refuses `ET_DYN` and `PT_INTERP`, and
  ignores `PT_TLS`. A file maps through the page cache (`Backing::File`).
- **The toolchain**: `x86_64-unknown-nitrox.json` (`"os": "nitrox"`, no target family,
  `panic=abort`) on `nightly-2026-07-20`, rebuilding `core`, `alloc` and `compiler_builtins` only.
- **Pipelines**: a stage's stdout is the next stage's stdin, and the shell holds the last stage's
  output. Every reader requires the TSM1 header. The shell reads a program's head before it runs
  it (`exec::what_runs`). Arguments and streams come in a setup message after spawn.
- **The rest `std` stands on**: libheap is thread-safe, by a spinlock; `Monotonic` and `Realtime`
  clocks; `/dev/entropy`; the online CPU count in `/proc/sched/stats`.
- **ripgrep 16.0.0**, audited by reading: 37 crates for our target, Linux's set but `libc`. Every
  item gated on `unix` or `windows` that the rest of a library calls has a third arm, `memmap2`'s
  stub and `same-file`'s `unknown` among them; the few without one are extras (`crossbeam-utils`'
  `JoinHandleExt` impls, `grep-searcher`'s `madvise`) or tests. Some third arms change what a
  flag does: F.4 lists them.

---

## Part A — The kernel's threads, ready for `std`

Kernel changes, each a syscall-ABI change: `syscall-abi.md`, `thread-args.md` and the ABI hash
move with them.

### A.1 Thread-local storage

- **`sys_thread_set_tls(base)`** sets the calling thread's `FS_BASE`. A thread keeps it in an
  `fs_base` field, and **a switch into a thread writes it, by `wrmsr`, every time**: ring 3 can
  change `FS_BASE` without a syscall, by loading a selector into `FS` (`mov fs, ds` loads the user
  data descriptor's base, 0), so no remembered value can stand for the register. The recorded base
  is the thread's: one that loads `FS` itself has the base restored at its next switch. The
  `wrmsr`'s cost on the switch path is measured. A new thread starts at 0, a spawned process's
  first thread too.
- **A base at or past `USER_VIRT_END` is refused** (`InvalidArgument`), as `sys_thread_create`
  checks an entry and a stack: a non-canonical `wrmsr` is a #GP in ring 0, which stops every CPU.
- **Not `wrfsbase`**: enabling `CR4.FSGSBASE` would let userspace set `GS_BASE` as well, and the
  syscall entry's `swapgs` discipline is argued on user `GS_BASE` being 0.
- **Tests**: the switch path's host tests; the bound at `USER_VIRT_END` and one below it; a
  boot-probe check of two threads on two CPUs each reading its own base through `fs:`, across
  forced switches; a thread that loads `FS` itself, then a thread of another process with the same
  base switched in after it on that CPU; and a base kept across a return from an interrupt.

**Built 2026-11-30.** Where it departs from the above:
- **The field is `tls_base`**, a `TlsBase` no larger than the user half, so the register's load is
  a safe call and the bound is checked once, where a base is made.
- **`CR4.FSGSBASE` is cleared**, where it was left as the firmware and Limine had it, and a
  boot-probe check runs `rdfsbase` in ring 3 and requires the fault; a test build sets the bit
  first, so the fault is the clear's.
- **`FS` is left null at bring-up**: an `iretq` to ring 3 nulls a kernel selector, and a CPU that
  clears the base with it would lose a thread's TLS. The Intel machine tested keeps the base, under
  KVM; no AMD one was tested.
- **`reload_segments` had a scratch register the compiler could give an input's**, a fault the third
  input met at once, as a boot that reset. Fixed, and no other `lateout` operand has it.
- **The write costs about 100 cycles** of a switch of about 11,000 (KVM, the least of 256), and
  a build without it switches no faster that the measurement can see.

### A.2 Waiting on an address

- **`sys_wait(handles, count, results, deadline, word, expected)`**: with a non-null `word`, the
  wait also ends when the word is woken. If the word does not hold `expected` when the wait
  begins, it returns at once. With `count == 0` and a word, waiting for ever is allowed.
- **The word is a 4-aligned `u32`**, `std`'s futex, read by one aligned 32-bit load and compared
  in 32 bits; a misaligned one is refused (`InvalidArgument`), so no word straddles two pages.
- **`sys_wake(word, count)`** wakes up to `count` of the word's waiters, and says how many. A
  waiter it counts reports woken, even if its deadline came at the same moment, so a `Condvar`'s
  notify is not spent on a thread told it timed out.
- **Private to a process**: keyed by address space and address. Waits on shared memory, keyed by
  memory object and offset, can come later in the same shape.
- **The read of the word under the wait's lock must not fault.** It reads with faults off; on a
  page not present it drops the lock, faults the page in, and starts again. **A page that cannot
  be faulted in** (unmapped, a guard page, a file page whose fill fails) ends the wait with the
  fault's error, not another try. This is the part to get right, and its own sub-part's tests: a
  word on a page never touched, one on a file page, and one on no page at all.
- **The kernel counts address waits and wakes**, so a gate can tell contention happened.
- **Tests**: the table's host tests (Miri runs them); a lost-wakeup check (the waker stores, then
  wakes; the waiter reads under the lock) between threads on several CPUs under KVM, the window
  between the waiter's read and its sleep widened by a probe delay, so a check outside the lock
  is caught; a mismatch returning at once; a misaligned word; a timed wait ending at its
  deadline, and a wake meeting a deadline; a wake of `n` of `m`; a process exit ending its
  threads' waits.

**Built 2026-12-01.** Where it adds to the above:
- **What `sys_wait` returns** has `WAIT_WORD` (bit 32) set where the word ended it, by a wake or by
  not holding what was expected, beside the count of handles, which may be 0. A count alone could
  not say that a wake met a signal, and the wake would be lost to the thread it was counted for.
- **A wake claims only a thread still blocked.** One its deadline, a signal or its process's exit
  claimed first is skipped, so a wake meeting a deadline goes to the next waiter.
- **The table is a list in `SchedState`**, a place a thread, not a hash: a wake reads 24 bytes a
  waiter, of any process.
- **The load's exception-table entry says it is never served**, a third word each entry gained, and
  what serves a fault moved from the `#PF` handler to `Process::page_in`, which the wait calls with
  the lock let go.
- **A file's page not resident is not read**, the plan's "faults the page in" aside: the wait ends at
  once, unread, and the caller's look at its word reads it (the maintainer's call, the review's
  finding 1). Nothing in a syscall waits on a device, and a poll stays a poll.
- **libos has `word::wait` and `word::wake`**, over an `AtomicU32`.

### A.3 A thread's end, waitable

- **A `Thread` handle signals in `sys_wait` once its thread has ended** and the kernel no longer
  touches its user stack, so `std`'s `join` frees the stack only then. Waiting on it needs `WAIT`
  on the handle, which `sys_thread_create`'s handle gains.
- **Tests**: a join after the thread ended and one before; a handle waited on by two threads; a
  joiner that unmaps the stack the moment it wakes, while a probe delay holds the ended thread's
  last steps in the kernel after the signal, so a signal given too early faults.

**Built 2026-12-02.** Where it adds to the above:
- **The signal is in the tail every exit takes**, under the `SCHED` hold that parks the thread for
  reaping and switches it away: `sys_thread_exit`, a process's exit, and a supervisor's `Terminate`
  of a thread suspended on a fault, which has not ended until then. No exit status is reported.
- **The hold is after `SCHED` is let go**, the thread still on its CPU with its process's page
  tables: under `SCHED` the joiner could not run in it. The joiner's unmap waits for that CPU to take
  its shootdown, so its time says it fell in the hold.
- **Nothing after the signal touches the thread's memory**, so a signal anywhere past its last user
  instruction passes; what fails is one before it, where the thread blocks or faults, and the tests
  check that the join returned after the thread's last step too.
- **libos has `spawn_on` and `Joinable::join`**, which gives the stack back once the thread has
  ended.

### A.4 The CPU count

- `std::thread::available_parallelism` sizes ripgrep's walker: without it the walk runs on one
  thread. The count is in `/proc/sched/stats`, which an application's namespace may not reach.
  **This sub-part decides between that snapshot and a general query**, by what an application's
  namespace holds; a call of its own is the last choice.

**Built 2026-12-02.** An application's namespace holds no `/proc`: `libsession` builds every
session's and application's from named members. The maintainer's call:
- **A kernel leaf, `/proc/cpus`**, one decimal line, how many CPUs are online: a snapshot beside
  `/proc/cmdline`, bound in the root at boot.
- **`libsession` binds it into every namespace it builds**, as it binds `/dev/entropy`: the snapshot
  resolved from the supervisor's root, `MAP_READ` and `INSPECT`, so the shell's `open` reads it too.
  A sandbox built without it reads `NotFound`, and `std` will answer `Unsupported`: one thread.
- **Not `/proc/sched/stats`**, which would hand every application the machine's per-CPU counters
  for one number; **not a syscall**, which would be a channel outside namespace construction.
- **libos has `system::cpus(ns)`**, which the PAL will call.

## Part B — Our toolchain, and a first `std` program

### B.1 The patched toolchain

- **The patch lives in `tools/std/`**, against the pinned nightly's `library/`: the PAL's new files
  whole, and each edit to an existing file as a small diff. `cargo xtask toolchain` assembles
  `tools/build-cache/toolchain/`, the pinned nightly with its `rust-src` replaced, and links it
  with `rustup` under a name of its own.
- **Measured first**: `rustc` finds its sysroot from its own binary, so the directory must hold
  copies where links would lead back to the stock toolchain. What it costs to build, in time and
  bytes, decides how CI caches it, keyed by the patch's hash.
- **The no-nightly rule is unchanged.** The patch is the toolchain's: `std`'s own source uses
  nightly features, as it always has. `check-nightly` reads `kernel/` and `userspace/`, which
  still hold no `#![feature]`.

**Built 2026-12-02** ([`toolchain.md`](../architecture/toolchain.md)). Where it departs:
- **Hard links, not copies**, for all but the source: measured, `rustc` through symbolic links finds
  the stock sysroot, as the plan said, and through hard links its own, which cost nothing on one
  filesystem. The source is copied and patched, as `tools/std/library/`'s files are written over it
  in place, which through a link would rewrite the stock's.
- **Not cached in CI**: the assembly takes under a second, so CI runs it every time, which also
  fails a nightly bump a patch no longer fits.
- **`std` does not build yet.** With `nitrox` on `build.rs`'s list, as the one patch has it, `std`
  stops at eight `sys` modules with no arm for it (the four locks, the allocator, randomness, I/O
  errors, thread-local keys), stock as patched: the platform layer is B.2's.
- **A patch is proven by its files**: inside this repository `git apply` applies nothing and
  succeeds, unless kept from finding it, so every file a patch names must change.
- **`nitrox` is never taken from another checkout's live assembly** (the maintainer's call, on
  review), and a build `xtask` runs names its own checkout's assembly by path: B.2 and B.3 build
  with `cargo +<path>`, not `cargo +nitrox`.

### B.2 The target, and what `std` stands on

- **What a `std` program needs to link is the target's**, not each crate's: a port's workspace has
  no `.cargo/config.toml` or `build.rs` of ours. Today's link scripts cannot link one, and linking
  a test object against `nxsh`'s `user.ld` shows why: no `PT_TLS` segment (a thread-local "doesn't
  have a PT_TLS segment"), the ELF and program headers not loaded (so `__ehdr_start` is 0), and
  `.note.*` discarded. The target spec gains `has-thread-local` and a link script of its own with
  a `PT_TLS` segment, the headers in the first segment, and the stdio note kept; and it carries the
  static, non-PIE link the native crates set in their own config, so a port does not come out
  position-independent, which the loader refuses.
- **`std` reaches the kernel through `libkern`**, which takes a `rustc-dep-of-std` feature, so the
  syscall numbers and layouts have one source. `std::fs` stands on `librsproto` and `libfs` the
  same way: `librsproto::path::resolve` stays the one path resolution (`nxsh/CLAUDE.md`). Each such
  crate, `libos` with them, must build as a dependency of `std`.
- **`userspace/CLAUDE.md`'s dependency rules** say "`no_std`, with `alloc` at most" and "anything
  reaching for `std` will not build". A ported program is the exception, and the rules say so in
  this sub-part, with the root `CLAUDE.md`'s toolchain paragraph.

**Built 2026-12-03** ([`toolchain.md`](../architecture/toolchain.md)). Where it departs:
- **One link script for every program, the target spec's** (the maintainer's call): a native
  crate's own `-T` on top of a target-carried script is not refused, lld merges the two into a
  layout neither describes, so the 26 native `user.ld` files, identical but for comments, their
  `build.rs` files and their link flags are gone. The spec declares its program headers, as lld
  left to itself gives the headers a read-only segment on the text's page, which the loader would
  refuse as an overlap; a program without thread-locals or notes carries those two headers empty.
  **Measured**: with no script at all, lld's own layout also loads the headers and makes a
  `PT_TLS`, at `0x200000`; it was the native script that could not link a `std` program.
- **`ports/` at the repository's root** (the maintainer's call), outside userspace's
  configuration and pin, built by a new `cargo xtask ports`, which then checks each binary's link
  (`ET_EXEC`, its entry, its headers and TLS template loaded). CI runs it, about twenty seconds.
- **The platform layer is more of `std` than the plan's B.2**: `std` does not build until every
  `sys` module has an arm, and its lock arms have no placeholder on a target with threads (the
  `no_threads` ones refuse to compile). So `nitrox` joins the futex arms now, over A.2's calls
  through libos, and the thread-local guard arm Hermit's and Xous's share; C.2 and C.3 keep their
  gates. The allocator is `libheap::Heap`, an I/O error a `KError`'s code, and randomness `std`'s
  `unsupported` arm until D.5 (`TODO(std-random)`, which D.5 resolved).
- **The five crates are copied into the toolchain** by `cargo xtask toolchain`, and the stamp
  covers them. Their `rustc-dep-of-std` feature takes `core` and `alloc` through
  `rustc-std-workspace-*`, which userspace's workspace patches to two stand-ins of its own, so no
  crates.io crate is added. `std`'s lockfile did not change: `-Z build-std` resolved the new path
  dependencies without it.
- **No program runs yet**: with no entry, lld collects everything away, and `std` has no `_start`
  until B.3 (`TODO(std-start)`), so `ports/hello` declares its own and is linked, not run.

### B.3 A first `std` program

- **The start**, in the PAL: `_start` finds `PT_TLS` through `__ehdr_start`, builds the main
  thread's TLS block and sets it (A.1), receives the setup message, and calls `main` with the
  heap ready (libheap as `System`).
- **stdout and stderr** write raw bytes on the stage's channels; `main`'s return and
  `process::exit` set the exit status.
- **The process's notification queue has one owner**, a runtime thread `_start` starts, as no
  other `std` code reads it. It routes each notification: `TerminateRequested` ends the process as
  a native stage asked to stop ends (Ctrl-C at the shell, a supervisor's stop: without it a ported
  program ignores both, and the shell waits on it for ever); a `ChildExited` goes to the `Child`
  waiting on that pid (D.6); a fault of one of the process's own threads ends the process.
- **An abort ends the process.** `std`'s fallback `abort_internal` is `core::intrinsics::abort()`,
  a trap, and on Nitrox a ring-3 fault suspends its thread for good: the process would never exit.
  The PAL's `abort_internal` is a process exit instead, and a panic writes its message, then
  aborts. A thread that faults, one run into its guard page among them, ends the process through
  the runtime thread. **Either reads to the parent as `Crashed`**, not as a normal exit, which
  `sys_process_exit` cannot say today: this sub-part decides how the kernel lets it.
- **The program carries the note**, which a test reads back from the built binary.
- **Gate**: a "hello" `std` program, run by boot-probe, prints its args and environment; one that
  panics, one that overflows a thread's stack, and one asked to stop each end, the first two read
  as `Crashed`.

**Built 2026-12-03** ([`toolchain.md`](../architecture/toolchain.md)). Where it departs:
- **`sys_process_exit` takes a kind** (the maintainer's call): `Normal` or `Crashed`, `Killed` and any
  other refused; a crash's code the exception's kind, or `CRASH_ABORTED` for an abort.
- **Args and the environment came forward from D.3**, as the gate prints them, and `libstream`
  joined `std`'s crates for the setup message. stdin reads nothing until D.2.
- **A stack overflow reads as a segment fault**: the kernel never sends `StackOverflow`, so
  `std-overflow` ends `Crashed` with `0x0100`. The gate asks only that it crash.
- **The runtime thread drops a `ChildExited`** until D.6 routes one; it has no TLS block.
- **The gate's programs are ports staged in the test image** (`std-hello`, `std-panic`,
  `std-overflow`, `std-stop`), so a test image's build now builds `std`.

## Part C — Threads and locks

- **C.1 `std::thread`**: spawn maps **one region a thread**, a guard page, its stack and its TLS
  block, and starts the thread at an entry that sets its TLS first. `join` waits on the `Thread`
  handle (A.3), then unmaps the region. **A detached thread** (its `JoinHandle` dropped) frees its
  own: its last step closes its handle and unmaps the region, then exits, in a few instructions
  that use no stack, as musl's `__unmapself` does. `sleep`, `yield_now`, names,
  `available_parallelism` (A.4).
- **C.2 `std::sync`**: `nitrox` joins the futex arms of the `Mutex`, `Condvar`, `RwLock`, `Once` and
  thread-parking lists; the PAL's `futex_wait`, `futex_wake` and `futex_wake_all` call A.2. A
  timed wait's deadline resolves on the 10 ms tick, as every `sys_wait`'s does.
- **C.3 `thread_local!`** on native TLS. For an OS not on its list, `std`'s destructor guard
  falls to `key::enable`, which needs a `LazyKey` the key list's catch-all does not define, so
  Nitrox joins the guard arm Hermit's and Xous's share (`enable() {}`), and the PAL's thread entry
  runs `destructors::run` and `rt::thread_cleanup` before the thread exits, as Hermit's does.
- **Gate**: a `std` test program on four vCPUs under KVM: threads contending a `Mutex`, a
  `Condvar` ping-pong, `RwLock` readers and a writer, a `Once`, a `thread_local!` per thread whose
  `Drop` is seen to run at the thread's end, every thread joined, and a thread detached. The
  kernel's address-wait and wake counts (A.2) must each pass a floor the test sets, so a run in
  which no thread waited, or a `sys_wake` that did nothing while waiters spun, fails.
- **libheap's lock** may sleep on A.2 under contention, if C's gate measures it spinning.

**Built 2026-12-03** ([`toolchain.md`](../architecture/toolchain.md), [`libos.md`](../architecture/libos.md)). Where it departs:
- **A thread's stack is demand-paged, 2 MiB** (the maintainer's call), 64 KiB at least:
  `sys_memory_map` of the null handle is anonymous memory, at most 256 MiB. A native thread's
  `Stack` stays a memory object. The guard is the page the kernel leaves free below every mapping it
  places.
- **`Instant` came forward from D.4**, so the gate holds a timed wait and a sleep to their length.
- **`yield_now` is a syscall, `sys_thread_yield`** (the maintainer's call).
- **The dropper closes a detached thread's handle**; the thread unmaps its region and exits.
- **The region's protocol is libos's `Detachable`**, held by host tests in both orders.
- **libheap's lock was not changed**: the gate passed with it as it is, and measured nothing of it.

## Part D — `std`'s I/O

- **D.1 `fs`**: `File` (open, create, read, write, seek, `set_len`, metadata, sync), `read_dir`,
  `create_dir`, `remove_file`, `remove_dir`, `rename`, `metadata`, over `librsproto` and `libfs` and
  the file-backed mapping. A relative path resolves against `PWD` in the process's own namespace,
  the bounded ambient authority of 2026-07-20. `OsStr` is bytes.
- **D.2 `io`**: blocking is `sys_io_submit` and `block_on`. stdin reads raw bytes from the fed
  channel or the terminal. `is_terminal` answers from the setup message: stdout when the stage is
  last and shown, stdin when it reads the terminal.
- **D.3 `env`**: `args_os` from the setup message's `argv`, `vars` from the environment record,
  `current_dir` from `PWD` and `set_current_dir` setting it.
- **D.4 `time`**: `Instant` on `Monotonic`, `SystemTime` on `Realtime`.
- **D.5 random**: `HashMap`'s keys from `/dev/entropy`.
- **D.6 `process`**: `Command` spawns by path with a copy of the parent's namespace (call 6), its
  args, env and stdio. `wait` waits for its own child's `ChildExited`, which the runtime thread
  (B.3) routes by pid: the queue also carries other children's exits, so two threads waiting on
  two children each get their own. No `fork`. `net` answers `Unsupported`.
- **Gate**: a `std` test program for each area, run by boot-probe, each asserting what it read
  back and printing a line a check: a file written, read, sought, cut and renamed, a directory
  listed; args and env as sent; `Instant` moving forward and `SystemTime` near the clock's; a child
  spawned, its output read and its exit code waited on, two children at once from two threads. The
  gate matches each line, and an area answering `Unsupported` must fail its program.

**D.1 to D.5 built 2026-12-04** ([`toolchain.md`](../architecture/toolchain.md)); D.6 is a PR of its own
(the maintainer's call). Where they depart:
- **`create_new` is exclusive in the protocol** (the maintainer's call): `RESOLVE_OP_CREATE_NEW`,
  which `libfsserver` refuses on a taken name.
- **A file is read and written through `sys_io_submit`**, not the file-backed mapping, by way of a
  64 KiB bounce buffer a thread; it is grown and cut by its path, which it keeps
  (`TODO(file-resize-by-handle)`).
- **A file's time comes from its parent's listing**, read when asked.
- **The gate plays a terminal**, a channel whose `ReadLine`s boot-probe answers, as test images have
  none to type at.

**D.6 built 2026-12-04**. Where it departs:
- **A child's end is found by its pid, which its handle's stat says** (`HandleInfo.id`, the
  maintainer's call): a spawned child had no pid its parent could learn.
- **The narrower-namespace extension of call 6 is deferred** (`TODO(std-narrower-namespace)`, the
  maintainer's call).
- **A child gets a terminal only when it inherits a stdin its parent reads from one.**

## Part E — The shell meets ported programs

**Built 2026-12-04**. Where it departs:
- **The adapters are `lines` and `text` in `/bin`**, the `stdio` note saying which of their streams
  is bytes (`bytes-in`, `bytes-out`), so they compose by hand (the maintainer's call).
- **The shell's own ends convert in itself**, with the adapters' code, rather than through a stage.
- **A bytes stage's stderr is one channel the pipeline's bytes stages share**, read as lines by the
  sender pid the kernel stamps, not a channel a stage.
- **Each exit is paired by pid**, closing `TODO(pipeline-stage-attribution)`, and the adapters are
  stages in `$last.status`.
- **The gate types at nxsh's prompt** at a terminal boot-probe plays, and adds `list | prog`,
  `prog | text`, `prog | lines` and a chain whose exits come out of order.
- **A program `with` runs in a view is taken as typed**, as `with` carries no note: deferred to F.5
  (`TODO(with-program-kinds)`), within this phase (the maintainer's call, on the review).

- **E.1 The note**, found by the shell from the program headers its head holds: a second read at the
  `PT_NOTE` they name. The head is `HEAD_LEN`, 256 bytes, and a `std` program's ELF and program
  headers alone pass it (64 and 56 bytes each), so the note is never within it. A program without
  the note is typed.
- **E.2 Two adapter stages**, native programs with host-tested logic: one wraps bytes as a
  text-fallback stream, a `line` record a line, invalid UTF-8 replaced; one renders a stream as
  text, a text-fallback or one-column stream as its lines and any other table as `display` shows
  it, uncoloured.
- **E.3 The shell places them**: at a typed-to-bytes or bytes-to-typed pipe, an adapter; bytes to
  bytes, a direct pipe; a bytes stage last and shown, its bytes straight to the terminal; captured,
  wrapped. A bytes stage gets a stderr of its own, shown as plain error text, as the shared one's
  lines open with a level byte.
- **E.4 The specs**: `pipeline-stdio.md` gains the two kinds, the note and the adapters;
  `typed-stream-format.md` § Text fallback, "wrapped by the runtime", becomes "by the shell".
- **Gate**: a bytes test program in the test package, which only a test root holds, so
  `check-images`' allow-list is unchanged: boot-probe runs `nxsh` over `prog | count`,
  `open f.txt | prog`, `prog | prog` and `prog` shown, and matches each result. `test-interactive`,
  which boots the release image, holds the same through ripgrep in F.3.

## Part F — ripgrep

**Built 2026-12-07**. Where it departs:
- **ripgrep needed a change, and stays the proof** (the maintainer's call): `ignore` 0.4.35's parallel
  walk, which ripgrep uses on more than one thread, makes no entry on a system neither Unix nor
  Windows, its two arms there stubs that fail. tokei walks with the same. `ports/ripgrep/ignore.diff`
  gives them `walkdir`'s bodies, kept here and not sent upstream (the maintainer's call).
- **Fetched from crates.io, not vendored** (the maintainer's call), and built from a copy of the
  package, as a `[patch]` is not `cargo install --locked`'s; under its manifest's `release-lto`, as
  `release`'s line tables make 28 MB, past a spawn's 4 MiB.
- **The gate's tree is `/system/manual`**: `/system/licenses` is not in a session. Its long search
  is the regex's NFA, its DFA starved, over 8 MB of long lines it writes into the home.
- **F.4's `-L` and non-UTF-8 items are not said**, neither seen in a boot; `rg(1)` says the rest.
- **F.5: a note says so** (the maintainer's call): `with`'s `stdio` note says `as-program`, its
  streams its program's, and the shell reads that program's note from `/bin`, where the broker finds
  it too. `with` reads it as well, for the one warning it says on the stderr the two share.

- **F.1 Built unmodified**: ripgrep 16.0.0 from crates.io, `--locked`, built by our toolchain for
  our target in a workspace of its own, with its own `Cargo.lock`. The dependency rules apply to
  its 37 crates: pure Rust, pinned, each licence in `assets/licenses`. **This sub-part decides**
  between fetching through CI's registry cache and vendoring the sources.
- **F.2 In the image**: `/bin/rg` from the store, its licences staged.
- **F.3 The gate**: `test-interactive` runs `rg` over a known tree: a match, `-i`, `-c`,
  `rg foo | count`, `open f.txt | rg foo -`, `rg --version`, and Ctrl-C during a long search
  returning the prompt. **The walk on several threads is read back**: `rg --debug` logs
  `using N thread(s)`, and the gate requires N above one.
- **F.4 What it cannot do yet**, said:
  - **A pipe into `rg` needs `-`**: `grep-cli`'s `is_readable_stdin` answers false on an OS that
    is neither `unix` nor `windows`, so `rg foo` with no path searches `./`, not its stdin.
  - `--one-file-system` fails on every entry (`ignore`'s `device_num` has no third arm that
    answers), and `-L` on each followed directory (`same-file`'s `unknown` handle always errors).
  - A non-UTF-8 argument or path does not round-trip: `std::os::unix::ffi` is absent.
  - Memory maps fall back to reads (`memmap2`'s stub), and hyperlinks have no hostname.
- **F.5 A port in a view**: `with` says the kinds of the program it runs, read where the view
  resolves it, or the shell asks it, so `with VIEW rg pat | count` places `lines`; closes
  `TODO(with-program-kinds)`.
- **If ripgrep needs a source change**, it stops being the proof, and tokei takes its place.

## Part G — Dynamic linking (may be deferred)

**Deferred 2026-12-07** (the maintainer's call): measured, it would share 0.6 MB of toolkit code on
a 256 MB machine, for a kernel change, a userspace `ld.so` and a `/lib`. Its entry in
`deferred-decisions.md` holds the measurements and the triggers; the sub-parts below stay its shape.

- **G.1 The kernel** accepts `ET_DYN` and `PT_INTERP`: it maps the interpreter at a random base
  and enters it.
- **G.2 A userspace `ld.so`** maps segments over file-backed memory, walks the dependency graph,
  applies the `RELATIVE`, `GLOB_DAT` and `JUMP_SLOT` relocations, resolves symbols, runs the init
  and fini arrays, and serves TLS's dynamic models (`__tls_get_addr`).
- **G.3 The toolkit as the first shared library** in the five applications, under the deferral's
  ABI answer: one compiler a generation, Rust's ABI within it. `std` stays static.
- **G.4 Measured**: the image's bytes and the pages resident, against today's 176–539 KB
  binaries. If the maintainer defers the part, its entry in `deferred-decisions.md` stays, with this
  plan as its shape.

## Part H — Miri at the phase's end

Over the job's targets the phase changes, the kernel's among them; Tree Borrows over the `unsafe`
added. The ported crates are not in the job: their `unsafe` is theirs.

**Run 2026-12-07, at `82b74fc3`**: the kernel and all thirty-four of the job's userspace targets
under Stacked Borrows through `cargo xtask miri`, side by side: the kernel in 95 minutes, the
thirty-four in 110. Under Tree Borrows as well, the code the phase added `unsafe` to: `libkern`
and `libos` whole, and the kernel's tests of the scheduler, the syscalls, `mm`'s address spaces,
user access and ELF loader, the kernel server and `arch`, 415 tests in 45 minutes. The whole kernel
also ran under Tree Borrows, in 171 minutes. All three kernel runs came before the word table's
change below; the scheduler's tests ran under both models after it.
- **The targets the phase changed**, measured from #470's merge, `7713078f`: the kernel and thirteen
  of the job's userspace targets, `libkern`, `libos`, `librsproto`, `libstream`, `libfs`,
  `libfsserver`, `libsession`, `libviews`, `libinput`, `view-broker`, `compositor`, `coreutils`
  and `nxsh`, each in code. The rest changed only in their build configuration, as B.2 moved the
  link into the target's spec.
- **No undefined behaviour in either model.** 3,636 tests pass, the kernel's 1,401 and userspace's
  2,235. 24 are ignored with their reasons, one new in the phase: `libos`'s 256 MiB mapping, which
  the model zeroes.
- **One test's own fault, fixed.** `word_waits`' "a word with no waiter" woke `a`'s address plus
  four, which Miri, laying locals out at random, sometimes made `b`'s. It failed CI's nightly kernel
  job on 2026-12-03 and 2026-12-06, two of the five runs since A.2 merged (#475), and seeds 8 and
  28 of 32 here. It now wakes a word of its own, and all 32 seeds pass.
- **The kernel's integer-to-pointer casts are at 41 sites, 38 at the phase's start**; the runs
  found 42, the word table's among them. Two of the new are addresses that are integers by nature:
  a user word's load, and a test's look at a mapped frame. One is `timers.rs`'s thread deadline,
  older, which A.3's tests now reach. Each of the 41 is followed. The word table's thread is only
  compared, never followed: the table now keeps the address alone, through to the compare, so a
  follow does not compile, where the cast let one pass. `libos`'s are addresses a syscall hands
  over as integers: a mapping, a thread's start block, and a program's thread-local template.
- **The phase's `unsafe` that a host test reaches ran under both models**: `libos`'s detached
  threads and thread-local blocks, through its model, and the kernel's read of a user word, whose
  host arm is an atomic load. The rest is the target's: the kernel's `FSGSBASE` and `FS`-base
  writes, `libkern`'s and `libos`'s syscalls, and the entry points of `coreutils`' programs, which
  the job's `--lib` does not build.
- **Not run**, as the job leaves them out: the ported crates and our `std` patch, which build for
  the target alone, and `test-harness`, a boot's.

Part H's condition is met: what Miri reports at the phase's end is triaged.

---

### What Phase 7 does not do

- **`std::net`**, until [Phase 8](phase-8-networking.md).
- **Unwinding**: panics abort (call 5).
- **`fork`**, and **the POSIX C shim**, deferred until a must-have C dependency forces it.
- **A Nitrox program on Linux**, dropped at the detail pass (the Goal, above).
- **`thread_set_affinity` and `io_cancel`**: `std` asks for neither. Both stay deferred.
- **Waits on shared memory**: A.2's waits are private to a process.

### Definition of Done

- **ripgrep 16.0.0, built unmodified from its published source**, runs on Nitrox, searching a tree
  on more than one thread by its own count, in a gate.
- **`std`'s `fs`, `io`, `thread`, `sync`, `env`, `time` and `process`** each hold their test
  program's checks in a gate (C's and D's), the threads on several CPUs with contention counted.
- **Ported programs and native ones pipe into each other** both ways, and a ported program stops
  when it is asked to.
- **Dynamic linking** built, or deferred with its entry (the maintainer's call).
- **Miri at the phase's end** triaged.

### Checked 2026-12-08

On `main` at #486's merge (`85f35318`), each item by the gate that holds it, run under KVM: all met.
- **ripgrep**: met, as the maintainer's call of Part F has it. `test-interactive`'s `rg` steps pass,
  and `--debug` says it walked on 4 threads. ripgrep's own source is as published; one of its 37
  crates, `ignore`, carries `ports/ripgrep/ignore.diff`, two stubs given `walkdir`'s bodies.
- **`std`'s areas**: met. `test-qemu` boots four CPUs, and boot-probe passes a check for each:
  `std-files` for `fs`; `std-stdin` for `io`, fed and at a terminal; `std-threads` for `thread`
  and `sync`, whose threads waited in the kernel 4,522 times and were woken 4,521, each past the
  floor of 1,000; `std-env`; `std-clock` for `time`; and `std-process` for `process`, its
  children fed, read and waited on, two at once, and asked to stop with it.
- **Pipes, and a stop**: met. Bytes into a typed stage and out of one, at nxsh's prompt in
  `test-qemu` (`std-filter a b c | count`, `open … | std-filter`, `std-filter a b | std-filter`) and
  through `rg` in `test-interactive` (`list … | rg -F .1.md -`, `rg … | count`). A `std` program
  asked to stop by its parent stops, `Ctrl-C` stops `std-child` at nxsh's prompt, and stops `rg`
  mid-search.
- **Dynamic linking**: deferred, the maintainer's call, with its entry and triggers in
  `deferred-decisions.md`.
- **Miri**: triaged, Part H above.
