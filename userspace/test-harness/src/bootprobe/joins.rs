//! A thread's end, waited on: before it and after it, by two at once, not on a fault, and by a
//! joiner letting the thread's stack go as it ends.

use super::words::{until, verdict_line, within};
use super::*;
use core::sync::atomic::{AtomicU64, Ordering};
use libkern::RawHandle;
use libkern::abi::{KIND_DIVIDE_BY_ZERO, KIND_ILLEGAL_INSN, KIND_SEG_FAULT, KIND_STACK_OVERFLOW, THREAD_END_HELD};
use libos::thread::{self, Disposition, Joinable, Stack};
use libos::{Notify, Thread};

/// The round of the last step a thread took before it ended.
static LAST_STEP: AtomicU64 = AtomicU64::new(0);
/// What a second waiter found, once it has: 4 where it saw the end, after the last step.
static SECOND: AtomicU64 = AtomicU64::new(0);
/// The held-end rounds: joins that returned before their thread's last step, or not in 5 s, and
/// stacks whose unmap waited out the hold.
static TOO_EARLY: AtomicU64 = AtomicU64::new(0);
static NOT_ENDED: AtomicU64 = AtomicU64::new(0);
static IN_HOLD: AtomicU64 = AtomicU64::new(0);
static JOINS_DONE: AtomicU64 = AtomicU64::new(0);

fn spawn(entry: thread::Entry, arg0: u64, cpus: u8) -> Option<Joinable> {
    thread::spawn_on(entry, Stack::new(4 * PAGE as usize).ok()?, arg0, cpus).ok()
}

/// Whether `j`'s thread ends within `ms`, its stack let go.
fn joined(j: &mut Joinable, ms: u64) -> bool {
    matches!(j.join(within(ms)), Ok(Some(_)))
}

const REFUSED: &[u8] = b"a thread's handle could not be waited on";

/// Whether `j`'s thread can be waited on at all, so a failure after is not a refusal.
fn waitable(j: &Joinable) -> bool {
    j.thread().ended(Deadline::POLL).is_ok()
}

/// A fault notification queued on `notify`, every other read and dropped.
fn a_fault_queued(notify: &Handle<Notify, Only>) -> bool {
    let faults = [KIND_SEG_FAULT, KIND_ILLEGAL_INSN, KIND_DIVIDE_BY_ZERO, KIND_STACK_OVERFLOW];
    let mut found = false;
    while let Ok(Some(n)) = notify.recv() {
        found |= faults.contains(&n.kind);
    }
    found
}

/// Nap `ms`, blocked, then take its last step.
extern "C" fn naps_then_ends(_: u64, _: u64, _: u64, ms: u64) -> ! {
    if ms > 0 {
        nap(ms * MS);
    }
    LAST_STEP.store(1, Ordering::Release);
    thread::exit(0)
}

/// Wait for the end of the thread whose handle `raw` names, saying in [`SECOND`] what it found.
extern "C" fn waits_for_its_end(_: u64, _: u64, _: u64, raw: u64) -> ! {
    // SAFETY: the test keeps the handle open until this thread has ended.
    let t = unsafe { Ref::<Thread, Only>::from_raw(RawHandle(raw), Rights::WAIT) };
    let ended = t.ended(within(5_000)).ok() == Some(true);
    SECOND.store(1 + (u64::from(ended) << 1 | LAST_STEP.load(Ordering::Acquire)), Ordering::Release);
    thread::exit(0)
}

/// **A join returns once its thread has ended**, whether it began before the end or after, and two
/// threads waiting on one handle both see it.
pub(super) fn a_join_waits_for_the_threads_end_test() -> bool {
    const WHAT: &[u8] = b"a thread's end is waited on, before it and after it, by two at once";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    LAST_STEP.store(0, Ordering::Release);
    SECOND.store(0, Ordering::Release);
    let Some(mut ending) = spawn(naps_then_ends, 50, 1 << 3) else { return fail(b"no thread") };
    if !waitable(&ending) {
        return fail(REFUSED);
    }
    let Some(mut second) = spawn(waits_for_its_end, ending.thread().raw().0, 1 << 2) else {
        return fail(b"no second waiter");
    };
    let ended = joined(&mut ending, 5_000);
    let last_step = LAST_STEP.load(Ordering::Acquire);
    if !joined(&mut second, 10_000) {
        // It may still borrow the handle `ending` holds, which must not close under it.
        core::mem::forget(ending);
        return fail(b"the second waiter on the handle did not end");
    }
    if !ended {
        return fail(b"a join before the end did not return in 5 s");
    }
    if last_step != 1 {
        return fail(b"a join returned before its thread's last step");
    }
    if SECOND.load(Ordering::Acquire) != 4 {
        return fail(b"the second waiter on the handle did not see the end");
    }

    LAST_STEP.store(0, Ordering::Release);
    let Some(mut ended) = spawn(naps_then_ends, 0, 0) else { return fail(b"no thread") };
    if !until(5_000, || ended.thread().ended(Deadline::POLL).ok() == Some(true)) {
        return fail(b"a poll did not find the end in 5 s");
    }
    let began = clock_ns();
    if !joined(&mut ended, 5_000) || clock_ns() - began > 50 * MS {
        return fail(b"a join after the end waited");
    }
    verdict_line(WHAT, None)
}

