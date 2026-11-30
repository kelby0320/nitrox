//! The per-device event ring: **whole records in, whole records out, losses announced**.
//!
//! `docs/architecture/input-subsystem.md` §3a. [`InputEvent`](crate::libkern::input::InputEvent) is
//! **fixed-size** with no sync word, so one byte lost at a non-record boundary (what the console's
//! byte ring does when full) misaligns the stream *permanently*. So overflow discards the **oldest
//! whole record** — the newest are what a user is waiting to see — and the next drain is preceded
//! by [`SYN_DROPPED`](crate::libkern::input::SYN_DROPPED) so the consumer discards accumulated
//! state rather than carrying a phantom held key.

use crate::libkern::input::{EV_SYN, INPUT_EVENT_LEN, InputEvent, SYN_REPORT};

/// Events held per device.
///
/// Sized against a burst: 128 is roughly a second of a PS/2 mouse (100 reports a second, up to
/// three events each); **a USB mouse polled every millisecond fills it in about 32 ms**. A consumer
/// that falls further behind learns of it by `SYN_DROPPED` — for relative motion, a loss: this ring
/// does not carry motion forward as `input-server` does.
pub const RING_EVENTS: usize = 128;

/// A fixed-capacity ring of whole [`InputEvent`]s with loss announcement.
pub struct EventRing {
    buf: [InputEvent; RING_EVENTS],
    head: usize,
    len: usize,
    /// Whole records discarded since the last announcement, `0` when nothing is owed.
    lost: u32,
}

impl EventRing {
    /// An empty ring.
    pub const fn new() -> Self {
        Self { buf: [InputEvent { kind: 0, code: 0, value: 0, time_ns: 0 }; RING_EVENTS], head: 0, len: 0, lost: 0 }
    }

    /// Events currently buffered.
    pub fn len(&self) -> usize {
        self.len
    }

    /// True when the ring holds nothing to deliver.
    ///
    /// **Deliberately just `len == 0`**: `lost` is only incremented when the ring is *full* and
    /// that same push refills the slot, so `lost > 0` implies `len == RING_EVENTS`; and
    /// [`drain_into`](Self::drain_into) clears `lost` before it removes anything. So `len == 0`
    /// already implies nothing is owed.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Push one event, discarding the oldest whole record if the ring is full.
    pub fn push(&mut self, e: InputEvent) {
        if self.len == RING_EVENTS {
            self.head = (self.head + 1) % RING_EVENTS;
            self.len -= 1;
            self.lost = self.lost.saturating_add(1);
        }
        let tail = (self.head + self.len) % RING_EVENTS;
        self.buf[tail] = e;
        self.len += 1;
        debug_assert!(self.lost == 0 || self.len == RING_EVENTS, "a loss implies a full ring");
    }

    /// Push a group, all-or-nothing: half a `SYN`-terminated group (a click with no coordinates) is
    /// worse than none, so a group that does not fit makes room by discarding oldest records — a
    /// loss announced — rather than truncating.
    pub fn push_group(&mut self, group: &[InputEvent]) {
        debug_assert!(group.len() <= RING_EVENTS, "a group larger than the ring cannot be atomic");
        for &e in group {
            self.push(e);
        }
    }

    /// How many records a drain with `room` takes: all, or to the end of the last group that fits.
    /// A group larger than `room` is cut: a reader with a smaller buffer is not stuck.
    fn whole_groups(&self, room: usize) -> usize {
        let room = room.min(self.len);
        let ends = |i: &usize| {
            let e = self.buf[(self.head + i) % RING_EVENTS];
            e.kind == EV_SYN && e.code == SYN_REPORT
        };
        if room == self.len { room } else { (0..room).rfind(ends).map_or(room, |i| i + 1) }
    }

    /// Drain whole records, and whole groups while they fit, into `dst`, which is truncated to a
    /// whole number of records.
    ///
    /// Returns bytes written. When a loss is owed, the **first** record written is `SYN_DROPPED`,
    /// so the consumer resynchronises before interpreting anything past the gap.
    pub fn drain_into(&mut self, dst: &mut [u8], now_ns: u64) -> usize {
        let capacity = dst.len() / INPUT_EVENT_LEN;
        if capacity == 0 {
            return 0;
        }
        let mut written = 0usize;
        let mut put = |e: InputEvent, written: &mut usize| {
            let off = *written * INPUT_EVENT_LEN;
            let mut b = [0u8; INPUT_EVENT_LEN];
            e.write(&mut b);
            dst[off..off + INPUT_EVENT_LEN].copy_from_slice(&b);
            *written += 1;
        };

        if self.lost > 0 {
            put(InputEvent::dropped(self.lost as i32, now_ns), &mut written);
            self.lost = 0;
        }
        for _ in 0..self.whole_groups(capacity - written) {
            let e = self.buf[self.head];
            self.head = (self.head + 1) % RING_EVENTS;
            self.len -= 1;
            put(e, &mut written);
        }
        written * INPUT_EVENT_LEN
    }
}

