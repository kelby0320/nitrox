//! **The rings**: 16-byte descriptors, each with a 2 KiB buffer, in memory the chip is given for
//! good (`docs/reference/rtl8411b.md` § 4). Ownership is a bit in each descriptor, not a register:
//! the chip clears `OWN` on a descriptor it is done with.

use super::chip::{POLL_NORMAL, TX_POLL};
use crate::drivers::net::{Rx, Tx};
use crate::libkern::AllocError;
use crate::libkern::net::{NET_FRAME_MAX, NET_FRAME_MIN};
use crate::mm::Mmio;
use crate::mm::dma::{DmaBuffer, Programmed};

/// Descriptors a ring holds, as both drivers run them.
pub const RING_LEN: usize = 256;
/// A descriptor's buffer: the longest frame and its CRC fit, as the chip puts no frame across two.
pub const BUF_LEN: usize = 2048;
const DESC_LEN: usize = 16;

const OWN: u32 = 1 << 31;
const EOR: u32 = 1 << 30;
const FS: u32 = 1 << 29;
const LS: u32 = 1 << 28;
const RX_ERROR: u32 = 1 << 21;
/// A received frame's length, its CRC included.
const RX_LEN: u32 = 0x3FFF;
const CRC_LEN: usize = 4;

/// **One ring's memory**, its descriptors and their buffers, each descriptor given its buffer's
/// address and the end-of-ring bit on the last.
pub struct Memory {
    descs: DmaBuffer,
    bufs: DmaBuffer,
}

impl Memory {
    /// A receive ring's, every descriptor the chip's to fill.
    pub fn receive() -> Result<Memory, AllocError> {
        let mem = Memory::alloc()?;
        for i in 0..RING_LEN {
            mem.descs.write::<u32>(i * DESC_LEN, rx_word(i));
        }
        Ok(mem)
    }

    /// A transmit ring's, every descriptor the host's.
    pub fn transmit() -> Result<Memory, AllocError> {
        let mem = Memory::alloc()?;
        mem.descs.write::<u32>((RING_LEN - 1) * DESC_LEN, EOR);
        Ok(mem)
    }

    fn alloc() -> Result<Memory, AllocError> {
        let (descs, bufs) = (DmaBuffer::alloc(RING_LEN * DESC_LEN)?, DmaBuffer::alloc(RING_LEN * BUF_LEN)?);
        for i in 0..RING_LEN {
            descs.write::<u64>(i * DESC_LEN + 8, bufs.phys().as_u64() + (i * BUF_LEN) as u64);
        }
        Ok(Memory { descs, bufs })
    }

    /// Where its descriptors are, for the chip's ring base.
    pub fn at(&self) -> u64 {
        self.descs.phys().as_u64()
    }

    /// Given to the chip, which keeps it from here on.
    fn programmed(self) -> (Programmed, Programmed) {
        (Programmed::new(self.descs), Programmed::new(self.bufs))
    }
}

/// A receive descriptor's first word as the host arms it: the chip's, its buffer's size, and the
/// end-of-ring bit on the last.
fn rx_word(i: usize) -> u32 {
    let eor = if i == RING_LEN - 1 { EOR } else { 0 };
    OWN | eor | BUF_LEN as u32
}

/// **The receive ring.** The descriptor at `next` is the first the chip may have filled.
pub struct RxRing {
    descs: Programmed,
    bufs: Programmed,
    next: usize,
}

impl RxRing {
    /// The ring whose memory the chip has been given.
    pub fn given(mem: Memory) -> RxRing {
        let (descs, bufs) = mem.programmed();
        RxRing { descs, bufs, next: 0 }
    }

    /// Its descriptors and buffers, for a test to write what the chip would.
    #[cfg(test)]
    pub fn memory(&self) -> (&DmaBuffer, &DmaBuffer) {
        (&self.descs, &self.bufs)
    }

    fn word(&self) -> u32 {
        self.descs.read::<u32>(self.next * DESC_LEN)
    }

