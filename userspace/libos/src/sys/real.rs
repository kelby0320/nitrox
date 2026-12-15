//! The calls themselves: each a `syscallN` with the arguments its types say.

use core::sync::atomic::AtomicU32;

use libkern::{
    HandleInfo, IPC_HANDLE_MAX, IoOp, IoResult, IpcMsg, Notification, NsEntry, RegisterValues, SpawnArgs, ThreadArgs,
    syscall0, syscall1, syscall2, syscall3, syscall4, syscall5, syscall6,
};

use super::Resolve;

pub(super) fn wait_exact(handles: &[u64], results: &mut [IoResult], deadline: u64) -> i64 {
    let count = handles.len().min(results.len());
    // SAFETY: the kernel reads `count` handles and writes at most `count` results, and both
    // slices hold at least that many.
    unsafe { syscall4(libkern::SYS_WAIT, handles.as_ptr() as u64, count as u64, results.as_mut_ptr() as u64, deadline) }
}

/// `sys_wait` on `word` alone, while it holds `expected`.
pub fn wait_word(word: &AtomicU32, expected: u32, deadline: u64) -> i64 {
    // SAFETY: no handles and no results; the kernel only reads `word`, a live, aligned word.
    unsafe { syscall6(libkern::SYS_WAIT, 0, 0, 0, deadline, word.as_ptr() as u64, expected as u64) }
}

/// `sys_wake(word, count)`.
pub fn wake(word: &AtomicU32, count: u64) -> i64 {
    // SAFETY: the kernel reads nothing at `word`.
    unsafe { syscall2(libkern::SYS_WAKE, word.as_ptr() as u64, count) }
}

/// `sys_io_submit` — never blocks; returns a `PendingOperation` handle or an error.
pub fn io_submit(resource: u64, op: &IoOp) -> i64 {
    // SAFETY: `op` is a live `IoOp`, which the kernel copies in.
    unsafe { syscall2(libkern::SYS_IO_SUBMIT, resource, op as *const IoOp as u64) }
}

/// `sys_clock_read` into `out`, which is written only on success.
pub fn clock_read(clock: u64, out: &mut u64) -> i64 {
    // SAFETY: `out` is a live `u64`, which the kernel writes.
    unsafe { syscall2(libkern::SYS_CLOCK_READ, clock, out as *mut u64 as u64) }
}

/// `sys_handle_close(h)` — release the caller's reference to a handle.
pub fn handle_close(h: u64) {
    // SAFETY: a register-only call; closing names no memory.
    unsafe { syscall1(libkern::SYS_HANDLE_CLOSE, h) };
}

/// `sys_handle_restrict(h, mask)` — intersect a handle's rights with `mask` in place.
pub fn handle_restrict(h: u64, mask: u64) -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall2(libkern::SYS_HANDLE_RESTRICT, h, mask) }
}

/// `sys_handle_watch(h, key)` — `KIND_READY` with `key` at `h`'s next signal.
pub fn handle_watch(h: u64, key: u64) -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall2(libkern::SYS_HANDLE_WATCH, h, key) }
}

/// `sys_handle_duplicate(h, rights)` — a second handle to `h`'s object, with at most `rights`.
pub fn handle_duplicate(h: u64, rights: u64) -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall2(libkern::SYS_HANDLE_DUPLICATE, h, rights) }
}

/// `sys_handle_stat(h)` into `out`.
pub fn handle_stat(h: u64, out: &mut HandleInfo) -> i64 {
    // SAFETY: `out` is a live `HandleInfo`, the layout the kernel writes, which `abi.rs` asserts.
    unsafe { syscall2(libkern::SYS_HANDLE_STAT, h, out as *mut HandleInfo as u64) }
}

/// `sys_memory_create(size)` — an anonymous `MemoryObject`; returns a handle.
pub fn memory_create(size: u64) -> i64 {
    // SAFETY: a register-only call; `flags = 0`.
    unsafe { syscall2(libkern::SYS_MEMORY_CREATE, size, 0) }
}

/// `sys_memory_map` — returns the base address (`hint = 0` lets the kernel choose).
pub fn memory_map(h: u64, hint: u64, size: u64, rights: u64, offset: u64) -> i64 {
    // SAFETY: a register-only call; the kernel places the mapping where nothing is mapped.
    unsafe { syscall5(libkern::SYS_MEMORY_MAP, h, hint, size, rights, offset) }
}

