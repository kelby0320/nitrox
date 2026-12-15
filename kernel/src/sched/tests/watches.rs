use super::*;
use crate::handle::{HandleTable, global};
use crate::libkern::handle::RawHandle;
use crate::libkern::notification::{KIND_NOTIFICATIONS_DROPPED, KIND_READY};
use crate::syscall::error::KError;

fn queue() -> Ref<NotificationChannel> {
    Ref::new(NotificationChannel::try_new().unwrap())
}

/// Every record on `q`, as `(kind, key)`.
fn heard(st: &mut SchedState, q: &NotificationChannel) -> std::vec::Vec<(u32, u64)> {
    core::iter::from_fn(|| q.try_recv(&mut st.tok))
        .map(|n| (n.kind(), u64::from_le_bytes(n.as_bytes()[8..16].try_into().unwrap())))
        .collect()
}

fn ready(keys: &[u64]) -> std::vec::Vec<(u32, u64)> {
    keys.iter().map(|&k| (KIND_READY, k)).collect()
}

const H: RawHandle = RawHandle(0x10_0001);

fn watch(st: &mut SchedState, obj: &ObjectRef, h: RawHandle, key: u64, q: &Ref<NotificationChannel>) {
    let replaced = watch_in(st, obj, h, key, q.clone(), 0, || true).map_err(|(e, _)| e).unwrap();
    drop(replaced);
}

