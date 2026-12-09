//! **The e1000's rings**: legacy descriptors of 16 bytes, each with a 2 KiB buffer, in memory the
//! device is given for good (Intel's 8254x manual, § 3.2 and § 3.3).

use crate::drivers::net::{Rx, Tx};
use crate::libkern::AllocError;
use crate::libkern::net::{NET_FRAME_MAX, NET_FRAME_MIN};
use crate::mm::Mmio;
use crate::mm::dma::{DmaBuffer, Programmed};

/// Descriptors a ring holds.
pub const RING_LEN: usize = 128;
/// A descriptor's buffer: `RCTL.BSIZE`'s 2,048 bytes, which the longest frame fits.
pub const BUF_LEN: usize = 2048;
const DESC_LEN: usize = 16;

pub(super) const RDBAL: u64 = 0x2800;
pub(super) const RDBAH: u64 = 0x2804;
pub(super) const RDLEN: u64 = 0x2808;
pub(super) const RDH: u64 = 0x2810;
pub(super) const RDT: u64 = 0x2818;
pub(super) const TDBAL: u64 = 0x3800;
pub(super) const TDBAH: u64 = 0x3804;
pub(super) const TDLEN: u64 = 0x3808;
pub(super) const TDH: u64 = 0x3810;
pub(super) const TDT: u64 = 0x3818;

/// Where a descriptor's fields are: its buffer's address, a frame's length, a send's command,
/// and the status and errors the device writes back.
const ADDR_AT: usize = 0;
const LEN_AT: usize = 8;
const CMD_AT: usize = 11;
const STATUS_AT: usize = 12;
const ERRORS_AT: usize = 13;

/// Status: the device is done with the descriptor; on receive, the frame ends in it.
const DD: u8 = 1 << 0;
const EOP: u8 = 1 << 1;
/// A send's command: the frame ends here, the device adds the FCS, and reports when sent.
const SEND: u8 = (1 << 0) | (1 << 1) | (1 << 3);

/// **One ring's memory**, its descriptors and their buffers, allocated before the device is
/// touched, each descriptor given its buffer's address.
pub struct Memory {
    descs: DmaBuffer,
    bufs: DmaBuffer,
}

impl Memory {
    /// A ring's memory, zeroed.
    pub fn alloc() -> Result<Memory, AllocError> {
        let (descs, bufs) = (DmaBuffer::alloc(RING_LEN * DESC_LEN)?, DmaBuffer::alloc(RING_LEN * BUF_LEN)?);
        for i in 0..RING_LEN {
            descs.write::<u64>(i * DESC_LEN + ADDR_AT, bufs.phys().as_u64() + (i * BUF_LEN) as u64);
        }
        Ok(Memory { descs, bufs })
    }

    /// Give the device the ring, its descriptors' address and length in `[low, high, len]`; the
    /// device keeps the memory from here on.
    fn program(self, regs: Mmio<'static>, [low, high, len]: [u64; 3]) -> (Programmed, Programmed) {
        let at = self.descs.phys().as_u64();
        regs.write32(low, at as u32);
        regs.write32(high, (at >> 32) as u32);
        regs.write32(len, (RING_LEN * DESC_LEN) as u32);
        (Programmed::new(self.descs), Programmed::new(self.bufs))
    }
}

/// **The receive ring.** The device owns every descriptor from its head to the one before `RDT`;
/// the one at `next` is the first it may have filled.
pub struct RxRing {
    regs: Mmio<'static>,
    descs: Programmed,
    bufs: Programmed,
    next: usize,
}

impl RxRing {
    /// The ring given to the device, every descriptor but one its to fill.
    pub fn program(regs: Mmio<'static>, mem: Memory) -> RxRing {
        let (descs, bufs) = mem.program(regs, [RDBAL, RDBAH, RDLEN]);
        regs.write32(RDH, 0);
        regs.write32(RDT, (RING_LEN - 1) as u32);
        RxRing { regs, descs, bufs, next: 0 }
    }