impl Default for EventRing {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libkern::input::*;

    const SCRATCH: usize = (RING_EVENTS + 4) * INPUT_EVENT_LEN;

    fn ev(n: u16) -> InputEvent {
        InputEvent::key(n, KEY_PRESS, n as u64)
    }

    fn drain(r: &mut EventRing, records: usize, out: &mut [InputEvent]) -> usize {
        let mut buf = [0u8; SCRATCH];
        let cap = (records * INPUT_EVENT_LEN).min(SCRATCH);
        let n = r.drain_into(&mut buf[..cap], 999);
        let count = n / INPUT_EVENT_LEN;
        for (i, chunk) in buf[..n].as_chunks::<INPUT_EVENT_LEN>().0.iter().enumerate() {
            out[i] = InputEvent::read(chunk).expect("whole record");
        }
        count
    }

    #[test]
    fn events_come_out_in_order() {
        let mut r = EventRing::new();
        for i in 1..=3 {
            r.push(ev(i));
        }
        let mut out = [InputEvent::default(); 8];
        assert_eq!(drain(&mut r, 8, &mut out), 3);
        assert_eq!(&out[..3], &[ev(1), ev(2), ev(3)]);
        assert!(r.is_empty());
    }

    #[test]
    fn a_drain_never_writes_a_partial_record() {
        // A destination of 1.5 records must yield exactly one, not one and a half.
        let mut r = EventRing::new();
        r.push(ev(1));
        r.push(ev(2));
        let mut buf = [0u8; INPUT_EVENT_LEN + INPUT_EVENT_LEN / 2];
        let n = r.drain_into(&mut buf, 0);
        assert_eq!(n, INPUT_EVENT_LEN, "one whole record, the half discarded from the count");
        assert_eq!(r.len(), 1, "and the second event is still buffered");
    }

    /// **A drain ends on a group's `SYN`**, at each room that cuts one, and after a loss marker too.
    #[test]
    fn a_drain_cuts_no_group_it_could_have_ended() {
        let group = |n: u16, len: u16| -> Vec<InputEvent> {
            let syn = InputEvent::syn(n as u64);
            (1..len).map(|i| ev(n * 10 + i)).chain([syn]).collect()
        };
        let filled = || {
            let mut r = EventRing::new();
            for n in 0..10 {
                r.push_group(&group(n, 3));
            }
            r.push_group(&group(10, 4));
            r
        };
        for (room, took) in [(30, 30), (31, 30), (32, 30), (33, 30), (34, 34), (64, 34), (2, 2)] {
            let mut r = filled();
            let mut out = [InputEvent::default(); 64];
            let n = drain(&mut r, room, &mut out);
            assert_eq!(n, took, "room for {room}");
            let rest = drain(&mut r, 64, &mut out[n..]);
            assert_eq!(n + rest, 34, "and the rest after it");
            let groups: Vec<InputEvent> = (0..10).flat_map(|n| group(n, 3)).chain(group(10, 4)).collect();
            assert_eq!(out[..34], groups[..], "room for {room}");
        }
        let mut r = filled();
        let mut out = [InputEvent::default(); 64];
        let n = drain(&mut r, 2, &mut out);
        assert_eq!(out[n - 1].code, 2, "a group too long for the room is cut, not stuck");

        let mut r = EventRing::new();
        for n in 0..43 {
            r.push_group(&group(n % 50, 3));
        }
        let n = drain(&mut r, 8, &mut out);
        assert_eq!(out[0].code, SYN_DROPPED, "the loss first");
        assert_eq!(out[n - 1].kind, EV_SYN, "and then whole groups");
        assert!(n < 8, "not the first record of the next");
    }

