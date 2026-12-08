//! **A raw input node's reader side**, shared by every driver that publishes one: the event ring,
//! the one read parked on it, and the hand-off of a finished read from the interrupt path to thread
//! context (`docs/architecture/input-subsystem.md`). One copy, because the hand-off is the subtle
//! part: an earlier version let another CPU drop a read the DPC was still using.
//!
//! A driver keeps one [`Reader`] per node, under a lock of its own (PS/2: one over its two).
//! Everything here runs under that lock except [`deliver`] and the drop of a read
//! [`Reader::take_owed`] hands back, which must not happen with a leaf lock held, or in a DPC at
//! all.
//!
//! 1. **A read** ([`Reader::read_now`]) is satisfied from the ring at once, refused if another is
//!    parked, or parked until events arrive, never beside an unreclaimed read ([`read_or_park`]).
//! 2. **The interrupt path** pushes events, and its DPC takes a parked read that has something to
//!    deliver ([`Reader::take_ready`]). **Taken out, it is the DPC's alone.**
//! 3. The DPC delivers it ([`deliver`]) with no lock held, then hands it back ([`Reader::owe`]).
//!    **The DPC never drops it**: a last-reference drop reaches `SlabCache::free`, whose plain
//!    `SpinLock` is the same-CPU deadlock fixed for `io::block`.
//! 4. Thread context takes it ([`Reader::take_owed`]) and drops it outside the lock: from
//!    `sched::reap_pending` and before a new read parks.

use super::input::ring::EventRing;
use crate::libkern::handoff::{Handoff, Loan};
use crate::object::header::Ref;
use crate::object::{MemoryObject, PendingOperation};
use crate::syscall::error::KError;

/// A parked `sys_io_submit(Read)` waiting for events on one node.
pub struct ParkedRead {
    po: Ref<PendingOperation>,
    buffer: Ref<MemoryObject>,
    buf_offset: u64,
    max_len: usize,
}

impl ParkedRead {
    /// A read of up to `max_len` bytes into `buffer` at `buf_offset`, completing `po`.
    pub fn new(po: &Ref<PendingOperation>, buffer: &Ref<MemoryObject>, buf_offset: u64, max_len: usize) -> ParkedRead {
        ParkedRead { po: po.clone(), buffer: buffer.clone(), buf_offset, max_len }
    }

    /// No one can collect it: its operation is held by this read alone, and stays so.
    pub fn abandoned(&self) -> bool {
        self.po.held_alone()
    }

    /// Its buffer, the offset in it, and the most it takes.
    pub fn target(&self) -> (&MemoryObject, u64, usize) {
        (&self.buffer, self.buf_offset, self.max_len)
    }
}

/// What a read found.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ReadNow {
    /// This many bytes of records, drained into the caller's scratch.
    Drained(usize),
    /// Nothing in the ring, and no read parked: the read is parked.
    Parked,
    /// Another read is already parked. One reader per device.
    Busy,
    /// **The device has gone and its ring is drained**: the read is refused at submission with
    /// `PeerClosed`, so a reader cannot spin on reads that each complete with an error.
    Gone,
    /// The read before is still being delivered, or is owed: reclaim and ask again.
    Retry,
}

/// What a read's submission came to: [`ReadNow`] with its `Retry` waited out by [`read_or_park`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Submitted {
    /// This many bytes drained into the caller's scratch.
    Drained(usize),
    /// The read is parked until events arrive.
    Parked,
    /// Another read is already parked.
    Busy,
    /// The device has gone and its ring is drained.
    Gone,
}

/// **A node's ring**, as its reader drains it.
pub trait Drain {
    /// Whether it holds nothing to read.
    fn is_empty(&self) -> bool;
    /// Drain into `out` what fits, at `now_ns`: the bytes written.
    fn drain_into(&mut self, out: &mut [u8], now_ns: u64) -> usize;
}

/// **One node's reader side**: its ring, and the read parked on it, lent to the DPC or owed.
pub struct Reader<R = EventRing> {
    /// The node's events: the interrupt path pushes them, a read drains them.
    pub ring: R,
    pub(super) read: Handoff<ParkedRead>,
    /// The device has gone: what the ring holds is still read, and then nothing.
    pub(super) retired: bool,
}

