//! Waits on a word of memory: no wake lost, each counted one reported, and a word paged in to be read.

use super::*;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use libkern::KError;
use libkern::abi::{KIND_CHILD_EXITED, USER_VIRT_END, WAIT_WORD};
use libos::{MapReadWrite, Memory, Notify, Timer, fs, thread, word};
use refused::words::{wait_raw, wake_raw};

/// `test-stage`'s children, by `arg0`.
const WORD_FOREVER: u64 = 0x574f_0001;
const WORD_APART: u64 = 0x574f_0002;
/// What `WORD_FOREVER` exits with, as no other child does.
const WORD_FOREVER_STATUS: i32 = 0x574f;

/// The expected value the kernel's `wait-word-gate` widens a wait's window for.
const WIDENED: u32 = 0x5749_4445;

fn code(e: KError) -> i64 {
    i64::from(e.as_i32())
}

fn within(ms: u64) -> Deadline {
    Deadline::at(clock_ns() + ms * MS)
}

/// `name=` in `/proc/sched/stats`.
fn sched_count(root: Root<'_>, name: &[u8]) -> Option<u64> {
    let stats = lookup::<File, MapRead, _>(root, "/proc/sched/stats", Rights::MAP_READ).ok()?;
    let mut text = [0u8; 4096];
    stats.map(4096).ok()?.read_into(0, &mut text).ok()?;
    let line = text.split(|&b| b == b'\n').find_map(|l| l.strip_prefix(name))?;
    Some(line.iter().take_while(|b| b.is_ascii_digit()).fold(0, |n, b| n * 10 + u64::from(b - b'0')))
}

/// Wait up to `ms` for `met`.
fn until(ms: u64, met: impl Fn() -> bool) -> bool {
    let end = clock_ns() + ms * MS;
    while !met() {
        if clock_ns() > end {
            return false;
        }
        nap(MS);
    }
    true
}

fn start(entry: thread::Entry, arg0: u64, cpus: u8) -> bool {
    thread::Stack::new(4 * PAGE as usize).and_then(|s| thread::start_on(entry, s, arg0, cpus)).is_ok()
}

fn verdict_line(what: &[u8], failed: Option<&[u8]>) -> bool {
    let mut line = Line::new();
    line.s(b"boot-probe: ").s(what);
    match failed {
        None => line.s(b" ok").end(),
        Some(why) => line.s(b" FAIL: ").s(why).end(),
    }
    failed.is_none()
}

/// **A wait looks at its word first**, and blocks only while it holds what is expected, till its
/// deadline; what is no word is refused.
pub(super) fn a_wait_looks_at_its_word_test() -> bool {
    const WHAT: &[u8] = b"a wait looks at its word before it blocks";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    let w = AtomicU32::new(5);
    let at = w.as_ptr() as u64;
    if word::wait(&w, 4, Deadline::NEVER).ok() != Some(true) {
        return fail(b"one that differs did not end it");
    }
    if word::wait(&w, 5, Deadline::POLL).ok() != Some(false) || word::wait(&w, 4, Deadline::POLL).ok() != Some(true) {
        return fail(b"a poll");
    }
    let began = clock_ns();
    let waited = word::wait(&w, 5, Deadline::at(began + 20 * MS)).ok();
    let took = clock_ns() - began;
    if waited != Some(false) || !(20 * MS..500 * MS).contains(&took) {
        return fail(b"a wait did not end at its deadline");
    }
    let refused = |at: u64, expected: u64| wait_raw(&[], &mut [], u64::MAX, at, expected);
    if (1..4).any(|i| refused(at + i, 5) != code(KError::InvalidArgument)) {
        return fail(b"a misaligned word was not refused");
    }
    if refused(USER_VIRT_END, 5) != code(KError::FaultFromUser) {
        return fail(b"a word of the kernel's was not refused");
    }
    if refused(at, 1 << 32) != code(KError::InvalidArgument) || refused(0, 5) != code(KError::InvalidArgument) {
        return fail(b"an expected value that is none was not refused");
    }
    if wake_raw(0, 1) != code(KError::InvalidArgument) || wake_raw(at + 2, 1) != code(KError::InvalidArgument) {
        return fail(b"a wake of no word was not refused");
    }
    if wake_raw(at, u64::MAX) != 0 {
        return fail(b"a wake with no one waiting woke some");
    }
    verdict_line(WHAT, None)
}