    #[test]
    fn a_destination_too_small_for_one_record_takes_nothing() {
        let mut r = EventRing::new();
        r.push(ev(1));
        let mut buf = [0u8; INPUT_EVENT_LEN - 1];
        assert_eq!(r.drain_into(&mut buf, 0), 0);
        assert_eq!(r.len(), 1, "and nothing was consumed");
    }

    #[test]
    fn overflow_discards_the_oldest_whole_record() {
        let mut r = EventRing::new();
        for i in 0..RING_EVENTS as u16 + 3 {
            r.push(ev(i));
        }
        let mut out = [InputEvent::default(); RING_EVENTS + 4];
        let n = drain(&mut r, RING_EVENTS + 4, &mut out);
        assert_eq!(out[0], InputEvent::dropped(3, 999), "the loss is announced first");
        assert_eq!(out[1], ev(3), "the three oldest went, not the three newest");
        assert_eq!(out[n - 1], ev(RING_EVENTS as u16 + 2));
    }

    #[test]
    fn syn_dropped_precedes_the_survivors_not_follows_them() {
        // A consumer must resynchronise *before* interpreting anything past the gap.
        let mut r = EventRing::new();
        for i in 0..RING_EVENTS as u16 + 1 {
            r.push(ev(i));
        }
        let mut out = [InputEvent::default(); 4];
        assert_eq!(drain(&mut r, 2, &mut out), 2);
        assert_eq!(out[0].kind, EV_SYN);
        assert_eq!(out[0].code, SYN_DROPPED);
        assert_eq!(out[1], ev(1), "then the oldest survivor");
    }

    #[test]
    fn a_loss_is_announced_once() {
        let mut r = EventRing::new();
        for i in 0..RING_EVENTS as u16 + 1 {
            r.push(ev(i));
        }
        let mut out = [InputEvent::default(); RING_EVENTS + 4];
        let n = drain(&mut r, RING_EVENTS + 1, &mut out);
        assert_eq!(out[0].code, SYN_DROPPED);
        assert!(n > 1);
        r.push(ev(0xFF));
        let n2 = drain(&mut r, 4, &mut out);
        assert_eq!(n2, 1, "no second announcement for the same gap");
        assert_eq!(out[0], ev(0xFF));
    }

    #[test]
    fn a_loss_is_only_ever_recorded_by_a_full_ring() {
        // The invariant that makes `is_empty` safe as `len == 0`: overflow is the only source of
        // `lost`, and the overflowing push refills the ring. Asserted on the *strong* form (`len ==
        // RING_EVENTS`): the weak `len > 0` passes against a `push` that drops without refilling.
        let mut r = EventRing::new();
        for i in 0..RING_EVENTS as u16 * 3 {
            r.push(ev(i));
            assert!(r.lost == 0 || r.len() == RING_EVENTS, "after {i} pushes: lost={} with len={}", r.lost, r.len());
        }
        assert!(r.lost > 0, "the run overflowed, so the invariant was actually exercised");
    }

    #[test]
    fn a_drained_ring_is_empty_and_owes_nothing() {
        let mut r = EventRing::new();
        for i in 0..RING_EVENTS as u16 + 5 {
            r.push(ev(i));
        }
        assert!(!r.is_empty(), "records buffered");
        let mut out = [InputEvent::default(); RING_EVENTS + 4];
        let n = drain(&mut r, RING_EVENTS + 4, &mut out);
        assert_eq!(out[0].code, SYN_DROPPED, "the announcement leads");
        assert_eq!(n, RING_EVENTS + 1, "announcement plus every survivor");
        assert_eq!(r.len(), 0);
        assert!(r.is_empty(), "and nothing is owed afterwards");
    }

    #[test]
    fn the_lost_count_is_carried() {
        let mut r = EventRing::new();
        for i in 0..RING_EVENTS as u16 * 2 {
            r.push(ev(i));
        }
        let mut out = [InputEvent::default(); 4];
        drain(&mut r, 1, &mut out);
        assert_eq!(out[0].value, RING_EVENTS as i32, "one full ring's worth was discarded");
    }

    #[test]
    fn a_group_arrives_whole() {
        let mut r = EventRing::new();
        let group = [InputEvent::rel(REL_X, 1, 5), InputEvent::rel(REL_Y, 2, 5), InputEvent::syn(5)];
        r.push_group(&group);
        let mut out = [InputEvent::default(); 8];
        assert_eq!(drain(&mut r, 8, &mut out), 3);
        assert_eq!(&out[..3], &group, "the SYN terminator is never separated from its group");
    }
}
