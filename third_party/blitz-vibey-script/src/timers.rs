//! Timer support (`setTimeout` / `setInterval` / `requestAnimationFrame`)

use blitz_traits::time::Timestamp;
use boa_engine::JsValue;
use boa_engine::object::JsObject;
use web_time::Duration;

pub(crate) struct Timer {
    pub id: u64,
    pub deadline: Timestamp,
    /// `Some` for `setInterval` timers, which reschedule themselves.
    pub interval: Option<Duration>,
    pub callback: JsObject,
    pub args: Vec<JsValue>,
}

#[derive(Default)]
pub(crate) struct TimerQueue {
    next_id: u64,
    timers: Vec<Timer>,
}

impl TimerQueue {
    pub fn add(
        &mut self,
        now: Timestamp,
        delay: Duration,
        interval: Option<Duration>,
        callback: JsObject,
        args: Vec<JsValue>,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.timers.push(Timer {
            id,
            deadline: now + delay,
            interval,
            callback,
            args,
        });
        id
    }

    pub fn remove(&mut self, id: u64) {
        self.timers.retain(|timer| timer.id != id);
    }

    /// The deadline of the timer which is due soonest (if any)
    pub fn next_deadline(&self) -> Option<Timestamp> {
        self.timers.iter().map(|timer| timer.deadline).min()
    }

    /// Nitrox: timers taken due and not run, back in the queue as they were. An interval's is
    /// already rescheduled by [`take_due`](Self::take_due), and that firing is let go.
    pub fn put_back(&mut self, timers: impl Iterator<Item = Timer>) {
        self.timers
            .extend(timers.filter(|timer| timer.interval.is_none()));
    }

    /// Remove and return all timers that are due at `now`, soonest first.
    /// Interval timers are rescheduled.
    pub fn take_due(&mut self, now: Timestamp) -> Vec<Timer> {
        let mut due: Vec<Timer> = Vec::new();
        let mut idx = 0;
        while idx < self.timers.len() {
            if self.timers[idx].deadline <= now {
                due.push(self.timers.swap_remove(idx));
            } else {
                idx += 1;
            }
        }

        // Reschedule interval timers
        for timer in &due {
            if let Some(interval) = timer.interval {
                self.timers.push(Timer {
                    id: timer.id,
                    deadline: now + interval.max(Duration::from_millis(1)),
                    interval: timer.interval,
                    callback: timer.callback.clone(),
                    args: timer.args.clone(),
                });
            }
        }

        // Nitrox: timers due together run in the order they were set, as HTML has them: `swap_remove`
        // above reorders them, and their ids are in that order.
        due.sort_by_key(|timer| (timer.deadline, timer.id));
        due
    }
}
