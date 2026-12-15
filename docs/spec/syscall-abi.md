# Syscall ABI Specification

This document specifies the Nitrox syscall interface: calling convention, return value encoding, error space, and the complete set of syscalls with their signatures. This is a normative contract between the kernel and userspace; both sides must agree on every detail here.

**Status:** Pre-stabilization. The syscall set may change before the v1.0 ABI freeze. Until then, the canonical source is `kernel/src/syscall/table.rs`; this document tracks it.

## Calling convention

### x86_64

Syscall entry uses the `syscall` instruction. Register conventions follow System V AMD64 ABI for the C-equivalent function call, with the syscall number in `RAX`:

| Register | Purpose |
|---|---|
| `RAX` | Syscall number (input); return value (output) |
| `RDI` | Argument 1 |
| `RSI` | Argument 2 |
| `RDX` | Argument 3 |
| `R10` | Argument 4 (note: `RCX` is clobbered by `syscall`) |
| `R8` | Argument 5 |
| `R9` | Argument 6 |

Syscalls take at most 6 arguments. Calls requiring more pass a pointer to a struct containing the additional fields.

`RCX` and `R11` are clobbered by the `syscall` instruction (saved RIP and RFLAGS respectively). The kernel saves and restores **all** other general-purpose registers (including the argument registers `RDI`/`RSI`/`RDX`/`R10`/`R8`/`R9`), so apart from `RAX` (the return value) and the `syscall`-clobbered `RCX`/`R11`, every register a caller holds across a `syscall` is preserved. (Userspace syscall wrappers therefore need only declare `RCX`/`R11` clobbered and `RAX` as the result.)

A thread's `FS_BASE` is its **TLS base**, 0 until [`sys_thread_set_tls`](#process-and-thread) sets it. The kernel never uses `FS`, keeps the base across a syscall and an interrupt, and loads the thread's own at every switch to it, so a base a program changes by loading a selector into `FS` lasts until its next switch. The instructions that read and write a segment base (`wrfsbase` and the rest) fault: `CR4.FSGSBASE` is clear, as it would let ring 3 set `GS_BASE`. The kernel uses `swapgs` to swap `GS_BASE` for per-CPU kernel data.

### aarch64 (deferred implementation)

Syscall entry uses the `svc` instruction with immediate `0`. Register conventions:

| Register | Purpose |
|---|---|
| `X8` | Syscall number (input) |
| `X0`-`X5` | Arguments 1-6 (input); `X0` is return value (output) |

This follows Linux's aarch64 convention.

## Return value convention

All syscalls return a single `isize` value:

- **Negative values** are `KError` discriminants. The complete set, with what each means and who produces it, is catalogued in [error-codes.md](../reference/error-codes.md); `kernel/src/syscall/error.rs` remains the canonical source. **Do not assign a new discriminant from the v5.1 design document** — its numbering and the implemented numbering diverge in the `-1x` range, and the catalogue explains where.
- **Non-negative values** are operation-specific. Common patterns: a count of bytes transferred, a handle value, or `0` for "success with no value."

Userspace code typically wraps this as `Result<NonNegative, KError>`:

```rust
pub fn check(ret: isize) -> Result<isize, KError> {
    if ret < 0 { Err(unsafe { core::mem::transmute::<i32, KError>(ret as i32) }) }
    else { Ok(ret) }
}
```

## Pointer arguments

All pointer arguments to syscalls are typed as `UserPtr<T>` or `UserMutPtr<T>` in the kernel. The userspace ABI passes raw integers; the kernel wraps them in the type-safe wrappers immediately. Userspace code typically passes these as Rust references that are coerced to raw pointers at the syscall boundary.

The kernel validates every pointer argument before access:
- Range check: address must fall in the user half of the address space
- Length check: `address + length` must not overflow or cross into kernel space
- Maximum size: total copy size must not exceed `MAX_USER_COPY_SIZE` (16 MiB)

A page of the user buffer not yet faulted in is served where nothing has to wait: anonymous memory zeroed, a file's page the page cache holds. Any other page fault during user memory access is recovered via the exception table, and the syscall returns `FaultFromUser` (`-31`): a buffer not mapped, not mapped for the access, in a file's page not resident, or one the kernel had no memory to back.

## Syscall numbering

Syscall numbers are not yet stabilized; stable assignments are made before the v1.0 ABI freeze.
Userspace code references syscalls by name through `libkern`, not by number, and both copies are
held equal by `cargo xtask abi-sync-check`.

**The numbers are `0` to `31`, dense**, the first 28 in family order: the handles, memory, the clock
and timers, waits and notifications, the channels, processes and threads, namespaces, and I/O.
Those added since follow in the order they came. `SYSCALLS` (`32`) is how many there are, and **every other number below the debug calls'
(§ *Debug syscalls*) answers `Unsupported`**, as one past the last does:

| Number | Syscall |
|---|---|
| `0` | `sys_handle_close` |
| `1` | `sys_handle_duplicate` |
| `2` | `sys_handle_restrict` |
| `3` | `sys_handle_stat` |
| `4` | `sys_memory_create` |
| `5` | `sys_memory_map` |
| `6` | `sys_memory_unmap` |
| `7` | `sys_clock_read` |
| `8` | `sys_timer_create` |
| `9` | `sys_timer_set` |
| `10` | `sys_wait` |
| `11` | `sys_notif_recv` |
| `12` | `sys_channel_create` |
| `13` | `sys_channel_send` |
| `14` | `sys_channel_recv` |
| `15` | `sys_process_spawn` |
| `16` | `sys_process_exit` |
| `17` | `sys_process_terminate` |
| `18` | `sys_thread_exit` |
| `19` | `sys_thread_create` |
| `20` | `sys_thread_get_registers` |
| `21` | `sys_exception_resume` |
| `22` | `sys_ns_create` |
| `23` | `sys_ns_lookup` |
| `24` | `sys_ns_bind` |
| `25` | `sys_ns_unbind` |
| `26` | `sys_ns_enumerate` |
| `27` | `sys_io_submit` |
| `28` | `sys_thread_set_tls` |
| `29` | `sys_wake` |
| `30` | `sys_thread_yield` |
| `31` | `sys_handle_watch` |

A new syscall takes the next number, `SYSCALLS`, whatever its family, and `SYSCALLS` moves past it.

Syscall numbers are **not** part of the kernel ABI version hash (`docs/spec/abi-version-hash.md`).

### Debug syscalls (not ABI-stable)

A small set of **debug-only** syscalls exists to bootstrap and exercise the kernel before the stable syscall surface lands. They occupy a deliberately high, non-stable number range (`0xFFFF_0000+`) so they never shadow the stable sequential numbers, and they are **excluded from the v1.0 ABI freeze** — they may change or be removed without notice.