/// **A word whose page is not there is paged in and looked at**, anonymous memory's or a file's, the
/// file's waiting for its fill; one nothing pages in is refused, and not waited on.
pub(super) fn a_word_is_paged_in_test(root: Root<'_>) -> bool {
    const WHAT: &[u8] = b"a word not faulted in is paged in to be waited on";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    let here = 0u8;
    let below = (core::ptr::addr_of!(here) as u64 - 5 * (1 << 20)) & !(PAGE - 1);
    // Pages of this thread's stack, eight MiB reserved and zero as it is touched; none is, yet.
    if wait_raw(&[], &mut [], u64::MAX, below, 1) != WAIT_WORD as i64 {
        return fail(b"an untouched stack page's word is not 0");
    }
    if wait_raw(&[], &mut [], clock_ns() + 20 * MS, below - PAGE, 0) != code(KError::TimedOut) {
        return fail(b"an untouched stack page's word was not waited on");
    }

    let path = "/system/a2word";
    let Ok(file) = block_on(fs::create::<_, MapReadWrite>(root, path, 3 * PAGE, RW)) else {
        return fail(b"no file");
    };
    let (Ok(map), Some((mine, _its))) = (file.map(3 * PAGE as usize), channel()) else {
        return fail(b"the file was not mapped");
    };
    let base = map.as_ptr() as u64;
    // SAFETY: a page of a mapping held to the end of this function, and any bytes are a `Msg`;
    // nothing here reads it, so its first touch is the kernel's.
    let copied = mine.send(unsafe { &*((base + PAGE) as *const Msg) }, &mut libos::Carried::new());
    if copied.err().map(|e| e.code()) != Some(KError::FaultFromUser) {
        return fail(b"the file's page was there already");
    }
    if wait_raw(&[], &mut [], clock_ns() + 20 * MS, base + PAGE + 8, 0) != code(KError::TimedOut) {
        return fail(b"a file's page not resident was not filled and waited on");
    }
    if wait_raw(&[], &mut [], u64::MAX, base + 2 * PAGE, 1) != WAIT_WORD as i64 {
        return fail(b"a file's word is not 0");
    }

    let unmapped = base + PAGE;
    drop(map);
    // The page below a mapping placed anywhere, as a stack's guard is.
    let Some((_held, above)) = shared_page() else { return fail(b"no page") };
    let guard = above.as_ptr() as u64 - PAGE;
    for at in [unmapped, guard, PAGE] {
        for deadline in [0, u64::MAX] {
            if wait_raw(&[], &mut [], deadline, at, 0) != code(KError::FaultFromUser) {
                return fail(b"a word on no page was not a fault");
            }
        }
    }
    verdict_line(WHAT, None)
}

static WORD: AtomicU32 = AtomicU32::new(0);
static TURN: AtomicU32 = AtomicU32::new(0);
static ROUND: AtomicU64 = AtomicU64::new(0);
static ANSWERED: AtomicU64 = AtomicU64::new(0);
static WAKER: AtomicU64 = AtomicU64::new(0);
static LOST: AtomicU64 = AtomicU64::new(0);
static FINISHED: AtomicU64 = AtomicU64::new(0);
static BOTH: AtomicU64 = AtomicU64::new(0);

/// All of the above at 0, for the next test.
fn fresh() {
    for word in [&WORD, &TURN] {
        word.store(0, Ordering::Release);
    }
    for count in [&ROUND, &ANSWERED, &WAKER, &LOST, &FINISHED, &BOTH] {
        count.store(0, Ordering::Release);
    }
}

const WIDE_ROUNDS: u64 = 50;

