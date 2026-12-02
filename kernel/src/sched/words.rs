//! Waits on a word of memory, and the wakes that end them.
//!
//! A waiter reads the word and joins the table under one `SCHED` hold, and a waker writes it before
//! it takes `SCHED`: the waiter sees the write or the waker sees the waiter, so no wake is lost.

use super::*;
use crate::mm::VirtAddr;
use crate::mm::user_access::{UserPtr, load_user_word};

/// A word a thread waits on, and what it must hold for the thread to block.
#[derive(Clone, Copy)]
pub struct Word {
    at: UserPtr<u32>,
    expected: u32,
}

impl Word {
    /// The word at `at`, a wait on which blocks while it holds `expected`.
    pub fn new(at: UserPtr<u32>, expected: u32) -> Word {
        Word { at, expected }
    }

    /// Where it is, in the process of the thread that waits.
    pub(super) fn addr(&self) -> u64 {
        self.at.as_u64()
    }

    /// Where it is, to page in.
    pub fn page(&self) -> VirtAddr {
        VirtAddr::new(self.at.as_u64())
    }

    /// Whether it holds what is expected; `None` where its page is not present.
    pub(super) fn holds(&self) -> Option<bool> {
        Some(load_user_word(self.at)? == self.expected)
    }

    /// In a test kernel, hold a wait that asks for it a millisecond between its read and its
    /// registration, for a wake to fall there: `SCHED`'s hold keeps it out.
    pub(super) fn widen_window(&self) {
        #[cfg(feature = "wait-word-gate")]
        if self.expected == crate::libkern::io_result::WAIT_WORD_WIDENED {
            use crate::arch::timer::ArchTimer;
            let until = crate::arch::Timer::read_ns() + 1_000_000;
            while crate::arch::Timer::read_ns() < until {
                core::hint::spin_loop();
            }
        }
    }
}

/// One thread's wait on a word, from its block to its wake or its own resumption. A `usize` keeps the
/// table `Send`; the thread is only compared, never followed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Waiter {
    pid: u32,
    word: u64,
    thread: usize,
}

/// Every thread blocked on a word, in the order they blocked. A thread waits on one at most, so it
/// holds every thread's.
pub(super) struct WordWaiters {
    list: Reserved<Waiter>,
    /// Waits that blocked, and waiters woken, since boot.
    pub(super) waits: u64,
    pub(super) wakes: u64,
}

/// A place for each thread a wait may block.
const WORD_RESERVE: usize = MAX_THREADS + MAX_CPUS;

impl WordWaiters {
    /// A table of no room, until [`init`](super::init) reserves one.
    pub(super) const fn unreserved() -> WordWaiters {
        WordWaiters { list: Reserved::unreserved(), waits: 0, wakes: 0 }
    }

    pub(super) fn reserved() -> Result<WordWaiters, AllocError> {
        Ok(WordWaiters { list: Reserved::with_capacity(WORD_RESERVE)?, waits: 0, wakes: 0 })
    }

    /// `thread` of process `pid` blocks on `word`.
    pub(super) fn add(&mut self, pid: u32, word: u64, thread: *const Thread) {
        push_reserved(&mut self.list, Waiter { pid, word, thread: thread as usize }, "waits on words");
        self.waits += 1;
    }

    /// Take `thread` out, if no wake has.
    pub(super) fn remove(&mut self, thread: *const Thread) {
        if let Some(i) = self.list.iter().position(|w| w.thread == thread as usize) {
            self.list.remove(i);
        }
    }

    /// The first waiter on `pid`'s `word` at or past place `from`: its place, and its thread.
    fn next(&self, pid: u32, word: u64, from: usize) -> Option<(usize, *const Thread)> {
        let i = from + self.list.get(from..)?.iter().position(|w| (w.pid, w.word) == (pid, word))?;
        Some((i, self.list[i].thread as *const Thread))
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.list.len()
    }
}

/// Wake up to `count` of the threads of process `pid` blocked on `word`, the longest blocked first:
/// how many. **One its deadline, a signal or its process's exit has claimed is left to it**, neither
/// woken nor counted, so a thread counted is one that reports the wake.
pub(super) fn wake_word_in(g: &mut SchedState, pid: u32, word: u64, count: u64) -> u64 {
    let (mut woken, mut from) = (0, 0);
    while woken < count
        && let Some((i, thread)) = g.words.next(pid, word, from)
    {
        // The claimed have left `blocked`, and take themselves out of the table as they resume.
        let Some(r) = take_blocked(g, thread) else {
            from = i + 1;
            continue;
        };
        g.words.list.remove(i);
        let claimed = r.wait_try_wake();
        debug_assert!(claimed, "a blocked thread is one no waker has claimed");
        r.wait_mark_word(&mut g.tok);
        ready_woken(g, r);
        woken += 1;
    }
    g.words.wakes += woken;
    woken
}

/// Wake up to `count` of the calling process's threads waiting on `word`: how many.
pub fn wake_word(word: UserPtr<u32>, count: u64) -> u64 {
    wake_running_process(&mut SCHED.lock(), word.as_u64(), count)
}

/// [`wake_word_in`] for the process of the thread `g` runs.
pub(super) fn wake_running_process(g: &mut SchedState, word: u64, count: u64) -> u64 {
    let pid = g.running().0.owner_pid();
    wake_word_in(g, pid, word, count)
}