/// `sys_memory_unmap(addr, size)` — unmap the region covering `addr`.
/// # Safety
/// Nothing still uses that mapping.
pub unsafe fn memory_unmap(addr: u64, size: u64) -> i64 {
    // SAFETY: forwarded from this fn's contract.
    unsafe { syscall2(libkern::SYS_MEMORY_UNMAP, addr, size) }
}

/// `sys_notif_recv` — writes a `Notification` to `out`; `WouldBlock` if empty.
pub fn notif_recv(queue: u64, out: &mut Notification) -> i64 {
    // SAFETY: `out` is a live `Notification`, which the kernel writes whole or not at all.
    unsafe { syscall2(libkern::SYS_NOTIF_RECV, queue, out as *mut Notification as u64) }
}

/// `sys_channel_create(depth)` — the two endpoints into `ends`.
pub fn channel_create(depth: u64, ends: &mut [u64; 2]) -> i64 {
    let (a, b) = ends.split_at_mut(1);
    // SAFETY: two live `u64`s, which the kernel writes.
    unsafe { syscall4(libkern::SYS_CHANNEL_CREATE, a.as_mut_ptr() as u64, b.as_mut_ptr() as u64, depth, 0) }
}

/// `sys_channel_send` of `msg` and `handles`, in `mode`, by `deadline` for a bounded one.
pub fn channel_send(ch: u64, msg: &IpcMsg, handles: &[u64], mode: u64, deadline: u64) -> i64 {
    // SAFETY: the kernel reads one message from `msg` and `handles.len()` handles.
    unsafe {
        syscall6(
            libkern::SYS_CHANNEL_SEND,
            ch,
            msg as *const IpcMsg as u64,
            handles.as_ptr() as u64,
            handles.len() as u64,
            mode,
            deadline,
        )
    }
}

/// `sys_channel_recv` into `msg`, the handles the message brought into `handles`, the first
/// `*count` of them. Through `libkern`'s receive, the one place allowed to make it.
pub fn channel_recv(ch: u64, msg: &mut IpcMsg, handles: &mut [u64; IPC_HANDLE_MAX], count: &mut usize) -> i64 {
    // SAFETY: `msg` is a unique reference to a whole message, and an `IpcMsg` is its 4096 bytes.
    match unsafe { libkern::channel_recv_raw(ch, msg as *mut IpcMsg as *mut [u8; libkern::IPC_MSG_SIZE]) } {
        Ok(mut got) => {
            *count = got.count();
            *handles = got.take_all();
            0
        }
        Err(e) => e,
    }
}

/// `sys_ns_create(from)` — a new namespace, empty for `0`, else holding a copy of `from`'s bindings.
pub fn ns_create(from: u64) -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall1(libkern::SYS_NS_CREATE, from) }
}

/// `sys_ns_lookup` — a `PendingOperation` for `path` in `ns`, doing what `op` says there: its
/// completion carries a handle, or a flush's or a held's count.
pub fn ns_lookup(ns: u64, path: &[u8], rights: u64, op: Resolve<'_>) -> i64 {
    let op = op.op();
    let at = op.as_ref().map_or(0, |o| o as *const libkern::ResolveOp as u64);
    // SAFETY: `path`, the `ResolveOp` or null, and the destination a rename's points at are live
    // buffers of their lengths, which the kernel copies in.
    unsafe { syscall5(libkern::SYS_NS_LOOKUP, ns, path.as_ptr() as u64, path.len() as u64, rights, at) }
}

/// `sys_ns_bind` of `resource` at `path`, scoped to the server's `base` when that is not empty.
pub fn ns_bind(ns: u64, path: &[u8], resource: u64, base: &[u8]) -> i64 {
    // SAFETY: `path` and `base` are live buffers of their lengths, which the kernel copies in.
    unsafe {
        syscall6(
            libkern::SYS_NS_BIND,
            ns,
            path.as_ptr() as u64,
            path.len() as u64,
            resource,
            base.as_ptr() as u64,
            base.len() as u64,
        )
    }
}

/// `sys_ns_unbind` — remove the binding at `path`.
pub fn ns_unbind(ns: u64, path: &[u8]) -> i64 {
    // SAFETY: `path` is a live buffer of its length, which the kernel copies in.
    unsafe { syscall3(libkern::SYS_NS_UNBIND, ns, path.as_ptr() as u64, path.len() as u64) }
}