- `sys_debug_kprint(ptr: UserPtr<u8>, len: usize) -> isize` (`0xFFFF_0000`) — copy `len` user bytes (bounded) and write them to the kernel serial log; returns the byte count. The non-async exception to the async-first rule (it completes immediately).
- `sys_test_exit(verdict: u32) -> isize` (`0xFFFF_0002`) — **integration-test builds only.** Report a harness verdict (the low byte) to QEMU's `isa-debug-exit` device, which terminates the emulator. Compiled into the kernel **only** under its `test-harness` feature; a production kernel returns `Unsupported` for this number. Used by the self-test build to report the run's pass/fail from userspace after the full boot chain completes. See `docs/conventions/qemu-integration-tests.md`.

  **It does not diverge, and a caller must not assume it does.** Only `cargo xtask test-qemu` attaches the device; `check-input`, `check-display`, `check-terminal` and `test-interactive` boot the same `test-harness` image without it, because they need the guest alive afterwards. With no device the port write is ignored and the syscall **returns `Unsupported`** — the same answer a production kernel gives, which is the point: one code, one meaning. So `Unsupported` means "no verdict was delivered", never "your kernel is the wrong build". Writing a `-> !` helper around this and falling off its end is undefined behaviour on four of the five gates; the earlier `-> !` in this entry was wrong (corrected 2026-08-13, see the decision log).

(The earlier `sys_debug_exit` (`0xFFFF_0001`) has been **retired** in favour of the stable `sys_process_exit` (16) / `sys_thread_exit` (18); its number is left vacant — `sys_test_exit` deliberately takes the next one to avoid conflation.)

## The complete syscall set

### Handle Operations

```rust
fn sys_handle_close(h: RawHandle) -> isize
```
Releases the calling process's reference to the handle. After this returns, the handle value is invalid for the calling process.

```rust
fn sys_handle_restrict(h: RawHandle, new_rights: Rights) -> isize
```
Attenuates `h`'s rights **in place** to `h.rights & new_rights`; `h` keeps the same value and remains valid. Cannot amplify rights. Requires no right (this is self-attenuation). Returns `0`.

```rust
fn sys_handle_duplicate(h: RawHandle, new_rights: Rights) -> isize
```
Returns a new handle referring to the same kernel object, with rights = `h.rights & new_rights`. Original `h` remains valid. Requires `DUPLICATE` right on `h`.

```rust
fn sys_handle_stat(h: RawHandle, out: UserMutPtr<HandleInfo>) -> isize
```
Writes metadata about `h` to `*out`. Requires `INSPECT` right on `h`. Returns `0`.

`HandleInfo` is a fixed `#[repr(C)]` record (32 bytes, 8-byte aligned, no interior padding):

```rust
#[repr(C)]
pub struct HandleInfo {
    pub rights: u64,       // offset 0  — Rights::bits()
    pub object_type: u32,  // offset 8  — KObjectType discriminant
    pub generation: u32,   // offset 12 — handle generation counter
    pub size: u64,         // offset 16 — the object's byte size, or 0
    pub id: u64,           // offset 24 — a process's pid, a thread's tid, or 0
}
```

**`size` is the object's own measure, and `0` where it has none:**

| Object | `size` |
|---|---|
| `MemoryObject` | its page-rounded byte size |
| `FileObject` | the file's exact byte size |
| `DeviceNode`, block class | the device's capacity in bytes (`logical_block_size × block_count`) |
| anything else | `0` |

**`id` is the number the system knows the object by**: a `Process`'s pid, which the
`ChildExited` notification of its end carries, so a parent pairs a child with its end; a `Thread`'s
tid; `0` for anything else. It was added on 2026-12-04, making the record 32 bytes.

**This record was 24 bytes from the file object's landing until the `id`, and this document said 16 until
2026-09-16** — an omission worth naming, because a reader who sized a buffer from the spec would
have had the kernel write eight bytes past it (PR #307 review). The kernel and `libkern` both carry
layout assertions, which is why the drift was invisible.

`owner_pid` is intentionally not reported: a process can only `stat` handles it owns (the table enforces `owner_pid == caller`), so it would always equal the caller's pid.

```rust
fn sys_handle_watch(h: RawHandle, key: u64) -> isize
```
**Watches `h`**: when its object is next signalled, or at once if it is already, the kernel posts
`Ready { key }` (`KIND_READY`, `notification-format.md`) to the caller's notification queue, and
the watch is **spent**. The caller watches again once it has drained the handle; a watch on what is
signalled posts at once, so nothing that lands between the drain and the watch is lost. Requires
`WAIT`. Returns `0`.

- **What may be watched** is what a wait takes, and its signal is the same: an IPC channel's end,
  a `PendingOperation`, a `Timer`, an `InterruptObject`, a `Thread`. A `NotificationChannel` is
  `Unsupported`, as a watch on one's own queue would post into what it watches; so is any kind
  `sys_wait` refuses. **A watch takes nothing**: an `InterruptObject`'s latched interrupt is a
  wait's to take, so its watcher drains it by waiting, and a watch posts at once while one is latched.
- **One watch an object.** Watching it again through the same handle replaces the key, and the old
  key posts nothing; the new watch posts at once if the object is signalled, as any does. Watching
  it through another handle replaces a spent watch, and is `AlreadyExists` while one stands unspent,
  so no holder of a handle to a shared object takes another's watch.
- **A watch belongs to its handle**: a close, a move by `sys_channel_send` or a spawn's grant, and
  the process's exit each end it. A duplicate is not watched, and `sys_ns_bind`, which leaves the
  handle, leaves its watch. A handle closed between its lookup and its watch is `InvalidHandle`.
- **A post into a full queue counts a drop** (`NotificationsDropped`), as any notification's does:
  a server that meets one drains everything it watches, then watches each again.
- A process with no notification queue is `InvalidArgument`.

### I/O Core

The system's single generic asynchronous-I/O entry point; full descriptor and
semantics in [`io-operation.md`](io-operation.md). Syscall number:
`sys_io_submit = 27` (introduced with the storage slice, Phase 2 slice 5).

```rust
fn sys_io_submit(resource: RawHandle, op: UserPtr<IoOp>) -> isize
```
Initiates the [`IoOp`](io-operation.md) `*op` against `resource` and returns a
`PendingOperation` handle (positive value); it **never blocks**, but for one write: the power node's
(§ Power). `resource` is a
[`DeviceNode`](device-node.md), or a `FileObject`, which takes `Read` and `Write` a page at a time
through its page cache, and a copy from another file ([`io-operation.md`](io-operation.md) § *A file
as the resource*). A `Net` node takes `Read`, `Write` and `Query`, the last its state written at
once (§ *Net nodes* there). A block device's opcodes are `Read`/`Write`/`Flush`/`Rescan`/`Eject`;
the last three name no buffer and no range, and a `Flush` completes once the device's cache is on
its medium. **A `Flush` on a `FileObject`** puts every page of the file on the device instead: it
needs `MAP_WRITE`, as a writable mapping does, and runs on a kernel thread of its own, as a mount's
flush does (`sys_ns_lookup`, below), counted in the same budget. The operation's outcome is
delivered through the PO: `sys_wait` writes `IoResult.status` (`0` = success, negative `KError` on a
device/medium error) and `IoResult.result` (bytes transferred). A zero-length or cache-hit request
returns a **pre-signalled** PO, so callers have one code path; a `Query`, whose length bounds an
answer, refuses a zero-length one.

*Argument*, *permission*, and *allocation* failures (bad/under-righted
`resource`, malformed/misaligned `IoOp`, an unusable `buffer`, PO/handle
exhaustion) return a negative `KError` **synchronously**, with no PO created;
*device/medium* failures are delivered **through the PO** — the same split as the
namespace lookup. (Syscall number `27`.)

**Nothing cancels an operation once it is submitted** (`TODO(io-cancel)`): a waiter may give up
its wait, and the operation runs to its end, but for a stream device's read or a `Net` node's write
that no one can collect, which is passed over and taken over (`io-operation.md`).

```rust
fn sys_ns_enumerate(ns: RawHandle, index: u64, out: UserMutPtr<NsEntry>, count: u64) -> isize
```
Writes the bindings of namespace `ns` from the `index`-th (insertion order) into the array of
`count` entries at `out`, and returns how many it wrote: fewer than `count` only at the end, `0`
past it, so a listing of fewer bindings than its array holds is one call. `count` is `1` to
`NS_ENUMERATE_MAX` (64), else `InvalidArgument`, as is a misaligned `out`; **an array any part of
which lies outside the user half is `FaultFromUser`**, refused before any lookup and with nothing
written. A fault on an unmapped page inside it is `FaultFromUser` too, after the entries before it
are written. Each entry is read under the namespace's lock in turn, so a bind or unbind beside a
listing may shift what follows, and each is written whole, its path's unused bytes zero. Requires
`LOOKUP` on `ns`. `NsEntry` (`#[repr(C)]`, `16 + NS_ENTRY_PATH_MAX` bytes) carries `path_len` (the
binding path's true length), `kind` (`NS_KIND_DIRECT`/`KERNEL`/`MOUNT`), `rights` (the binding's max
rights), and the path inline (truncated to `NS_ENTRY_PATH_MAX = 256`). This **lists a namespace's
bindings** — mount points + kernel resources — not the files inside a mounted filesystem (that is an
fs-server `readdir`, deferred). Synchronous (the kernel holds the bindings). (Syscall number `26`.)

```rust
fn sys_wait(
    handles:  UserPtr<RawHandle>,
    count:    usize,
    results:  UserMutPtr<IoResult>,
    deadline: u64,
    word:     UserPtr<u32>,   // null: none
    expected: u32,            // 0 with no word
) -> isize
```
Blocks until at least one handle in `handles[0..count]` signals, until its `word` is woken, or until `deadline` (absolute monotonic nanoseconds) passes. Special deadline values: `0` = poll, `u64::MAX` = no timeout. Writes one `IoResult` per signaled handle to `results`. Returns the count of signaled handles (positive), `TimedOut` if the deadline elapsed with nothing signaled, or `WouldBlock` for a poll (`deadline == 0`) that found nothing ready. **With no handles and no word** (`count == 0`) it sleeps until a finite `deadline` and returns `TimedOut`, and is never refused, since each thread holds a place among the kernel's deadlines; a poll or a wait for ever on nothing is `InvalidArgument`. (Syscall number `10`.)

**With a `word`**, a 4-aligned `u32` of the caller's memory, the wait also ends once `sys_wake` wakes
it, and ends at once if the word does not hold `expected`. Either sets **`WAIT_WORD`** (bit 32) in
what it returns, beside the count of handles signaled, which may then be 0: a wake and a signal that
meet are both reported. With `count == 0` a word may be polled or waited on for ever, and the two
arrays are not looked at. **The word is read under the lock that blocks the thread**, by one aligned
32-bit load, so no wake that follows a change to it is lost: change the word, then wake it.
- **A wait is its process's alone**, keyed by the address: a word in memory two processes share wakes
  only the waiters of the process that wakes it.
- **Who may wake it spuriously**: anyone in the process, by a wake of the same address for another
  reason, so a waiter looks at its word again.
- **A word whose page is not present is paged in, and the wait begins again**, where nothing has to
  wait: anonymous memory, or a file's page the cache holds. **A file's page the cache does not hold
  ends the wait at once**, `WAIT_WORD` set beside the handles signaled, as a word that differs does:
  the caller's look at its word reads the page in. One nothing pages in (no mapping, a guard page, no
  memory for it) is `FaultFromUser`, whatever the handles hold.
