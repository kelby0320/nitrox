//! **A `Net` node's records** (`io-operation.md` § *Net nodes*): a read's bytes walked into the
//! NIC's state and its frames, and frames staged into a write.

use alloc::vec::Vec;
use libkern::net::{
    NET_FRAME_MAX, NET_FRAME_MIN, NET_HEADER_FLAGS_AT, NET_HEADER_KIND_AT, NET_HEADER_LEN, NET_IO_MAX, NET_KIND_FRAME,
    NET_KIND_STATE, NET_STATE_CHANGES_AT, NET_STATE_DUPLEX_AT, NET_STATE_LEN, NET_STATE_LINK_AT, NET_STATE_MAC_AT,
    NET_STATE_SPEED_AT,
};

/// The NIC's state, as a state record says it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// Its MAC address.
    pub mac: [u8; 6],
    /// Whether its link is up.
    pub link: bool,
    /// Whether the link is full duplex.
    pub full_duplex: bool,
    /// The link's speed, in Mbit/s.
    pub mbits: u16,
    /// The link's changes since bring-up, wrapping.
    pub changes: u16,
}

impl State {
    /// A state record's payload, or `None` if it is not one.
    pub fn parse(payload: &[u8]) -> Option<State> {
        if payload.len() != NET_STATE_LEN {
            return None;
        }
        let u16_at = |at: usize| u16::from_le_bytes([payload[at], payload[at + 1]]);
        let mut mac = [0u8; 6];
        mac.copy_from_slice(&payload[NET_STATE_MAC_AT..NET_STATE_MAC_AT + 6]);
        Some(State {
            mac,
            link: payload[NET_STATE_LINK_AT] == 1,
            full_duplex: payload[NET_STATE_DUPLEX_AT] == 1,
            mbits: u16_at(NET_STATE_SPEED_AT),
            changes: u16_at(NET_STATE_CHANGES_AT),
        })
    }

    /// A whole state record, header and payload: what a `Query` answers.
    pub fn parse_record(record: &[u8]) -> Option<State> {
        let mut at = 0;
        match next(record, &mut at)? {
            Record::State(s) if at == record.len() => Some(s),
            _ => None,
        }
    }
}

/// One record of a read.
#[derive(Debug, PartialEq, Eq)]
pub enum Record<'a> {
    /// An Ethernet frame, its FCS stripped.
    Frame(&'a [u8]),
    /// The NIC's state.
    State(State),
    /// A kind this server does not know, stepped over.
    Other,
}

/// **The record at `*at` in `bytes`**, `*at` moved past it; `None` at the end, or where what is
/// left is not a whole record, which ends the walk: the node delivers whole records only.
pub fn next<'a>(bytes: &'a [u8], at: &mut usize) -> Option<Record<'a>> {
    let head = bytes.get(*at..*at + NET_HEADER_LEN)?;
    let len = usize::from(u16::from_le_bytes([head[0], head[1]]));
    let payload = bytes.get(*at + NET_HEADER_LEN..*at + NET_HEADER_LEN + len)?;
    *at += NET_HEADER_LEN + len;
    Some(match usize::from(head[NET_HEADER_KIND_AT]) {
        NET_KIND_FRAME => Record::Frame(payload),
        NET_KIND_STATE => State::parse(payload).map_or(Record::Other, Record::State),
        _ => Record::Other,
    })
}

/// **Frames staged into one write**, as records, at most [`NET_IO_MAX`] bytes.
#[derive(Debug)]
pub struct Stage {
    bytes: Vec<u8>,
}

impl Default for Stage {
    fn default() -> Stage {
        Stage::new()
    }
}

impl Stage {
    /// Nothing staged.
    pub fn new() -> Stage {
        Stage { bytes: Vec::with_capacity(NET_IO_MAX) }
    }

    /// Whether a frame of the longest still fits.
    pub fn has_room(&self) -> bool {
        self.bytes.len() + NET_HEADER_LEN + NET_FRAME_MAX <= NET_IO_MAX
    }