/// Wait on [`WORD`] once a round, its window held open.
extern "C" fn waits_widened(_: u64, _: u64, _: u64, _: u64) -> ! {
    for round in 1..=WIDE_ROUNDS {
        WORD.store(WIDENED, Ordering::Release);
        ROUND.store(round, Ordering::Release);
        if word::wait(&WORD, WIDENED, within(1_000)).ok() != Some(true) {
            LOST.fetch_add(1, Ordering::AcqRel);
        }
        while WORD.load(Ordering::Acquire) == WIDENED {
            core::hint::spin_loop();
        }
        ANSWERED.store(round, Ordering::Release);
    }
    FINISHED.fetch_add(1, Ordering::AcqRel);
    thread::exit(0)
}

const TURNS: u32 = 4_000;

/// Take turns with another CPU on [`TURN`]: `arg0` is whose are this one's.
extern "C" fn takes_turns(_: u64, _: u64, _: u64, mine: u64) -> ! {
    for _ in 0..TURNS {
        loop {
            let now = TURN.load(Ordering::Acquire);
            if u64::from(now % 2) == mine {
                break;
            }
            if word::wait(&TURN, now, within(2_000)).ok() != Some(true) {
                LOST.fetch_add(1, Ordering::AcqRel);
                break;
            }
        }
        TURN.fetch_add(1, Ordering::AcqRel);
        let _ = word::wake(&TURN, 1);
    }
    FINISHED.fetch_add(1, Ordering::AcqRel);
    thread::exit(0)
}

/// **No wake is lost**: one put between a wait's look at its word and its sleep, and those two CPUs
/// give each other as fast as they run.
pub(super) fn no_wake_is_lost_test() -> bool {
    const WHAT: &[u8] = b"no wake on a word is lost";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    fresh();
    if !start(waits_widened, 0, 1 << 2) {
        return fail(b"no thread");
    }
    let mut met = 0;
    let end = clock_ns() + 120_000 * MS;
    for round in 1..=WIDE_ROUNDS {
        while ROUND.load(Ordering::Acquire) < round && clock_ns() < end {
            core::hint::spin_loop();
        }
        // Into the window: past the look, short of the sleep.
        let into = clock_ns() + MS / 5;
        while clock_ns() < into {
            core::hint::spin_loop();
        }
        WORD.store(0, Ordering::Release);
        met += word::wake(&WORD, 1).unwrap_or(0);
        while ANSWERED.load(Ordering::Acquire) < round && clock_ns() < end {
            core::hint::spin_loop();
        }
    }
    if !until(5_000, || FINISHED.load(Ordering::Acquire) == 1) {
        return fail(b"the waits did not finish");
    }
    let mut line = Line::new();
    line.s(b"boot-probe: ").u(met as u64).s(b" of ").u(WIDE_ROUNDS).s(b" wakes met a wait whose window was open").end();
    if LOST.load(Ordering::Acquire) != 0 {
        return fail(b"one that came in a wait's window was");
    }
    if met == 0 {
        return fail(b"none met a wait's window, so nothing is proved");
    }
    fresh();
    if !start(takes_turns, 0, 1 << 2) || !start(takes_turns, 1, 1 << 3) {
        return fail(b"no thread");
    }
    if !until(120_000, || FINISHED.load(Ordering::Acquire) == 2) {
        return fail(b"the turns did not finish");
    }
    match LOST.load(Ordering::Acquire) {
        0 => verdict_line(WHAT, None),
        _ => fail(b"one between two CPUs taking turns was"),
    }
}

extern "C" fn waits_once(_: u64, _: u64, _: u64, _: u64) -> ! {
    if word::wait(&WORD, 0, within(10_000)).ok() != Some(true) {
        LOST.fetch_add(1, Ordering::AcqRel);
    }
    FINISHED.fetch_add(1, Ordering::AcqRel);
    thread::exit(0)
}