- **A wake counted for the thread is reported** even where the handles signaled beside it cannot be
  written to `results`: `WAIT_WORD` alone, the handles left to the next wait.
- **Refused**: a misaligned word, an `expected` past 32 bits, or a non-zero one with no word
  (`InvalidArgument`); a word outside the user half (`FaultFromUser`).

```rust
fn sys_wake(
    word:  UserPtr<u32>,
    count: u64,
) -> isize
```
Wakes up to `count` of the calling process's threads waiting on `word` in `sys_wait`, the longest
waiting first, and returns how many. **A thread it counts reports the wake**, even if its deadline
came at the same moment; one its deadline, a signal or its process's exit had already claimed is
neither woken nor counted. Nothing is read at `word`, which need not be mapped. A null or misaligned
word is `InvalidArgument`, and one outside the user half `FaultFromUser`. (Syscall number `29`.)

**Implemented for `Timer`, `NotificationChannel`, `IpcChannel`, `PendingOperation`, `InterruptObject` and `Thread` handles** (a notification channel is signaled when its queue is non-empty; an IPC endpoint when its receive ring is non-empty or its peer has closed; a `PendingOperation` when its operation completes — its completion `status` is written to the `IoResult`; an `InterruptObject` when its interrupt has fired, which the wait consumes; a `Thread` once its thread has ended, for good — see `sys_thread_exit`); `Process` (exit) returns `Unsupported` until its slice lands. `count` is capped at `MAX_WAIT_HANDLES` (**32** since 2026-07-29; 8 before). That constant is
the **fan-out limit of every resource server**: a server holding a channel per client waits
on its serving endpoint plus one slot per client, so it serves at most `MAX_WAIT_HANDLES - 1`
of them at once. It is a fixed per-thread array (so registering a wait never allocates under
the scheduler lock) and the wait path holds several arrays of that width on the 16 KiB kernel
stack, so it cannot simply keep growing — a compile-time budget check fails the build well
before the stack does. **A server escapes it by watching** (`sys_handle_watch`): it waits on its
notification queue and its fixed handles, and each client's channel posts a `Ready` there, as
netstack does. The servers still bounded by the width are `TODO(server-fanout)` in
[`docs/rationale/deferred-decisions.md`](../rationale/deferred-decisions.md). Deadlines resolve on the periodic scheduler tick (~10 ms granularity), not exactly. `IoResult` carries a `result: u64` payload word (added with the namespace slice, at a stable offset past `status`/`reserved`) for completions that return a value rather than just a status — e.g. a namespace lookup's resolved handle; edge-style waitables report `result = 0`.

### Namespace

The per-process name-resolution substrate; full model in
[`docs/architecture/namespace-and-resource-servers.md`](../architecture/namespace-and-resource-servers.md).
Syscall numbers: `sys_ns_create = 22`, `sys_ns_lookup = 23`, `sys_ns_bind = 24`,
`sys_ns_unbind = 25` (**implemented** for direct-handle bindings as of Phase 2
slice 1; resource-server forwarding is slice 3). `path` is absolute,
`/`-separated, ≤ `NS_PATH_MAX` (1024) bytes, with no `.`/`..`/empty components.

```rust
fn sys_ns_lookup(
    ns:       RawHandle,
    path:     UserPtr<u8>,
    path_len: usize,
    rights:   Rights,
    op:       UserPtr<ResolveOp>,   // null: a plain lookup
) -> isize
```
Looks up `path` in namespace `ns` (longest-prefix match), requesting at most
`rights`, and does what `op` says there (below). Requires `LOOKUP` on `ns`. Returns a
`PendingOperation` handle; the operation completes carrying either the resolved resource handle in
`IoResult.result` (with rights = requested ∩ binding rights, `status == 0`) or a negative `KError`
in `IoResult.status`. (A direct-handle binding completes the PO immediately, pre-signalled; a
resource-server binding completes it after the IPC round-trip — slice 3.) The `IoResult.result` word
is the result-carrying extension noted under `sys_wait`.

