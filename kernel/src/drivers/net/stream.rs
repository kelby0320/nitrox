//! **What a `Net` node's reader reads**: the state record owed, then the frames waiting. The
//! receive ring is the queue: a frame waits in its buffer until a read drains it.

use crate::drivers::reader::Drain;
use crate::libkern::net::{NET_FRAME_MAX, NET_HEADER_LEN, NET_KIND_FRAME, NET_KIND_STATE, NET_RECORD_MAX};
use crate::libkern::net::{NET_HEADER_FLAGS_AT, NET_HEADER_KIND_AT, NET_HEADER_LEN_AT, NET_STATE_CHANGES_AT};
use crate::libkern::net::{NET_STATE_DUPLEX_AT, NET_STATE_LEN, NET_STATE_LINK_AT, NET_STATE_MAC_AT};
use crate::libkern::net::{NET_STATE_RECORD_LEN, NET_STATE_SPEED_AT};
use crate::object::MemoryObject;

/// A NIC's receive ring, as its driver keeps it.
pub trait Rx {
    /// Whether a frame may be waiting; a bad one counts until [`next_len`](Self::next_len).
    fn waiting(&self) -> bool;
    /// The next good frame's length, any bad one before it given back to the device.
    fn next_len(&mut self) -> Option<usize>;
    /// Copy the next frame into `out`, its length, and give its buffer back to the device.
    fn take(&mut self, out: &mut [u8]);
}

/// What a NIC is now: a state record's payload.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// Its MAC address.
    pub mac: [u8; 6],
    /// Whether its link is up.
    pub link_up: bool,
    /// Whether the link is full duplex.
    pub full_duplex: bool,
    /// The link's speed in Mbit/s, `0` while it is down.
    pub speed_mbps: u16,
    /// Link changes since bring-up, wrapping: a bounce coalesced into one record shows here.
    pub changes: u16,
}

impl State {
    /// A NIC at bring-up.
    pub const fn new(mac: [u8; 6], link_up: bool, full_duplex: bool, speed_mbps: u16) -> State {
        State { mac, link_up, full_duplex, speed_mbps, changes: 0 }
    }

    /// The whole record.
    pub fn record(&self) -> [u8; NET_STATE_RECORD_LEN] {
        let mut out = [0u8; NET_STATE_RECORD_LEN];
        out[..NET_HEADER_LEN].copy_from_slice(&header(NET_STATE_LEN, NET_KIND_STATE));
        let body = &mut out[NET_HEADER_LEN..];
        body[NET_STATE_MAC_AT..NET_STATE_MAC_AT + 6].copy_from_slice(&self.mac);
        body[NET_STATE_LINK_AT] = self.link_up as u8;
        body[NET_STATE_DUPLEX_AT] = self.full_duplex as u8;
        body[NET_STATE_SPEED_AT..NET_STATE_SPEED_AT + 2].copy_from_slice(&self.speed_mbps.to_le_bytes());
        body[NET_STATE_CHANGES_AT..NET_STATE_CHANGES_AT + 2].copy_from_slice(&self.changes.to_le_bytes());
        out
    }
}

/// A record's header.
pub fn header(len: usize, kind: usize) -> [u8; NET_HEADER_LEN] {
    let mut out = [0u8; NET_HEADER_LEN];
    out[NET_HEADER_LEN_AT..NET_HEADER_LEN_AT + 2].copy_from_slice(&(len as u16).to_le_bytes());
    out[NET_HEADER_KIND_AT] = kind as u8;
    out[NET_HEADER_FLAGS_AT] = 0;
    out
}

/// A `Net` node's stream.
pub struct Stream<R> {
    rx: R,
    state: State,
    /// One state record, the latest, is owed at the head of the next read.
    owed: bool,
}

#[cfg(test)]
impl<R> Stream<R> {
    /// Its receive ring, for a driver's test to write what the device would.
    pub fn rx_mut(&mut self) -> &mut R {
        &mut self.rx
    }
}

impl<R: Rx> Stream<R> {
    /// A stream whose first read is owed the state.
    pub const fn new(rx: R, state: State) -> Stream<R> {
        Stream { rx, state, owed: true }
    }

    /// The driver's receive ring.
    pub fn rx(&mut self) -> &mut R {
        &mut self.rx
    }

    /// What the NIC is now.
    pub fn state(&self) -> State {
        self.state
    }

    /// The link as the device now reports it: a change is counted and owed. Whether it changed.
    pub fn set_link(&mut self, link_up: bool, full_duplex: bool, speed_mbps: u16) -> bool {
        let s = &mut self.state;
        if (s.link_up, s.full_duplex, s.speed_mbps) == (link_up, full_duplex, speed_mbps) {
            return false;
        }
        (s.link_up, s.full_duplex, s.speed_mbps) = (link_up, full_duplex, speed_mbps);
        s.changes = s.changes.wrapping_add(1);
        self.owed = true;
        true
    }

    /// Each whole record that fits in `room`, through one record's buffer: a DPC's stack is small.
    fn drain_with(&mut self, room: usize, mut emit: impl FnMut(usize, &[u8])) -> usize {
        let mut at = 0;
        if self.owed && room >= NET_STATE_RECORD_LEN {
            emit(at, &self.state.record());
            at += NET_STATE_RECORD_LEN;
            self.owed = false;
        }
        let mut record = [0u8; NET_RECORD_MAX];
        while let Some(len) = self.rx.next_len() {
            let len = len.min(NET_FRAME_MAX);
            if at + NET_HEADER_LEN + len > room {
                break;
            }
            record[..NET_HEADER_LEN].copy_from_slice(&header(len, NET_KIND_FRAME));
            self.rx.take(&mut record[NET_HEADER_LEN..NET_HEADER_LEN + len]);
            emit(at, &record[..NET_HEADER_LEN + len]);
            at += NET_HEADER_LEN + len;
        }
        at
    }

    /// Drain whole records into `buffer` at `offset`, at most `max` bytes: the bytes written.
    pub fn drain_to(&mut self, buffer: &MemoryObject, offset: u64, max: usize) -> usize {
        self.drain_with(max, |at, record| buffer.copy_in(offset as usize + at, record))
    }
}

impl<R: Rx> Drain for Stream<R> {
    fn is_empty(&self) -> bool {
        !self.owed && !self.rx.waiting()
    }
    fn drain_into(&mut self, out: &mut [u8], _now_ns: u64) -> usize {
        let room = out.len();
        self.drain_with(room, |at, record| out[at..at + record.len()].copy_from_slice(record))
    }
}
