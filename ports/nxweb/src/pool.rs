//! Threads taking queued work, at most `live` of it at once. A thread whose work was stopped while
//! it waits on the network cannot be woken, so it no longer counts: another is started in its
//! place, while at most `stuck_max` are held so; past that, new work waits.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

/// Whether a piece of work has been stopped.
pub type Stopped = Arc<dyn Fn() -> bool + Send + Sync>;

/// A piece of work: whether it was stopped, and what it does.
pub struct Work {
    /// Asked of it while it runs, to see whether its thread still counts.
    pub stopped: Stopped,
    /// What it does, on a thread of the pool's.
    pub run: Box<dyn FnOnce() + Send>,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Work>,
    running: Vec<(u64, Stopped)>,
    threads: usize,
    next: u64,
}

impl State {
    fn stuck(&self) -> usize {
        self.running.iter().filter(|(_, stopped)| stopped()).count()
    }
}

/// The threads, started as work comes.
pub struct Pool {
    state: Mutex<State>,
    ready: Condvar,
    live: usize,
    stuck_max: usize,
}

impl Pool {
    /// A pool running `live` pieces at once, with `stuck_max` threads more for those stopped.
    pub fn new(live: usize, stuck_max: usize) -> Arc<Pool> {
        Arc::new(Pool { state: Mutex::new(State::default()), ready: Condvar::new(), live, stuck_max })
    }

    /// Queue `work`.
    pub fn push(self: &Arc<Self>, work: Work) {
        let mut state = self.lock();
        state.waiting.push_back(work);
        self.wake(&mut state);
    }

    /// Queue `work` in place of any not yet started, which is dropped.
    pub fn replace(self: &Arc<Self>, work: Work) {
        let mut state = self.lock();
        state.waiting.clear();
        state.waiting.push_back(work);
        self.wake(&mut state);
    }

    /// Some work may have been stopped: start threads for what waits, if the stuck leave too few.
    pub fn stopped(self: &Arc<Self>) {
        let mut state = self.lock();
        self.wake(&mut state);
    }

    /// How many threads it has: the test's window on it.
    #[cfg(test)]
    pub fn threads(&self) -> usize {
        self.lock().threads
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wake the idle, and start as many threads as what waits needs beyond them, the stuck aside.
    fn wake(self: &Arc<Self>, state: &mut State) {
        self.ready.notify_all();
        let counted = state.threads - state.stuck();
        let wanted = state.waiting.len().saturating_sub(state.threads - state.running.len());
        let room = (self.live + self.stuck_max).saturating_sub(state.threads);
        for _ in 0..wanted.min(self.live.saturating_sub(counted)).min(room) {
            state.threads += 1;
            let pool = self.clone();
            std::thread::spawn(move || pool.work());
        }
    }

    /// A thread: take work while fewer than `live` pieces run unstopped, and leave once more
    /// threads count than `live` needs.
    fn work(self: Arc<Self>) {
        let mut state = self.lock();
        loop {
            let unstopped = state.running.len() - state.stuck();
            if unstopped < self.live
                && let Some(work) = state.waiting.pop_front()
            {
                let id = state.next;
                state.next += 1;
                state.running.push((id, work.stopped.clone()));
                drop(state);
                (work.run)();
                state = self.lock();
                state.running.retain(|(running, _)| *running != id);
                self.ready.notify_all();
                continue;
            }
            if state.threads - state.stuck() > self.live {
                state.threads -= 1;
                return;
            }
            state = self.ready.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests;
