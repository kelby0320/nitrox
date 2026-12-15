//! `#[repr(C)]` boundary types — the userspace mirror of the kernel ABI structs.
//!
//! Mirrors `kernel/src/libkern/{spawn,thread,notification,ipc,io_result}.rs` and
//! the `HandleInfo` in `kernel/src/libkern/handle.rs`. Each layout carries the
//! same compile-time `offset_of!`/`size_of` asserts the kernel uses.
//!
//! Inline handle arrays use `u64` rather than `RawHandle`, which is `repr(transparent)` over
//! `u64`, so the layout is identical.

use core::mem::{align_of, offset_of, size_of};

/// Maximum initial handles a parent can install in a child at spawn.
pub const SPAWN_MAX_HANDLES: usize = 4;

/// **The largest image spawn takes**, a memory object's largest: a spawner refuses a larger one
/// before it reads it.
pub const SPAWN_IMAGE_MAX: u64 = 16_777_216;

/// The spawn argument block, passed by pointer to `sys_process_spawn`.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct SpawnArgs {
    /// A `MemoryObject` handle holding the program's ELF image (offset 0); needs `MAP_READ`.
    pub image: u64,
    /// Valid entries in `handles`/`rights`; `≤ SPAWN_MAX_HANDLES` (offset 8).
    pub handle_count: u32,
    /// Bit `i` set ⇒ **move** `handles[i]` to the child; clear ⇒ duplicate (offset 12).
    pub move_mask: u32,
    /// Opaque user data handed to the child at entry (in `rcx`) (offset 16).
    pub arg0: u64,
    /// Parent-side handles to install in the child's table (offset 24).
    pub handles: [u64; SPAWN_MAX_HANDLES],
    /// Per-handle rights attenuation bound; installed = `source & rights[i]` (offset 56).
    pub rights: [u64; SPAWN_MAX_HANDLES],
    /// Child's root namespace; `0` ⇒ inherit a LOOKUP-only handle to the parent's
    /// namespace, non-null ⇒ a (restricted) namespace the parent holds (offset 88).
    pub namespace: u64,
    /// Ambient [`SysCaps`](crate::syscaps::SysCaps) to grant the child, raw bits
    /// (offset 96). The kernel installs `parent.syscaps & syscaps` (⊆-parent). `0` ⇒
    /// unprivileged. See `docs/architecture/syscaps.md`.
    pub syscaps: u64,
}

const _: () = assert!(size_of::<SpawnArgs>() == 104);
const _: () = assert!(align_of::<SpawnArgs>() == 8);
const _: () = assert!(offset_of!(SpawnArgs, image) == 0);
const _: () = assert!(offset_of!(SpawnArgs, handle_count) == 8);
const _: () = assert!(offset_of!(SpawnArgs, move_mask) == 12);
const _: () = assert!(offset_of!(SpawnArgs, arg0) == 16);
const _: () = assert!(offset_of!(SpawnArgs, handles) == 24);
const _: () = assert!(offset_of!(SpawnArgs, rights) == 56);
const _: () = assert!(offset_of!(SpawnArgs, namespace) == 88);
const _: () = assert!(offset_of!(SpawnArgs, syscaps) == 96);

/// The argument block `sys_thread_create` reads to start a new thread.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct ThreadArgs {
    /// Ring-3 entry point VA (offset 0).
    pub entry: u64,
    /// Initial user stack pointer VA — the stack top (offset 8).
    pub user_sp: u64,
    /// Opaque bootstrap word, delivered to the thread in `rcx` (offset 16).
    pub arg0: u64,
    /// Scheduling class: `THREAD_CLASS_TIMESHARED` (`0`, default) or
    /// `THREAD_CLASS_REALTIME` (`1`; requires the `REAL_TIME` syscap) (offset 24).
    pub class: u8,
    /// RealTime fixed priority `0..=99`; ignored for TimeShared (offset 25).
    pub rt_priority: u8,
    /// TimeShared `nice` `-20..=19`; ignored for RealTime (offset 26).
    pub nice: i8,
    /// CPU affinity mask; `0` ⇒ no restriction (offset 27).
    pub cpu_affinity: u8,
    /// Reserved; must be zero (offset 28).
    pub _reserved: [u8; 36],
}

/// `ThreadArgs::class` — the default fair/cooperative class (a zeroed block).
pub const THREAD_CLASS_TIMESHARED: u8 = 0;
/// `ThreadArgs::class` — fixed-priority real-time (requires the `REAL_TIME` syscap).
pub const THREAD_CLASS_REALTIME: u8 = 1;

const _: () = assert!(size_of::<ThreadArgs>() == 64);
const _: () = assert!(align_of::<ThreadArgs>() == 8);
const _: () = assert!(offset_of!(ThreadArgs, entry) == 0);
const _: () = assert!(offset_of!(ThreadArgs, user_sp) == 8);
const _: () = assert!(offset_of!(ThreadArgs, arg0) == 16);
const _: () = assert!(offset_of!(ThreadArgs, class) == 24);
const _: () = assert!(offset_of!(ThreadArgs, rt_priority) == 25);
const _: () = assert!(offset_of!(ThreadArgs, nice) == 26);
const _: () = assert!(offset_of!(ThreadArgs, cpu_affinity) == 27);
const _: () = assert!(offset_of!(ThreadArgs, _reserved) == 28);

