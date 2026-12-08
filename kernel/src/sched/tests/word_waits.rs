//! Waits on a word: who is woken, who is counted, and what each wait answers.

use super::*;
use crate::arch::user_access::FAIL_LOADS;
use crate::sched::words::{WordWaiters, wake_running_process, wake_word_in};
use core::sync::atomic::AtomicU32;

/// A wait of `pid`'s thread `tid` on `word`, blocked as [`wait`] blocks it, beside `objs`.
fn blocked_on(
    st: &mut SchedState,
    (tid, pid): (u32, u32),
    word: &Word,
    objs: &[&ObjectRef],
    deadline_ns: u64,
) -> Ref<Thread> {
    block(st, inert_user_ref(tid, pid), word, objs, deadline_ns)
}

fn block(st: &mut SchedState, th: Ref<Thread>, word: &Word, objs: &[&ObjectRef], deadline_ns: u64) -> Ref<Thread> {
    *st.cur_slot() = Some(th.clone());
    assert!(begin(st, objs, Some(word), deadline_ns, 0).is_none(), "it blocks");
    let me = st.cur_slot().take().unwrap();
    me.set_state(&mut st.tok, ThreadState::Blocked);
    assert!(st.blocked.push(me).is_ok());
    th
}

/// `th`, made runnable, picked and resumed: what its wait answers.
fn answer(st: &mut SchedState, th: &Ref<Thread>, word: &Word, objs: &[&ObjectRef]) -> WaitResult {
    let i = st.ready[0].iter().position(|r| r.as_ptr() == th.as_ptr()).expect("made runnable");
    *st.cur_slot() = Some(st.ready[0].remove(i));
    let answered = resumed(st, objs, Some(word));
    let th = st.cur_slot().take();
    drop(th);
    answered
}

fn woken(r: &WaitResult) -> bool {
    matches!(r, WaitResult::Signaled(f) if f.word)
}

fn state() -> SchedState {
    init_global_heap();
    super::super::online_set::force(0b1);
    let mut st = reserved_state();
    st.words = WordWaiters::reserved().unwrap();
    st
}

fn word_at(w: &AtomicU32, expected: u32) -> Word {
    Word::new(crate::mm::user_access::UserPtr::new(w.as_ptr() as u64).unwrap(), expected)
}

fn at(w: &AtomicU32) -> u64 {
    w.as_ptr() as u64
}

/// **A wake takes the longest waiting, and only its own process's on its own word**, up to its
/// count.
#[test]
fn a_wake_takes_the_longest_waiting_on_its_word_in_its_process() {
    let mut st = state();
    // `none` is its own word: one past `a` may be `b`, as Miri lays locals out at random.
    let (a, b, none) = (AtomicU32::new(5), AtomicU32::new(5), AtomicU32::new(5));
    let (on_a, on_b) = (word_at(&a, 5), word_at(&b, 5));
    let other_process = blocked_on(&mut st, (1, 8), &on_a, &[], u64::MAX);
    let first = blocked_on(&mut st, (2, 7), &on_a, &[], u64::MAX);
    let other_word = blocked_on(&mut st, (3, 7), &on_b, &[], u64::MAX);
    let second = blocked_on(&mut st, (4, 7), &on_a, &[], u64::MAX);
    let third = blocked_on(&mut st, (5, 7), &on_a, &[], u64::MAX);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 0), 0, "a count of none");
    assert_eq!(wake_word_in(&mut st, 9, at(&a), 5), 0, "a process with no waiter");
    assert_eq!(wake_word_in(&mut st, 7, at(&none), 5), 0, "a word with no waiter");
    assert_eq!(st.blocked.len(), 5);

    assert_eq!(wake_word_in(&mut st, 7, at(&a), 2), 2);
    let ready: std::vec::Vec<u32> = st.ready[0].iter().map(|r| r.tid()).collect();
    assert_eq!(ready, [first.tid(), second.tid()], "the longest waiting first");
    assert_eq!(wake_word_in(&mut st, 7, at(&a), u64::MAX), 1, "the third, and no more");
    assert_eq!(wake_word_in(&mut st, 7, at(&a), u64::MAX), 0);
    for th in [&first, &second, &third] {
        assert!(woken(&answer(&mut st, th, &on_a, &[])));
    }
    let left: std::vec::Vec<u32> = st.blocked.iter().map(|r| r.tid()).collect();
    assert_eq!(left, [other_process.tid(), other_word.tid()]);
    assert_eq!(st.words.len(), 2);
    assert_eq!((st.words.waits, st.words.wakes), (5, 3));
    st.blocked = thread_list().unwrap();
}

