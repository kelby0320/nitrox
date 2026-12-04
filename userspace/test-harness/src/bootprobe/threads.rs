//! A yield that lets a peer run, and a detached thread giving its mapping back as it ends.

use super::words::{until, verdict_line, within};
use super::*;
use core::sync::atomic::{AtomicU64, Ordering};
use libos::thread::{self, Detachable, Stack};

static PEER_RAN: AtomicU64 = AtomicU64::new(0);
/// One more than the yields the spinner made once it had started the peer; `0` until it is done, and
/// `u64::MAX` if it could not start one.
static YIELDS: AtomicU64 = AtomicU64::new(0);

/// Start a peer on this CPU, then yield until it has run, or `limit` times: never blocking, so only a
/// yield, or the tick, gives the peer this CPU.
extern "C" fn starts_a_peer_then_yields(_: u64, _: u64, _: u64, limit: u64) -> ! {
    let peer =
        Stack::new(4 * PAGE as usize).ok().and_then(|stack| thread::start_on(marks_that_it_ran, stack, 0, 1).ok());
    if peer.is_none() {
        YIELDS.store(u64::MAX, Ordering::Release);
        thread::exit(0)
    }
    let mut counted = 0;
    while PEER_RAN.load(Ordering::Acquire) == 0 && counted < limit {
        thread::yield_now();
        counted += 1;
    }
    YIELDS.store(counted + 1, Ordering::Release);
    thread::exit(0)
}

extern "C" fn marks_that_it_ran(_: u64, _: u64, _: u64, _: u64) -> ! {
    PEER_RAN.store(1, Ordering::Release);
    thread::exit(0)
}

/// **A yield gives the CPU to a thread ready on it**: a spinner on CPU 0 starts a peer there and
/// yields, never blocking, until the peer has run, which takes a few yields, each running the next
/// ready thread. A yield that did nothing would spin until the tick, thousands of calls.
pub(super) fn a_yield_runs_a_ready_peer_test() -> bool {
    const WHAT: &[u8] = b"a yield gives the CPU to a thread ready on it";
    const FEW: u64 = 100;
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    PEER_RAN.store(0, Ordering::Release);
    YIELDS.store(0, Ordering::Release);
    let Some(mut spinner) = Stack::new(4 * PAGE as usize)
        .ok()
        .and_then(|stack| thread::spawn_on(starts_a_peer_then_yields, stack, 1_000_000, 1).ok())
    else {
        return fail(b"no spinner");
    };
    if !matches!(spinner.join(within(5_000)), Ok(Some(_))) || !until(5_000, || PEER_RAN.load(Ordering::Acquire) == 1) {
        return fail(b"the spinner or its peer had not ended in 5 s");
    }
    let yields = YIELDS.load(Ordering::Acquire);
    if yields == u64::MAX {
        return fail(b"no peer");
    }
    let yields = yields.saturating_sub(1);
    Line::new().s(b"boot-probe: the peer ran after ").u(yields).s(b" yields").end();
    match yields > FEW {
        true => fail(b"the spinner kept its CPU past a few yields"),
        false => verdict_line(WHAT, None),
    }
}

/// Where the detached thread's stack was, by an address in it; `0` until it has run.
static RAN_AT: AtomicU64 = AtomicU64::new(0);
static GO: AtomicU64 = AtomicU64::new(0);

/// Say where its stack is, then wait to be let go, so it is detached while it runs.
///
/// # Safety
/// None: it touches only its own stack and two statics.
unsafe fn says_where_then_waits(_: u64) {
    let here = 0u8;
    RAN_AT.store(core::hint::black_box(&here) as *const u8 as u64, Ordering::Release);
    while GO.load(Ordering::Acquire) == 0 {
        nap(MS);
    }
}

/// **A thread detached while it runs gives its mapping back as it ends**: a mapping of the same
/// length, larger than any gap below, is then placed where its stack was. One whose unmap never
/// landed leaves it mapped, and the new one goes above.
pub(super) fn a_detached_thread_gives_its_mapping_back_test() -> bool {
    const WHAT: &[u8] = b"a detached thread gives its mapping back as it ends";
    const STACK: usize = 250 << 20;
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    RAN_AT.store(0, Ordering::Release);
    GO.store(0, Ordering::Release);
    // SAFETY: the run touches its own stack and two statics; there is no template.
    let Ok(detached) = (unsafe { Detachable::spawn(says_where_then_waits, 0, STACK, None) }) else {
        return fail(b"no thread");
    };
    let Ok(watch) = detached.thread().duplicate(Rights::WAIT) else { return fail(b"no handle to watch it by") };
    if !until(5_000, || RAN_AT.load(Ordering::Acquire) != 0) {
        return fail(b"the thread never ran");
    }
    drop(detached);
    GO.store(1, Ordering::Release);
    if watch.ended(within(5_000)) != Ok(true) {
        return fail(b"the thread had not ended in 5 s");
    }
    let Ok(again) = Mapping::anonymous(STACK + PAGE as usize) else { return fail(b"no mapping of its length") };
    let (from, at) = (again.as_ptr() as u64, RAN_AT.load(Ordering::Acquire));
    match (from..from + again.len() as u64).contains(&at) {
        true => verdict_line(WHAT, None),
        false => fail(b"its stack was still mapped: the new mapping went elsewhere"),
    }
}