    /// **Stage a frame of `len` bytes, which `fill` writes.** One no node would take, shorter than
    /// a header or longer than a frame, is filled and dropped: staged, it would refuse the whole
    /// write. The caller has asked [`has_room`](Self::has_room).
    pub fn push<R>(&mut self, len: usize, fill: impl FnOnce(&mut [u8]) -> R) -> R {
        if !(NET_FRAME_MIN..=NET_FRAME_MAX).contains(&len) {
            return fill(&mut alloc::vec![0u8; len]);
        }
        let start = self.bytes.len();
        self.bytes.extend_from_slice(&(len as u16).to_le_bytes());
        self.bytes.push(NET_KIND_FRAME as u8);
        self.bytes.push(0);
        debug_assert_eq!(self.bytes.len(), start + NET_HEADER_FLAGS_AT + 1);
        self.bytes.resize(start + NET_HEADER_LEN + len, 0);
        fill(&mut self.bytes[start + NET_HEADER_LEN..])
    }

    /// What is staged, whole records.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Whether nothing is staged.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Drop what is staged: it was written, or no write will take it.
    pub fn clear(&mut self) {
        self.bytes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_record(link: bool, changes: u16) -> Vec<u8> {
        let mut r = Vec::from([NET_STATE_LEN as u8, 0, NET_KIND_STATE as u8, 0]);
        r.extend_from_slice(&[0x52, 0x54, 0, 0x4e, 0x58, 1, link as u8, 1]);
        r.extend_from_slice(&1000u16.to_le_bytes());
        r.extend_from_slice(&changes.to_le_bytes());
        r
    }

    #[test]
    fn a_read_walks_into_its_state_and_frames_and_stops_at_a_part_record() {
        let mut read = state_record(true, 3);
        let mut staged = Stage::new();
        staged.push(14, |f| f.copy_from_slice(&[7; 14]));
        staged.push(20, |f| f.fill(9));
        read.extend_from_slice(staged.bytes());
        read.extend_from_slice(&[2, 0, 9, 0, 1, 2]);
        read.extend_from_slice(&[60, 0, NET_KIND_FRAME as u8, 0, 1]);
        let mut at = 0;
        let mut walked = Vec::new();
        while let Some(r) = next(&read, &mut at) {
            walked.push(r);
        }
        let state =
            State { mac: [0x52, 0x54, 0, 0x4e, 0x58, 1], link: true, full_duplex: true, mbits: 1000, changes: 3 };
        assert_eq!(walked, [Record::State(state), Record::Frame(&[7; 14]), Record::Frame(&[9; 20]), Record::Other]);
        assert_eq!(at, read.len() - 5, "the part record is not walked");
        assert_eq!(State::parse_record(&state_record(false, 4)).map(|s| (s.link, s.changes)), Some((false, 4)));
        assert_eq!(State::parse_record(&read), None, "a query answers one record");
    }

    #[test]
    fn a_stage_takes_frames_a_node_takes_and_fills_to_its_write() {
        let mut stage = Stage::new();
        assert_eq!(stage.push(13, |f| f.len()), 13, "filled");
        assert_eq!(stage.push(NET_FRAME_MAX + 1, |f| f.len()), NET_FRAME_MAX + 1);
        assert!(stage.is_empty(), "neither would a node take");
        let mut n = 0;
        while stage.has_room() {
            stage.push(NET_FRAME_MAX, |f| f.fill(1));
            n += 1;
        }
        assert_eq!(n, NET_IO_MAX / (NET_HEADER_LEN + NET_FRAME_MAX));
        assert!(stage.bytes().len() <= NET_IO_MAX);
        let mut at = 0;
        assert!(core::iter::from_fn(|| next(stage.bytes(), &mut at)).all(|r| r == Record::Frame(&[1; NET_FRAME_MAX])));
        assert_eq!(at, stage.bytes().len());
    }
}
