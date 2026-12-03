//! The thread syscalls: one made, ended, and acted on while suspended on a fault.

use super::*;
use crate::arch::RegisterValues;
use crate::arch::tls::TlsBase;

/// `sys_thread_exit(status)` — terminate the **calling thread**; `ChildExited` fires only for
/// the last. Never returns.
pub(super) fn sys_thread_exit(status: i32) -> ! {
    crate::sched::exit_thread(ExitStatus { kind: ExitKind::Normal as u32, code: status })
}

/// `sys_thread_create(args)` — start another thread in the **calling process** and return a
/// `Thread` handle (`SIGNAL | TERMINATE | INSPECT | DUPLICATE | WAIT`) to it, which `sys_wait` finds
/// signaled once the thread has ended. The new thread begins at
/// `args.entry` (ring 3) with `rsp = args.user_sp` and `rcx = args.arg0`; the caller owns the
/// user stack. `entry` and `user_sp` must be non-null user-half addresses; that they are
/// *mapped* is the caller's responsibility (an unmapped one faults the new thread, which is
/// then contained by suspend/terminate).
///
/// The supervisor primitive behind exception handling.
pub(super) fn sys_thread_create(args_ptr: u64) -> SysResult {
    let aptr = UserPtr::<ThreadArgs>::new(args_ptr).map_err(from_user_access)?;
    let args = copy_from_user(aptr).map_err(from_user_access)?;
    if args._reserved != [0u8; 36] {
        return Err(KError::InvalidArgument);
    }
    if args.entry == 0 || args.user_sp == 0 {
        return Err(KError::InvalidArgument);
    }
    UserPtr::<u8>::new(args.entry).map_err(|_| KError::InvalidArgument)?;
    UserPtr::<u8>::new(args.user_sp).map_err(|_| KError::InvalidArgument)?;

    use crate::libkern::thread::{THREAD_CLASS_REALTIME, THREAD_CLASS_TIMESHARED};
    use crate::object::thread::SchedClass;
    // Only `RealTime` is gated: renicing or pinning your own thread is not privileged.
    let class = match args.class {
        THREAD_CLASS_TIMESHARED => SchedClass::TimeShared,
        THREAD_CLASS_REALTIME => {
            require_syscap(crate::libkern::SysCaps::REAL_TIME)?;
            if args.rt_priority > 99 {
                return Err(KError::InvalidArgument);
            }
            SchedClass::RealTime
        }
        _ => return Err(KError::InvalidArgument),
    };
    if args.nice < -20 || args.nice > 19 {
        return Err(KError::InvalidArgument);
    }
    // TODO(thread-affinity): a thread's CPUs are set here, and nothing changes them after.
    let cpu_mask = if args.cpu_affinity == 0 {
        u8::MAX
    } else {
        let valid = ((1u16 << crate::arch::MAX_CPUS) - 1) as u8;
        let m = args.cpu_affinity & valid;
        if m == 0 {
            return Err(KError::InvalidArgument);
        }
        m
    };

    let proc = crate::sched::current_process().ok_or(KError::InvalidArgument)?;
    let pid = crate::sched::current_owner_pid();

    let th = crate::sched::make_user_sched(
        proc,
        args.entry,
        args.user_sp,
        [0, 0, 0, args.arg0],
        class,
        args.rt_priority,
        args.nice,
        cpu_mask,
    )
    .map_err(|_| KError::OutOfMemory)?;

    // Its handle before it runs: nothing may fail once it does, or a retry would start another.
    let mut installed = installing::<1>(pid);
    let rights = Rights::from_bits_truncate(crate::libkern::thread::THREAD_RIGHTS);
    let h = installed.install(th.clone().erase(), rights).map_err(refused)?;
    crate::sched::start_user(th).map_err(|_| KError::OutOfMemory)?;
    installed.commit();
    Ok(h.bits() as isize)
}

/// `sys_thread_get_registers(thread, out)` — write the user registers of a **suspended**
/// (faulted) thread into the [`RegisterValues`] at `out`. Needs `SIGNAL`; a thread not
/// suspended on a fault is `InvalidArgument`.
pub(super) fn sys_thread_get_registers(thread_h: u64, out_ptr: u64) -> SysResult {
    let uptr = UserMutPtr::<RegisterValues>::new(out_ptr).map_err(from_user_access)?;

    let pid = crate::sched::current_owner_pid();
    let ok = lookup_as::<crate::object::Thread>(thread_h, pid, Rights::SIGNAL)?;

    let regs = crate::sched::suspended_registers(&ok).ok_or(KError::InvalidArgument)?;
    copy_to_user(uptr, &regs).map_err(from_user_access)?;
    Ok(0)
}

/// `sys_exception_resume(thread, disposition, code)` — act on a thread suspended on a fault.
/// `disposition` is `0` = **Resume** (re-enter the faulting instruction; without fixing the
/// cause it re-faults) or `2` = **Terminate** (exit the thread with `code`); other values are
/// `Unsupported`. Needs `SIGNAL` on a `Thread` handle; a thread not suspended is
/// `InvalidArgument`. Returns `0`.
pub(super) fn sys_exception_resume(thread_h: u64, disposition: u64, code: u64) -> SysResult {
    let tag = match disposition {
        0 => 0u8,
        2 => 2u8,
        _ => return Err(KError::Unsupported),
    };

    let pid = crate::sched::current_owner_pid();
    let ok = lookup_as::<crate::object::Thread>(thread_h, pid, Rights::SIGNAL)?;
    if !crate::sched::resume_suspended(&ok, tag, code as i32) {
        return Err(KError::InvalidArgument);
    }
    Ok(0)
}

/// `sys_thread_set_tls(base)` — set the **calling thread's** TLS base, 0 until it does. A base at or
/// past `USER_VIRT_END` is `InvalidArgument`. Returns `0`.
pub(super) fn sys_thread_set_tls(base: u64) -> SysResult {
    let base = TlsBase::new(base).ok_or(KError::InvalidArgument)?;
    crate::sched::set_tls_base(base);
    Ok(0)
}

/// `sys_thread_yield()` — give the calling thread's CPU to the next thread ready on it, round-robin,
/// and run again in its turn; at once if none is. Returns `0`.
pub(super) fn sys_thread_yield() -> SysResult {
    crate::sched::yield_now();
    Ok(0)
}
