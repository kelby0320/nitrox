//! The [`NotificationChannel`] kernel object — a process's bounded, waitable
//! queue of [`Notification`]s.
//!
//! Each process owns one channel; the kernel enqueues structured events (CPU-exception faults,
//! `ChildExited`) and the process drains them with `sys_notif_recv`. The channel is
//! `sys_wait`-able, signalling when its queue goes empty→non-empty, like a
//! [`Timer`](crate::object::Timer).
//!
//! ## Mutation discipline
//!
//! As for [`Timer`], all interior state lives in a [`SchedCell`], borrowed only with the token the
//! rank-1 `SCHED` lock keeps (`kernel/docs/lock-ordering.md`).

use crate::libkern::{AllocError, KBox, Notification, Reserved};
use crate::object::header::{Header, Shared, kobject};
use crate::object::{WaitQueue, Waiters};
use crate::sched::{SchedCell, SchedToken};
#[cfg(any(test, feature = "test-harness"))]
use core::sync::atomic::{AtomicU8, Ordering};

/// A per-process notification queue (`#[repr(C)]`, [`KObjectHeader`] first).
#[repr(C)]
pub struct NotificationChannel {
    header: Header<Self>,
    magic: u64,
    /// All mutable state.
    inner: SchedCell<Inner>,
}

kobject!(NotificationChannel);
// SAFETY: a channel changes once shared only in `inner`, a `SchedCell`.
unsafe impl Shared for NotificationChannel {}

struct Inner {
    /// FIFO of pending notifications; pre-reserved to [`NotificationChannel::QUEUE_CAP`].
    queue: Reserved<Notification>,
    /// Notifications dropped on overflow; surfaced as a synthetic `NotificationsDropped` on the
    /// next recv.
    dropped: u32,
    /// `Ready`s posted, for the test kernel's rule.
    #[cfg(any(test, feature = "test-harness"))]
    readies: u32,
    /// Blocked threads (type-erased, non-owning, removed before a waiter unparks); at most
    /// [`NotificationChannel::MAX_WAITERS`].
    waiters: WaitQueue<{ NotificationChannel::MAX_WAITERS }>,
}

impl NotificationChannel {
    /// Sentinel written into [`NotificationChannel::magic`] at construction.
    pub const MAGIC: u64 = 0x4e_6f_74_69_43_68_21_21; // "NotiCh!!"

    /// Bounded queue depth (default per `docs/spec/notification-format.md`).
    pub const QUEUE_CAP: usize = 64;

    /// Maximum simultaneous waiters.
    pub const MAX_WAITERS: usize = 4;

    /// Allocate an empty channel (refcount one), reserving its queue up front.
    pub fn try_new() -> Result<KBox<Self>, AllocError> {
        let queue = Reserved::with_capacity(Self::QUEUE_CAP)?;
        KBox::try_new(Self {
            header: Header::new(),
            magic: Self::MAGIC,
            inner: SchedCell::new(Inner {
                queue,
                dropped: 0,
                #[cfg(any(test, feature = "test-harness"))]
                readies: 0,
                waiters: WaitQueue::new(),
            }),
        })
    }

    /// `true` iff the self-check sentinel is intact.
    pub fn magic_ok(&self) -> bool {
        self.magic == Self::MAGIC
    }

    /// Enqueue `n`; `true` iff the channel went empty→signaled (the caller then wakes its
    /// waiters). A full queue gives up [`given_up_for`](Self::given_up_for)'s entry or drops `n`, a drop.
    pub(crate) fn enqueue(&self, tok: &mut SchedToken, n: Notification) -> bool {
        let inner = self.inner.get(tok);
        // "Signaled" is queue non-empty or a drop pending; report the edge to avoid a double wake.
        let was_signaled = !inner.queue.is_empty() || inner.dropped > 0;
        if Self::test_drops(inner, &n) {
            inner.dropped = inner.dropped.saturating_add(1);
        } else if inner.queue.len() < Self::QUEUE_CAP {
            // `QUEUE_CAP` is reserved at construction, so this cannot refuse.
            let _ = inner.queue.push(n);
        } else if let Some(i) = Self::given_up_for(&inner.queue, &n) {
            inner.queue.remove(i);
            let _ = inner.queue.push(n);
            inner.dropped = inner.dropped.saturating_add(1);
        } else {
            inner.dropped = inner.dropped.saturating_add(1);
        }
        !was_signaled
    }