**The handle is made by the read.** The PO completes with the resolved object held in
it, and the `sys_wait` that first reports the completion installs the handle in the
caller's table; every later read reports the same handle. A PO closed before it is read
releases the object, and no handle is made. A table that cannot take the handle fails
the lookup **for good** with `OutOfHandles` or `OutOfMemory` in `IoResult.status`, the
object released; every later read reports the same error, so the caller looks the path
up again. **The PO carries only `WAIT | INSPECT`**: it cannot be duplicated, sent,
granted or bound, so only its caller reads it, and one holding an endpoint cannot be
moved into that endpoint's ring.

**Error delivery.** *Resolution* failures — no covering binding, or a non-empty
suffix on a direct-handle leaf — are delivered **through the PO** as a `NotFound`
`status` (you are not told *why* a path does not resolve; it simply does not
exist). *Argument*, *permission*, and *allocation* failures (a bad `ns` handle or
missing `LOOKUP`, a malformed/oversize `path`, or exhaustion of the PO or its handle)
return **synchronously** as a negative isize, with **no** `PendingOperation` created;
the resolved handle's own exhaustion comes through the PO, at the read.

**A resolve carries its operation**, a `ResolveOp` by pointer, copied in whole:

```rust
#[repr(C)]                       // 32 bytes, 8-byte aligned
pub struct ResolveOp {
    pub code: u32,               // RESOLVE_OP_*
    pub flags: u32,              // a rename's
    pub size: u64,               // a size change's
    pub dest_ptr: u64,           // a rename's destination path
    pub dest_len: u64,
}
```

A field its `code` does not use must be `0`, and an unknown `code` is refused `InvalidArgument`.

| `code` | Value | What the resolve does |
|---|---|---|
| `RESOLVE_OP_CREATE` | `1` | Makes the file if it is absent, grows it to `size`, and resolves it |
| `RESOLVE_OP_GROW` | `2` | Grows the file to `size` first, if it is shorter |
| `RESOLVE_OP_TRUNCATE` | `3` | Shrinks the file to `size` first, if it is longer |
| `RESOLVE_OP_RENAME` | `4` | Renames `path` to the destination, on one filesystem; answers a status |
| `RESOLVE_OP_FLUSH` | `5` | Writes back the mount's dirty files; answers how many |
| `RESOLVE_OP_HELD` | `6` | Counts the mount's files something holds; answers how many |
| `RESOLVE_OP_CREATE_NEW` | `7` | Makes the file, `AlreadyExists` if the name is taken, grows it to `size`, and resolves it |

The first four are handed to the server that owns the path as `RESOLVE_GROW`, `RESOLVE_CREATE`,
`RESOLVE_TRUNCATE` and `RESOLVE_RENAME` in [`rsproto-namespace-ops.md`](rsproto-namespace-ops.md),
which says what each does there, and `RESOLVE_OP_CREATE_NEW` as a create with `RESOLVE_EXCLUSIVE`.
**A size change resizes only what a filesystem's server holds**: of a name a direct binding holds,
or a kernel server serves, a create-new is refused `AlreadyExists`, the name being taken, and a
create, grow or truncate `Unsupported`, rather than resolving what is there unchanged. **A `size` past `u32::MAX` is refused `TooLarge`, and `flags`
past `u16::MAX` `InvalidArgument`**, synchronously, before anything resolves: the request carries
32 and 16 bits, and a value cut to fit would truncate a file meant just over 4 GiB to its low bits.
A rename's destination must resolve through the same binding as its source, else `Unsupported`,
the cue to copy and remove.

**A flush writes back every dirty file** in the page cache of the userspace server that `path`
resolves to, and completes the operation with how many it wrote. That includes files nothing
holds any more: a file mapped writable stays cached and dirty until a write-back cleans it, so a
writer that exits without flushing loses nothing until this runs
([`filesystem-data-path.md`](../architecture/filesystem-data-path.md) § *One object per file*). An
unmount runs it before it marks a filesystem clean, and so does shutdown. It changes no file; it
only makes what was already written durable. A write that failed completes it `IoError`; the other
files are still written, and a file whose write failed stays dirty.

**It runs on a kernel thread of its own**, so the call returns at once and the caller waits on the
operation, with a deadline if it likes. The thread lets go of the files and the place it holds
before it completes the operation, so a held asked straight after counts none of them. **A mount
runs sixteen file operations at once** (`FILE_OPS_MAX`): its flushes, and its files' `Read`s and
`Write`s through `sys_io_submit`. One past them waits its turn: a thread that finishes one runs the
next waiting on its mount, first come first served. A device that stops answering so holds up its
own mount's operations, and no other, but for a copy, which waits on its source's device too and
runs in its destination's mount (`TODO(copy-two-budgets)`). **A process may have four of a mount's
file operations running or waiting** (`FILE_OPS_PER_PROCESS`): one past them is refused
`WouldBlock` synchronously, the operation not kept, which libos sleeps on and asks again, so no
process takes a mount's budget from the others. One write still waits inside its call: the power
node's, on its flush. `sys_process_spawn` takes a memory object alone, which libos reads a file into
first ([`process-spawn-args.md`](process-spawn-args.md)).

**A held counts the files the server has handed out that something still holds**: a handle, a
mapping, an IRP in flight, or a dirty file's pin on itself. A forgotten file is not counted, and
the page cache holds its files weakly, so a file nothing holds is not there to count. It waits on
nothing: the operation is complete when the call returns. **Ask it after a flush.** The flush
writes back every dirty file a write-back can clean, and lets go of its pin, so what is left is
held by someone. That is the storage service's check before an unmount, which it refuses while
the answer is not zero ([`storage.md`](../architecture/storage.md)). A filesystem is marked clean
as the last step of an unmount, and a file still mapped writable could otherwise be written after
it.

**A count taken straight after I/O can include a finished IRP.** An IRP holds the file whose
frames it moves until its box is freed in thread context. The kernel frees finished IRPs before
it counts. But an IRP whose completion is still running on another CPU has already woken its
waiter, before parking its box, so for that moment its file counts. So the storage service asks
again after a few milliseconds before it believes a non-zero answer. A real holder is still
holding then.

**A flush's and a held's scope is the whole server, not the path.** A namespace that reaches only
a subtree of a filesystem, such as a session's `/home`, writes back and counts every file of that
filesystem, wherever it lies and whoever holds it: a count, not which files or whose. Nothing
narrows it, since the unmount that needs it holds the whole mount. Both need only `LOOKUP`, and
ask for no rights: `rights` must be `0`, else `InvalidArgument`. **They act on the server the
path's binding names**, not on one a subnamespace reply would lead a lookup to: a path through the
storage service's `fs` reaches the storage service. A path that resolves to anything but a
userspace server completes the operation `Unsupported`, and one that resolves to nothing
`NotFound`.

```rust
fn sys_ns_bind(
    ns:       RawHandle,
    path:     UserPtr<u8>,
    path_len: usize,
    resource: RawHandle,
    base:     UserPtr<u8>,   // subtree base path; ignored when base_len == 0
    base_len: usize,
) -> isize
```
Binds `resource` (a direct kernel-object handle in slice 1; an IPC resource-server endpoint in slice 3) at `path` in `ns`. Requires the `BIND` right on `ns` (the enforced gate) **and** the `BIND_NAMESPACE` system capability (an additional gate; see [syscaps](../architecture/syscaps.md)). Returns `0` on success.