/// The faulted-register snapshot `sys_thread_get_registers` writes: the 16 GPRs
/// (incl. `rsp`), then `rip` (index 16) and `rflags` (index 17).
#[repr(C, align(8))]
#[derive(Copy, Clone)]
pub struct RegisterValues {
    pub regs: [u64; 18],
}

/// Index of `rip` within [`RegisterValues::regs`].
pub const REG_RIP: usize = 16;

/// Forward-compat fallback: a discriminant the recipient's ABI doesn't know.
pub const KIND_UNKNOWN: u32 = 0x0000;
/// Hardware exception: page fault / access violation.
pub const KIND_SEG_FAULT: u32 = 0x0100;
/// Hardware exception: invalid opcode.
pub const KIND_ILLEGAL_INSN: u32 = 0x0101;
/// Hardware exception: divide error.
pub const KIND_DIVIDE_BY_ZERO: u32 = 0x0102;
/// Hardware exception: stack overflow.
pub const KIND_STACK_OVERFLOW: u32 = 0x0103;
/// Process lifecycle: a child process exited.
pub const KIND_CHILD_EXITED: u32 = 0x0200;
/// Process lifecycle: an IPC peer closed. **Declared and never emitted** — a dead peer
/// is observed by `sys_channel_recv` answering `PeerClosed` instead, which is what lets
/// a supervisor tell its children's exits apart (`TODO(child-exit-attribution)`).
pub const KIND_PEER_CLOSED: u32 = 0x0201;
/// A holder of this process's handle has asked it to exit (§11h). A request: nothing
/// stops a process that ignores it, because there is no forcible kill.
pub const KIND_TERMINATE_REQUESTED: u32 = 0x0202;
/// Resource: a handle this process holds was invalidated.
pub const KIND_HANDLE_INVALIDATED: u32 = 0x0400;
/// Resource: notifications were dropped due to queue overflow (synthetic).
pub const KIND_NOTIFICATIONS_DROPPED: u32 = 0x0401;
/// Resource: a watched handle's object was signalled; its watch's key, a `u64`, at offset 8.
pub const KIND_READY: u32 = 0x0402;

/// `ExitStatus.kind`: voluntary exit; the code is in `code`.
pub const EXIT_NORMAL: u32 = 0;
/// `ExitStatus.kind`: terminated by a supervisor.
pub const EXIT_KILLED: u32 = 1;
/// `ExitStatus.kind`: crashed, on a fault with the exception's kind in `code`, or by aborting with
/// [`CRASH_ABORTED`]. The kinds a process may end itself as are this and [`EXIT_NORMAL`].
pub const EXIT_CRASHED: u32 = 2;
/// `ExitStatus.code` of a crash a program chose itself, aborting, as `std`'s `abort` and its panics
/// do: beside the exception kinds (`0x0100` range) a crash on a fault carries.
pub const CRASH_ABORTED: i32 = 0x01FF;

/// One 64-byte notification record: a `u32` discriminant + a 60-byte LE body.
/// Decode the body by discriminant (`docs/spec/notification-format.md`).
#[repr(C, align(8))]
#[derive(Copy, Clone)]
pub struct Notification {
    /// Discriminant (`KIND_*`) (offset 0).
    pub kind: u32,
    /// Variant body, little-endian, zero-padded (offset 4).
    pub body: [u8; 60],
}

const _: () = assert!(size_of::<Notification>() == 64);
const _: () = assert!(align_of::<Notification>() == 8);
const _: () = assert!(offset_of!(Notification, kind) == 0);
const _: () = assert!(offset_of!(Notification, body) == 4);

impl Notification {
    /// A zeroed notification (a valid out-param for `sys_notif_recv`).
    pub const fn zeroed() -> Self {
        Self { kind: 0, body: [0u8; 60] }
    }
}

/// Total size of an [`IpcMsg`], in bytes — one page on x86_64.
pub const IPC_MSG_SIZE: usize = 4096;
/// Size of the [`IpcMsgHeader`] prefix, in bytes.
pub const IPC_HEADER_SIZE: usize = 24;
/// Maximum transferable handles carried by one message.
pub const IPC_HANDLE_MAX: usize = 8;
/// Bytes of inline payload per message.
pub const IPC_PAYLOAD_SIZE: usize = IPC_MSG_SIZE - IPC_HEADER_SIZE - IPC_HANDLE_MAX * 8;
/// Largest per-direction queue depth `sys_channel_create` will honour; a deeper one is
/// `InvalidArgument`.
pub const IPC_MAX_QUEUE_DEPTH: u32 = 512;

/// Maximum handles one `sys_wait` call may block on — the kernel's `MAX_WAIT_HANDLES`; a larger
/// `count` is `InvalidArgument`. It is the **fan-out limit of a resource server that waits on its
/// clients**, its endpoint plus one slot each; one that watches them waits on its queue instead.
/// The kernel side is a fixed per-thread array, so a wait never allocates under the rank-1
/// scheduler lock.
/// The servers still bounded by it are `TODO(server-fanout)` in `docs/rationale/deferred-decisions.md`.
pub const MAX_WAIT_HANDLES: usize = 32;