/// **A thread its deadline claimed first is not counted, and reports the deadline**: the wake goes
/// to the one waiting after it.
#[test]
fn a_wake_after_the_deadline_goes_to_the_next_waiter() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let w = word_at(&a, 5);
    let timed = blocked_on(&mut st, (1, 7), &w, &[], 1_000);
    let patient = blocked_on(&mut st, (2, 7), &w, &[], u64::MAX);
    fire_expired_deadlines(&mut st, 1_000);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 1);
    assert!(matches!(answer(&mut st, &timed, &w, &[]), WaitResult::TimedOut));
    assert!(woken(&answer(&mut st, &patient, &w, &[])));
    assert_eq!(st.words.len(), 0);

    // Alone, it leaves the wake nobody to count.
    let timed = blocked_on(&mut st, (1, 7), &w, &[], 2_000);
    fire_expired_deadlines(&mut st, 2_000);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 0);
    assert!(matches!(answer(&mut st, &timed, &w, &[]), WaitResult::TimedOut));
    assert_eq!(st.words.len(), 0);
}

/// **A thread that times out takes its own entry out**, not one that blocked before it.
#[test]
fn a_timed_out_wait_takes_out_only_its_own_entry() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let w = word_at(&a, 5);
    let patient = blocked_on(&mut st, (1, 7), &w, &[], u64::MAX);
    let timed = blocked_on(&mut st, (2, 7), &w, &[], 1_000);
    fire_expired_deadlines(&mut st, 1_000);
    assert!(matches!(answer(&mut st, &timed, &w, &[]), WaitResult::TimedOut));
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 1, "the patient thread is still waiting");
    assert!(woken(&answer(&mut st, &patient, &w, &[])));
    assert_eq!(st.words.len(), 0);
}

/// **A thread counted reports the wake**, though its deadline comes before it runs.
#[test]
fn a_deadline_after_the_wake_changes_nothing() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let w = word_at(&a, 5);
    let th = blocked_on(&mut st, (1, 7), &w, &[], 1_000);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 1);
    assert!(!th.wait_try_wake(), "claimed, for whoever comes after");
    fire_expired_deadlines(&mut st, 1_000);
    assert_eq!(st.ready[0].len(), 1, "made runnable once");
    assert!(woken(&answer(&mut st, &th, &w, &[])));
    assert!(st.deadlines.is_empty());

    // And where the deadline is still to come, its entry goes with the wait.
    let th = blocked_on(&mut st, (1, 7), &w, &[], 9_000);
    assert_eq!(st.deadlines.len(), 1);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 1);
    assert!(woken(&answer(&mut st, &th, &w, &[])));
    assert!(st.deadlines.is_empty());
}

/// **A wake is one wait's**: a thread woken once reports nothing of it the next time.
#[test]
fn a_wake_is_reported_by_the_wait_it_ended_alone() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let w = word_at(&a, 5);
    let th = blocked_on(&mut st, (1, 7), &w, &[], u64::MAX);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 1);
    assert!(woken(&answer(&mut st, &th, &w, &[])));
    let th = block(&mut st, th, &w, &[], 1_000);
    fire_expired_deadlines(&mut st, 1_000);
    assert!(matches!(answer(&mut st, &th, &w, &[]), WaitResult::TimedOut));
}

/// **A wake that meets a signal is reported beside it**; a signal alone is not a wake, nor counted.
#[test]
fn a_wake_and_a_signal_are_reported_together() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let w = word_at(&a, 5);
    let timer = new_timer();
    let obj = timer.clone().erase();
    let fired = |r: WaitResult| match r {
        WaitResult::Signaled(f) => (f.objs[0], f.word),
        _ => (false, false),
    };
    let signal = |st: &mut SchedState| {
        let waiters = timer.take_waiters(&mut st.tok);
        wake_all(st, waiters, addr(&*timer));
    };
    let both = blocked_on(&mut st, (1, 7), &w, &[&obj], u64::MAX);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 1);
    signal(&mut st);
    assert_eq!(fired(answer(&mut st, &both, &w, &[&obj])), (true, true));

    let signaled = blocked_on(&mut st, (2, 7), &w, &[&obj], u64::MAX);
    signal(&mut st);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 0, "claimed by the signal");
    assert_eq!(fired(answer(&mut st, &signaled, &w, &[&obj])), (true, false));

    let woken_alone = blocked_on(&mut st, (3, 7), &w, &[&obj], u64::MAX);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 1);
    assert_eq!(fired(answer(&mut st, &woken_alone, &w, &[&obj])), (false, true));
    assert!(timer.take_waiters(&mut st.tok).is_empty(), "each unregistered from the object");
    assert_eq!(st.words.len(), 0);
}