extern "C" fn faults_first(_: u64, _: u64, _: u64, _: u64) -> ! {
    nap(20 * MS);
    // SAFETY: an undefined instruction: it faults, and the thread is terminated there.
    unsafe { core::arch::asm!("ud2", options(nomem, nostack)) };
    LAST_STEP.store(1, Ordering::Release);
    thread::exit(0)
}

/// **A thread suspended on a fault has not ended**; terminated, it has.
pub(super) fn a_faulted_thread_has_not_ended_test(notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"a thread suspended on a fault has not ended, and one terminated has";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    let Some(notify) = notify else { return fail(b"no notifications") };
    let _ = a_fault_queued(notify);
    LAST_STEP.store(0, Ordering::Release);
    let mut set = WaitSet::<1>::new();
    let (Some(mut faulting), Ok(_)) = (spawn(faults_first, 0, 0), set.add(notify)) else {
        return fail(b"no thread");
    };
    if !waitable(&faulting) {
        return fail(REFUSED);
    }
    let t = faulting.thread();
    let until = within(5_000);
    let suspended = loop {
        if !set.wait(until).is_ok_and(|s| !s.is_empty()) {
            break false;
        }
        if a_fault_queued(notify) && t.fault_registers().is_ok() {
            break true;
        }
    };
    if !suspended {
        return fail(b"the thread did not fault");
    }
    if t.ended(Deadline::POLL).ok() != Some(false) || t.ended(within(50)).ok() != Some(false) {
        return fail(b"a thread suspended on a fault was waited on as ended");
    }
    if t.settle(Disposition::Terminate(5)).is_err() || !joined(&mut faulting, 5_000) {
        return fail(b"a thread terminated did not end in 5 s");
    }
    if LAST_STEP.load(Ordering::Acquire) != 0 {
        return fail(b"the thread went on past its fault");
    }
    verdict_line(WHAT, None)
}

const HELD_ROUNDS: u64 = 30;

/// Nap a millisecond, blocked; write over its stack; take its last step; end, held on its CPU.
extern "C" fn ends_held(_: u64, _: u64, _: u64, round: u64) -> ! {
    nap(MS);
    let mut scratch = [0u8; 2048];
    for (i, b) in scratch.iter_mut().enumerate() {
        // SAFETY: a byte of this frame's own array.
        unsafe { core::ptr::write_volatile(b, i as u8) };
    }
    core::hint::black_box(&scratch);
    LAST_STEP.store(round, Ordering::Release);
    thread::exit(THREAD_END_HELD)
}

/// Each round, start [`ends_held`] on CPU 3, and let its stack go the moment its join returns.
extern "C" fn joins_and_lets_go(_: u64, _: u64, _: u64, _: u64) -> ! {
    for round in 1..=HELD_ROUNDS {
        let Some(mut j) = spawn(ends_held, round, 1 << 3) else { break };
        let stack = match j.join(within(5_000)) {
            Ok(Some(stack)) => stack,
            _ => {
                NOT_ENDED.fetch_add(1, Ordering::AcqRel);
                continue;
            }
        };
        if LAST_STEP.load(Ordering::Acquire) != round {
            TOO_EARLY.fetch_add(1, Ordering::AcqRel);
        }
        let began = clock_ns();
        drop(stack);
        // Its unmap waited for the ended thread's CPU, which takes no interrupt in the hold.
        IN_HOLD.fetch_add(u64::from(clock_ns() - began > MS / 2), Ordering::AcqRel);
    }
    JOINS_DONE.store(1, Ordering::Release);
    thread::exit(0)
}

/// **A joiner may let its thread's stack go the moment the join returns**: the kernel holds the
/// ended thread on its CPU after the signal, its process's page tables loaded, and nothing faults.
pub(super) fn a_joiner_lets_a_stack_go_as_its_thread_ends_test(notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"a joiner lets its thread's stack go as the thread ends";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    let Some(notify) = notify else { return fail(b"no notifications") };
    let _ = a_fault_queued(notify);
    for count in [&LAST_STEP, &TOO_EARLY, &NOT_ENDED, &IN_HOLD, &JOINS_DONE] {
        count.store(0, Ordering::Release);
    }
    // On a CPU of its own: on the ended thread's, it could run only after the hold.
    let Some(mut joiner) = spawn(joins_and_lets_go, 0, 1 << 2) else { return fail(b"no joiner") };
    if !waitable(&joiner) {
        return fail(REFUSED);
    }
    if !until(120_000, || JOINS_DONE.load(Ordering::Acquire) == 1) || !joined(&mut joiner, 5_000) {
        return fail(b"the joins did not finish");
    }
    let held = IN_HOLD.load(Ordering::Acquire);
    let mut line = Line::new();
    line.s(b"boot-probe: ").u(held).s(b" of ").u(HELD_ROUNDS).s(b" stacks were let go in their threads' ends").end();
    if TOO_EARLY.load(Ordering::Acquire) != 0 {
        return fail(b"a join returned before its thread's last step");
    }
    if NOT_ENDED.load(Ordering::Acquire) != 0 {
        return fail(b"a thread had not ended in 5 s");
    }
    if a_fault_queued(notify) {
        return fail(b"a thread faulted");
    }
    if held < HELD_ROUNDS / 5 {
        return fail(b"too few were let go in the hold, so nothing is proved");
    }
    verdict_line(WHAT, None)
}