/// Set in what `sys_wait` returns, beside the count of handles signaled, where its word ended it: by
/// a wake, or by not holding what was expected.
pub const WAIT_WORD: u64 = 0x1_0000_0000;

/// The expected value for which a test kernel holds a wait's window open (`wait-word-gate`).
pub const WAIT_WORD_WIDENED: u32 = 0x5749_4445;

/// The exit status for which a test kernel holds an ended thread on its CPU (`thread-end-gate`).
pub const THREAD_END_HELD: i32 = 0x4845_4c44;

/// The rights of the `Thread` handle `sys_thread_create` returns: `SIGNAL | TERMINATE | INSPECT |
/// DUPLICATE | WAIT`.
pub const THREAD_RIGHTS: u64 = 0x180d;

/// Bytes one `sys_wait` writes per signaled handle (an `IoResult`).
pub const WAIT_RESULT_SIZE: usize = 24;

/// `SendMode::Block` — block (return a `PendingOperation`) if the ring is full.
pub const SENDMODE_BLOCK: u64 = 0;
/// `SendMode::NoBlock` — fail with `WouldBlock` if the ring is full.
pub const SENDMODE_NOBLOCK: u64 = 1;
/// `SendMode::BlockBounded` — block with a deadline (6th `sys_channel_send` arg).
pub const SENDMODE_BLOCKBOUNDED: u64 = 2;

// --- Service control-channel protocol --------------------------------------
//
// The opcode a supervisor (service-mgr) sends to a service over its per-service
// **control channel**: a userspace convention (not a kernel ABI), the first payload byte of
// an `IpcMsg`. See `docs/architecture/service-manager.md`.

/// Control opcode: shut down gracefully and exit. The service should stop its work
/// and call `sys_process_exit(0)`.
pub const CTRL_OP_SHUTDOWN: u8 = 1;

/// `service-mgr` → `init`, on the **terminal channel**: a critical server did not come up at
/// boot (or none was started), so start the emergency shell. The console is still free then,
/// the critical servers starting before the terminal server. One byte of payload.
pub const TERMINAL_OP_EMERGENCY: u8 = 1;

/// `service-mgr` → `init`, on the terminal channel: every session and service has been asked to
/// stop, so finish the shutdown — `init`'s own mounts, last first, then the power node. Two bytes
/// of payload: this op, then `1` to reboot or `0` to halt.
pub const TERMINAL_OP_FINISH: u8 = 2;

/// The fixed 24-byte IPC message header. `sender_pid`/`timestamp` are stamped by
/// the kernel at send and cannot be forged.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct IpcMsgHeader {
    /// Sending process's PID; set by the kernel (offset 0).
    pub sender_pid: u32,
    /// Valid bytes in `payload[0..payload_len]` (offset 4).
    pub payload_len: u32,
    /// Valid handles in the message's handle array (offset 8).
    pub handle_count: u8,
    /// Padding (offset 9).
    pub _pad1: u8,
    /// The sender's flags, carried to the receiver as sent (offset 10).
    pub flags: u16,
    /// Padding to 8-byte-align `timestamp` (offset 12).
    pub _pad2: [u8; 4],
    /// Monotonic nanoseconds at enqueue; set by the kernel (offset 16).
    pub timestamp: u64,
}

impl IpcMsgHeader {
    /// An all-zero header.
    pub const ZEROED: IpcMsgHeader = IpcMsgHeader {
        sender_pid: 0,
        payload_len: 0,
        handle_count: 0,
        _pad1: 0,
        flags: 0,
        _pad2: [0; 4],
        timestamp: 0,
    };
}

/// One IPC message: header + inline payload + transferable-handle array; exactly
/// one page, `#[repr(C, align(4096))]`.
#[repr(C, align(4096))]
#[derive(Copy, Clone)]
pub struct IpcMsg {
    /// Fixed 24-byte header (offset 0).
    pub header: IpcMsgHeader,
    /// Inline payload bytes (offset 24).
    pub payload: [u8; IPC_PAYLOAD_SIZE],
    /// Transferable handles (offset 4032).
    pub handles: [u64; IPC_HANDLE_MAX],
}

impl IpcMsg {
    /// An all-zero one-page message (a valid send/recv buffer).
    pub const ZEROED: IpcMsg =
        IpcMsg { header: IpcMsgHeader::ZEROED, payload: [0; IPC_PAYLOAD_SIZE], handles: [0; IPC_HANDLE_MAX] };
}

const _: () = assert!(size_of::<IpcMsgHeader>() == IPC_HEADER_SIZE);
const _: () = assert!(align_of::<IpcMsgHeader>() == 8);
const _: () = assert!(offset_of!(IpcMsgHeader, sender_pid) == 0);
const _: () = assert!(offset_of!(IpcMsgHeader, payload_len) == 4);
const _: () = assert!(offset_of!(IpcMsgHeader, handle_count) == 8);
const _: () = assert!(offset_of!(IpcMsgHeader, _pad1) == 9);
const _: () = assert!(offset_of!(IpcMsgHeader, flags) == 10);
const _: () = assert!(offset_of!(IpcMsgHeader, _pad2) == 12);
const _: () = assert!(offset_of!(IpcMsgHeader, timestamp) == 16);
const _: () = assert!(size_of::<IpcMsg>() == IPC_MSG_SIZE);
const _: () = assert!(align_of::<IpcMsg>() == 4096);
const _: () = assert!(offset_of!(IpcMsg, payload) == 24);
const _: () = assert!(offset_of!(IpcMsg, handles) == 4032);