/// **Every kind posts its watch's key at a signal, once**, keeping its queue until ended.
#[test]
fn every_kind_posts_its_watchs_key_at_a_signal_and_then_none() {
    init_global_heap();
    super::online_set::force(0b1);
    let (ep, peer) = IpcChannel::try_new_pair(1).unwrap();
    let ep = ep.erase();
    let irq = ObjectRef::new(InterruptObject::try_new().unwrap());
    let thread = inert_ref(7);
    let thread_obj = thread.clone().erase();
    let (po, timer) = (ObjectRef::new(PendingOperation::try_new().unwrap()), new_timer());
    let fire = |g: &mut SchedState, timer: &ObjectRef| {
        let target = deadline::Target::Timer(timer.as_ptr() as usize);
        deadline::push(&mut g.deadlines, deadline::Entry { deadline_ns: 1, target }).unwrap();
        fire_expired_deadlines(g, 2);
    };
    type Signal<'a> = &'a dyn Fn(&mut SchedState, &ObjectRef);
    let signals: [(&ObjectRef, Signal<'_>); 5] = [
        (&ep, &|g, _| wake_peer(g, &peer)),
        (&po, &|g, o| signal_pending_op(g, o.downcast_ref().unwrap(), 0)),
        (&irq, &|g, o| signal_interrupt_in(g, o.downcast_ref().unwrap())),
        (timer.as_object(), &fire),
        (&thread_obj, &|g, _| thread_ended(g, &thread)),
    ];
    for (key, (obj, signal)) in (1..).zip(signals) {
        let (mut st, q) = (reserved_state(), queue());
        let kind = obj.object_type();
        watch(&mut st, obj, H, key, &q);
        assert_eq!(heard(&mut st, &q), [], "{kind:?}: nothing before its signal");
        signal(&mut st, obj);
        assert_eq!(heard(&mut st, &q), ready(&[key]), "{kind:?}: its key at the signal");
        signal(&mut st, obj);
        assert_eq!(heard(&mut st, &q), [], "{kind:?}: spent");
        assert!(!q.as_object().refcount_is_one(), "{kind:?}: the spent watch keeps its queue");
        drop(unwatch_in(&mut st, obj, H));
        assert!(q.as_object().refcount_is_one(), "{kind:?}: ended, it lets the queue go");
    }
}

/// **A watch that posts at once is spent**: a signal after posts nothing more.
#[test]
fn a_watch_on_a_signalled_object_is_spent_as_it_posts() {
    init_global_heap();
    super::online_set::force(0b1);
    let irq = ObjectRef::new(InterruptObject::try_new().unwrap());
    let thread = inert_ref(7);
    let thread_obj = thread.clone().erase();
    type Signal<'a> = &'a dyn Fn(&mut SchedState, &ObjectRef);
    let signals: [(&ObjectRef, Signal<'_>); 2] = [
        (&irq, &|g, o| signal_interrupt_in(g, o.downcast_ref().unwrap())),
        (&thread_obj, &|g, _| thread_ended(g, &thread)),
    ];
    for (key, (obj, signal)) in (1..).zip(signals) {
        let (mut st, q) = (reserved_state(), queue());
        signal(&mut st, obj);
        assert!(obj_already_signaled(&st.tok, obj, 0), "{:?}: signalled", obj.object_type());
        watch(&mut st, obj, H, key, &q);
        signal(&mut st, obj);
        assert_eq!(heard(&mut st, &q), ready(&[key]), "{:?}: once", obj.object_type());
        drop(unwatch_in(&mut st, obj, H));
    }
}

/// **A watch takes nothing**: an interrupt's latch stays a wait's to take, each watch posting at once.
#[test]
fn a_watch_leaves_an_interrupts_latch_for_a_wait() {
    init_global_heap();
    let (mut st, q) = (reserved_state(), queue());
    let irq = ObjectRef::new(InterruptObject::try_new().unwrap());
    signal_interrupt_in(&mut st, irq.downcast_ref().unwrap());
    watch(&mut st, &irq, H, 1, &q);
    watch(&mut st, &irq, H, 2, &q);
    irq.downcast_ref::<InterruptObject>().unwrap().consume(&mut st.tok);
    watch(&mut st, &irq, H, 3, &q);
    assert_eq!(heard(&mut st, &q), ready(&[1, 2]));
    drop(unwatch_in(&mut st, &irq, H));
}

/// **A watch on what is signalled posts at once**, and each watch after posts again.
#[test]
fn a_watch_on_a_signalled_object_posts_at_once() {
    init_global_heap();
    let (mut st, q) = (reserved_state(), queue());
    let po = ObjectRef::new(PendingOperation::try_new().unwrap());
    signal_pending_op(&mut st, po.downcast_ref().unwrap(), 0);
    watch(&mut st, &po, H, 5, &q);
    watch(&mut st, &po, H, 6, &q);
    assert_eq!(heard(&mut st, &q), ready(&[5, 6]));
    drop(unwatch_in(&mut st, &po, H));
}

/// **A replaced key posts nothing; another handle's watch is refused until the first is spent.**
#[test]
fn a_watch_through_another_handle_waits_for_the_first_to_be_spent() {
    init_global_heap();
    let (mut st, q, theirs) = (reserved_state(), queue(), queue());
    let po = ObjectRef::new(PendingOperation::try_new().unwrap());
    watch(&mut st, &po, H, 1, &q);
    watch(&mut st, &po, H, 2, &q);
    assert_eq!(heard(&mut st, &q), [], "a replaced key posts nothing");
    let other = RawHandle(0x20_0001);
    let refused = watch_in(&mut st, &po, other, 3, theirs.clone(), 0, || true).map(drop);
    assert!(matches!(refused, Err((KError::AlreadyExists, _))));
    drop(refused);
    assert!(theirs.as_object().refcount_is_one(), "nothing of theirs kept");
    signal_pending_op(&mut st, po.downcast_ref().unwrap(), 0);
    assert_eq!(heard(&mut st, &q), ready(&[2]), "the first's key, not taken");
    watch(&mut st, &po, other, 4, &theirs);
    assert_eq!(heard(&mut st, &theirs), ready(&[4]));
    assert!(q.as_object().refcount_is_one(), "the spent watch replaced");
    assert!(unwatch_in(&mut st, &po, H).is_none(), "replaced, it is not the first handle's to end");
    drop(unwatch_in(&mut st, &po, other));
}

/// **A notification channel is refused**, and a kind no wait takes; the queue comes back.
#[test]
fn a_watch_on_a_queue_or_a_kind_no_wait_takes_is_refused() {
    init_global_heap();
    let (mut st, q) = (reserved_state(), queue());
    let chan = ObjectRef::new(NotificationChannel::try_new().unwrap());
    let memory = ObjectRef::new(crate::object::MemoryObject::try_new(4096).unwrap());
    for obj in [&chan, &memory] {
        let refused = watch_in(&mut st, obj, H, 1, q.clone(), 0, || true).map(drop);
        assert!(matches!(refused, Err((KError::Unsupported, _))), "{:?}", obj.object_type());
    }
    assert!(q.as_object().refcount_is_one());
}

/// **A post into a full queue counts a drop**, which the queue hands out first.
#[test]
fn a_ready_into_a_full_queue_is_counted_dropped() {
    init_global_heap();
    let (mut st, q) = (reserved_state(), queue());
    for key in 0..NotificationChannel::QUEUE_CAP as u64 {
        q.enqueue(&mut st.tok, Notification::ready(key));
    }
    let po = ObjectRef::new(PendingOperation::try_new().unwrap());
    watch(&mut st, &po, H, 99, &q);
    signal_pending_op(&mut st, po.downcast_ref().unwrap(), 0);
    let all = heard(&mut st, &q);
    assert_eq!(all[0], (KIND_NOTIFICATIONS_DROPPED, 0), "the drop first");
    assert_eq!(all.len(), NotificationChannel::QUEUE_CAP + 1);
    assert!(!all.contains(&(KIND_READY, 99)));
    drop(unwatch_in(&mut st, &po, H));
}

/// **A post under the global `SCHED`, where a drop stops the test, lets no reference go.**
#[test]
fn a_post_under_the_scheduler_lock_keeps_the_watchs_reference() {
    init_global_heap();
    super::online_set::force(0b1);
    let q = queue();
    let po = ObjectRef::new(PendingOperation::try_new().unwrap());
    let irq = ObjectRef::new(InterruptObject::try_new().unwrap());
    global::init_for_tests();
    let pid = 0x7700_0004;
    let mut handles = [RawHandle::NULL; 2];
    for (key, obj) in [(1, &po), (2, &irq)] {
        let h = global::get().install(pid, obj.clone(), Rights::WAIT).unwrap();
        drop(crate::sched::watch(global::get(), obj, (h, pid), key, q.clone(), 0).map_err(|(e, _)| e).unwrap());
        handles[key as usize - 1] = h;
    }
    complete_pending_op(po.downcast_ref().unwrap(), 0, 0);
    signal_interrupt(irq.downcast_ref().unwrap());
    let keys: std::vec::Vec<_> = core::iter::from_fn(|| notif_try_recv(&q)).map(|n| n.kind()).collect();
    assert_eq!(keys, [KIND_READY, KIND_READY]);
    assert!(!q.as_object().refcount_is_one(), "both spent watches keep it");
    for h in handles {
        drop(global::get().close(h, pid).unwrap());
    }
    assert!(q.as_object().refcount_is_one());
}

/// A handle to a fresh operation, owned by `pid` in the global table, watched with `key`.
fn watched_handle(pid: u32, key: u64, q: &Ref<NotificationChannel>) -> (ObjectRef, RawHandle) {
    global::init_for_tests();
    let po = ObjectRef::new(PendingOperation::try_new().unwrap());
    let h = global::get().install(pid, po.clone(), Rights::WAIT | Rights::TRANSFER | Rights::DUPLICATE).unwrap();
    drop(crate::sched::watch(global::get(), &po, (h, pid), key, q.clone(), 0).unwrap());
    (po, h)
}

/// Whether a watch on `po` posts at its completion.
fn posts(po: &ObjectRef, q: &NotificationChannel) -> bool {
    complete_pending_op(po.downcast_ref().unwrap(), 0, 0);
    core::iter::from_fn(|| notif_try_recv(q)).any(|n| n.kind() == KIND_READY)
}

/// **A watch ends with its handle**, by a close, a move's commit or the exit's sweep, not a duplicate's.
#[test]
fn a_watch_ends_as_its_handle_leaves_and_not_with_a_duplicate() {
    init_global_heap();
    super::online_set::force(0b1);
    let q = queue();
    let pid = 0x7700_0001;
    let (po, h) = watched_handle(pid, 1, &q);
    drop(global::get().close(h, pid).unwrap());
    assert!(q.as_object().refcount_is_one() && !posts(&po, &q), "a close");
    let (po, h) = watched_handle(pid, 2, &q);
    let (_, claim) = global::get().claim(h, pid, Rights::TRANSFER).unwrap();
    claim.commit();
    assert!(q.as_object().refcount_is_one() && !posts(&po, &q), "a move");
    let (po, _) = watched_handle(pid + 1, 3, &q);
    global::close_all_owned_by(pid + 1);
    assert!(q.as_object().refcount_is_one() && !posts(&po, &q), "the exit's sweep");
    let (po, h) = watched_handle(pid, 4, &q);
    let dup = global::get().duplicate(h, pid, Rights::WAIT).unwrap();
    drop(global::get().close(dup, pid).unwrap());
    assert!(posts(&po, &q), "a duplicate's close");
    drop(global::get().close(h, pid).unwrap());
    assert!(q.as_object().refcount_is_one());
}

/// **A watch after its handle's close is refused**, nothing installed.
#[test]
fn a_watch_on_a_handle_closed_since_its_lookup_is_refused() {
    init_global_heap();
    global::init_for_tests();
    let q = queue();
    let pid = 0x7700_0003;
    let po = ObjectRef::new(PendingOperation::try_new().unwrap());
    let h = global::get().install(pid, po.clone(), Rights::WAIT).unwrap();
    let looked = global::get().lookup(h, pid, Rights::WAIT).unwrap().object;
    drop(global::get().close(h, pid).unwrap());
    let watched = crate::sched::watch(global::get(), &looked, (h, pid), 1, q.clone(), 0);
    assert!(matches!(watched, Err((KError::InvalidHandle, _))));
    drop(watched);
    assert!(q.as_object().refcount_is_one() && !posts(&looked, &q), "nothing installed");
}

/// **A mark is its owner's, on its object, and its generation's**, cleared by a close.
#[test]
fn a_mark_is_its_owners_and_its_generations() {
    init_global_heap();
    let t = HandleTable::try_new(0x5EED).unwrap();
    let pid = 0x7700_0005;
    let (po, other) = (ObjectRef::new(PendingOperation::try_new().unwrap()), queue());
    let h = t.install(pid, po.clone(), Rights::WAIT).unwrap();
    assert!(t.mark_watched(h, pid + 1, po.as_ptr()).is_none(), "another process");
    assert!(t.mark_watched(h, pid, other.as_object().as_ptr()).is_none(), "another object");
    let mark = t.mark_watched(h, pid, po.as_ptr()).unwrap();
    assert!(mark.holds());
    drop(t.close(h, pid).unwrap());
    assert!(!mark.holds(), "a close clears it");
    let reused = t.install(pid, po.clone(), Rights::WAIT).unwrap();
    assert_eq!(reused.decode().1, h.decode().1, "the slot reused");
    let again = t.mark_watched(reused, pid, po.as_ptr()).unwrap();
    assert!(again.holds() && !mark.holds(), "the reuse's mark is not the first handle's");
    drop(t.close(reused, pid).unwrap());
}