impl<R: Drain> Reader<R> {
    /// An empty reader over `ring`.
    pub const fn over(ring: R) -> Reader<R> {
        Reader { ring, read: Handoff::new(), retired: false }
    }

    /// **A read arriving**: drain whole records if the ring has any, else park the read `parked`
    /// makes, taking the place of one no one can collect: else a reader restarted would be
    /// refused until an event completed the dead one's read.
    pub fn read_now(&mut self, out: &mut [u8], now_ns: u64, parked: impl FnOnce() -> ParkedRead) -> ReadNow {
        if !self.ring.is_empty() { ReadNow::Drained(self.ring.drain_into(out, now_ns)) } else { self.park(parked) }
    }

    /// [`read_now`](Self::read_now) without the drain, for a reader that drains in place.
    pub fn park(&mut self, parked: impl FnOnce() -> ParkedRead) -> ReadNow {
        if self.retired && self.ring.is_empty() {
            ReadNow::Gone
        } else if self.read.parked().is_some_and(ParkedRead::abandoned) {
            self.read.owe_parked();
            ReadNow::Retry
        } else if self.read.is_parked() {
            ReadNow::Busy
        } else if self.read.park_with(parked) {
            ReadNow::Parked
        } else {
            ReadNow::Retry
        }
    }

    /// Whether a read is parked: what an interrupt checks before queueing its DPC.
    pub fn has_parked(&self) -> bool {
        self.read.is_parked()
    }

    /// **The DPC's half**: lent the parked read if the ring has something for it, with what it
    /// asked for drained into `scratch`, until [`Reader::owe`]. One no one can collect is passed
    /// over.
    pub fn take_ready(&mut self, scratch: &mut [u8], now_ns: u64) -> Option<(Loan<ParkedRead>, usize)> {
        if self.ring.is_empty() || self.read.parked().is_some_and(ParkedRead::abandoned) {
            return None;
        }
        let read = self.read.lend()?;
        let len = read.max_len.min(scratch.len());
        let n = self.ring.drain_into(&mut scratch[..len], now_ns);
        Some((read, n))
    }

    /// **The DPC's half for a reader that drains in place**: `drain` fills the parked read, if
    /// someone can collect it, and it is lent with the bytes, until [`Reader::owe`], only if it
    /// was given some. A read is never lent with nothing to deliver, so an arrival finds it parked.
    pub fn drain_parked(
        &mut self,
        drain: impl FnOnce(&mut R, &ParkedRead) -> usize,
    ) -> Option<(Loan<ParkedRead>, usize)> {
        let read = self.read.parked().filter(|r| !self.ring.is_empty() && !r.abandoned())?;
        match drain(&mut self.ring, read) {
            0 => None,
            n => self.read.lend().map(|read| (read, n)),
        }
    }

    /// Hand a delivered read back for thread context to drop; done last, after use.
    pub fn owe(&mut self, read: Loan<ParkedRead>) {
        self.read.give_back(read);
    }

    /// The read owed to thread context, if any. **Drop it outside the lock**: it frees memory.
    pub fn take_owed(&mut self) -> Option<ParkedRead> {
        let [owed] = self.read.take_all();
        owed
    }

    /// **The device has gone.** What the ring holds is still read, and a read after that is
    /// [`ReadNow::Gone`]. The parked read is handed back, not owed: with what the ring answers it,
    /// for the caller to [`deliver`], or to [`refuse`] on an empty ring. Thread context.
    pub fn retire(&mut self, scratch: &mut [u8], now_ns: u64) -> (Option<(ParkedRead, usize)>, Option<ParkedRead>) {
        self.retired = true;
        let read = self.read.take_parked();
        if self.ring.is_empty() {
            return (None, read);
        }
        let ready = read.map(|read| {
            let len = read.max_len.min(scratch.len());
            let n = self.ring.drain_into(&mut scratch[..len], now_ns);
            (read, n)
        });
        (ready, None)
    }
}