/// `ClockId::Monotonic` — nanoseconds since boot, never decreasing, and never set.
pub const CLOCK_MONOTONIC: u64 = 0;

/// `ClockId::Realtime` — nanoseconds since the Unix epoch (UTC).
///
/// Monotonic plus an offset anchored from the hardware RTC at boot. **A set steps it**,
/// backwards as readily as forwards, so an interval is measured on [`CLOCK_MONOTONIC`]. Returns
/// `Unsupported` on a machine whose RTC could not be read, until it is set.
pub const CLOCK_REALTIME: u64 = 1;

/// A write to the clock node set the clock, and the machine's hardware clock holds it: the next
/// boot anchors to it. The write's `result`, never `0`, a zero-length write's.
pub const CLOCK_SET_KEPT: u64 = 1;
/// A write to the clock node set the clock, but the hardware clock did not take the time — there
/// is none, or it did not read back — so it lasts until the next boot.
pub const CLOCK_SET_THIS_BOOT: u64 = 2;

/// One completion record `sys_wait` writes per signaled handle; 24 bytes.
#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct IoResult {
    /// The signaled handle (offset 0).
    pub handle: u64,
    /// Completion status: `0` = ready/success; negative = `KError` (offset 8).
    pub status: i32,
    /// Reserved; written as `0` (offset 12).
    pub reserved: u32,
    /// Result payload (e.g. a namespace lookup's resolved handle) when
    /// `status == 0`; `0` for edge-style waitables and errors (offset 16).
    pub result: u64,
}

const _: () = assert!(size_of::<IoResult>() == 24);
const _: () = assert!(align_of::<IoResult>() == 8);
const _: () = assert!(offset_of!(IoResult, handle) == 0);
const _: () = assert!(offset_of!(IoResult, status) == 8);
const _: () = assert!(offset_of!(IoResult, reserved) == 12);
const _: () = assert!(offset_of!(IoResult, result) == 16);

// --- sys_io_submit operation descriptor (docs/spec/io-operation.md) ---------

/// `IoOpcode::Read` — device → buffer.
pub const IO_OPCODE_READ: u32 = 0;
/// `IoOpcode::Write` — buffer → device.
pub const IO_OPCODE_WRITE: u32 = 1;
/// `IoOpcode::Flush` — make what has been written to the device durable: its volatile cache
/// written to its medium. No buffer and no range (`buffer`, `buf_offset`, `offset`, `length`
/// all `0`), and needs `WRITE` on the device.
pub const IO_OPCODE_FLUSH: u32 = 2;
/// `IoOpcode::Rescan` — read a disk's partition table again and publish what it says now: the
/// old partitions departed, the new ones arriving. No buffer and no range, as for a flush, and
/// needs `WRITE` on the disk. A partition, and every disk but a USB one, answers `Unsupported`.
pub const IO_OPCODE_RESCAN: u32 = 3;
/// `IoOpcode::Eject` — stop a removable disk's medium; every later request on it is refused
/// `PeerClosed` until it is plugged in again. As for a rescan: no buffer, no range, `WRITE`.
pub const IO_OPCODE_EJECT: u32 = 4;
/// `IoOpcode::Query` — what a device is now, written into the buffer at once: a `Net` node's state
/// record. `READ` on the device, `MAP_WRITE` on the buffer, `offset` `0`.
pub const IO_OPCODE_QUERY: u32 = 5;

/// **`IoOp::flags`: let the window's pages go once the op completes**, written back first if dirty:
/// a file's `Read` or `Write`, and a copy's source too. A hint: they stay while anything uses them.
pub const IO_NOCACHE: u32 = 1 << 0;
/// The end of the user half: an address at or past it is never a program's, nor its TLS base.
pub const USER_VIRT_END: u64 = 0x0000_8000_0000_0000;
/// The most anonymous memory one `sys_memory_map` of no object maps; past it, `TooLarge`.
pub const ANONYMOUS_MAX: u64 = 256 << 20;

/// **The most one `Read` or `Write` of a file moves**, a copy's window.
pub const MAX_USER_COPY_SIZE: u64 = 16 << 20;

/// The `sys_io_submit` operation descriptor — the userspace mirror of the
/// kernel's `IoOp` (`docs/spec/io-operation.md`). 40 bytes, 8-byte aligned.
#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct IoOp {
    /// Operation selector ([`IO_OPCODE_READ`] / [`IO_OPCODE_WRITE`] / [`IO_OPCODE_FLUSH`]) —
    /// offset 0.
    pub opcode: u32,
    /// [`IO_NOCACHE`] on a file's `Read` or `Write`; otherwise 0 — offset 4.
    pub flags: u32,
    /// The data buffer: a `MemoryObject`, or for a copy, the source file — offset 8.
    pub buffer: u64,
    /// Byte offset within `buffer` — offset 16.
    pub buf_offset: u64,
    /// Byte offset within the resource, a device or a file — offset 24.
    pub offset: u64,
    /// Bytes to transfer — offset 32.
    pub length: u64,
}