    /// Its descriptors and buffers, for a test to write what the device would.
    #[cfg(test)]
    pub fn memory(&self) -> (&DmaBuffer, &DmaBuffer) {
        (&self.descs, &self.bufs)
    }

    fn at(&self, field: usize) -> usize {
        self.next * DESC_LEN + field
    }

    /// The descriptor at `next` back to the device: its status cleared, and `RDT` past it.
    fn give_back(&mut self) {
        self.descs.write::<u8>(self.at(STATUS_AT), 0);
        self.regs.write32(RDT, self.next as u32);
        self.next = (self.next + 1) % RING_LEN;
    }
}

impl Rx for RxRing {
    fn waiting(&self) -> bool {
        self.descs.read::<u8>(self.at(STATUS_AT)) & DD != 0
    }

    fn next_len(&mut self) -> Option<usize> {
        while self.waiting() {
            let status = self.descs.read::<u8>(self.at(STATUS_AT));
            let errors = self.descs.read::<u8>(self.at(ERRORS_AT));
            let len = self.descs.read::<u16>(self.at(LEN_AT)) as usize;
            if status & EOP != 0 && errors == 0 && (NET_FRAME_MIN..=NET_FRAME_MAX).contains(&len) {
                return Some(len);
            }
            self.give_back();
        }
        None
    }

    fn take(&mut self, out: &mut [u8]) {
        self.bufs.copy_out(self.next * BUF_LEN, out);
        self.give_back();
    }
}

/// **The transmit ring.** Frames are placed at `tail`, which `TDT` follows; the device sends
/// them in order, and those from `clean` on are not yet given back. One descriptor stays empty, as
/// a full ring and an empty one would read alike. A descriptor given back keeps the `DD` its send
/// set, so only those in flight are looked at, and a placing clears it.
pub struct TxRing {
    regs: Mmio<'static>,
    descs: Programmed,
    bufs: Programmed,
    tail: usize,
    clean: usize,
    in_flight: usize,
}

impl TxRing {
    /// The ring given to the device, empty.
    pub fn program(regs: Mmio<'static>, mem: Memory) -> TxRing {
        let (descs, bufs) = mem.program(regs, [TDBAL, TDBAH, TDLEN]);
        regs.write32(TDH, 0);
        regs.write32(TDT, 0);
        TxRing { regs, descs, bufs, tail: 0, clean: 0, in_flight: 0 }
    }
}

#[cfg(test)]
impl TxRing {
    /// Its descriptors and buffers, for a test to write what the device would.
    pub fn memory(&self) -> (&DmaBuffer, &DmaBuffer) {
        (&self.descs, &self.bufs)
    }
}

impl Tx for TxRing {
    fn reclaim(&mut self) {
        while self.in_flight > 0 && self.descs.read::<u8>(self.clean * DESC_LEN + STATUS_AT) & DD != 0 {
            self.clean = (self.clean + 1) % RING_LEN;
            self.in_flight -= 1;
        }
    }

    fn place(&mut self, frame: &[u8]) -> bool {
        if self.in_flight == RING_LEN - 1 || frame.len() > BUF_LEN {
            return false;
        }
        let at = self.tail * DESC_LEN;
        self.bufs.copy_in(self.tail * BUF_LEN, frame);
        self.descs.write::<u16>(at + LEN_AT, frame.len() as u16);
        self.descs.write::<u8>(at + CMD_AT, SEND);
        self.descs.write::<u8>(at + STATUS_AT, 0);
        self.tail = (self.tail + 1) % RING_LEN;
        self.in_flight += 1;
        // TODO(dma-ordering): x86_64 orders the descriptor's writes before this doorbell, as it
        // does a `DD` read before the reads after it; a weak-memory target needs a barrier at each.
        self.regs.write32(TDT, self.tail as u32);
        true
    }
}
