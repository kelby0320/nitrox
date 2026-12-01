//! `boot-probe`'s TLS children. Every base a thread here sets is a small offset into one static, so
//! a wrong one reads the number of the base it was and nothing faults.

use super::{start_thread, timer_nap_ms};
use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};
use libkern::abi::KIND_ILLEGAL_INSN;
use libos::thread::{self, Disposition, Stack};
use libos::{Deadline, Handle, MapReadWrite, Memory, Notify, Only, WaitSet, exit, time};

/// `arg0` of each child, which holds a copy of a page shared with `boot-probe` and a channel.
pub(super) const TLS_OWN: u64 = 0x544c_0001;
pub(super) const TLS_LOADER: u64 = 0x544c_0002;
pub(super) const TLS_SPINNER: u64 = 0x544c_0003;
pub(super) const TLS_NO_INSTRUCTION: u64 = 0x544c_0004;

const DONE: usize = 0;
const WRONG: usize = 1;
const FIRST_WRONG: usize = 2;
const SPINNING: usize = 3;
const ZEROED: usize = 4;
const RAN: usize = 5;
const TURNS: usize = 6;

fn word(page: u64, i: usize) -> &'static AtomicU64 {
    // SAFETY: `page` is the page `mapped` mapped, kept for the life of the process, and the words
    // used lie inside it; an atomic is what a page several processes write holds.
    unsafe { &*(page as *const AtomicU64).add(i) }
}

const RUNGS: usize = 16;

/// `LADDER[i]` is `i`, so a thread whose base is rung `i`'s, `8 * i`, reads `i` through `fs:`.
static LADDER: [u64; RUNGS] = {
    let mut ladder = [0; RUNGS];
    let mut i = 0;
    while i < RUNGS {
        ladder[i] = i as u64;
        i += 1;
    }
    ladder
};

/// The rung of the calling thread's TLS base: 0 for a thread that has set none.
fn rung() -> u64 {
    let found: u64;
    // SAFETY: every base a thread here sets is a rung's, so the load is of `LADDER`.
    unsafe {
        asm!(
            "mov {found}, fs:[{ladder}]",
            ladder = in(reg) LADDER.as_ptr(),
            found = lateout(reg) found,
            options(readonly, nostack, preserves_flags),
        );
    }
    found
}

/// Set the calling thread's base to `rung`'s, or end the process.
fn stand_on(rung: u64) {
    assert!((rung as usize) < RUNGS);
    // SAFETY: nothing in this program reads TLS but `rung`, for which any rung's base will do.
    if unsafe { thread::set_tls_base(8 * rung) }.is_err() {
        exit(2);
    }
}

/// Count a wrong base in `page`, and keep the first, as `(wanted << 32) | found`.
fn check(page: u64, wanted: u64) {
    let found = rung();
    if found != wanted {
        word(page, WRONG).fetch_add(1, Ordering::AcqRel);
        let first = wanted << 32 | found;
        let _ = word(page, FIRST_WRONG).compare_exchange(0, first, Ordering::AcqRel, Ordering::Relaxed);
    }
}

fn check_for(page: u64, wanted: u64, ms: u64) {
    let until = now().saturating_add(ms * 1_000_000);
    while now() < until {
        for _ in 0..10_000 {
            check(page, wanted);
        }
    }
}

fn now() -> u64 {
    time::now().unwrap_or(u64::MAX)
}

fn mapped(mem: Option<Handle<Memory, MapReadWrite>>) -> u64 {
    match mem.as_ref().map(|mem| mem.map(4096)) {
        Some(Ok(page)) => page.into_raw().0 as u64,
        _ => exit(1),
    }
}

static PAGE: AtomicU64 = AtomicU64::new(0);

fn start_on_cpu_2(entry: thread::Entry, page: u64) {
    PAGE.store(page, Ordering::Release);
    if !start_thread(entry, 1 << 2) {
        exit(1);
    }
}

/// Exit once `count` are done, or after 15 s: the parent has given up, and a spinner would go on.
fn wait_for_done(page: u64, count: u64) -> ! {
    let until = now().saturating_add(15_000_000_000);
    while word(page, DONE).load(Ordering::Acquire) < count && now() < until {
        timer_nap_ms(5);
    }
    exit(0);
}

/// The CPUs of each worker of `TLS_OWN`: two share one, two another, and two move between them.
const WORKERS: [u8; 6] = [1 << 2, 1 << 2, 1 << 3, 1 << 3, 0b1100, 0b1100];
const ROUNDS: u32 = 30;