const _: () = assert!(size_of::<IoOp>() == 40);
const _: () = assert!(align_of::<IoOp>() == 8);
const _: () = assert!(offset_of!(IoOp, opcode) == 0);
const _: () = assert!(offset_of!(IoOp, flags) == 4);
const _: () = assert!(offset_of!(IoOp, buffer) == 8);
const _: () = assert!(offset_of!(IoOp, buf_offset) == 16);
const _: () = assert!(offset_of!(IoOp, offset) == 24);
const _: () = assert!(offset_of!(IoOp, length) == 32);

/// **What a resolve does beyond resolving**; a field its `code` does not use must be `0`.
#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct ResolveOp {
    /// A `RESOLVE_*` code — offset 0.
    pub code: u32,
    /// A rename's flags — offset 4.
    pub flags: u32,
    /// A size change's size — offset 8.
    pub size: u64,
    /// A rename's destination path — offset 16.
    pub dest_ptr: u64,
    /// Its length — offset 24.
    pub dest_len: u64,
}

const _: () = assert!(size_of::<ResolveOp>() == 32);
const _: () = assert!(align_of::<ResolveOp>() == 8);
const _: () = assert!(offset_of!(ResolveOp, code) == 0);
const _: () = assert!(offset_of!(ResolveOp, flags) == 4);
const _: () = assert!(offset_of!(ResolveOp, size) == 8);
const _: () = assert!(offset_of!(ResolveOp, dest_ptr) == 16);
const _: () = assert!(offset_of!(ResolveOp, dest_len) == 24);

/// Make the file, at least `size` bytes, and resolve it.
pub const RESOLVE_OP_CREATE: u32 = 1;
/// Resolve the file, grown to `size` first if it is shorter.
pub const RESOLVE_OP_GROW: u32 = 2;
/// Resolve the file, shrunk to `size` first if it is longer.
pub const RESOLVE_OP_TRUNCATE: u32 = 3;
/// Rename the path to the destination, on one filesystem.
pub const RESOLVE_OP_RENAME: u32 = 4;
/// Write back every dirty file of the mount the path resolves through: how many it wrote.
pub const RESOLVE_OP_FLUSH: u32 = 5;
/// How many of the mount's files something still holds.
pub const RESOLVE_OP_HELD: u32 = 6;
/// Make the file, which must not exist, at least `size` bytes, and resolve it.
pub const RESOLVE_OP_CREATE_NEW: u32 = 7;

/// The most bytes of a path past a server's binding that the server is shown, a lookup's suffix
/// or a rename's destination.
pub const LOOKUP_SUFFIX_MAX: u32 = 256;

/// Handle metadata written by `sys_handle_stat`; 32 bytes.
#[repr(C)]
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct HandleInfo {
    /// The handle's current rights bitmask (offset 0).
    pub rights: u64,
    /// The referenced object's `KObjectType` discriminant (`as u32`) (offset 8).
    pub object_type: u32,
    /// The handle's generation counter (offset 12).
    pub generation: u32,
    /// The referenced object's byte size for sized resources (a `MemoryObject`'s
    /// page-rounded size, a `FileObject`'s exact file size), else `0` (offset 16).
    pub size: u64,
    /// The id the system knows the object by: a process's pid, a thread's tid; else `0` (offset
    /// 24).
    pub id: u64,
}

const _: () = assert!(size_of::<HandleInfo>() == 32);
const _: () = assert!(align_of::<HandleInfo>() == 8);

/// Longest binding path an [`NsEntry`] carries inline; a longer path is truncated
/// (its true length is still reported in `path_len`).
pub const NS_ENTRY_PATH_MAX: usize = 256;

/// The most bindings one `sys_ns_enumerate` writes.
pub const NS_ENUMERATE_MAX: u64 = 64;

/// [`NsEntry::kind`]: a directly-bound resource handle.
pub const NS_KIND_DIRECT: u32 = 0;
/// [`NsEntry::kind`]: an in-kernel resource server (`/dev/blk`, `/dev/entropy`, …).
pub const NS_KIND_KERNEL: u32 = 1;
/// [`NsEntry::kind`]: a userspace resource server — a **mount** (`/` → fs-server).
pub const NS_KIND_MOUNT: u32 = 2;

/// One namespace binding, written by `sys_ns_enumerate`: its path, target kind (`NS_KIND_*`)
/// and max rights — not a filesystem `readdir`. `16 + NS_ENTRY_PATH_MAX` bytes.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct NsEntry {
    /// The binding path's true byte length (may exceed `NS_ENTRY_PATH_MAX`).
    pub path_len: u32,
    /// One of `NS_KIND_*`.
    pub kind: u32,
    /// The binding's maximum rights (`Rights::bits()`).
    pub rights: u64,
    /// The binding path bytes (`path[..min(path_len, NS_ENTRY_PATH_MAX)]`).
    pub path: [u8; NS_ENTRY_PATH_MAX],
}

