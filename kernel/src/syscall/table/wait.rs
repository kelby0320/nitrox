//! Waiting, and the notifications a wait is for.

use super::*;

/// `sys_wait(handles, count, results, deadline)` — block until ≥1 of `handles[0..count]`
/// signals or `deadline` (absolute monotonic ns; `0` = poll, `u64::MAX` = no timeout) elapses.
/// Each handle needs `WAIT` and must be a `Timer`, `NotificationChannel`, `IpcChannel`,
/// `PendingOperation` or `InterruptObject` (else `Unsupported`). Writes one [`IoResult`] per
/// signaled handle to `results` and returns the count signaled (≥1), or `TimedOut` /
/// `WouldBlock`. On no handles it sleeps until a finite `deadline` ([`crate::sched::sleep_until`]).
pub(super) fn sys_wait(handles_ptr: u64, count: usize, results_ptr: u64, deadline_ns: u64) -> SysResult {
    if count == 0 {
        return crate::sched::sleep_until(deadline_ns, Timer::read_ns());
    }
    if count > MAX_WAIT_HANDLES {
        return Err(KError::TooLarge);
    }
    let hptr = UserPtr::<u8>::new(handles_ptr).map_err(from_user_access)?;
    let rptr = UserMutPtr::<u8>::new(results_ptr).map_err(from_user_access)?;

    let mut handles = [0u64; MAX_WAIT_HANDLES];
    copy_array_from_user(&mut handles[..count], hptr).map_err(from_user_access)?;

    let pid = crate::sched::current_owner_pid();
    let waitable = |handle: u64| -> Result<ObjectRef, KError> {
        let ok = global::get().lookup(RawHandle(handle), pid, Rights::WAIT).map_err(map_handle_err)?;
        match ok.object.object_type() {
            KObjectType::Timer
            | KObjectType::NotificationChannel
            | KObjectType::IpcChannel
            | KObjectType::PendingOperation
            | KObjectType::InterruptObject => Ok(ok.object),
            _ => Err(KError::Unsupported),
        }
    };
    let mut refs: [Option<ObjectRef>; MAX_WAIT_HANDLES] = core::array::from_fn(|_| None);
    for (r, &h) in refs.iter_mut().zip(&handles[..count]) {
        *r = Some(waitable(h)?);
    }
    let mut waiting = crate::libkern::ArrayVec::<&ObjectRef, MAX_WAIT_HANDLES>::new();
    for r in refs.iter().flatten() {
        let _ = waiting.try_push(r);
    }

    let now = Timer::read_ns();
    let result = crate::sched::wait_on(&waiting[..count], deadline_ns, now);

    match result {
        crate::sched::WaitResult::Signaled(bits) => {
            let mut out = [IoResult::ready(0); MAX_WAIT_HANDLES];
            let mut k = 0usize;
            for i in 0..count {
                if bits[i] {
                    let obj = waiting[i];
                    out[k] = if let Some(po) = obj.downcast_ref::<PendingOperation>() {
                        let (status, result) = read_completion(po, pid);
                        IoResult::completed_with_result(handles[i], status, result)
                    } else {
                        if let Some(irq) = obj.downcast_ref::<crate::object::InterruptObject>() {
                            crate::sched::interrupt_consume(irq);
                        }
                        IoResult::ready(handles[i])
                    };
                    k += 1;
                }
            }
            copy_array_to_user(rptr, &out[..k]).map_err(from_user_access)?;
            Ok(k as isize)
        }
        crate::sched::WaitResult::TimedOut => {
            if deadline_ns == 0 {
                Err(KError::WouldBlock) // poll found nothing ready
            } else {
                Err(KError::TimedOut)
            }
        }
        crate::sched::WaitResult::OutOfMemory => Err(KError::OutOfMemory),
        // Never seen: the thread ends on its way back to ring 3.
        crate::sched::WaitResult::Ended => Err(KError::TimedOut),
    }
}

/// `sys_notif_recv(channel, out)` — copy the oldest notification on `channel` to the 64-byte
/// [`Notification`] at `out`, remove it, return 0. `WouldBlock` if the queue is empty.
///
/// Gated by handle ownership, not a right: `WAIT` gates *blocking* via `sys_wait`.
pub(super) fn sys_notif_recv(channel_h: u64, out: u64) -> SysResult {
    let uptr = UserMutPtr::<Notification>::new(out).map_err(from_user_access)?;
    let pid = crate::sched::current_owner_pid();
    let ok = lookup_as::<NotificationChannel>(channel_h, pid, Rights::empty())?;
    // Copied out after the lock is released (never hold the IrqSpinLock across a user copy).
    let n = crate::sched::notif_try_recv(&ok).ok_or(KError::WouldBlock)?;
    copy_to_user(uptr, &n).map_err(from_user_access)?;
    Ok(0)
}

/// A completed PO's `(status, result)` for `sys_wait`. A lookup's object is installed in the
/// reader's table on its first read, and that handle is every later read's result, or the
/// error a table that could not take it fails the lookup with for good.
pub(super) fn read_completion(po: &PendingOperation, pid: u32) -> (i32, u64) {
    use crate::sched::Completion;
    loop {
        let (obj, rights) = match crate::sched::pending_op_take(po) {
            Completion::Read(status, result) => return (status, result),
            Completion::Installing => continue,
            Completion::Install(obj, rights) => (obj, rights),
        };
        // A refusal's reference is released at the end of the arm, outside `SCHED`.
        let (outcome, _refused) = match global::get().install(pid, obj, rights) {
            Ok(h) => (Ok(h.bits()), None),
            Err((e, obj)) => (Err(map_handle_err(e) as i32), Some(obj)),
        };
        crate::sched::pending_op_installed(po, outcome);
        return outcome.map_or_else(|status| (status, 0), |h| (0, h));
    }
}
