//! **A raw input node's events**: the ring, the read lengths, a keyboard's lights, and the key
//! count the hardware report turns its pages on. The reader they are read through is
//! [`super::reader`]'s, which the console shares (`docs/architecture/input-subsystem.md`).

pub mod ring;

use core::sync::atomic::{AtomicU64, Ordering};

use crate::libkern::input::{INPUT_EVENT_LEN, InputEvent};
use crate::object::MemoryObject;
use crate::syscall::error::KError;
use ring::EventRing;

#[cfg(test)]
pub(crate) use super::reader::test_support;
pub use super::reader::{Drain, ParkedRead, ReadNow, Reader, Submitted, deliver, deliver_now, read_or_park, refuse};

/// Scratch for one drain. Sized to the ring, so a large read is satisfied in one pass.
pub const DRAIN_MAX: usize = ring::RING_EVENTS * INPUT_EVENT_LEN;

impl Drain for EventRing {
    fn is_empty(&self) -> bool {
        EventRing::is_empty(self)
    }
    fn drain_into(&mut self, out: &mut [u8], now_ns: u64) -> usize {
        EventRing::drain_into(self, out, now_ns)
    }
}

impl Reader {
    /// An empty reader of input events.
    pub const fn new() -> Reader {
        Reader::over(EventRing::new())
    }

    /// **Ready for another device**: its ring emptied and the device not gone, its hand-off kept,
    /// so a read lent to the DPC is given back where it was lent. A read still parked, the last
    /// device's, is handed back to be refused.
    pub fn renew(&mut self) -> Option<ParkedRead> {
        self.ring = EventRing::new();
        self.retired = false;
        self.read.take_parked()
    }

    /// **Events from the interrupt path**, pushed as one group, or dropped once the device has
    /// gone: a retired node's ring ends with the releases its departure pushed. Whether they
    /// were pushed.
    pub fn offer(&mut self, events: &[InputEvent]) -> bool {
        if !self.retired {
            self.ring.push_group(events);
        }
        !self.retired
    }
}

impl Default for Reader {
    fn default() -> Self {
        Self::new()
    }
}

/// The bytes a read of `max_len` may take: **floored to whole records** and to [`DRAIN_MAX`] — the
/// record has no sync word, so a partial tail would misalign everything after it
/// (`input-subsystem.md` §3a). Too small for one record is refused: zero would look like
/// end-of-stream.
pub fn read_len(max_len: u64) -> Result<usize, KError> {
    let len = ((max_len as usize) / INPUT_EVENT_LEN * INPUT_EVENT_LEN).min(DRAIN_MAX);
    if len == 0 { Err(KError::InvalidArgument) } else { Ok(len) }
}

/// **The lights a write to a keyboard's node carries**: exactly one byte at `buf_offset`, of
/// `LIGHT_NUM`, `LIGHT_CAPS` and `LIGHT_SCROLL` alone, else `InvalidArgument`. Thread context.
pub fn lights_from(buffer: &MemoryObject, buf_offset: u64, len: u64) -> Result<u8, KError> {
    use crate::libkern::input::{LIGHT_CAPS, LIGHT_NUM, LIGHT_SCROLL};
    if len != 1 {
        return Err(KError::InvalidArgument);
    }
    let mut byte = [0u8];
    if buffer.copy_out(buf_offset as usize, &mut byte) != 1 {
        return Err(KError::InvalidArgument);
    }
    let [byte] = byte;
    if byte as u16 & !(LIGHT_NUM | LIGHT_CAPS | LIGHT_SCROLL) != 0 {
        return Err(KError::InvalidArgument);
    }
    Ok(byte)
}

static KEY_PRESSES: AtomicU64 = AtomicU64::new(0);

/// A keyboard decoded a press (typematic repeats count). The hardware report needs *that* a key
/// went down, not which, so no keystroke is kept.
pub fn note_key_press() {
    KEY_PRESSES.fetch_add(1, Ordering::Relaxed);
}

