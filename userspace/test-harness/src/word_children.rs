//! `boot-probe`'s children that wait on words.

use super::timer_nap_ms;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use libos::thread::{self, Stack};
use libos::{Deadline, Handle, MapReadWrite, Memory, exit, time, word};

/// `arg0` of each child, which holds a copy of a page shared with `boot-probe` and a channel.
pub(super) const WORD_FOREVER: u64 = 0x574f_0001;
pub(super) const WORD_APART: u64 = 0x574f_0002;

/// What the shared page holds, by 64-bit word.
const WAITING: usize = 0;
const AT: usize = 1;
const ANSWER: usize = 2;
/// The word of the page itself that `WORD_APART` waits on, by 32-bit word.
const SHARED: usize = 16;

static NEVER_WOKEN: AtomicU32 = AtomicU32::new(0);
static PAGE: AtomicU64 = AtomicU64::new(0);

fn mapped(mem: Option<Handle<Memory, MapReadWrite>>) -> u64 {
    match mem.as_ref().map(|mem| mem.map(4096)) {
        Some(Ok(page)) => page.into_raw().0 as u64,
        _ => exit(1),
    }
}

fn slot(page: u64, i: usize) -> &'static AtomicU64 {
    // SAFETY: `page` is the page `mapped` mapped, kept for the life of the process, and the words
    // used lie inside it; an atomic is what a page several processes write holds.
    unsafe { &*(page as *const AtomicU64).add(i) }
}

/// `WORD_FOREVER`: three threads wait for ever, and the process exits under them.
pub(super) fn forever(mem: Option<Handle<Memory, MapReadWrite>>) -> ! {
    let page = mapped(mem);
    PAGE.store(page, Ordering::Release);
    for _ in 0..3 {
        if Stack::new(4 * 4096).and_then(|stack| thread::start(waits_for_ever, stack, 0)).is_err() {
            exit(1);
        }
    }
    while slot(page, WAITING).load(Ordering::Acquire) < 3 {
        timer_nap_ms(1);
    }
    timer_nap_ms(20);
    exit(0x574f)
}

extern "C" fn waits_for_ever(_: u64, _: u64, _: u64, _: u64) -> ! {
    slot(PAGE.load(Ordering::Acquire), WAITING).fetch_add(1, Ordering::AcqRel);
    loop {
        let _ = word::wait(&NEVER_WOKEN, 0, Deadline::NEVER);
    }
}

/// `WORD_APART`: wait 300 ms on a word of the shared page, saying where it is mapped here.
pub(super) fn apart(mem: Option<Handle<Memory, MapReadWrite>>) -> ! {
    let page = mapped(mem);
    // SAFETY: as `slot`'s, at a word none of it covers.
    let shared = unsafe { &*(page as *const AtomicU32).add(SHARED) };
    slot(page, AT).store(shared.as_ptr() as u64, Ordering::Release);
    let until = Deadline::at(time::now().unwrap_or(0) + 300_000_000);
    let answer = match word::wait(shared, 0, until) {
        Ok(false) => 1,
        Ok(true) => 2,
        Err(_) => 3,
    };
    slot(page, ANSWER).store(answer, Ordering::Release);
    exit(0)
}