/// `sys_ns_enumerate` — writes the bindings from `index` into `out`: how many, `0` past the end.
pub fn ns_enumerate(ns: u64, index: u64, out: &mut [NsEntry]) -> i64 {
    // SAFETY: `out` is a live array of `out.len()` entries, which the kernel writes in place.
    unsafe { syscall4(libkern::SYS_NS_ENUMERATE, ns, index, out.as_mut_ptr() as u64, out.len() as u64) }
}

/// `sys_process_spawn(&args)` — spawn a child process; returns a `Process` handle.
pub fn process_spawn(args: &SpawnArgs) -> i64 {
    // SAFETY: `args` is a live `SpawnArgs`; the kernel copies it in.
    unsafe { syscall1(libkern::SYS_PROCESS_SPAWN, args as *const SpawnArgs as u64) }
}

/// `sys_process_terminate(process)` — ask it to exit.
pub fn process_terminate(process: u64) -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall1(libkern::SYS_PROCESS_TERMINATE, process) }
}

/// `sys_process_exit(status)`.
pub fn process_exit(status: i32) -> ! {
    libkern::exit(status as i64)
}

/// `sys_process_exit(code, Crashed)`.
pub fn process_crash(code: i32) -> ! {
    libkern::crash(code)
}

/// `sys_thread_create(&args)` — start a thread in this process; returns a `Thread` handle.
/// # Safety
/// As [`crate::thread_create`].
pub unsafe fn thread_create(args: &ThreadArgs) -> i64 {
    // SAFETY: forwarded from this fn's contract; the kernel copies `args` in.
    unsafe { syscall1(libkern::SYS_THREAD_CREATE, args as *const ThreadArgs as u64) }
}

/// `sys_thread_exit(status)` — end the calling thread.
pub fn thread_exit(status: i32) -> ! {
    libkern::thread_exit(status as i64)
}

/// `sys_memory_unmap(addr, len)` then `sys_thread_exit(status)`, touching no memory between them.
/// # Safety
/// Nothing uses the mapping at `addr` once this is called, the calling thread included.
pub unsafe fn thread_exit_unmapping(addr: u64, len: u64, status: i32) -> ! {
    // SAFETY: forwarded from this fn's contract.
    unsafe { libkern::thread_exit_unmapping(addr, len, status as i64) }
}

/// `sys_thread_get_registers(thread, out)` — the registers a thread suspended on a fault stopped with.
pub fn thread_get_registers(thread: u64, out: &mut RegisterValues) -> i64 {
    // SAFETY: `out` is a live `RegisterValues`, which the kernel writes.
    unsafe { syscall2(libkern::SYS_THREAD_GET_REGISTERS, thread, out as *mut RegisterValues as u64) }
}

/// `sys_exception_resume(thread, disposition, code)` — go on with a thread suspended on a fault.
pub fn exception_resume(thread: u64, disposition: u64, code: u64) -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall3(libkern::SYS_EXCEPTION_RESUME, thread, disposition, code) }
}

/// `sys_thread_set_tls(base)` — set the calling thread's TLS base.
/// # Safety
/// As [`crate::thread::set_tls_base`].
pub unsafe fn thread_set_tls(base: u64) -> i64 {
    // SAFETY: a register-only call, its effect on TLS accesses this fn's contract.
    unsafe { syscall1(libkern::SYS_THREAD_SET_TLS, base) }
}

/// `sys_thread_yield()`.
pub fn thread_yield() -> i64 {
    // SAFETY: a call with no argument, which touches nothing of this process.
    unsafe { syscall0(libkern::SYS_THREAD_YIELD) }
}

/// `sys_timer_create`, with no flags, as none is defined.
pub fn timer_create() -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall1(libkern::SYS_TIMER_CREATE, 0) }
}

/// `sys_timer_set(timer, at, interval)`: `at` an absolute monotonic time, `0` disarming.
pub fn timer_set(timer: u64, at: u64, interval: u64) -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall3(libkern::SYS_TIMER_SET, timer, at, interval) }
}

/// `sys_test_exit(code)`: under the kernel's test harness it ends the run, and returns elsewhere.
pub fn test_exit(code: u64) -> i64 {
    // SAFETY: a register-only call.
    unsafe { syscall1(libkern::SYS_TEST_EXIT, code) }
}

/// `sys_debug_kprint` of `bytes`.
pub fn kprint(bytes: &[u8]) {
    // SAFETY: `bytes` is a live buffer of its length, which the kernel copies.
    unsafe { syscall2(libkern::SYS_DEBUG_KPRINT, bytes.as_ptr() as u64, bytes.len() as u64) };
}
