//! The futex `std`'s locks are built on: a wait on a word of this process's memory, and its wakes.

use crate::sync::atomic::Atomic;
use crate::time::Duration;

pub type Futex = Atomic<Primitive>;
pub type Primitive = u32;
pub type SmallFutex = Atomic<SmallPrimitive>;
pub type SmallPrimitive = u32;

/// Wait while `futex` holds `expected`, until it is woken or `timeout` passes: `false` if it passed.
/// A wait the kernel refuses reads as a wake, so the caller looks at the word again.
pub fn futex_wait(futex: &Atomic<u32>, expected: u32, timeout: Option<Duration>) -> bool {
    // A timeout longer than the clock can count is none.
    let deadline = match timeout.and_then(|t| u64::try_from(t.as_nanos()).ok()) {
        None => libos::Deadline::NEVER,
        Some(ns) => match libos::Deadline::after(ns) {
            Ok(deadline) => deadline,
            Err(_) => return false,
        },
    };
    !matches!(libos::word::wait(futex, expected, deadline), Ok(false))
}

/// Wake one thread waiting on `futex`: whether there was one.
pub fn futex_wake(futex: &Atomic<u32>) -> bool {
    libos::word::wake(futex, 1).is_ok_and(|woken| woken > 0)
}

/// Wake every thread waiting on `futex`.
pub fn futex_wake_all(futex: &Atomic<u32>) {
    let _ = libos::word::wake(futex, usize::MAX);
}
