//! Waiting, and the notifications a wait is for.

use super::*;
use crate::libkern::io_result::WAIT_WORD;
use crate::mm::vmm::FaultAccess;
use crate::sched::Word;

/// `sys_wait(handles, count, results, deadline, word, expected)` — block until ≥1 of
/// `handles[0..count]` signals or `deadline` (absolute monotonic ns; `0` = poll, `u64::MAX` = no
/// timeout) elapses, writing an [`IoResult`] per handle signaled and returning how many, or
/// `TimedOut` / `WouldBlock`. Each needs `WAIT`, and a kind a wait takes. On nothing it sleeps
/// ([`crate::sched::sleep_until`]). **With a `word`**, a 4-aligned `u32`, it also ends once `sys_wake`
/// wakes it, or at once if it does not hold `expected` or is unread: [`WAIT_WORD`] beside the count.
pub(super) fn sys_wait(
    handles_ptr: u64,
    count: usize,
    results_ptr: u64,
    deadline_ns: u64,
    word_ptr: u64,
    expected: u64,
) -> SysResult {
    let word = word_waited_on(word_ptr, expected)?;
    if count == 0 && word.is_none() {
        return crate::sched::sleep_until(deadline_ns, Timer::read_ns());
    }
    if count > MAX_WAIT_HANDLES {
        return Err(KError::TooLarge);
    }
    // On no handles the arrays are not looked at.
    let (handles_ptr, results_ptr) = if count == 0 { (0, 0) } else { (handles_ptr, results_ptr) };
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
            | KObjectType::InterruptObject
            | KObjectType::Thread => Ok(ok.object),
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

    let result = match &word {
        Some(word) => wait_on_paged_word(&waiting[..count], word, deadline_ns)?,
        None => crate::sched::wait_on(&waiting[..count], deadline_ns, Timer::read_ns()),
    };

    match result {
        crate::sched::WaitResult::Signaled(fired) => {
            let mut out = [IoResult::ready(0); MAX_WAIT_HANDLES];
            let mut k = 0usize;
            for i in 0..count {
                if fired.objs[i] {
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
            match copy_array_to_user(rptr, &out[..k]) {
                Ok(()) => Ok(k as isize | if fired.word { WAIT_WORD as isize } else { 0 }),
                // A wake counted for this thread is reported, though its handles cannot be.
                Err(_) if fired.word => Ok(WAIT_WORD as isize),
                Err(e) => Err(from_user_access(e)),
            }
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
        crate::sched::WaitResult::WordAbsent => Err(KError::FaultFromUser),
    }
}

/// The word a wait names, none if null, as `expected` then is.
fn word_waited_on(word_ptr: u64, expected: u64) -> Result<Option<Word>, KError> {
    let expected = u32::try_from(expected).map_err(|_| KError::InvalidArgument)?;
    if word_ptr == 0 {
        return if expected == 0 { Ok(None) } else { Err(KError::InvalidArgument) };
    }
    let at = UserPtr::new(word_ptr).map_err(from_user_access)?;
    Ok(Some(Word::new(at, expected)))
}

/// Wait on `word` beside `objs`, paging it in as often as it is not there. **A file's page that only
/// a fill would bring in ends the wait**, unread: the caller's look at its word reads it in.
fn wait_on_paged_word(objs: &[&ObjectRef], word: &Word, deadline_ns: u64) -> Result<crate::sched::WaitResult, KError> {
    use crate::object::process::PageIn;
    use crate::sched::{Fired, WaitResult};
    loop {
        let result = crate::sched::wait_on_word(objs, word, deadline_ns, Timer::read_ns());
        if !matches!(result, WaitResult::WordAbsent) {
            return Ok(result);
        }
        let process = crate::sched::current_process().ok_or(KError::FaultFromUser)?;
        match process.page_in(word.page(), FaultAccess::Read, false) {
            PageIn::Retry => {}
            PageIn::Unread => {
                return Ok(match crate::sched::wait_on(objs, 0, Timer::read_ns()) {
                    WaitResult::Signaled(fired) => WaitResult::Signaled(Fired { word: true, ..fired }),
                    WaitResult::Ended => WaitResult::Ended,
                    _ => WaitResult::Signaled(Fired { objs: [false; MAX_WAIT_HANDLES], word: true }),
                });
            }
            PageIn::Refused => return Err(KError::FaultFromUser),
        }
    }
}

/// `sys_wake(word, count)` — wake up to `count` of the calling process's threads waiting on the
/// 4-aligned `word` in `sys_wait`, the longest waiting first, and return how many. Nothing is read
/// at `word`, which need not be mapped. A null or misaligned word is `InvalidArgument`.
pub(super) fn sys_wake(word_ptr: u64, count: u64) -> SysResult {
    if word_ptr == 0 {
        return Err(KError::InvalidArgument);
    }
    let word = UserPtr::<u32>::new(word_ptr).map_err(from_user_access)?;
    Ok(crate::sched::wake_word(word, count) as isize)
}

/// `sys_handle_watch(handle, key)` — `Ready { key }` to the caller's queue at the handle's next
/// signal, or at once (`docs/spec/syscall-abi.md`). Needs `WAIT`.
pub(super) fn sys_handle_watch(h: u64, key: u64) -> SysResult {
    let pid = crate::sched::current_owner_pid();
    let ok = global::get().lookup(RawHandle(h), pid, Rights::WAIT).map_err(map_handle_err)?;
    let process = crate::sched::current_process().ok_or(KError::KernelError)?;
    let queue = process.notification_channel_ref().ok_or(KError::InvalidArgument)?;
    let object = ok.object.as_ptr();
    let held = || global::get().mark_watched(RawHandle(h), pid, object);
    match crate::sched::watch(&ok.object, RawHandle(h), key, queue, Timer::read_ns(), held) {
        Ok(replaced) => {
            drop(replaced);
            Ok(0)
        }
        Err((e, queue)) => {
            drop(queue);
            Err(e)
        }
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
    #[cfg(feature = "test-harness")]
    if crate::object::notification_channel::test_drop_to_say() {
        crate::kprintln!("readiness: the test kernel dropped a Ready, as it does every 16th");
    }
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
