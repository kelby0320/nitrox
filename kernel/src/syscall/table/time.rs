//! The clocks and timers.

use super::*;

/// `sys_clock_read(clock, out)` — write the selected clock's value, in nanoseconds, to the user
/// `u64` at `out`. Returns 0.
///
/// `Realtime` is serviced once anchored from the RTC at boot ([`crate::clock`]) or set, else
/// `Unsupported`. Reading time-of-day is deliberately **ambient**; *setting* it is a write to the
/// clock node.
///
/// TODO(sched-acct): `ProcessCpu`/`ThreadCpu` need per-thread CPU accounting from the
/// scheduler tick (none yet). See docs/planning/implementation-plan.md.
pub(super) fn sys_clock_read(clock: u64, out: u64) -> SysResult {
    let id = u32::try_from(clock).ok().and_then(ClockId::from_u32).ok_or(KError::InvalidArgument)?;
    let uptr = UserMutPtr::<u64>::new(out).map_err(from_user_access)?;
    let ns = match id {
        ClockId::Monotonic => Timer::read_ns(),
        // Never negative: the RTC anchor is validated as a 21st-century date.
        ClockId::Realtime => crate::clock::realtime_ns().ok_or(KError::Unsupported)? as u64,
        ClockId::ProcessCpu | ClockId::ThreadCpu => {
            return Err(KError::Unsupported);
        }
    };
    copy_to_user(uptr, &ns).map_err(from_user_access)?;
    Ok(0)
}

/// `sys_timer_create(flags)` — create an unarmed `Timer`; `flags` must be 0.
pub(super) fn sys_timer_create(flags: u64) -> SysResult {
    if TimerFlags::from_bits(flags).is_none() {
        return Err(KError::InvalidArgument);
    }
    let obj = TimerObject::try_new().map_err(|_| KError::OutOfMemory)?;
    let pid = crate::sched::current_owner_pid();
    Ok(install(pid, obj.erase(), timer_rights())?.bits() as isize)
}

/// `sys_timer_set(timer, deadline_ns, interval_ns)` — arm `timer` to fire at the absolute
/// monotonic deadline `deadline_ns` (`0` disarms), re-arming every `interval_ns` (`0` =
/// one-shot). Returns 0. Needs only handle ownership: `WAIT` gates `sys_wait`, not arming.
pub(super) fn sys_timer_set(timer_h: u64, deadline_ns: u64, interval_ns: u64) -> SysResult {
    let pid = crate::sched::current_owner_pid();
    let ok = lookup_as::<TimerObject>(timer_h, pid, Rights::empty())?;
    crate::sched::timer_arm(&ok, deadline_ns, interval_ns).map_err(|()| KError::OutOfMemory)?;
    Ok(0)
}