/// **A process's exit ends its threads' waits on words**, which take themselves out of the table;
/// another process's are left.
#[test]
fn a_process_ending_ends_its_waits_on_words() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let w = word_at(&a, 5);
    let ending = blocked_on(&mut st, (1, 7), &w, &[], u64::MAX);
    let other = blocked_on(&mut st, (2, 8), &w, &[], u64::MAX);
    end_siblings(&mut st, 7);
    assert_eq!(wake_word_in(&mut st, 7, at(&a), 1), 0, "claimed by the exit");
    assert!(matches!(answer(&mut st, &ending, &w, &[]), WaitResult::TimedOut));
    assert_eq!(st.words.len(), 1);
    assert_eq!(wake_word_in(&mut st, 8, at(&a), 1), 1);
    assert!(woken(&answer(&mut st, &other, &w, &[])));
}

/// **A wait looks at its word before it blocks**: one that differs ends it at once, a page not
/// present answers so with nothing registered, and a poll on one that holds finds nothing.
#[test]
fn a_wait_that_need_not_block_registers_nothing() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let timer = new_timer();
    timer.set_armed(&mut st.tok, 1, 0);
    let fired = timer.clone().erase();
    let quiet = new_timer().erase();
    *st.cur_slot() = Some(inert_user_ref(1, 7));
    let mut look =
        |objs: &[&ObjectRef], expected, deadline| begin(&mut st, objs, Some(&word_at(&a, expected)), deadline, 100);
    let answered = |r: Option<WaitResult>| match r {
        Some(WaitResult::Signaled(f)) => (f.objs[0], f.word),
        _ => panic!("not signaled"),
    };
    assert_eq!(answered(look(&[], 4, u64::MAX)), (false, true), "it differs");
    assert_eq!(answered(look(&[], 4, 0)), (false, true), "a poll too");
    assert_eq!(answered(look(&[&quiet], 4, 500)), (false, true));
    assert_eq!(answered(look(&[&fired], 4, 500)), (true, true), "beside a signal");
    assert_eq!(answered(look(&[&fired], 5, 500)), (true, false), "a signal alone");
    assert!(matches!(look(&[&quiet], 5, 0), Some(WaitResult::TimedOut)), "a poll that finds nothing");
    for objs in [&[][..], &[&fired][..]] {
        FAIL_LOADS.with(|f| f.set(1));
        assert!(matches!(look(objs, 5, 500), Some(WaitResult::WordAbsent)));
    }
    let refused = look(&[&ObjectRef::new(crate::object::Process::try_new(9).unwrap())], 5, 500);
    assert!(matches!(refused, Some(WaitResult::OutOfMemory)), "a kind no thread waits on");
    assert_eq!((st.words.len(), st.words.waits, st.deadlines.len()), (0, 0, 0));
    assert!(quiet.downcast_ref::<Timer>().unwrap().take_waiters(&mut st.tok).is_empty());
    let me = st.cur_slot().take();
    drop(me);
}

/// Every thread the cap admits may wait on a word at once, and one wake ends them all.
#[test]
fn every_thread_the_cap_admits_can_wait_on_a_word() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let w = word_at(&a, 5);
    for tid in 0..MAX_THREADS as u32 {
        blocked_on(&mut st, (tid, 7), &w, &[], u64::MAX);
    }
    assert_eq!(wake_word_in(&mut st, 7, at(&a), u64::MAX), MAX_THREADS as u64);
    assert_eq!((st.words.len(), st.blocked.len()), (0, 0));
}

/// **A wake is the waking thread's process's**: the one `g` runs.
#[test]
fn a_wake_is_its_callers_processes() {
    let mut st = state();
    let a = AtomicU32::new(5);
    let w = word_at(&a, 5);
    let other = blocked_on(&mut st, (1, 8), &w, &[], u64::MAX);
    let mine = blocked_on(&mut st, (2, 7), &w, &[], u64::MAX);
    *st.cur_slot() = Some(inert_user_ref(3, 7));
    assert_eq!(wake_running_process(&mut st, at(&a), u64::MAX), 1);
    let me = st.cur_slot().take();
    drop(me);
    assert!(woken(&answer(&mut st, &mine, &w, &[])));
    assert_eq!(st.blocked.len(), 1);
    assert_eq!(st.blocked[0].tid(), other.tid());
    st.blocked = thread_list().unwrap();
}
