//! The children a program started and their ends: the runtime thread keeps each `ChildExited` by
//! its pid for the `Child` that waits on it, and each child's handle is kept, so a program asked to
//! stop, or crashing, asks its children to stop too. **The runtime thread must never wait on what a
//! faulted thread can hold**: it takes `std`'s raw lock, as `Mutex` reads TLS, and never allocates,
//! a start reserving its child's entry; no thread allocates while holding the lock.

use libos::{Handle, Only, Process};

use crate::cell::UnsafeCell;
use crate::sync::atomic::{AtomicU32, Ordering};
use crate::sys::futex::{futex_wait, futex_wake_all};
use crate::sys::sync::Mutex;

/// A child's end: `ExitKind`'s discriminant, and its code.
pub type End = (u32, i32);

struct Child {
    pid: u32,
    /// `None` only for one that ended before its start had returned.
    handle: Option<Handle<Process, Only>>,
    end: Option<End>,
    /// Let go unwaited: its end, when it comes, is thrown away.
    abandoned: bool,
}

struct Children {
    list: Vec<Child>,
    /// Entries reserved for children started and not yet listed.
    reserved: usize,
}

struct Table {
    lock: Mutex,
    children: UnsafeCell<Children>,
}

// SAFETY: `children` is reached only in `with`, under `lock`.
unsafe impl Sync for Table {}

static TABLE: Table =
    Table { lock: Mutex::new(), children: UnsafeCell::new(Children { list: Vec::new(), reserved: 0 }) };

/// Bumped at each end kept, which a waiter waits on.
static KEPT: AtomicU32 = AtomicU32::new(0);

fn with<R>(f: impl FnOnce(&mut Children) -> R) -> R {
    TABLE.lock.lock();
    // SAFETY: `lock` is held, so no other borrow of the table is live.
    let r = f(unsafe { &mut *TABLE.children.get() });
    // SAFETY: this thread locked it above.
    unsafe { TABLE.lock.unlock() };
    r
}

impl Children {
    fn at(&self, pid: u32) -> Option<usize> {
        self.list.iter().position(|c| c.pid == pid)
    }

    fn room(&self) -> bool {
        self.list.capacity() > self.list.len() + self.reserved
    }
}

/// Room for one more entry before a child starts, as its end may come before its start returns.
pub fn reserve() {
    loop {
        let short = with(|c| {
            let room = c.room();
            c.reserved += usize::from(room);
            (!room).then(|| (c.list.len() + c.reserved + 1).max(4) * 2)
        });
        let Some(want) = short else { return };
        let mut larger = Vec::with_capacity(want);
        with(|c| {
            if larger.capacity() > c.list.len() + c.reserved {
                larger.append(&mut c.list);
                crate::mem::swap(&mut c.list, &mut larger);
            }
        });
        drop(larger);
    }
}

/// A reserved entry not needed, as its child did not start.
pub fn unreserve() {
    with(|c| c.reserved -= 1);
}

/// Child `pid` started, its handle kept here, in its reserved entry.
pub(crate) fn started(pid: u32, handle: Handle<Process, Only>) {
    with(|c| match c.at(pid) {
        Some(i) => c.list[i].handle = Some(handle),
        None => {
            c.reserved -= 1;
            c.list.push(Child { pid, handle: Some(handle), end: None, abandoned: false });
        }
    })
}

/// The runtime thread read child `pid`'s end. One with no entry ended before its start returned,
/// and takes the entry reserved for it; one not started here has none, and is dropped.
pub fn ended(pid: u32, end: End) {
    let (kept, gone) = with(|c| match c.at(pid) {
        Some(i) if c.list[i].abandoned => (false, Some(c.list.swap_remove(i))),
        Some(i) => {
            c.list[i].end = Some(end);
            (true, None)
        }
        None if c.reserved > 0 => {
            c.reserved -= 1;
            c.list.push(Child { pid, handle: None, end: Some(end), abandoned: false });
            (true, None)
        }
        None => (false, None),
    });
    drop(gone);
    if kept {
        KEPT.fetch_add(1, Ordering::Release);
        futex_wake_all(&KEPT);
    }
}

/// Child `pid`'s end if it has come, taken.
pub fn take(pid: u32) -> Option<End> {
    let taken = with(|c| match c.at(pid) {
        Some(i) if c.list[i].end.is_some() => Some(c.list.swap_remove(i)),
        _ => None,
    });
    taken.and_then(|child| child.end)
}

/// Child `pid`'s end, waited for: for ever if the queue dropped it (`TODO(std-child-end-dropped)`).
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
    let gone = with(|c| match c.at(pid) {
        Some(i) if c.list[i].end.is_some() => Some(c.list.swap_remove(i)),
        Some(i) => {
            c.list[i].abandoned = true;
            None
        }
        None => None,
    });
    drop(gone);
}

/// Ask child `pid` to stop, unless it has ended.
pub(crate) fn stop(pid: u32) -> libos::Result<()> {
    with(|c| match c.at(pid).map(|i| &c.list[i]) {
        Some(Child { end: None, handle: Some(h), .. }) => h.terminate(),
        _ => Ok(()),
    })
}

/// Ask every child still running to stop, when the program is asked to or ends crashed. `wait`
/// false gives up at once if another thread holds the table, as a thread faulting or aborting
/// might.
pub fn stop_all(wait: bool) {
    if wait {
        TABLE.lock.lock();
    } else if !TABLE.lock.try_lock() {
        return;
    }
    // SAFETY: `lock` is held.
    let c = unsafe { &*TABLE.children.get() };
    for child in c.list.iter().filter(|c| c.end.is_none()) {
        if let Some(h) = &child.handle {
            let _ = h.terminate();
        }
    }
    // SAFETY: this thread locked it above.
    unsafe { TABLE.lock.unlock() };
}