/// **A read's submission**: `attempt` until it is not [`ReadNow::Retry`], with `reclaim` before
/// each, so a read waits out the delivery before it rather than parking beside it. Thread context.
pub fn read_or_park(mut reclaim: impl FnMut(), mut attempt: impl FnMut() -> ReadNow) -> Submitted {
    loop {
        reclaim();
        match attempt() {
            ReadNow::Drained(n) => return Submitted::Drained(n),
            ReadNow::Parked => return Submitted::Parked,
            ReadNow::Busy => return Submitted::Busy,
            ReadNow::Gone => return Submitted::Gone,
            ReadNow::Retry => core::hint::spin_loop(),
        }
    }
}

/// **Copy `bytes` into a read's buffer and complete it**; no lock held, as completing takes the
/// scheduler's.
pub fn deliver(read: &ParkedRead, bytes: &[u8]) {
    read.buffer.copy_in(read.buf_offset as usize, bytes);
    crate::sched::complete_pending_op(&read.po, 0, bytes.len() as u64);
}

/// **Complete a read its device drained into in place** with the `n` bytes it wrote. No lock held.
pub fn finish(read: &ParkedRead, n: usize) {
    crate::sched::complete_pending_op(&read.po, 0, n as u64);
}

/// **Complete a parked read with `err`** and no bytes, for a device that has gone. No lock held.
pub fn refuse(read: &ParkedRead, err: KError) {
    crate::sched::complete_pending_op(&read.po, err as i32, 0);
}

/// Copy `bytes` into `buffer` at `buf_offset` and complete `po`: a read satisfied at once.
pub fn deliver_now(buffer: &MemoryObject, po: &Ref<PendingOperation>, buf_offset: u64, bytes: &[u8]) {
    buffer.copy_in(buf_offset as usize, bytes);
    crate::sched::complete_pending_op(po, 0, bytes.len() as u64);
}

/// **Drives a driver's own read through the race**: a second read must not park beside the first.
#[cfg(test)]
pub(crate) mod test_support {
    use crate::mm::PAGE_SIZE;
    use crate::object::header::Ref;
    use crate::object::{MemoryObject, PendingOperation};
    use crate::syscall::error::KError;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    type ReadFn<S> = fn(&S, &Ref<MemoryObject>, &Ref<PendingOperation>) -> Result<(), KError>;

    /// **A driver's read beside one its reader let go of takes its place**, and is refused beside
    /// one still held.
    pub(crate) fn a_read_takes_the_place_of_an_abandoned_one<S>(state: S, read: ReadFn<S>, parked: fn(&S) -> bool) {
        crate::mm::test_support::init_global_heap();
        let buf = Ref::new(MemoryObject::try_new(PAGE_SIZE).unwrap());
        let (gone, next) =
            (Ref::new(PendingOperation::try_new().unwrap()), Ref::new(PendingOperation::try_new().unwrap()));
        assert_eq!(read(&state, &buf, &gone), Ok(()), "the first reader's read parks");
        assert_eq!(read(&state, &buf, &next), Err(KError::WouldBlock), "beside it while it is held");
        drop(gone);
        assert_eq!(read(&state, &buf, &next), Ok(()), "in its place once it is not");
        assert!(parked(&state));
    }

    pub(crate) fn a_read_waits_out_the_delivery_before_it<S: Send + Sync + 'static, T>(
        state: S,
        read: ReadFn<S>,
        take: fn(&S) -> T,
        owe: fn(&S, T),
        parked: fn(&S) -> bool,
    ) {
        crate::mm::test_support::init_global_heap();
        let state = Arc::new(state);
        let buf = Ref::new(MemoryObject::try_new(PAGE_SIZE).unwrap());
        // Each read's reader holds its operation, as a live one does, until the test ends.
        let (po1, po2) =
            (Ref::new(PendingOperation::try_new().unwrap()), Ref::new(PendingOperation::try_new().unwrap()));
        assert_eq!(read(&state, &buf, &po1), Ok(()));
        let first = take(&state);
        let (done, answer) = mpsc::channel();
        let (second, buf2, po2) = (state.clone(), buf.clone(), po2.clone());
        std::thread::spawn(move || done.send(read(&second, &buf2, &po2)).unwrap());
        crate::mm::test_support::settle();
        assert!(!parked(&state), "parked beside a delivery in flight");
        owe(&state, first);
        let r = answer.recv_timeout(Duration::from_secs(10)).expect("still waiting once the first was handed back");
        assert_eq!(r, Ok(()));
        assert!(parked(&state), "parked once the first was reclaimed");
    }
}
