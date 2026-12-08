//! **A `Net` node's writes**, each read once at its submission into a buffer it owns: a record
//! its writer changes while it waits for the ring changes nothing sent.

use crate::libkern::handoff::{Handoff, Loan};
use crate::libkern::kvec::KVec;
use crate::libkern::net::{NET_FRAME_MAX, NET_FRAME_MIN, NET_HEADER_LEN, NET_IO_MAX, NET_KIND_FRAME};
use crate::libkern::net::{NET_HEADER_FLAGS_AT, NET_HEADER_KIND_AT, NET_HEADER_LEN_AT};
use crate::object::header::Ref;
use crate::object::{MemoryObject, PendingOperation};
use crate::syscall::error::KError;

/// A NIC's transmit ring, as its driver keeps it.
pub trait Tx {
    /// Give back the descriptors the device has sent.
    fn reclaim(&mut self);
    /// Put `frame` on the ring and tell the device, or `false` if none is free.
    fn place(&mut self, frame: &[u8]) -> bool;
}

/// A write's records, read once.
pub struct StagedWrite {
    po: Ref<PendingOperation>,
    records: KVec<u8>,
    placed: usize,
}

impl StagedWrite {
    /// Read `len` bytes of records once, each a whole frame's. Thread context: it allocates.
    pub fn stage(
        buffer: &MemoryObject,
        buf_offset: u64,
        len: u64,
        po: &Ref<PendingOperation>,
    ) -> Result<StagedWrite, KError> {
        if len == 0 || len > NET_IO_MAX as u64 {
            return Err(KError::InvalidArgument);
        }
        let mut records = KVec::try_filled(0u8, len as usize).map_err(|_| KError::OutOfMemory)?;
        if buffer.copy_out(buf_offset as usize, &mut records) != records.len() {
            return Err(KError::InvalidArgument);
        }
        frames_end(&records).ok_or(KError::InvalidArgument)?;
        Ok(StagedWrite { po: po.clone(), records, placed: 0 })
    }

    /// No one can collect it: its operation is held by this write alone.
    pub fn abandoned(&self) -> bool {
        self.po.held_alone()
    }

    /// Place frames on `tx` while it takes them: whether every one is.
    pub fn place(&mut self, tx: &mut impl Tx) -> bool {
        while let Some((frame, next)) = frame_at(&self.records, self.placed) {
            if !tx.place(frame) {
                return false;
            }
            self.placed = next;
        }
        true
    }

    /// Complete it with every byte it carried. No lock held.
    pub fn finish(&self) {
        crate::sched::complete_pending_op(&self.po, 0, self.records.len() as u64);
    }
}

fn frame_at(records: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let head = records.get(at..at + NET_HEADER_LEN)?;
    let end = at + NET_HEADER_LEN + record_len(head);
    Some((records.get(at + NET_HEADER_LEN..end)?, end))
}

/// The count of `records` if they are whole frame records back to back, flags zero.
pub fn frames_end(records: &[u8]) -> Option<usize> {
    let (mut at, mut count) = (0, 0);
    while at < records.len() {
        let head = records.get(at..at + NET_HEADER_LEN)?;
        let len = record_len(head);
        let frame = head[NET_HEADER_KIND_AT] as usize == NET_KIND_FRAME && head[NET_HEADER_FLAGS_AT] == 0;
        if !frame || !(NET_FRAME_MIN..=NET_FRAME_MAX).contains(&len) || at + NET_HEADER_LEN + len > records.len() {
            return None;
        }
        at += NET_HEADER_LEN + len;
        count += 1;
    }
    Some(count)
}

fn record_len(head: &[u8]) -> usize {
    u16::from_le_bytes([head[NET_HEADER_LEN_AT], head[NET_HEADER_LEN_AT + 1]]) as usize
}

/// What a write's submission found.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WriteNow {
    /// All placed: complete and drop it outside the lock.
    Done,
    /// Parked for the DPC to place the rest.
    Parked,
    /// Another write waits that someone can collect.
    Busy,
    /// The write before is lent or owed: reclaim and ask again.
    Retry,
}

/// One node's writes: the one parked while the ring is full.
pub struct Writes {
    write: Handoff<StagedWrite>,
}

impl Writes {
    /// None waiting.
    pub const fn new() -> Writes {
        Writes { write: Handoff::new() }
    }

    /// A write arriving, placed or parked; `staged` still holds it but on `Parked`.
    pub fn submit(&mut self, staged: &mut Option<StagedWrite>, tx: &mut impl Tx) -> WriteNow {
        if self.write.parked().is_some_and(StagedWrite::abandoned) {
            self.write.owe_parked();
            return WriteNow::Retry;
        }
        if self.write.is_parked() {
            return WriteNow::Busy;
        }
        if !self.write.is_empty() {
            return WriteNow::Retry;
        }
        let Some(write) = staged.as_mut() else { return WriteNow::Done };
        tx.reclaim();
        if write.place(tx) {
            return WriteNow::Done;
        }
        match staged.take().map(|w| self.write.park(w)) {
            Some(Ok(())) => WriteNow::Parked,
            Some(Err(back)) => {
                *staged = Some(back);
                WriteNow::Retry
            }
            None => WriteNow::Done,
        }
    }

    /// The DPC's half: more of the parked write placed, lent once all is.
    pub fn resume(&mut self, tx: &mut impl Tx) -> Option<Loan<StagedWrite>> {
        let write = self.write.parked_mut()?;
        if write.abandoned() || !write.place(tx) {
            return None;
        }
        self.write.lend()
    }

    /// Hand a finished write back for thread context to drop.
    pub fn owe(&mut self, write: Loan<StagedWrite>) {
        self.write.give_back(write);
    }

    /// The write owed to thread context; drop it outside the lock.
    pub fn take_owed(&mut self) -> Option<StagedWrite> {
        let [owed] = self.write.take_all();
        owed
    }
}

impl Default for Writes {
    fn default() -> Self {
        Self::new()
    }
}
