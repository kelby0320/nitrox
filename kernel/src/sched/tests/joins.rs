//! Waits on a thread's end: who is woken, and what a wait on a thread not yet ended finds.

use super::*;

fn sched_with_reserves() -> SchedState {
    init_global_heap();
    super::super::online_set::force(0b1);
    reserved_state()
}

/// Thread `tid` of process 7 waiting on `objs`, blocked as [`wait`] blocks it.
fn waits_on(st: &mut SchedState, tid: u32, objs: &[&ObjectRef], deadline_ns: u64) -> Ref<Thread> {
    let th = inert_user_ref(tid, 7);
    *st.cur_slot() = Some(th.clone());
    assert!(begin(st, objs, None, deadline_ns, 0).is_none(), "it blocks");
    let me = st.cur_slot().take().unwrap();
    me.set_state(&mut st.tok, ThreadState::Blocked);
    assert!(st.blocked.push(me).is_ok());
    th
}

fn resumes(st: &mut SchedState, th: &Ref<Thread>, objs: &[&ObjectRef]) -> WaitResult {
    let i = st.ready[0].iter().position(|r| r.as_ptr() == th.as_ptr()).expect("made runnable");
    *st.cur_slot() = Some(st.ready[0].remove(i));
    let answered = resumed(st, objs, None);
    drop(st.cur_slot().take());
    answered
}

fn at_once(st: &mut SchedState, objs: &[&ObjectRef], deadline_ns: u64) -> Option<WaitResult> {
    *st.cur_slot() = Some(inert_user_ref(99, 7));
    let answered = begin(st, objs, None, deadline_ns, 0);
    drop(st.cur_slot().take());
    answered
}

fn ended_first(r: &WaitResult) -> bool {
    matches!(r, WaitResult::Signaled(f) if f.objs[0] && !f.word)
}

/// **A thread's end wakes every thread waiting for it**, each told the handle signaled.
#[test]
fn a_threads_end_wakes_each_thread_waiting_for_it() {
    let mut st = sched_with_reserves();
    let t = inert_user_ref(1, 7);
    let obj = t.clone().erase();
    let first = waits_on(&mut st, 2, &[&obj], u64::MAX);
    let second = waits_on(&mut st, 3, &[&obj], 5_000);
    assert!(st.ready[0].is_empty());
    thread_ended(&mut st, &t);
    assert_eq!(st.blocked.len(), 0);
    for th in [&first, &second] {
        assert!(ended_first(&resumes(&mut st, th, &[&obj])));
    }
    assert!(st.deadlines.is_empty(), "the second's deadline went with its wait");
}

/// **A wait after the end finds it at once**, a poll among them.
#[test]
fn a_wait_after_the_end_finds_it_ended_at_once() {
    let mut st = sched_with_reserves();
    let t = inert_user_ref(1, 7);
    let obj = t.clone().erase();
    thread_ended(&mut st, &t);
    for deadline_ns in [0, 5_000, u64::MAX] {
        let answered = at_once(&mut st, &[&obj], deadline_ns);
        assert!(answered.as_ref().is_some_and(ended_first), "deadline {deadline_ns}");
    }
    assert!(st.deadlines.is_empty());
}

/// **A thread not ended is not signaled, whatever it is doing**: running, ready, blocked, suspended
/// on a fault, or marked to end as its process exits.
#[test]
fn a_thread_not_ended_is_not_signaled_whatever_it_is_doing() {
    let mut st = sched_with_reserves();
    let t = inert_user_ref(1, 7);
    let obj = t.clone().erase();
    for doing in [ThreadState::Running, ThreadState::Ready, ThreadState::Blocked, ThreadState::Suspended] {
        t.set_state(&mut st.tok, doing);
        assert!(matches!(at_once(&mut st, &[&obj], 0), Some(WaitResult::TimedOut)), "{doing:?}");
    }
    t.set_state(&mut st.tok, ThreadState::Running);
    st.current[0] = Some(t.clone());
    end_siblings(&mut st, 7);
    assert!(t.is_ending(&st.tok));
    st.current[0] = None;
    assert!(matches!(at_once(&mut st, &[&obj], 0), Some(WaitResult::TimedOut)), "marked to end");
}

/// **A waiter that gave up is gone from the thread's queue**, so its end wakes nobody, and a fifth
/// waiter at once is refused, unregistered from all it asked.
#[test]
fn a_thread_takes_four_waiters_and_keeps_none_that_gave_up() {
    let mut st = sched_with_reserves();
    let t = inert_user_ref(1, 7);
    let obj = t.clone().erase();
    let timer = new_timer();
    let timed = timer.clone().erase();
    let gave_up = waits_on(&mut st, 2, &[&obj], 1_000);
    fire_expired_deadlines(&mut st, 1_000);
    assert!(matches!(resumes(&mut st, &gave_up, &[&obj]), WaitResult::TimedOut));
    let four: std::vec::Vec<_> = (3..7).map(|tid| waits_on(&mut st, tid, &[&obj], u64::MAX)).collect();
    let refused = at_once(&mut st, &[&timed, &obj], u64::MAX);
    assert!(matches!(refused, Some(WaitResult::OutOfMemory)), "a fifth");
    assert!(timer.take_waiters(&mut st.tok).is_empty(), "unregistered from the timer");
    thread_ended(&mut st, &t);
    assert_eq!(st.ready[0].len(), 4, "the four, and not the one that gave up");
    for th in &four {
        assert!(ended_first(&resumes(&mut st, th, &[&obj])));
    }
}