    /// The descriptor at `next` back to the chip.
    fn give_back(&mut self) {
        // TODO(dma-ordering): x86_64 orders the second word's write before the first's, which hands
        // the descriptor over; a weak-memory target needs a barrier between them.
        self.descs.write::<u32>(self.next * DESC_LEN + 4, 0);
        self.descs.write::<u32>(self.next * DESC_LEN, rx_word(self.next));
        self.next = (self.next + 1) % RING_LEN;
    }
}

/// **A received frame's length**, less its CRC, if its first word holds a whole, good frame of a
/// length a record carries. The raw length is checked before the CRC is taken off it.
pub fn frame_len(word: u32) -> Option<usize> {
    let raw = (word & RX_LEN) as usize;
    let whole = word & (FS | LS) == FS | LS && word & RX_ERROR == 0;
    (whole && (NET_FRAME_MIN + CRC_LEN..=NET_FRAME_MAX + CRC_LEN).contains(&raw)).then(|| raw - CRC_LEN)
}

impl Rx for RxRing {
    fn waiting(&self) -> bool {
        self.word() & OWN == 0
    }

    fn next_len(&mut self) -> Option<usize> {
        while self.waiting() {
            if let Some(len) = frame_len(self.word()) {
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

#[cfg(test)]
impl RxRing {
    /// Its memory freed when it drops, as a host test's chip writes it no more.
    pub fn release(&mut self) {
        // SAFETY: a host test's rings have no device behind them, and nothing writes them once the
        // test that made them is done.
        let stopped = unsafe { crate::mm::dma::Quiesced::assume() };
        self.descs.release(&stopped);
        self.bufs.release(&stopped);
    }
}

/// **The transmit ring.** Frames are placed at `tail`; the chip sends them in order, and those from
/// `clean` on are not yet given back. One descriptor stays free, as FreeBSD keeps one.
pub struct TxRing {
    regs: Mmio<'static>,
    descs: Programmed,
    bufs: Programmed,
    tail: usize,
    clean: usize,
    in_flight: usize,
}

impl TxRing {
    /// The ring whose memory the chip has been given, empty, its doorbell in `regs`.
    pub fn given(regs: Mmio<'static>, mem: Memory) -> TxRing {
        let (descs, bufs) = mem.programmed();
        TxRing { regs, descs, bufs, tail: 0, clean: 0, in_flight: 0 }
    }

    /// Its descriptors and buffers, for a test to write what the chip would.
    #[cfg(test)]
    pub fn memory(&self) -> (&DmaBuffer, &DmaBuffer) {
        (&self.descs, &self.bufs)
    }

    /// Its memory freed when it drops, as a host test's chip writes it no more.
    #[cfg(test)]
    pub fn release(&mut self) {
        // SAFETY: as `RxRing::release`'s.
        let stopped = unsafe { crate::mm::dma::Quiesced::assume() };
        self.descs.release(&stopped);
        self.bufs.release(&stopped);
    }

    fn doorbell(&self) {
        self.regs.write8(TX_POLL, POLL_NORMAL);
    }
}

impl Tx for TxRing {
    /// Descriptors the chip is done with given back; **the doorbell rung again while frames are
    /// still outstanding**, as both drivers ring it for a request the chip can lose.
    fn reclaim(&mut self) {
        while self.in_flight > 0 && self.descs.read::<u32>(self.clean * DESC_LEN) & OWN == 0 {
            self.clean = (self.clean + 1) % RING_LEN;
            self.in_flight -= 1;
        }
        if self.in_flight > 0 {
            self.doorbell();
        }
    }

    fn place(&mut self, frame: &[u8]) -> bool {
        if self.in_flight == RING_LEN - 1 || frame.len() > BUF_LEN {
            return false;
        }
        let at = self.tail * DESC_LEN;
        let eor = if self.tail == RING_LEN - 1 { EOR } else { 0 };
        self.bufs.copy_in(self.tail * BUF_LEN, frame);
        self.descs.write::<u32>(at + 4, 0);
        // TODO(dma-ordering): as `give_back`'s, and the doorbell after it.
        self.descs.write::<u32>(at, OWN | eor | FS | LS | frame.len() as u32);
        self.tail = (self.tail + 1) % RING_LEN;
        self.in_flight += 1;
        self.doorbell();
        true
    }
}