const _: () = assert!(size_of::<NsEntry>() == 16 + NS_ENTRY_PATH_MAX);
const _: () = assert!(offset_of!(NsEntry, path_len) == 0);
const _: () = assert!(offset_of!(NsEntry, kind) == 4);
const _: () = assert!(offset_of!(NsEntry, rights) == 8);
const _: () = assert!(offset_of!(NsEntry, path) == 16);
const _: () = assert!(align_of::<NsEntry>() == 8);

impl NsEntry {
    /// An all-zero entry (the kernel fills it).
    pub const fn zeroed() -> Self {
        Self { path_len: 0, kind: 0, rights: 0, path: [0; NS_ENTRY_PATH_MAX] }
    }
}
const _: () = assert!(offset_of!(HandleInfo, rights) == 0);
const _: () = assert!(offset_of!(HandleInfo, object_type) == 8);
const _: () = assert!(offset_of!(HandleInfo, generation) == 12);
const _: () = assert!(offset_of!(HandleInfo, size) == 16);

/// What a block device is, mirroring `kernel/src/libkern/block.rs` byte for byte; read from
/// `/dev/blk/<n>/info`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BlockDeviceInfo {
    /// A [`BlockKind`] discriminant; anything unrecognised is [`BlockKind::Unknown`].
    pub kind: u32,
    /// Bytes per logical block — 512 or 4096.
    pub logical_block_size: u32,
    /// Total addressable logical blocks.
    pub block_count: u64,
    /// Bytes of [`name`](Self::name) that are meaningful.
    pub name_len: u32,
    /// Reserved; zero.
    pub _reserved: u32,
    /// The device's name: a disk's model and serial, a partition's label, a module's path.
    pub name: [u8; MAX_DEVICE_NAME],
}

/// Longest device name served, in bytes. See `kernel/src/libkern/block.rs`.
pub const MAX_DEVICE_NAME: usize = 72;

const _: () = assert!(core::mem::size_of::<BlockDeviceInfo>() == 96);
const _: () = assert!(core::mem::align_of::<BlockDeviceInfo>() == 8);
const _: () = assert!(offset_of!(BlockDeviceInfo, kind) == 0);
const _: () = assert!(offset_of!(BlockDeviceInfo, logical_block_size) == 4);
const _: () = assert!(offset_of!(BlockDeviceInfo, block_count) == 8);
const _: () = assert!(offset_of!(BlockDeviceInfo, name_len) == 16);
const _: () = assert!(offset_of!(BlockDeviceInfo, _reserved) == 20);
const _: () = assert!(offset_of!(BlockDeviceInfo, name) == 24);

impl Default for BlockDeviceInfo {
    fn default() -> Self {
        Self {
            kind: BlockKind::Unknown as u32,
            logical_block_size: 0,
            block_count: 0,
            name_len: 0,
            _reserved: 0,
            name: [0; MAX_DEVICE_NAME],
        }
    }
}

impl BlockDeviceInfo {
    /// What kind of device this is. **An unrecognised discriminant reads as
    /// [`BlockKind::Unknown`]**: a newer kernel's new kind must not be mistaken for a disk.
    pub fn kind(&self) -> BlockKind {
        match self.kind {
            1 => BlockKind::Disk,
            2 => BlockKind::Partition,
            3 => BlockKind::RamDisk,
            _ => BlockKind::Unknown,
        }
    }

    /// The name, as the bytes that are meaningful.
    pub fn name(&self) -> &[u8] {
        &self.name[..(self.name_len as usize).min(MAX_DEVICE_NAME)]
    }

    /// Capacity in bytes — the same number `sys_handle_stat` reports for the device's handle.
    pub fn byte_capacity(&self) -> u64 {
        self.block_count.saturating_mul(self.logical_block_size as u64)
    }

    /// Read one out of the bytes `/dev/blk/<n>/info` maps. `None` if there are too few.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < core::mem::size_of::<Self>() {
            return None;
        }
        let mut info = Self::default();
        let u32_at = |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
        info.kind = u32_at(0);
        info.logical_block_size = u32_at(4);
        info.block_count = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
        info.name_len = u32_at(16).min(MAX_DEVICE_NAME as u32);
        info.name.copy_from_slice(&bytes[24..24 + MAX_DEVICE_NAME]);
        Some(info)
    }
}

/// What kind of block device a node is; mirrors `kernel/src/libkern/block.rs`.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BlockKind {
    /// A driver claimed it but said nothing about what it is.
    #[default]
    Unknown = 0,
    /// A whole disk — the thing a partition table goes on.
    Disk = 1,
    /// One partition of a disk.
    Partition = 2,
    /// Memory published as a disk: a bootloader module.
    RamDisk = 3,
}

impl BlockKind {
    /// A word for a message or a disk list.
    pub const fn name(self) -> &'static str {
        match self {
            BlockKind::Unknown => "unknown",
            BlockKind::Disk => "disk",
            BlockKind::Partition => "partition",
            BlockKind::RamDisk => "ram disk",
        }
    }
}

