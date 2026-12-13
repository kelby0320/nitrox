//! **A NIC's node as smoltcp's `Device`**: the frames of the read last completed, handed over one at
//! a time, and the frames smoltcp sends, staged into the next write.

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::ops::Range;
use libkern::net::NET_HEADER_LEN;
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::time::Instant;

use crate::records::{self, Record, Stage, State};

/// The longest frame smoltcp sends: 1,500 bytes behind an Ethernet header.
pub const MTU: usize = 1514;

/// One NIC's frames in and out.
#[derive(Debug, Default)]
pub struct Port {
    read: Vec<u8>,
    frames: VecDeque<Range<usize>>,
    state: Option<State>,
    stage: Stage,
}

impl Port {
    /// Nothing read, nothing staged.
    pub fn new() -> Port {
        Port::default()
    }

    /// **A completed read of `len` bytes**, which `copy` puts into the slice it is given: its state
    /// kept for [`take_state`](Self::take_state), its frames queued. Whether `copy` did.
    pub fn load(&mut self, len: usize, copy: impl FnOnce(&mut [u8]) -> bool) -> bool {
        self.frames.clear();
        self.read.clear();
        self.read.resize(len, 0);
        if !copy(&mut self.read) {
            self.read.clear();
            return false;
        }
        let mut at = 0;
        loop {
            let start = at;
            match records::next(&self.read, &mut at) {
                Some(Record::Frame(_)) => self.frames.push_back(start + NET_HEADER_LEN..at),
                Some(Record::State(s)) => self.state = Some(s),
                Some(Record::Other) => {}
                None => break,
            }
        }
        true
    }

    /// Whether every frame read has been handed over, so the next read may be armed.
    pub fn drained(&self) -> bool {
        self.frames.is_empty()
    }

    /// The frames not yet handed over.
    pub fn pending(&self) -> impl Iterator<Item = &[u8]> {
        self.frames.iter().map(|r| &self.read[r.clone()])
    }

    /// Drop the frames not yet handed over, as nothing will take them.
    pub fn discard(&mut self) {
        self.frames.clear();
    }

    /// The latest state a read brought, once.
    pub fn take_state(&mut self) -> Option<State> {
        self.state.take()
    }

    /// What is staged for the next write.
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// Drop what is staged: written, or refused for good.
    pub fn clear_stage(&mut self) {
        self.stage.clear();
    }

    /// **What is staged handed back as read**, after the frames not yet handed over: a loopback's
    /// wire, which drops nothing.
    pub fn loop_back(&mut self) {
        let mut read = Vec::new();
        for frame in &self.frames {
            read.extend_from_slice(&self.read[frame.start - NET_HEADER_LEN..frame.end]);
        }
        read.extend_from_slice(self.stage.bytes());
        self.stage.clear();
        self.load(read.len(), |b| {
            b.copy_from_slice(&read);
            true
        });
    }

    /// **Whether the stage is full**: smoltcp is then refused both a frame to send and one to
    /// receive, which must come with a token to answer it.
    pub fn full(&self) -> bool {
        !self.stage.has_room()
    }
}

/// A frame handed to smoltcp.
pub struct Rx<'a>(&'a [u8]);

/// A frame smoltcp sends, staged.
pub struct Tx<'a>(&'a mut Stage);

impl RxToken for Rx<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(self.0)
    }
}

impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        self.0.push(len, f)
    }
}

impl Device for Port {
    type RxToken<'a> = Rx<'a>;
    type TxToken<'a> = Tx<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Rx<'_>, Tx<'_>)> {
        if self.full() {
            return None;
        }
        let frame = self.frames.pop_front()?;
        Some((Rx(&self.read[frame]), Tx(&mut self.stage)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Tx<'_>> {
        (!self.full()).then_some(Tx(&mut self.stage))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = MTU;
        caps
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use libkern::net::{NET_FRAME_MAX, NET_IO_MAX, NET_KIND_FRAME};

    fn records(frames: &[&[u8]]) -> Vec<u8> {
        let mut stage = Stage::new();
        for f in frames {
            stage.push(f.len(), |b| b.copy_from_slice(f));
        }
        stage.bytes().to_vec()
    }

    #[test]
    fn a_read_hands_its_frames_over_one_at_a_time_then_the_next_may_be_read() {
        let mut port = Port::new();
        let read = records(&[&[1; 14], &[2; 60]]);
        assert!(port.load(read.len(), |b| {
            b.copy_from_slice(&read);
            true
        }));
        assert!(!port.drained());
        let (rx, _) = port.receive(Instant::ZERO).unwrap();
        assert_eq!(rx.consume(|f| f.to_vec()), [1; 14]);
        let (rx, tx) = port.receive(Instant::ZERO).unwrap();
        assert_eq!(rx.consume(|f| f.len()), 60);
        tx.consume(20, |f| f.fill(3));
        assert!(port.receive(Instant::ZERO).is_none() && port.drained());
        assert_eq!(port.stage().bytes()[..4], [20, 0, NET_KIND_FRAME as u8, 0], "the reply is staged");
        assert!(!port.load(8, |_| false) && port.drained(), "a copy that failed queues nothing");
    }

    #[test]
    fn a_loop_back_reads_what_was_staged_after_what_was_not_yet_taken() {
        let mut port = Port::new();
        let read = records(&[&[1; 14], &[2; 14]]);
        port.load(read.len(), |b| {
            b.copy_from_slice(&read);
            true
        });
        let (rx, tx) = port.receive(Instant::ZERO).unwrap();
        assert_eq!(rx.consume(|f| f[0]), 1);
        tx.consume(20, |f| f.fill(3));
        port.loop_back();
        let got: Vec<Vec<u8>> = port.pending().map(<[u8]>::to_vec).collect();
        assert_eq!(got, [vec![2; 14], vec![3; 20]]);
        assert!(port.stage().bytes().is_empty());
    }

    #[test]
    fn a_full_stage_refuses_a_frame_to_send_and_one_to_receive() {
        let mut port = Port::new();
        let read = records(&[&[1; 14]]);
        port.load(read.len(), |b| {
            b.copy_from_slice(&read);
            true
        });
        while let Some(tx) = port.transmit(Instant::ZERO) {
            tx.consume(NET_FRAME_MAX, |f| f.fill(0));
        }
        assert!(port.full() && port.stage().bytes().len() <= NET_IO_MAX);
        assert!(port.receive(Instant::ZERO).is_none(), "no token to answer with");
        assert!(!port.drained(), "the frame waits for room");
        port.clear_stage();
        assert!(port.receive(Instant::ZERO).is_some());
    }
}