/// **A wake ends as many waits as it is asked to**, and says how many; the kernel counts both.
pub(super) fn a_wake_takes_its_count_test(root: Root<'_>) -> bool {
    const WHAT: &[u8] = b"a wake ends as many waits as it is asked to";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    fresh();
    let counts = || Some((sched_count(root, b"word_waits=")?, sched_count(root, b"word_wakes=")?));
    let Some((waits, wakes)) = counts() else { return fail(b"no counts") };
    if !(0..4).all(|_| start(waits_once, 0, 0)) {
        return fail(b"no threads");
    }
    if !until(5_000, || counts().is_some_and(|(w, _)| w == waits + 4)) {
        return fail(b"four waits were not counted");
    }
    let done = |n| until(2_000, || FINISHED.load(Ordering::Acquire) == n);
    if word::wake(&WORD, 0).ok() != Some(0) || word::wake(&WORD, 3).ok() != Some(3) || !done(3) {
        return fail(b"three of four");
    }
    nap(20 * MS);
    if FINISHED.load(Ordering::Acquire) != 3 {
        return fail(b"the fourth was woken too");
    }
    if word::wake(&WORD, usize::MAX).ok() != Some(1) || !done(4) {
        return fail(b"the fourth");
    }
    if LOST.load(Ordering::Acquire) != 0 {
        return fail(b"a wait woken did not say so");
    }
    if counts() != Some((waits + 4, wakes + 4)) {
        return fail(b"four wakes were not counted");
    }
    verdict_line(WHAT, None)
}

const DEADLINE_ROUNDS: u64 = 150;

/// Wait once a round for 10 ms on a word that never changes: woken, or not.
extern "C" fn waits_to_a_deadline(_: u64, _: u64, _: u64, _: u64) -> ! {
    for round in 1..=DEADLINE_ROUNDS {
        ROUND.store(round, Ordering::Release);
        let woken = word::wait(&WORD, 0, within(10)).ok() == Some(true);
        ANSWERED.store(round << 1 | u64::from(woken), Ordering::Release);
        // The round's wake is over before another wait begins, which it would count instead.
        while WAKER.load(Ordering::Acquire) < round {
            core::hint::spin_loop();
        }
    }
    FINISHED.fetch_add(1, Ordering::AcqRel);
    thread::exit(0)
}

/// **A wait woken as its deadline comes reports the wake exactly if the wake counted it.**
pub(super) fn a_counted_wake_is_reported_test() -> bool {
    const WHAT: &[u8] = b"a wake that counts a wait is the one it reports";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    fresh();
    if !start(waits_to_a_deadline, 0, 1 << 2) {
        return fail(b"no thread");
    }
    let (mut woken, mut apart) = (0, 0);
    let end = clock_ns() + 60_000 * MS;
    for round in 1..=DEADLINE_ROUNDS {
        while ROUND.load(Ordering::Acquire) < round && clock_ns() < end {
            core::hint::spin_loop();
        }
        // Around the tick that ends the wait, 10 to 20 ms on, a little later each round.
        let at = clock_ns() + (8 * MS) + round * 80_000;
        while clock_ns() < at {
            core::hint::spin_loop();
        }
        let counted = word::wake(&WORD, 1).unwrap_or(9) as u64;
        WAKER.store(round, Ordering::Release);
        while ANSWERED.load(Ordering::Acquire) >> 1 < round && clock_ns() < end {
            core::hint::spin_loop();
        }
        let answered = ANSWERED.load(Ordering::Acquire);
        woken += counted;
        apart += u64::from(answered != (round << 1 | counted));
    }
    if !until(5_000, || FINISHED.load(Ordering::Acquire) == 1) {
        return fail(b"the waits did not finish");
    }
    let mut line = Line::new();
    line.s(b"boot-probe: ").u(woken).s(b" of ").u(DEADLINE_ROUNDS).s(b" waits were woken before their deadline").end();
    if apart != 0 {
        return fail(b"a wait and the wake that met it did not agree");
    }
    if woken == 0 || woken == DEADLINE_ROUNDS {
        return fail(b"all were one or all the other, so no wake met a deadline");
    }
    verdict_line(WHAT, None)
}

extern "C" fn wakes_once(_: u64, _: u64, _: u64, _: u64) -> ! {
    nap(20 * MS);
    BOTH.store(word::wake(&WORD, 1).unwrap_or(9) as u64, Ordering::Release);
    FINISHED.fetch_add(1, Ordering::AcqRel);
    thread::exit(0)
}