/// Geometry and pixel layout of the system framebuffer.
///
/// Mirrors `kernel/src/libkern/framebuffer.rs`. Obtained by mapping `/dev/framebuffer/info`,
/// a read-only `MemoryObject` holding exactly one of these; the aperture is `/dev/framebuffer`.
/// `cargo xtask abi-sync-check` does not compare `#[repr(C)]` layouts; the asserts below do.
///
/// **Channel layout is reported, not assumed.** Firmware does not always choose
/// `0x00RRGGBB`; a client that hardcodes it swaps channels on hardware that reports BGR.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FramebufferInfo {
    /// Visible width in pixels.
    pub width: u32,
    /// Visible height in pixels.
    pub height: u32,
    /// Bytes per row. **Not** `width * bytes_per_pixel` — firmware pads rows.
    pub pitch: u64,
    /// Total mappable bytes of the aperture.
    pub byte_len: u64,
    /// Bits per pixel. Only 32 is served.
    pub bits_per_pixel: u16,
    /// Bit offset of the red channel's least significant bit.
    pub red_shift: u8,
    /// Red channel width in bits.
    pub red_size: u8,
    /// Bit offset of the green channel's least significant bit.
    pub green_shift: u8,
    /// Green channel width in bits.
    pub green_size: u8,
    /// Bit offset of the blue channel's least significant bit.
    pub blue_shift: u8,
    /// Blue channel width in bits.
    pub blue_size: u8,
}

const _: () = assert!(core::mem::size_of::<FramebufferInfo>() == 32);
const _: () = assert!(core::mem::align_of::<FramebufferInfo>() == 8);
const _: () = assert!(offset_of!(FramebufferInfo, width) == 0);
const _: () = assert!(offset_of!(FramebufferInfo, height) == 4);
const _: () = assert!(offset_of!(FramebufferInfo, pitch) == 8);
const _: () = assert!(offset_of!(FramebufferInfo, byte_len) == 16);
const _: () = assert!(offset_of!(FramebufferInfo, bits_per_pixel) == 24);
const _: () = assert!(offset_of!(FramebufferInfo, red_shift) == 26);
const _: () = assert!(offset_of!(FramebufferInfo, red_size) == 27);
const _: () = assert!(offset_of!(FramebufferInfo, green_shift) == 28);
const _: () = assert!(offset_of!(FramebufferInfo, green_size) == 29);
const _: () = assert!(offset_of!(FramebufferInfo, blue_shift) == 30);
const _: () = assert!(offset_of!(FramebufferInfo, blue_size) == 31);

impl FramebufferInfo {
    /// Read one from the first 32 bytes of a mapped `/dev/framebuffer/info` object.
    /// `None` if the slice is short, which would otherwise read as a plausible geometry.
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < core::mem::size_of::<Self>() {
            return None;
        }
        let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let u64_at =
            |o: usize| u64::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5], b[o + 6], b[o + 7]]);
        Some(Self {
            width: u32_at(0),
            height: u32_at(4),
            pitch: u64_at(8),
            byte_len: u64_at(16),
            bits_per_pixel: u16::from_le_bytes([b[24], b[25]]),
            red_shift: b[26],
            red_size: b[27],
            green_shift: b[28],
            green_size: b[29],
            blue_shift: b[30],
            blue_size: b[31],
        })
    }
}

// Input events, read from a raw input node (`/dev/input/raw/<n>`): the mirror of
// `kernel/src/libkern/input.rs`. `cargo xtask abi-sync-check` compares the `EV_*`/`KEY_*`/
// `REL_*`/`BTN_*` constants across the boundary.

/// One input event: what happened, on what, when. See the kernel module for the semantics.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct InputEvent {
    /// Event class: [`EV_SYN`], [`EV_KEY`], [`EV_REL`], [`EV_ABS`].
    pub kind: u16,
    /// Code within the class — a keycode, [`REL_X`], [`BTN_LEFT`].
    pub code: u16,
    /// Press/release/repeat for `EV_KEY`; a signed delta for `EV_REL`.
    pub value: i32,
    /// Kernel monotonic time at the interrupt.
    pub time_ns: u64,
}

const _: () = assert!(size_of::<InputEvent>() == 16);
const _: () = assert!(align_of::<InputEvent>() == 8);
const _: () = assert!(offset_of!(InputEvent, kind) == 0);
const _: () = assert!(offset_of!(InputEvent, code) == 2);
const _: () = assert!(offset_of!(InputEvent, value) == 4);
const _: () = assert!(offset_of!(InputEvent, time_ns) == 8);

/// Bytes one [`InputEvent`] occupies on the wire.
pub const INPUT_EVENT_LEN: usize = size_of::<InputEvent>();

/// Group separator.
pub const EV_SYN: u16 = 0x00;
/// A key or button changed state.
pub const EV_KEY: u16 = 0x01;
/// A relative axis moved.
pub const EV_REL: u16 = 0x02;
/// An absolute axis was reported.
pub const EV_ABS: u16 = 0x03;

/// End of a logical event group.
pub const SYN_REPORT: u16 = 0;
/// Events were lost; discard accumulated state and resynchronise.
pub const SYN_DROPPED: u16 = 3;