**A direct handle needs `TRANSFER` and `DUPLICATE`** (`NoAccess` without either). Every resolve of the binding mints a handle to the object for whoever asked, so a bind gives the object away as an IPC send and a spawn grant do, and like them it needs the right that says a handle may leave its process; and the binder keeps its own, so a bind is a copy, which needs `DUPLICATE` as a copied grant does (since 2026-11-13). A binding carries the handle's rights, so it then carries `DUPLICATE`, which grants a resolver nothing a second resolve would not. Until the PR #342 review it needed none, so a handle issued not to leave — `init`'s power node — could have been published. An IPC endpoint bound as a userspace server needs no right: the kernel keeps it, and no resolve hands it out.

**Subtree scoping** (`base_len > 0`): for an IPC resource-server (userspace-server) bind, `base` is an absolute namespace path the kernel prepends to every forwarded lookup's suffix, so the binding exposes only that sub-tree of the server — e.g. `sys_ns_bind(ns, "/home", …, fs_endpoint, "/home/alice", 11)` makes a lookup of `/home/notes` reach the server as `home/alice/notes`, and nothing above `/home/alice` nameable. `base` is validated like any binding path (no `.`/`..`, so it cannot escape the subtree; root `/` and paths over 128 bytes are rejected → `InvalidArgument`). `base_len == 0` = an unscoped whole-tree mount (the original behaviour; existing callers via `syscall4` pass 0 automatically). A non-zero `base` on a **direct-handle** bind is rejected (`InvalidArgument`) — scoping applies only to servers. See [session-and-auth](../architecture/session-and-auth.md) § Session construction.

```rust
fn sys_ns_unbind(
    ns:       RawHandle,
    path:     UserPtr<u8>,
    path_len: usize,
) -> isize
```
Removes the binding at `path` in `ns`. Requires `UNBIND` right on `ns`.

```rust
fn sys_ns_create(from: RawHandle) -> isize
```
Creates a new `Namespace` kernel object: **empty if `from` is null**, independent of the caller's
root namespace, and otherwise holding **a copy of every binding in `from`** — each path, target,
subtree base and rights value. Returns a handle with full namespace rights (`LOOKUP | BIND | UNBIND`
plus the generic duplicate/transfer/inspect band). A copy needs `LOOKUP` on `from`: every binding in
the copy is one the caller could already resolve, and binding into the result still needs
`BIND_NAMESPACE`. **Unbinding in it does not only narrow**: resolution is longest-prefix, so
removing a narrower binding exposes the broader one beneath it, and a copy can reach through `/`
what the source's `/home` confined. A namespace must therefore never rely on a narrower binding to
hide part of a broader one —
[`namespace-and-resource-servers.md`](../architecture/namespace-and-resource-servers.md) states the
rule. A process's own root arrives `LOOKUP`-only and cannot be transferred; creating a copy is how
it hands its namespace to someone. **A snapshot**: targets are shared, so both resolve the same
paths to the same resources, but a later bind or unbind in either does not reach the other. Returns
`OutOfMemory` if the copy cannot be allocated, and the usual handle errors. Built for the view
broker (`docs/planning/administration.md` § Part A). (Syscall number `22`.)

### Entropy

**There is no entropy syscall.** The kernel CSPRNG is read through `/dev/entropy`, a char
`DeviceNode`, with `sys_io_submit` (`Read`, into a `MemoryObject` held with `MAP_WRITE`). A read
answers at most 256 bytes, so a reader reads again for more. Before the generator seeds (only on a
CPU with neither `RDSEED` nor `RDRAND`) the operation waits and completes with `result` 0; a reader
reads again. The contract is in [`docs/architecture/entropy.md`](../architecture/entropy.md)
and [`io-operation.md`](io-operation.md).

### Process and Thread

```rust
fn sys_process_spawn(args: UserPtr<SpawnArgs>) -> isize
```
Spawns a new process per the `SpawnArgs` struct (see [SpawnArgs spec](process-spawn-args.md)) and returns a handle to it (`SIGNAL | TERMINATE | INSPECT`), whose stat's `id` is the child's pid. The child's initial handle table is populated from `args.handles` (each installed with `source_rights & args.rights[i]`; `args.move_mask` chooses move vs. duplicate per handle), plus a fresh notification channel. (Syscall number `15`.)

The image (`args.image`) is a **`MemoryObject` handle** holding the child's ELF: the spawner resolves the executable path in userspace (`sys_ns_lookup` → a readable object) and passes the handle, which the kernel reads (requires `MAP_READ`) and loads. No filesystem code enters the kernel. (This retired the Phase-1 kernel-embedded `ImageId` selector; see [SpawnArgs spec](process-spawn-args.md) § Image loading.) The loader reads the image through its frames, every header field it bounds by read once, so a spawner writing its image during the spawn changes only what its child runs. An image past 16 MiB, a memory object's largest, is refused `TooLarge`; so are `PT_LOAD`s claiming more than 256 MiB in all, more than 64 of them, or their file bytes filling more pages than the image holds and one a segment. A segment's pages past its file bytes are zeroed on first touch. A borrowed `MemoryObject`, over a device aperture, is `InvalidArgument`: the kernel reads an image's frames itself, and an aperture's are only for mapping. A handle listed twice is `InvalidArgument`, and a duplicate grant without `DUPLICATE` is `NoAccess`. Once the kernel's process ids are spent, every spawn is refused `OutOfMemory`, for good: a pid is never reused.

**Remaining Phase-1 form (deferred):**
- The child learns its installed handle *values* through a **register bootstrap ABI** seeded at entry: `rdi` = its notification-channel handle, `rsi` = its root-namespace handle, `rdx` = its first installed handle, `rcx` = `args.arg0`. A later phase replaces this with a stack-resident bootstrap block / the real init handoff.