    /// What a full queue gives up for `n`: its oldest `Ready` for any other kind, else a fault's oldest not one.
    fn given_up_for(queue: &[Notification], n: &Notification) -> Option<usize> {
        use crate::libkern::notification::KIND_READY;
        if n.kind() == KIND_READY {
            return None;
        }
        let ready = queue.iter().position(|e| e.kind() == KIND_READY);
        ready.or_else(|| n.is_exception().then(|| queue.iter().position(|e| !e.is_exception())).flatten())
    }

    /// **The test kernel's rule**: every 16th `Ready` is dropped, so a server's drop path runs in every
    /// gate.
    #[cfg(any(test, feature = "test-harness"))]
    fn test_drops(inner: &mut Inner, n: &Notification) -> bool {
        use crate::libkern::notification::KIND_READY;
        if n.kind() != KIND_READY || !rule_on() {
            return false;
        }
        inner.readies = inner.readies.wrapping_add(1);
        let drop = inner.readies.is_multiple_of(16);
        if drop {
            let _ = TEST_DROP.compare_exchange(0, 1, Ordering::Relaxed, Ordering::Relaxed);
        }
        drop
    }

    #[cfg(not(any(test, feature = "test-harness")))]
    fn test_drops(_: &mut Inner, _: &Notification) -> bool {
        false
    }

    /// Pop the oldest notification, or first a synthetic `NotificationsDropped { count }` if drops
    /// are pending (resetting the counter).
    pub(crate) fn try_recv(&self, tok: &mut SchedToken) -> Option<Notification> {
        let inner = self.inner.get(tok);
        if inner.dropped > 0 {
            let count = inner.dropped;
            inner.dropped = 0;
            return Some(Notification::notifications_dropped(count));
        }
        if inner.queue.is_empty() { None } else { Some(inner.queue.remove(0)) }
    }

    /// `true` iff a recv would return something — the waitable "signaled" predicate.
    pub(crate) fn already_signaled(&self, tok: &SchedToken) -> bool {
        let inner = self.inner.read(tok);
        !inner.queue.is_empty() || inner.dropped > 0
    }

    /// Register `thread` as a waiter; `Err(())` at [`MAX_WAITERS`](Self::MAX_WAITERS).
    pub(crate) fn add_waiter(&self, tok: &mut SchedToken, thread: *mut ()) -> Result<(), ()> {
        let inner = self.inner.get(tok);
        inner.waiters.add(thread)
    }

    /// Remove `thread` from the waiter set if present (idempotent).
    pub(crate) fn remove_waiter(&self, tok: &mut SchedToken, thread: *mut ()) {
        let inner = self.inner.get(tok);
        inner.waiters.remove(thread);
    }

    /// Take every waiter, leaving none.
    pub(crate) fn take_waiters(&self, tok: &mut SchedToken) -> Waiters<{ NotificationChannel::MAX_WAITERS }> {
        let inner = self.inner.get(tok);
        inner.waiters.take()
    }
}

/// The test rule's first drop: 0 none yet, 1 dropped and not yet said, 2 said.
#[cfg(any(test, feature = "test-harness"))]
static TEST_DROP: AtomicU8 = AtomicU8::new(0);

#[cfg(feature = "test-harness")]
fn rule_on() -> bool {
    true
}

