//! The ends of a program's children: the runtime thread, the notification queue's one reader, keeps
//! each `ChildExited` by its pid, and a `Child` waiting on its own takes it, two waiting on two
//! each getting their own. **The runtime thread has no TLS block**, so this takes no lock that
//! reads one: `std`'s `Mutex` may, as its poisoning asks whether the thread is panicking.

use crate::cell::UnsafeCell;
use crate::sync::atomic::{AtomicU32, Ordering};
use crate::sys::futex::{futex_wait, futex_wake_all};
use crate::sys::sync::Mutex;

/// A child's end: `ExitKind`'s discriminant, and its code.
pub type End = (u32, i32);

struct Ends {
    lock: Mutex,
    /// Ends read and not yet taken.
    ended: UnsafeCell<Vec<(u32, End)>>,
    /// Children let go unwaited, whose ends are thrown away as they come.
    abandoned: UnsafeCell<Vec<u32>>,
}

// SAFETY: both lists are reached only in `with`, under `lock`.
unsafe impl Sync for Ends {}

static ENDS: Ends =
    Ends { lock: Mutex::new(), ended: UnsafeCell::new(Vec::new()), abandoned: UnsafeCell::new(Vec::new()) };

/// Bumped at each end kept, which a waiter waits on.
static KEPT: AtomicU32 = AtomicU32::new(0);

fn with<R>(f: impl FnOnce(&mut Vec<(u32, End)>, &mut Vec<u32>) -> R) -> R {
    ENDS.lock.lock();
    // SAFETY: `lock` is held, so no other borrow of either list is live.
    let r = f(unsafe { &mut *ENDS.ended.get() }, unsafe { &mut *ENDS.abandoned.get() });
    // SAFETY: this thread locked it above.
    unsafe { ENDS.lock.unlock() };
    r
}

/// The runtime thread read child `pid`'s end.
pub fn ended(pid: u32, end: End) {
    let kept = with(|ended, abandoned| match abandoned.iter().position(|&p| p == pid) {
        Some(i) => {
            abandoned.swap_remove(i);
            false
        }
        None => {
            ended.push((pid, end));
            true
        }
    });
    if kept {
        KEPT.fetch_add(1, Ordering::Release);
        futex_wake_all(&KEPT);
    }
}

/// Child `pid`'s end if it has come, taken.
pub fn take(pid: u32) -> Option<End> {
    with(|ended, _| ended.iter().position(|e| e.0 == pid).map(|i| ended.swap_remove(i).1))
}

/// Child `pid`'s end, waited for.
pub fn wait(pid: u32) -> End {
    loop {
        let seen = KEPT.load(Ordering::Acquire);
        if let Some(end) = take(pid) {
            return end;
        }
        futex_wait(&KEPT, seen, None);
    }
}

/// Child `pid` let go unwaited: its end, come or to come, is thrown away.
pub fn abandon(pid: u32) {
    with(|ended, abandoned| match ended.iter().position(|e| e.0 == pid) {
        Some(i) => drop(ended.swap_remove(i)),
        None => abandoned.push(pid),
    });
}