```rust
fn sys_thread_create(args: UserPtr<ThreadArgs>) -> isize
```
Creates a new thread in the **calling process** and returns a `Thread` handle (`SIGNAL | TERMINATE | INSPECT | DUPLICATE | WAIT`), which `sys_wait` finds signaled once the thread has ended. The new thread begins at `args.entry` (ring 3) with `rsp = args.user_sp` and `rcx = args.arg0`; the caller owns the user stack (map it, anonymous memory or an object's, with `sys_memory_map`, and pass its top). `entry`/`user_sp` must be non-null user-half addresses — that they are *mapped* is the caller's responsibility. See [ThreadArgs spec](thread-args.md). (Syscall number `19`.) This is the supervisor primitive behind exception handling: a sibling thread holds a faulting thread's handle and acts on it via `sys_thread_get_registers` / `sys_exception_resume`.

```rust
fn sys_thread_exit(status: i32) -> !
```
Exits the **calling thread** with `status`. A `ChildExited { pid, Normal(status) }` fires to the parent's notification channel only if this was the process's last thread (sibling threads keep the process alive); after a `sys_process_exit` by another of its threads, its `status` and kind are that call's, not this one's. Does not return. (Syscall number `18`.)

**A thread's end signals its `Thread` handle in `sys_wait`**, however it ends: this call, `sys_process_exit` (by it, or by a sibling, which ends it on its way back to ring 3), or a supervisor's `Terminate` of it suspended on a fault. A thread suspended on a fault has not ended. The signal is given under the scheduler hold the thread leaves its CPU in, past its last instruction in ring 3 and its last touch of its process's memory, so **a joiner may unmap the thread's stack the moment its wait returns**. Its exit status is not reported there.

```rust
fn sys_process_exit(status: i32, kind: u64) -> isize
```
Exits the **calling process** with `status`, its end read as `kind`: `Normal` (`0`), or `Crashed`
(`2`) for a program that ends itself on a fault or an abort, `status` then the exception's kind or
`CRASH_ABORTED` (`0x01FF`, `notification-format.md`). `kind` is read whole, all 64 bits, as
`sys_exception_resume`'s disposition is. `Killed` (`1`) is a supervisor's to say; it
and any other kind are `InvalidArgument`, returned with nothing ended, the only way this call
returns. Otherwise the kernel records `status` first, so a second `sys_process_exit` racing the first, a sibling's that saw a handle close among them, exits with the first's; then closes the process's handles, and sets every other thread of the process on its way to end: a blocked one is woken and its `sys_wait` never returns to it, a suspended one is resumed to terminate, and one running on another CPU is stopped by an interrupt. Each ends on its way back to ring 3, so whatever it held is let go. The last thread out delivers `ChildExited { pid, kind(status) }` to the parent's notification channel (if any), and the process is reaped (freeing its address space). Does not return. (Syscall number `16`.)

**A thread's CPUs are set when it is made** (`ThreadArgs::cpu_affinity`, `sys_thread_create`), and
nothing changes them after (`TODO(thread-affinity)`).

```rust
fn sys_thread_set_tls(base: usize) -> isize
```
Sets the **calling thread's** TLS base, `FS_BASE` on x86_64 (`TPIDR_EL0` on aarch64): `0` for a new
thread, a spawned process's first among them, until it calls this. A base at or past the end of the
user half, `0x0000_8000_0000_0000`, is `InvalidArgument` and changes nothing. Any other is taken,
mapped or not: a read through an unmapped one faults as any other does. Returns `0`. (Syscall
number `28`.)

```rust
fn sys_thread_yield() -> isize
```
Gives the **calling thread's** CPU to the next thread ready on that CPU, round-robin, and returns
once the thread is run again in its turn; at once if no other is ready there. A thread ready on
another CPU is not looked at, and the idle thread is never run in its place. Returns `0`. (Syscall
number `30`.)

```rust
fn sys_thread_get_registers(thread: RawHandle, out: UserMutPtr<RegisterValues>) -> isize
```
Writes the saved user register state of `thread` to `*out` (the 16 GPRs plus `rip`/`rflags`; see [RegisterValues](#registervalues)). The thread must be **suspended on a fault** (else `InvalidArgument`); the registers are those it faulted with, copied out of its exception frame as it suspended and read under the scheduler lock, so a resume racing the call cannot change them. Requires `SIGNAL` right and a `Thread` handle. (Syscall number `20`.)

```rust
fn sys_exception_resume(thread: RawHandle, disposition: u64, code: u64) -> isize
```
Acts on a thread **suspended on a fault**. `disposition` is `0` = **Resume** (re-enter the faulting instruction — without first fixing the fault's cause it simply re-faults) or `2` = **Terminate** (exit the thread with `code`); other values are reserved and return `Unsupported`. Requires `SIGNAL` right and a `Thread` handle; the thread must currently be suspended (else `InvalidArgument`). Returns `0`. (Syscall number `21`.)

The exception model is **suspend + supervised resume/terminate**: a ring-3 fault suspends the faulting thread and delivers a `Notification` (`SegFault`/`IllegalInsn`/`DivideByZero`) to the faulting process's `NotificationChannel`; a supervisor (a sibling thread holding the faulter's handle) inspects it via `sys_thread_get_registers` and resumes or terminates it. **Deferred to Phase 2:** the `ResumeSkip` / `ModifyAndResume` dispositions (`1` / `3`), the 30 s auto-terminate timeout, and the debugger exception-channel priority chain.

```rust
fn sys_process_terminate(process: RawHandle) -> isize
```
**Asks** a process to exit: enqueues a `TerminateRequested` notification (`0x0202`, empty
body) on the target's own `NotificationChannel` and wakes anything blocked on it. Requires
`SIGNAL` right and a `Process` handle. Returns `0`, or `Unsupported` if the target has no
notification channel attached — it cannot be asked, and saying so beats succeeding at a
message nobody will read. (Syscall number `17`.)

**It is a request, and the kernel does nothing else.** No thread is stopped, no stack is
unwound, and the target's execution is not touched — so there is no "safe point" question
and no teardown path beside `sys_process_exit`. A process that listens exits itself; **a
process that ignores it keeps running.** That is the whole contract: this system has no
signals and no forcible kill, and cooperative shutdown over the notification queue is what
it has instead of `SIGTERM`.

Gated on `SIGNAL` rather than `TERMINATE` deliberately. `sys_process_spawn` grants both on
every handle it returns, so the choice is invisible today — but this is a request, and
leaving `TERMINATE` unspent keeps it available to gate a forcible kill if one is ever
built. The authority is the handle itself: no syscall accepts a pid, so "you may terminate
your own children" needs no rule — a child's handle is the only one you have unless a
supervisor was *given* more, which is hand-down policy rather than a kernel check.

### Memory

```rust
fn sys_memory_create(size: usize, flags: MemFlags) -> isize
```
Allocates a `MemoryObject` of `size` bytes (rounded up to page size), zero-filled, owned by the calling process; the object owns its physical frames for its lifetime. Returns a handle with full rights (`MAP_READ | MAP_WRITE | MAP_EXEC | DUPLICATE | INSPECT | TRANSFER`). `MemFlags` is a reserved `#[repr(transparent)]` bitflags `u64`; **no flags are defined yet, so `flags` must be `0`** — any set bit returns `InvalidArgument`. `size` of `0` returns `InvalidArgument`; `size` above the Phase 1 cap (16 MiB) returns `TooLarge`.

```rust
fn sys_memory_map(
    obj:    RawHandle,
    hint:   usize,
    size:   usize,
    rights: Rights,
    offset: usize,
) -> isize
```
Maps `size` bytes of `obj`, from byte `offset`, into the calling process's address space. `hint` is an advisory page-aligned address (`0` = "anywhere", chosen from a kernel mmap window: the lowest range free with **an unmapped page below it and below the next mapping above it**, so a stack placed there faults as it overruns, and found under the same lock hold as the mapping is made, so two threads mapping at once never meet). A hinted range is not held off those pages. **A non-zero `hint` intersecting the stack guard gap is refused** with `InvalidArgument` — the gap below the initial thread's stack is reserved so that a stack overrun faults instead of landing in mapped memory, and the "anywhere" window's own bound cannot enforce that against a caller naming its own address. **So is one reaching the top page of the user half**, which no mapping covers: a `syscall` in its last bytes would return to a non-canonical address. `rights` is the `MAP_*` subset to install; the handle must carry every requested `MAP_*` bit (so a mapping cannot amplify — e.g. mapping writable requires `MAP_WRITE`), **and `MAP_READ` whatever was asked**, since every mapped page can be read, else `NoAccess`. `size` is rounded up to a page; `offset` must be page-aligned, and `offset + size` ≤ the object's size rounded up to a page, else `InvalidArgument`: a file's last page maps whole. Returns the mapped base virtual address. Mapping the same object twice **aliases the same physical memory** (the object owns the frames).

**With no object**, `obj` the null handle `0`, the mapping is **anonymous memory**: no frame is
taken until a page is first touched, when it is zeroed and mapped, so a reservation costs what is
used of it. `rights` are `MAP_READ`, and `MAP_WRITE` if asked; `MAP_EXEC` is `InvalidArgument`, as
are an `offset` other than `0` and a `size` of `0`. **256 MiB is the most**, `TooLarge` past it: an
unmap walks each of a mapping's pages with interrupts masked, and the bound bounds that walk. It is placed as any other mapping is, `hint`
and all. A `std` thread's stack is one: unlike a `MemoryObject`, whose frames are all taken and
zeroed when it is made, its unused pages cost nothing. **A first touch the kernel cannot find a frame
for is refused as a touch no mapping covers**: the thread is suspended on a `SegFault`, or a kernel
copy of the page is refused `FaultFromUser`. So a mapping that succeeds may still fail at its first
use; a memory object fails when it is made.

```rust
fn sys_memory_unmap(addr: usize, size: usize) -> isize
```
Unmaps the mapping at `addr`. **Phase 1 unmaps the whole VMA covering `addr`; the `size` argument is not yet honored** (partial/splitting unmap is a later refinement — see the kernel TODO). Returns `0`, or `InvalidArgument` if nothing is mapped at `addr`. For an object-backed mapping the object's frames are *not* freed — they are released when the object's last handle/mapping is dropped. An anonymous mapping's touched pages are freed with it, in batches of a fixed array, each shot down first, so an unmap is **never refused for memory**. The range stays taken until the last is shot down: a map onto it meanwhile is refused `Overlap`, one placed anywhere goes elsewhere, and a touch of a page already taken down faults as unmapped.

### IPC

```rust
fn sys_channel_create(
    end0:        UserMutPtr<RawHandle>,
    end1:        UserMutPtr<RawHandle>,
    queue_depth: u32,
) -> isize
```
Creates a new IPC channel with the specified queue depth (`0` → default 16; `> 512` → `InvalidArgument`). Writes the two endpoint handles to `*end0` and `*end1`, each carrying `SEND | RECV | DUPLICATE | TRANSFER | INSPECT | WAIT`. Each endpoint brings a place among the kernel's deadlines for every `BlockBounded` send it can hold, so such a send's deadline is always kept. (Syscall number `12`.)

```rust
fn sys_channel_send(
    ch:       RawHandle,
    msg:      UserPtr<IpcMsg>,
    handles:  UserPtr<RawHandle>,
    count:    usize,
    mode:     SendMode,
    deadline: u64,        // absolute monotonic ns; consumed only by BlockBounded
) -> isize
```
Sends `*msg` plus `handles[0..count]` over `ch` (requires `SEND`). The kernel stamps `header.sender_pid` / `timestamp`. Returns `0`, `WouldBlock` if the queue is full (`NoBlock`), or `PeerClosed` if the peer endpoint has closed. A `mode` other than the three below, high bits included, is `InvalidArgument`. (Syscall number `13`.)

Sends `handles[0..count]` along with the message (always **move**; a sender that wants to keep a copy `sys_handle_duplicate`s first). Each transferred handle must carry `TRANSFER`; the move commits only after the message is queued, so a `WouldBlock`/`PeerClosed` send loses no capability. **Refused `InvalidArgument`**: a handle listed twice, the endpoint the message is for, and an endpoint whose own receive side holds an endpoint ([`ipc-message-format.md`](ipc-message-format.md) § *Handle transfer in messages*).

**Implemented subset:** `mode == NoBlock` returns `0` / `WouldBlock` / `PeerClosed` as above. `mode == Block` returns a **`PendingOperation` handle** (non-negative): the message is committed to the kernel (delivered into the peer ring if it has space, else held in a bounded per-endpoint pending-sender queue) and the PO completes — `sys_wait` then reports `status 0` — when the message is delivered; a dead peer / full pending queue is the synchronous `PeerClosed` / `WouldBlock` error. `mode == BlockBounded` is `Block` with a delivery deadline (the 6th arg, absolute monotonic ns): identical to `Block`, except a held (undelivered) message is cancelled when the deadline elapses — its PO completes `TimedOut` and the message is reclaimed. The `deadline` arg is ignored for `NoBlock`/`Block`.

**A send on a userspace server's forwarding endpoint reaches the kernel**, which holds its peer, and is consumed inline rather than queued. It is normally a reply to a request the kernel forwarded ([`rsproto-namespace-ops.md`](rsproto-namespace-ops.md)), and returns `0` whatever the mode. **One request travels that way: `File::Forget`** ([`rsproto-file-ops.md`](rsproto-file-ops.md) § *Forget*), a server saying it is about to free a file. It must be sent `Block` and carry no handles, else `InvalidArgument`. It returns a `PendingOperation` handle that completes once no device I/O of the file is in flight, which is when the server may free the file's blocks (administration Part C.1b).

```rust
fn sys_channel_recv(
    ch:      RawHandle,
    msg:     UserMutPtr<IpcMsg>,
    handles: UserMutPtr<RawHandle>,
    count:   UserMutPtr<usize>,
) -> isize
```
Receives a message from `ch` (requires `RECV`). Returns `WouldBlock` if no message is queued — the caller `sys_wait`s on `ch` to block — or `PeerClosed` if the inbox is empty and the peer has closed. On success writes the 4096-byte message to `*msg`, installs any transferred handles into the caller's table (their values written to `handles[0..*count]` and the in-message `handles[]`), and writes the count to `*count`. The handles are installed whether or not the caller asked for them, so a receiver closes every one it does not keep: userspace receives through `libkern::channel_recv`, whose `Received` does (`ipc-message-format.md`). (Syscall number `14`.)

### Kernel Objects

```rust
fn sys_timer_create(flags: TimerFlags) -> isize
```
Creates a new `Timer` kernel object (unarmed). Returns a handle carrying `WAIT | DUPLICATE | INSPECT | TRANSFER`. `flags` must be a valid `TimerFlags` (none defined yet → must be 0). The timer brings its own place among the kernel's deadlines, so arming it never fails and holding many fails no one else's: `OutOfMemory` here if that place cannot be made. (Syscall number `8`; implemented in the wait-queues slice.)

```rust
fn sys_timer_set(timer: RawHandle, deadline_ns: u64, interval_ns: u64) -> isize
```
Programs the timer to fire at `deadline_ns` (**absolute** monotonic ns; `0` disarms) and re-fire every `interval_ns` thereafter. `interval_ns` of `0` is one-shot. **A one-shot timer reads signaled from its deadline until it is set again**, so a `sys_wait` that arrives after the tick still returns at once; a periodic one is signaled at each fire, to the threads then waiting. Returns `0`. (Syscall number `9`; implemented in the wait-queues slice. Deadlines resolve on the periodic scheduler tick, ~10 ms granularity.)

```rust
fn sys_notif_recv(queue: RawHandle, out: UserMutPtr<Notification>) -> isize
```
Receives one notification from the queue (a `NotificationChannel` handle). Returns `0` and writes the 64-byte `Notification` to `*out` on success; returns `WouldBlock` if the queue is empty. A pending overflow surfaces as a synthetic `NotificationsDropped { count }` before further entries. Gated by handle ownership (no special right; `WAIT` gates *blocking* on the channel via `sys_wait`). (Syscall number `11`; implemented in the notifications slice.)

```rust
fn sys_clock_read(clock: ClockId, out: UserMutPtr<u64>) -> isize
```
Reads the current value of the specified clock (Monotonic, Realtime, ProcessCpu, ThreadCpu) in nanoseconds. Writes to `*out`. Returns `0`. (Syscall number `7`.)

**`Monotonic` and `Realtime` are serviced**; `ProcessCpu` and `ThreadCpu` return `Unsupported`, since the per-CPU clocks need scheduler CPU accounting (`TODO(sched-acct)`). `Realtime` is the monotonic counter plus an offset anchored from the RTC at boot (2026-07-24), and returns `Unsupported` on a machine whose RTC could not be read, until something sets it. The selector and the `out` pointer are validated before any clock is read, so an unknown `ClockId` returns `InvalidArgument` and an unsupported clock returns `Unsupported` without touching `*out`. (This paragraph said `Monotonic` only until 2026-09-29.)

**No syscall sets the clock.** The **clock node**
does: a char node `init` holds from boot and moves on to the view broker, written with
**eight bytes**, little-endian nanoseconds since the Unix epoch, by `sys_io_submit`
([`io-operation.md`](io-operation.md) § *The clock node*). `sys_clock_read` is unchanged.

```rust
fn sys_device_map_mmio(
    device:     RawHandle,
    region_idx: u32,
    flags:      MmioFlags,
) -> isize
```
Returns a `MemoryObject` handle for the MMIO region indexed by `region_idx` in the device's resource descriptor (see [`device-node.md`](device-node.md)). Requires appropriate rights on `device`. Subsequent `sys_memory_map` on the returned object installs MMIO PTEs. **Deferred** — this is the *userspace*-driver path; Phase 2's Tier 1 drivers map their BARs in kernel space directly, so the syscall is unimplemented until userspace drivers + IOMMU land (`deferred-decisions.md`).

### Power

There is no power syscall. **The machine is stopped by a write to the power node**
([`power.md`](../architecture/power.md)): one char `DeviceNode`, made by the kernel at boot and
handed to `init` in `rdx`, bound in no namespace, with `WRITE` and `INSPECT` and neither
`DUPLICATE` nor `TRANSFER`. `init` submits a one-byte `Write` of `POWER_HALT` (`0`) or
`POWER_REBOOT` (`1`) with `sys_io_submit` ([`io-operation.md`](io-operation.md) § *Device classes*).

**That write is the one `sys_io_submit` that may wait inside the call, and it returns only to
refuse.** It acts before any `PendingOperation` is made: it flushes every disk, stops every
processor and halts or resets the machine. A machine that is stopping has nothing to hand a
`PendingOperation` to, and one that cannot stop for want of memory is the worse outcome. Any other
length or byte is refused `InvalidArgument`, synchronously, with no `PendingOperation` made.

### High-Throughput Ring (additive optimization)

**Not built, and neither call has a number**: every operation goes through `sys_io_submit` today.
The ring is designed as an addition beside it ([`why-async-syscalls.md`](../rationale/why-async-syscalls.md)).

```rust
fn sys_ring_create(sq_depth: u32, cq_depth: u32, flags: RingFlags) -> isize
```
Creates an `IoRing` with the specified submission and completion queue depths. Returns a handle. The ring's shared-memory mappings are obtained via subsequent `sys_memory_map` calls on the handle.

```rust
fn sys_ring_notify(
    ring:         RawHandle,
    to_submit:    u32,
    min_complete: u32,
    deadline:     u64,
) -> isize
```
Notifies the kernel that `to_submit` new entries are in the ring's submission queue, and waits for at least `min_complete` completions. With `RING_KERNEL_POLL` set on the ring, this syscall is unnecessary in the steady state.

## Argument types

Argument types referenced above are defined in `libkern`:

- `RawHandle`: `#[repr(transparent)] pub struct RawHandle(u64);`
- `Rights`: a bitflags type, see [handle-encoding.md](handle-encoding.md)
- `IoResult`: `#[repr(C)]` 16-byte record, 8-aligned, no padding: `handle: u64` (offset 0, the signaled handle), `status: i32` (offset 8, `0` = ready, negative = a `KError`), `reserved: u32` (offset 12, zeroed). Defined in `kernel/src/libkern/io_result.rs`. **Part of the ABI version hash** (`abi-version-hash.md` § "IoOp and IoResult layouts").
- `TimerFlags`: `#[repr(transparent)]` bitflags over `u64`; no flags defined yet (must be 0). Defined in `kernel/src/libkern/timer_flags.rs`.
- `IoOp`, `IoOpcode`: `#[repr(C)]` / `#[repr(u32)]`, see [io-operation.md](io-operation.md); an ABI-version-hash input.
- `SpawnArgs`, `ThreadArgs`, `IpcMsg`, `Notification`: see relevant spec documents ([ThreadArgs](thread-args.md))
- `ClockId`: `#[repr(u32)]` enum, `Monotonic = 0`, `Realtime = 1`, `ProcessCpu = 2`, `ThreadCpu = 3`; defined in `kernel/src/libkern/clock.rs`
- `Disposition`, `SendMode`, `MemFlags`: small `#[repr(u32)]` or bitflag enums; values stable, definitions in `libkern`. `MmioFlags` and `RingFlags` come with their calls, which are not built. (`sys_exception_resume` currently takes the disposition as a raw `u64` — `0` Resume / `2` Terminate — pending the full `Disposition` enum in Phase 2.)

<a id="registervalues"></a>
- `RegisterValues`: `#[repr(C)]` snapshot a faulted thread's registers are read into by `sys_thread_get_registers`. On x86_64: 18 `u64`s = the 16 GPRs in the order `rax, rbx, rcx, rdx, rsi, rdi, rbp, rsp, r8..r15` (offsets 0–120), then `rip` (offset 128) and `rflags` (offset 136); 144 bytes, 8-aligned. aarch64 will define its own ordering when that arch lands. **This is a per-architecture type** — it lives behind the arch boundary in `kernel/src/arch/<arch>/registers.rs` (exposed neutrally as `crate::arch::RegisterValues`, decoded by the arch's fault path and copied into the `Thread` as it suspends), not in `libkern`, because the register set itself is arch-specific. **An ABI-version-hash input** (a cross-boundary layout, like `SpawnArgs` / `ThreadArgs`); its hashed layout is the active architecture's.

## Stability

Syscall numbers, names, and signatures are pre-stabilization until v1.0. Until then:

- Source code in `userspace/libkern/src/` is the canonical syscall table
- This document tracks the canonical table; if the two disagree, the source wins and this document is updated

After v1.0, syscall numbers and the existing signatures become a stability commitment. New syscalls may be added (with new numbers); existing ones may not be modified incompatibly.

## Where to read more

- [Handle encoding](handle-encoding.md)
- [IPC message format](ipc-message-format.md)
- [Notification format](notification-format.md)
- [IoOp](io-operation.md) / [IRP layout](irp-layout.md) / [DeviceNode](device-node.md)
- [Error codes](../reference/error-codes.md) — the `KError` catalogue (`kernel/src/syscall/error.rs` is the canonical source)
- [Process spawn args](process-spawn-args.md)
- [Why async-first syscalls](../rationale/why-async-syscalls.md)