#[cfg(all(test, not(feature = "test-harness")))]
std::thread_local! {
    static RULE_ON: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

#[cfg(all(test, not(feature = "test-harness")))]
fn rule_on() -> bool {
    RULE_ON.with(core::cell::Cell::get)
}

/// Whether the test rule has dropped a `Ready` that has not yet been said, saying it now.
#[cfg(any(test, feature = "test-harness"))]
pub fn test_drop_to_say() -> bool {
    TEST_DROP.compare_exchange(1, 2, Ordering::Relaxed, Ordering::Relaxed).is_ok()
}

impl Drop for NotificationChannel {
    /// A live waiter pins this channel (it holds an `ObjectRef` across `sys_wait`), so the last
    /// reference cannot drop while waiters remain.
    fn drop(&mut self) {
        debug_assert!(self.inner.get_mut().waiters.is_empty(), "NotificationChannel dropped with live waiters");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libkern::notification::{FaultKind, KIND_NOTIFICATIONS_DROPPED};
    use crate::mm::test_support::init_global_heap;
    use crate::object::ObjectRef;
    use crate::object::header::test_probe;

    fn new_chan() -> (KBox<NotificationChannel>, SchedToken) {
        (NotificationChannel::try_new().unwrap(), SchedToken::for_test())
    }

    #[test]
    fn enqueue_recv_fifo_and_empty_edge() {
        init_global_heap();
        let (obj, mut tok) = new_chan();
        let tok = &mut tok;
        assert!(!obj.already_signaled(tok));
        assert!(obj.try_recv(tok).is_none());
        assert!(obj.enqueue(tok, Notification::divide_by_zero(1, 0x10)));
        assert!(!obj.enqueue(tok, Notification::illegal_insn(2, 0x20)));
        assert!(obj.already_signaled(tok));
        assert_eq!(obj.try_recv(tok).unwrap().kind(), crate::libkern::notification::KIND_DIVIDE_BY_ZERO);
        assert_eq!(obj.try_recv(tok).unwrap().kind(), crate::libkern::notification::KIND_ILLEGAL_INSN);
        assert!(obj.try_recv(tok).is_none());
    }

    #[test]
    fn overflow_non_exception_drops_and_synthesizes() {
        init_global_heap();
        let (obj, mut tok) = new_chan();
        let tok = &mut tok;
        for _ in 0..NotificationChannel::QUEUE_CAP {
            obj.enqueue(tok, Notification::notifications_dropped(0));
        }
        for _ in 0..5 {
            obj.enqueue(tok, Notification::notifications_dropped(0));
        }
        let first = obj.try_recv(tok).unwrap();
        assert_eq!(first.kind(), KIND_NOTIFICATIONS_DROPPED);
        assert_eq!(u32::from_le_bytes(first.as_bytes()[4..8].try_into().unwrap()), 5);
        let mut n = 0;
        while obj.try_recv(tok).is_some() {
            n += 1;
        }
        assert_eq!(n, NotificationChannel::QUEUE_CAP);
    }

    /// **An eviction counts as a drop**: a `Ready` evicted unseen would stall its server.
    #[test]
    fn overflow_exception_evicts_oldest_non_exception_and_counts_it_dropped() {
        init_global_heap();
        let (obj, mut tok) = new_chan();
        let tok = &mut tok;
        for key in 0..NotificationChannel::QUEUE_CAP as u64 {
            obj.enqueue(tok, Notification::ready(key));
        }
        obj.enqueue(tok, Notification::seg_fault(7, 0x1000, FaultKind::NotMapped));
        let first = obj.try_recv(tok).unwrap();
        assert_eq!(first.kind(), KIND_NOTIFICATIONS_DROPPED, "the eviction counted");
        assert_eq!(u32::from_le_bytes(first.as_bytes()[4..8].try_into().unwrap()), 1);
        let rest: std::vec::Vec<_> = core::iter::from_fn(|| obj.try_recv(tok)).collect();
        assert_eq!(rest.len(), NotificationChannel::QUEUE_CAP, "stayed at capacity");
        assert_eq!(u64::from_le_bytes(rest[0].as_bytes()[8..16].try_into().unwrap()), 1, "the oldest evicted");
        assert!(rest.last().unwrap().is_exception(), "the seg_fault survived");
    }

    /// **A full queue gives up its oldest `Ready` for an exit or a fault**, and drops a `Ready`.
    #[test]
    fn a_full_queue_gives_up_a_ready_for_an_exit_or_a_fault_and_drops_a_ready() {
        use crate::libkern::notification::{KIND_CHILD_EXITED, KIND_READY};
        use crate::libkern::{ExitKind, ExitStatus};
        init_global_heap();
        let (obj, mut tok) = new_chan();
        let tok = &mut tok;
        let exit = |child| Notification::child_exited(child, ExitStatus { kind: ExitKind::Normal as u32, code: 0 });
        obj.enqueue(tok, exit(1));
        for key in 0..NotificationChannel::QUEUE_CAP as u64 - 1 {
            obj.enqueue(tok, Notification::ready(key));
        }
        obj.enqueue(tok, exit(2));
        obj.enqueue(tok, Notification::ready(99));
        obj.enqueue(tok, Notification::seg_fault(7, 0x1000, FaultKind::NotMapped));
        let first = obj.try_recv(tok).unwrap();
        assert_eq!(u32::from_le_bytes(first.as_bytes()[4..8].try_into().unwrap()), 3, "each counted");
        let rest: std::vec::Vec<_> = core::iter::from_fn(|| obj.try_recv(tok)).collect();
        let key = |n: &Notification| u64::from_le_bytes(n.as_bytes()[8..16].try_into().unwrap());
        let readies: std::vec::Vec<_> = rest.iter().filter(|n| n.kind() == KIND_READY).map(key).collect();
        assert_eq!(readies, (2..63).collect::<std::vec::Vec<_>>(), "the two oldest given up, the last refused");
        assert_eq!(rest.iter().filter(|n| n.kind() == KIND_CHILD_EXITED).count(), 2, "both exits kept");
        assert!(rest.last().unwrap().is_exception(), "the fault kept");
    }

    /// **The rule drops in `enqueue`, after the edge is read**, so a drop into an empty queue
    /// signals it; and its first drop is said once.
    #[test]
    fn the_test_rule_drops_every_16th_ready_and_signals_an_empty_queue() {
        init_global_heap();
        RULE_ON.with(|on| on.set(true));
        let (obj, mut tok) = new_chan();
        let tok = &mut tok;
        for key in 1..16 {
            obj.enqueue(tok, Notification::ready(key));
        }
        assert_eq!(core::iter::from_fn(|| obj.try_recv(tok)).count(), 15, "none dropped before the 16th");
        assert!(obj.enqueue(tok, Notification::ready(16)), "the 16th's edge, though it was dropped");
        assert!(obj.already_signaled(tok));
        assert_eq!(obj.try_recv(tok).map(|n| n.kind()), Some(KIND_NOTIFICATIONS_DROPPED));
        assert!(obj.try_recv(tok).is_none());
        assert!(test_drop_to_say() && !test_drop_to_say(), "said once");
    }

    #[test]
    fn overflow_all_exceptions_drop_counts() {
        init_global_heap();
        let (obj, mut tok) = new_chan();
        let tok = &mut tok;
        for _ in 0..NotificationChannel::QUEUE_CAP {
            obj.enqueue(tok, Notification::seg_fault(1, 0, FaultKind::NotMapped));
        }
        obj.enqueue(tok, Notification::seg_fault(2, 0, FaultKind::NotMapped));
        let first = obj.try_recv(tok).unwrap();
        assert_eq!(first.kind(), KIND_NOTIFICATIONS_DROPPED);
        assert_eq!(u32::from_le_bytes(first.as_bytes()[4..8].try_into().unwrap()), 1);
    }

    #[test]
    fn waiters_add_remove_take_caps_at_max() {
        init_global_heap();
        let (obj, mut tok) = new_chan();
        let tok = &mut tok;
        let ths: [*mut (); NotificationChannel::MAX_WAITERS] =
            core::array::from_fn(|i| core::ptr::without_provenance_mut(0x1000 + i));
        for &t in &ths {
            assert!(obj.add_waiter(tok, t).is_ok());
        }
        assert!(obj.add_waiter(tok, core::ptr::without_provenance_mut(0xDEAD)).is_err());
        obj.remove_waiter(tok, ths[0]);
        assert!(obj.add_waiter(tok, core::ptr::without_provenance_mut(0xBEEF)).is_ok());
        assert_eq!(&obj.take_waiters(tok)[..], &[ths[1], ths[2], ths[3], core::ptr::without_provenance_mut(0xBEEF)]);
        assert!(obj.take_waiters(tok).is_empty());
    }

    #[test]
    fn dispatch_destroy_runs_channel_arm() {
        init_global_heap();
        test_probe::reset();
        let r = ObjectRef::new(NotificationChannel::try_new().unwrap());
        assert_eq!(test_probe::notification_channel_destroys(), 0);
        drop(r);
        assert_eq!(test_probe::notification_channel_destroys(), 1);
    }
}