/// Key presses decoded since boot; two readings tell whether a key went down between them.
pub fn key_presses() -> u64 {
    KEY_PRESSES.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libkern::input::KEY_PRESS;
    use crate::mm::PAGE_SIZE;
    use crate::mm::test_support::init_global_heap;
    use crate::object::PendingOperation;
    use crate::object::header::Ref;
    use crate::object::header::test_probe;

    std::thread_local! {
        /// The readers' own holds on their reads' operations: each read here is a live reader's.
        static HELD: core::cell::RefCell<std::vec::Vec<Ref<PendingOperation>>> =
            const { core::cell::RefCell::new(std::vec::Vec::new()) };
    }

    /// A live reader's read: the reader holds its operation until [`let_go`].
    fn read(max_len: usize) -> ParkedRead {
        let po = Ref::new(PendingOperation::try_new().unwrap());
        HELD.with(|held| held.borrow_mut().push(po.clone()));
        let buf = Ref::new(MemoryObject::try_new(PAGE_SIZE).unwrap());
        ParkedRead::new(&po, &buf, 0, max_len)
    }

    /// A read whose reader has gone: its operation held by the read alone.
    fn abandoned_read(max_len: usize) -> ParkedRead {
        let po = Ref::new(PendingOperation::try_new().unwrap());
        let buf = Ref::new(MemoryObject::try_new(PAGE_SIZE).unwrap());
        ParkedRead::new(&po, &buf, 0, max_len)
    }

    /// Every reader lets go of its operations, as an exiting process's handles close.
    fn let_go() {
        HELD.with(|held| held.borrow_mut().clear());
    }

    fn key(n: u16) -> InputEvent {
        InputEvent::key(n, KEY_PRESS, 7)
    }

    #[test]
    fn a_read_drains_parks_or_is_refused() {
        init_global_heap();
        let mut r = Reader::new();
        let mut out = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut out, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        assert!(r.has_parked());
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Busy, "a second reader while one is parked");
        r.ring.push(key(30));
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Drained(INPUT_EVENT_LEN), "taken at once");
    }

    /// **A retired reader is read until its ring is empty, and then refuses.**
    #[test]
    fn a_retired_reader_drains_then_refuses() {
        init_global_heap();
        let mut r = Reader::new();
        let mut out = [0u8; DRAIN_MAX];
        r.ring.push(key(30));
        assert!(r.retire(&mut out, 0).1.is_none(), "nothing parked");
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Drained(INPUT_EVENT_LEN), "its events still read");
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Gone);
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Gone, "and stays gone");

        let mut parked = Reader::new();
        assert_eq!(parked.read_now(&mut out, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        assert!(parked.retire(&mut out, 0).1.is_some(), "a read waiting on an empty ring is handed back");
        assert!(!parked.has_parked());
        assert_eq!(parked.read_now(&mut out, 0, || read(1)), ReadNow::Gone);
    }

    #[test]
    fn a_retired_reader_takes_no_more_events() {
        init_global_heap();
        let mut r = Reader::new();
        let mut out = [0u8; DRAIN_MAX];
        assert!(r.offer(&[key(30)]), "taken while the device is here");
        r.ring.push(key(31));
        assert!(r.retire(&mut [0u8; DRAIN_MAX], 0).1.is_none());
        assert!(!r.offer(&[key(32)]), "and not after it has gone");
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Drained(2 * INPUT_EVENT_LEN), "only what came before");
        assert_eq!(InputEvent::read(&out[INPUT_EVENT_LEN..]).map(|e| e.code), Some(31));
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Gone);
    }

    #[test]
    fn a_parked_read_is_taken_once_with_what_it_asked_for() {
        init_global_heap();
        let mut r = Reader::new();
        let mut scratch = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut scratch, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        assert!(r.take_ready(&mut scratch, 0).is_none(), "nothing in the ring, nothing taken");
        r.ring.push(key(30));
        r.ring.push(key(31));
        let (lent, n) = r.take_ready(&mut scratch, 0).expect("events and a reader");
        assert_eq!(n, INPUT_EVENT_LEN, "one record, as asked");
        assert!(!r.has_parked(), "lent: the DPC's alone");
        assert!(!r.ring.is_empty(), "the second event waits for the next read");
        assert!(r.take_ready(&mut scratch, 0).is_none(), "and no second taker");
        r.owe(lent);
    }

    /// The `check-logout` interleaving: a reader woken by a delivery must not park before reclaim.
    #[test]
    fn a_read_waits_out_the_delivery_before_it() {
        init_global_heap();
        let mut r = Reader::new();
        let mut scratch = [0u8; DRAIN_MAX];
        let mut out = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut out, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        r.ring.push(key(30));
        let (first, _) = r.take_ready(&mut scratch, 0).unwrap();
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Retry, "in flight");
        r.owe(first);
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Retry, "owed");
        assert!(r.take_owed().is_some());
        assert_eq!(r.read_now(&mut out, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        r.ring.push(key(31));
        let (second, _) = r.take_ready(&mut scratch, 0).unwrap();
        r.owe(second);
        r.ring.push(key(32));
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Drained(INPUT_EVENT_LEN), "events never wait");
    }

    #[test]
    fn read_or_park_reclaims_before_every_attempt() {
        let calls = core::cell::RefCell::new(std::vec::Vec::new());
        let mut answers = [ReadNow::Retry, ReadNow::Retry, ReadNow::Parked].into_iter();
        let found = read_or_park(
            || calls.borrow_mut().push("reclaim"),
            || {
                calls.borrow_mut().push("attempt");
                answers.next().unwrap()
            },
        );
        assert_eq!(found, Submitted::Parked);
        assert_eq!(*calls.borrow(), ["reclaim", "attempt", "reclaim", "attempt", "reclaim", "attempt"]);
    }

    #[test]
    fn retiring_leaves_no_delivery_in_flight() {
        init_global_heap();
        let mut r = Reader::new();
        let mut scratch = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut scratch, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        r.ring.push(key(30));
        let (ready, refused) = r.retire(&mut scratch, 0);
        assert!(ready.is_some() && refused.is_none(), "the ring answers it");
        assert!(r.read.is_empty(), "handed back, not lent");
        assert_eq!(r.read_now(&mut scratch, 0, || read(1)), ReadNow::Gone);
    }

    /// **A finished read is dropped only by thread context.**
    #[test]
    fn a_delivered_read_is_dropped_by_its_reclaimer_alone() {
        init_global_heap();
        test_probe::reset();
        let mut r = Reader::new();
        let mut scratch = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut scratch, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        r.ring.push(key(30));
        let (done, _) = r.take_ready(&mut scratch, 0).unwrap();
        r.owe(done);
        assert_eq!(test_probe::pending_op_destroys(), 0, "owed, not dropped");
        let owed = r.take_owed().expect("owed to thread context");
        assert!(r.take_owed().is_none(), "once");
        let_go();
        drop(owed);
        assert_eq!(test_probe::pending_op_destroys(), 1, "dropped by the reclaimer");
    }

    /// **A read beside one no one can collect takes its place**, the old one owed to thread
    /// context: a reader restarted is not refused until an event completes the dead one's read.
    #[test]
    fn a_read_beside_an_abandoned_read_takes_its_place() {
        init_global_heap();
        test_probe::reset();
        let mut r = Reader::new();
        let mut out = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut out, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Busy, "its reader still holds it");
        let_go();
        let r = core::cell::RefCell::new(r);
        let found = read_or_park(
            || drop(r.borrow_mut().take_owed()),
            || r.borrow_mut().read_now(&mut out, 0, || read(INPUT_EVENT_LEN)),
        );
        assert_eq!(found, Submitted::Parked, "the new read parked in its place");
        assert_eq!(test_probe::pending_op_destroys(), 1, "the dead read dropped by thread context");
        assert!(!r.borrow().read.parked().unwrap().abandoned(), "and the read parked is the live one");
    }

    /// **The DPC delivers nothing into an abandoned read**: the events wait for the next reader.
    #[test]
    fn the_dpc_passes_over_an_abandoned_read() {
        init_global_heap();
        let mut r = Reader::new();
        let mut scratch = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut scratch, 0, || abandoned_read(INPUT_EVENT_LEN)), ReadNow::Parked);
        r.ring.push(key(30));
        assert!(r.take_ready(&mut scratch, 0).is_none(), "passed over");
        assert!(!r.ring.is_empty(), "its event kept");
        let mut out = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut out, 0, || read(1)), ReadNow::Drained(INPUT_EVENT_LEN), "for the next reader");
        assert_eq!(InputEvent::read(&out).map(|e| e.code), Some(30));
    }

    /// **A lent read whose reader goes is still delivered**: the DPC holds it, and no one else
    /// drops it.
    #[test]
    fn a_read_abandoned_while_lent_is_delivered_and_owed() {
        init_global_heap();
        test_probe::reset();
        let mut r = Reader::new();
        let mut scratch = [0u8; DRAIN_MAX];
        assert_eq!(r.read_now(&mut scratch, 0, || read(INPUT_EVENT_LEN)), ReadNow::Parked);
        r.ring.push(key(30));
        let (lent, _) = r.take_ready(&mut scratch, 0).unwrap();
        let_go();
        assert_eq!(r.read_now(&mut scratch, 0, || read(1)), ReadNow::Retry, "lent, not taken over");
        r.owe(lent);
        drop(r.take_owed());
        assert_eq!(test_probe::pending_op_destroys(), 1, "dropped once, by thread context");
    }

    #[test]
    fn a_lights_write_is_one_byte_of_three_bits() {
        init_global_heap();
        let mo = MemoryObject::try_new_filled(&[0x02, 0x08, 0x07]).unwrap();
        let buf = Ref::new(mo);
        assert_eq!(lights_from(&buf, 0, 1), Ok(0x02), "Caps Lock");
        assert_eq!(lights_from(&buf, 2, 1), Ok(0x07), "all three");
        assert_eq!(lights_from(&buf, 1, 1), Err(KError::InvalidArgument), "bit 3 is no light");
        assert_eq!(lights_from(&buf, 0, 2), Err(KError::InvalidArgument), "two bytes");
        assert_eq!(lights_from(&buf, 0, 0), Err(KError::InvalidArgument), "none");
    }

    #[test]
    fn a_read_length_is_whole_records() {
        assert_eq!(read_len(24), Ok(INPUT_EVENT_LEN));
        assert_eq!(read_len(INPUT_EVENT_LEN as u64), Ok(INPUT_EVENT_LEN));
        assert_eq!(read_len(INPUT_EVENT_LEN as u64 - 1), Err(KError::InvalidArgument));
        assert_eq!(read_len(u32::MAX as u64), Ok(DRAIN_MAX));
    }
}