/// `TLS_OWN`: threads with a base each, sharing two CPUs, check it through ticks and sleeps.
pub(super) fn own(mem: Option<Handle<Memory, MapReadWrite>>) -> ! {
    let page = mapped(mem);
    check(page, 0);
    for (i, cpus) in WORKERS.into_iter().enumerate() {
        PAGE.store(page, Ordering::Release);
        let started = Stack::new(4 * 4096).and_then(|stack| thread::start_on(own_worker, stack, i as u64 + 1, cpus));
        if started.is_err() {
            exit(1);
        }
    }
    wait_for_done(page, WORKERS.len() as u64)
}

extern "C" fn own_worker(_: u64, _: u64, _: u64, mine: u64) -> ! {
    let page = PAGE.load(Ordering::Acquire);
    check(page, 0);
    stand_on(mine);
    for _ in 0..ROUNDS {
        check_for(page, mine, 3);
        timer_nap_ms(1);
        check(page, mine);
    }
    word(page, DONE).fetch_add(1, Ordering::AcqRel);
    thread::exit(0)
}

const SHARED_RUNG: u64 = 5;

/// `TLS_LOADER`: on CPU 2, loads `FS` itself, which zeroes the base, and sleeps, over and over.
pub(super) fn loader(mem: Option<Handle<Memory, MapReadWrite>>) -> ! {
    let page = mapped(mem);
    start_on_cpu_2(loading, page);
    wait_for_done(page, 1)
}

extern "C" fn loading(_: u64, _: u64, _: u64, _: u64) -> ! {
    let page = PAGE.load(Ordering::Acquire);
    stand_on(SHARED_RUNG);
    while word(page, SPINNING).load(Ordering::Acquire) == 0 {
        timer_nap_ms(1);
    }
    for _ in 0..ROUNDS {
        // SAFETY: `ss` is the user data segment, which ring 3 may load, and its base is 0, a rung's.
        unsafe { asm!("mov {sel:x}, ss", "mov fs, {sel:x}", sel = out(reg) _, options(nostack, preserves_flags)) };
        if rung() == 0 {
            word(page, ZEROED).fetch_add(1, Ordering::AcqRel);
        }
        // A nap whose time has passed returns with no switch, so wait to see the spinner run since.
        let turns = word(page, TURNS).load(Ordering::Acquire);
        while word(page, TURNS).load(Ordering::Acquire) == turns {
            timer_nap_ms(1);
        }
        check(page, SHARED_RUNG);
    }
    word(page, DONE).fetch_add(1, Ordering::AcqRel);
    thread::exit(0)
}

/// `TLS_SPINNER`: on CPU 2, never blocking, so `TLS_LOADER`'s thread is always switched out to it.
pub(super) fn spinner(mem: Option<Handle<Memory, MapReadWrite>>) -> ! {
    let page = mapped(mem);
    start_on_cpu_2(spinning, page);
    wait_for_done(page, 1);
}

extern "C" fn spinning(_: u64, _: u64, _: u64, _: u64) -> ! {
    let page = PAGE.load(Ordering::Acquire);
    stand_on(SHARED_RUNG);
    word(page, SPINNING).store(1, Ordering::Release);
    while word(page, DONE).load(Ordering::Acquire) == 0 {
        check_for(page, SHARED_RUNG, 1);
        word(page, TURNS).fetch_add(1, Ordering::AcqRel);
    }
    thread::exit(0)
}

/// `TLS_NO_INSTRUCTION`: a thread reads its base by the instruction, waited for, and must fault.
pub(super) fn no_instruction(mem: Option<Handle<Memory, MapReadWrite>>, notify: Option<Handle<Notify, Only>>) -> ! {
    let page = mapped(mem);
    let Some(notify) = notify else { exit(1) };
    PAGE.store(page, Ordering::Release);
    let mut set = WaitSet::<1>::new();
    let reader = Stack::new(4 * 4096).and_then(|stack| thread::start(reads_by_instruction, stack, 0));
    let (Ok(reader), Ok(_)) = (reader, set.add(&notify)) else { exit(1) };
    let until = Deadline::at(now().saturating_add(2_000_000_000));
    while set.wait(until).is_ok_and(|s| !s.is_empty()) {
        if matches!(notify.recv(), Ok(Some(n)) if n.kind == KIND_ILLEGAL_INSN) && reader.fault_registers().is_ok() {
            word(page, DONE).fetch_add(1, Ordering::AcqRel);
            let _ = reader.settle(Disposition::Terminate(0));
            break;
        }
    }
    exit(0)
}

extern "C" fn reads_by_instruction(_: u64, _: u64, _: u64, _: u64) -> ! {
    timer_nap_ms(20);
    // SAFETY: it reads a register, or faults.
    unsafe { asm!("rdfsbase {}", out(reg) _, options(nomem, nostack, preserves_flags)) };
    word(PAGE.load(Ordering::Acquire), RAN).store(1, Ordering::Release);
    thread::exit(0)
}