/// The key came up.
pub const KEY_RELEASE: i32 = 0;
/// The key went down.
pub const KEY_PRESS: i32 = 1;
/// Autorepeat while held.
pub const KEY_REPEAT: i32 = 2;

/// Horizontal motion; positive is right.
pub const REL_X: u16 = 0x00;
/// Vertical motion; positive is **down**.
pub const REL_Y: u16 = 0x01;
/// Wheel detents; positive is **down**, toward the user.
///
/// **The same direction [`REL_Y`] is positive in**, and deliberately *not* Linux's, which is
/// positive-up: the sign convention here is the screen's, so nothing above the driver needs a
/// sign of its own. See `docs/spec/rsproto-input-ops.md`.
pub const REL_WHEEL: u16 = 0x08;

/// Keycodes — `EV_KEY` codes for keyboard keys. Identical to the kernel's table, which
/// takes them from Linux; for `0x01..=0x53` they equal the AT set-1 scancode.
/// Escape. Also the lowest valid keycode: `0` is "no key".
pub const KEY_ESC: u16 = 1;
/// Backspace.
pub const KEY_BACKSPACE: u16 = 14;
/// Tab.
pub const KEY_TAB: u16 = 15;
/// Return/Enter on the main block.
pub const KEY_ENTER: u16 = 28;
/// Left Control.
pub const KEY_LEFTCTRL: u16 = 29;
/// Left Shift.
pub const KEY_LEFTSHIFT: u16 = 42;
/// Right Shift.
pub const KEY_RIGHTSHIFT: u16 = 54;
/// Left Alt.
pub const KEY_LEFTALT: u16 = 56;
/// Space.
pub const KEY_SPACE: u16 = 57;
/// Caps Lock.
pub const KEY_CAPSLOCK: u16 = 58;
/// F1.
pub const KEY_F1: u16 = 59;
/// F10: with Shift, the keyboard's way to a context menu, beside [`KEY_COMPOSE`].
pub const KEY_F10: u16 = 68;
/// Num Lock.
pub const KEY_NUMLOCK: u16 = 69;
/// Scroll Lock.
pub const KEY_SCROLLLOCK: u16 = 70;
/// Keypad `.`/Del — the highest key reachable without an `E0` prefix.
pub const KEY_KPDOT: u16 = 83;
/// Keypad Enter (`E0 1C`).
pub const KEY_KPENTER: u16 = 96;
/// Right Control (`E0 1D`).
pub const KEY_RIGHTCTRL: u16 = 97;
/// Keypad `/` (`E0 35`).
pub const KEY_KPSLASH: u16 = 98;
/// Right Alt / AltGr (`E0 38`).
pub const KEY_RIGHTALT: u16 = 100;
/// Home (`E0 47`).
pub const KEY_HOME: u16 = 102;
/// Cursor up (`E0 48`).
pub const KEY_UP: u16 = 103;
/// Page Up (`E0 49`).
pub const KEY_PAGEUP: u16 = 104;
/// Cursor left (`E0 4B`).
pub const KEY_LEFT: u16 = 105;
/// Cursor right (`E0 4D`).
pub const KEY_RIGHT: u16 = 106;
/// End (`E0 4F`).
pub const KEY_END: u16 = 107;
/// Cursor down (`E0 50`).
pub const KEY_DOWN: u16 = 108;
/// Page Down (`E0 51`).
pub const KEY_PAGEDOWN: u16 = 109;
/// Insert (`E0 52`).
pub const KEY_INSERT: u16 = 110;
/// Delete (`E0 53`).
pub const KEY_DELETE: u16 = 111;
/// (`display-substrate.md` §5a).
pub const KEY_LEFTMETA: u16 = 125;
/// Right Meta (`E0 5C`).
pub const KEY_RIGHTMETA: u16 = 126;
/// Menu / Compose (`E0 5D`).
pub const KEY_COMPOSE: u16 = 127;

/// Primary button.
pub const BTN_LEFT: u16 = 0x110;
/// Secondary button.
pub const BTN_RIGHT: u16 = 0x111;
/// Wheel click.
pub const BTN_MIDDLE: u16 = 0x112;

/// **A keyboard's lights**, the one byte a write to its raw node carries, in HID's order: Num
/// Lock in bit 0. Typed `u16` with the codes above; the byte is their low eight bits.
pub const LIGHT_NUM: u16 = 0x01;
/// Caps Lock's light.
pub const LIGHT_CAPS: u16 = 0x02;
/// Scroll Lock's light, which nothing sets: Scroll Lock is not a lock here.
pub const LIGHT_SCROLL: u16 = 0x04;

impl InputEvent {
    /// Parse from exactly [`INPUT_EVENT_LEN`] little-endian bytes.
    pub fn read(b: &[u8]) -> Option<Self> {
        if b.len() < INPUT_EVENT_LEN {
            return None;
        }
        Some(Self {
            kind: u16::from_le_bytes([b[0], b[1]]),
            code: u16::from_le_bytes([b[2], b[3]]),
            value: i32::from_le_bytes([b[4], b[5], b[6], b[7]]),
            time_ns: u64::from_le_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]),
        })
    }
}