/// **A wait on a handle and a word ends with either, and says which, or both.**
pub(super) fn a_word_beside_a_handle_test() -> bool {
    const WHAT: &[u8] = b"a wait on a handle and a word ends with either";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    fresh();
    let Ok(timer) = Handle::<Timer, Only>::create() else { return fail(b"no timer") };
    let handles = [timer.as_ref().raw().0];
    let mut result = [0u8; 24];
    let mut wait =
        |expected: u64| wait_raw(&handles, &mut result, clock_ns() + 5_000 * MS, WORD.as_ptr() as u64, expected);
    if timer.set(clock_ns() + 20 * MS).is_err() || wait(0) != 1 {
        return fail(b"the handle alone");
    }
    if wait(1) != WAIT_WORD as i64 + 1 {
        return fail(b"a handle signaled and a word that differs");
    }
    if timer.set(clock_ns() + 60_000 * MS).is_err() || wait(1) != WAIT_WORD as i64 {
        return fail(b"a word that differs alone");
    }
    if !start(wakes_once, 0, 1 << 2) || wait(0) != WAIT_WORD as i64 {
        return fail(b"a wake alone");
    }
    if !until(2_000, || FINISHED.load(Ordering::Acquire) == 1) || BOTH.load(Ordering::Acquire) != 1 {
        return fail(b"the wake did not count it");
    }
    verdict_line(WHAT, None)
}

/// The 64-bit word `i` of a page a child shares.
fn shared_word(page: &Mapping<MapReadWrite>, i: usize) -> u64 {
    let mut bytes = [0u8; 8];
    let _ = page.read_into(8 * i, &mut bytes);
    u64::from_le_bytes(bytes)
}

fn child(root: Root<'_>, kind: u64) -> Option<(Chan, Handle<Memory, MapReadWrite>, Mapping<MapReadWrite>)> {
    let (mem, page) = shared_page()?;
    let (mine, its) = channel()?;
    spawn_stage(root, kind, Some(&mem), its).then_some((mine, mem, page))
}

/// **A process's exit ends its threads' waits on words**: the last thread out tells its parent, where
/// its handles close as the exit begins.
pub(super) fn an_exit_ends_waits_on_words_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"a process exiting ends its threads' waits on words";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    let Some(notify) = notify else { return fail(b"no notifications") };
    while matches!(notify.recv(), Ok(Some(_))) {}
    let Some((_mine, _mem, page)) = child(root, WORD_FOREVER) else { return fail(b"no child") };
    let ended = until(10_000, || {
        while let Ok(Some(n)) = notify.recv() {
            if n.kind == KIND_CHILD_EXITED && n.body[8..12] == WORD_FOREVER_STATUS.to_le_bytes() {
                return true;
            }
        }
        false
    });
    if shared_word(&page, 0) != 3 {
        return fail(b"its threads did not wait");
    }
    if !ended {
        return fail(b"it had not ended in 10 s");
    }
    verdict_line(WHAT, None)
}

/// **A wait is its process's alone**, though two processes map its word.
pub(super) fn a_wait_is_its_processes_test(root: Root<'_>) -> bool {
    const WHAT: &[u8] = b"a wait on a word is its own process's alone";
    let fail = |why: &[u8]| verdict_line(WHAT, Some(why));
    let Some((mine, _mem, page)) = child(root, WORD_APART) else { return fail(b"no child") };
    if !until(5_000, || shared_word(&page, 1) != 0) {
        return fail(b"the child did not wait");
    }
    nap(50 * MS);
    let woken = wake_raw(shared_word(&page, 1), u64::MAX) + wake_raw(page.as_ptr() as u64 + 64, u64::MAX);
    if !peer_gone_by(&mine, clock_ns() + 10_000 * MS) {
        return fail(b"the child had not gone in 10 s");
    }
    if woken != 0 || shared_word(&page, 2) != 1 {
        return fail(b"another process's wake ended it");
    }
    verdict_line(WHAT, None)
}
