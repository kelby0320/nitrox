//! **The RTL8411B's registers**, as `docs/reference/rtl8411b.md` § 3 gives them, reached through a
//! [`Chip`]: the driver writes through it, and a host test's fake records what it was told.

use crate::arch::timer::ArchTimer;
use crate::mm::Mmio;

pub(super) const IDR0: u64 = 0x00;
pub(super) const IDR4: u64 = 0x04;
pub(super) const MAR0: u64 = 0x08;
pub(super) const MAR4: u64 = 0x0C;
pub(super) const TX_RING_LO: u64 = 0x20;
pub(super) const TX_RING_HI: u64 = 0x24;
pub(super) const COMMAND: u64 = 0x37;
pub(super) const TX_POLL: u64 = 0x38;
pub(super) const IMR: u64 = 0x3C;
pub(super) const ISR: u64 = 0x3E;
pub(super) const TX_CONFIG: u64 = 0x40;
pub(super) const RX_CONFIG: u64 = 0x44;
pub(super) const MISSED: u64 = 0x4C;
/// The config-write unlock (`Cfg9346`): the config registers and the station address take writes
/// only while it holds [`UNLOCKED`].
pub(super) const UNLOCK: u64 = 0x50;
pub(super) const CONFIG1: u64 = 0x52;
pub(super) const CONFIG2: u64 = 0x53;
pub(super) const CONFIG3: u64 = 0x54;
pub(super) const CONFIG4: u64 = 0x55;
pub(super) const CONFIG5: u64 = 0x56;
pub(super) const TIMER_INT: u64 = 0x58;
pub(super) const PHYAR: u64 = 0x60;
pub(super) const PHY_STATUS: u64 = 0x6C;
pub(super) const RX_MAX: u64 = 0xDA;
pub(super) const CPLUS: u64 = 0xE0;
pub(super) const MITIGATION: u64 = 0xE2;
pub(super) const RX_RING_LO: u64 = 0xE4;
pub(super) const RX_RING_HI: u64 = 0xE8;
pub(super) const EARLY_TX: u64 = 0xEC;
pub(super) const MISC: u64 = 0xF0;
/// Every register the path reaches lies below this.
pub(super) const WINDOW: u64 = 0x100;

pub(super) const RESET: u8 = 1 << 4;
pub(super) const RX_ON: u8 = 1 << 3;
pub(super) const TX_ON: u8 = 1 << 2;
pub(super) const POLL_NORMAL: u8 = 0x40;
pub(super) const UNLOCKED: u8 = 0xC0;
pub(super) const LOCKED: u8 = 0x00;
pub(super) const CONFIG1_PME: u8 = 1 << 0;
/// Config2 bit 5: FreeBSD's "MSI enable", which Linux reads as a wake signal (§ 6.2).
pub(super) const CONFIG2_MSI: u8 = 1 << 5;
pub(super) const CONFIG3_JUMBO: u8 = 1 << 2;
pub(super) const CONFIG4_JUMBO: u8 = 1 << 1;
/// Config5 keeps bit 0 alone; bits 7 to 1 are wake-on-LAN's.
pub(super) const CONFIG5_KEPT: u8 = 1 << 0;
/// The receive-data gate in `MISC`: while set, nothing received reaches the rings.
pub(super) const RX_GATE: u32 = 1 << 19;

/// What the driver writes, each FreeBSD's for this revision (§ 5.2) but C+ command, which leaves
/// out FreeBSD's receive checksum and VLAN stripping (bits 5 and 6).
// TODO(rtl8168-offloads): checksum, VLAN and segmentation offload, and timer moderation, off.
pub(super) const CPLUS_ON: u16 = 0x0089;
pub(super) const TX_CONFIG_ON: u32 = 0x0300_0700;
pub(super) const EARLY_TX_ON: u8 = 16;
/// Receive: DMA burst, early-off and FreeBSD's old fields, frames for our address and broadcasts.
pub(super) const RX_CONFIG_ON: u32 = 0x0000_FF0A;
pub(super) const MITIGATION_ON: u16 = 0x5100;

/// **The registers the driver reaches**, at their own widths, and a wait.
pub(super) trait Chip {
    fn read8(&self, off: u64) -> u8;
    fn read16(&self, off: u64) -> u16;
    fn read32(&self, off: u64) -> u32;
    fn write8(&self, off: u64, val: u8);
    fn write16(&self, off: u64, val: u16);
    fn write32(&self, off: u64, val: u32);
    /// Wait `us` microseconds.
    fn pause(&self, us: u64);
}

impl Chip for Mmio<'_> {
    fn read8(&self, off: u64) -> u8 {
        Mmio::read8(self, off)
    }
    fn read16(&self, off: u64) -> u16 {
        Mmio::read16(self, off)
    }
    fn read32(&self, off: u64) -> u32 {
        Mmio::read32(self, off)
    }
    fn write8(&self, off: u64, val: u8) {
        Mmio::write8(self, off, val)
    }
    fn write16(&self, off: u64, val: u16) {
        Mmio::write16(self, off, val)
    }
    fn write32(&self, off: u64, val: u32) {
        Mmio::write32(self, off, val)
    }
    fn pause(&self, us: u64) {
        let start = crate::arch::Timer::read_ns();
        while crate::arch::Timer::read_ns().wrapping_sub(start) < us * 1_000 {
            core::hint::spin_loop();
        }
    }
}

/// The 8-bit register at `off` with `change` made to it.
pub(super) fn modify8<C: Chip>(chip: &C, off: u64, change: impl FnOnce(u8) -> u8) {
    chip.write8(off, change(chip.read8(off)));
}

/// **The revision as Linux names it**, the XID: the transmit config's bits 31 to 20, less the gap.
pub fn xid(tx_config: u32) -> u16 {
    ((tx_config >> 20) & 0xFCF) as u16
}

/// **Whether the revision is the RTL8411B's**, XID `0x5C8`, under Linux's table mask, which holds
/// bits 20 to 23 and 26 to 30 and leaves the gap and bit 31 out (§ 1.1). FreeBSD's leaves out bits
/// 20 and 21 too, and would take three revisions nothing describes.
pub fn is_rtl8411b(tx_config: u32) -> bool {
    tx_config & 0x7CF0_0000 == 0x5C80_0000
}

/// The link the PHY status (`0x6C`) reports: up, full duplex, and its speed in Mbit/s (`0` while
/// down).
pub fn link(status: u8) -> (bool, bool, u16) {
    let up = status & (1 << 1) != 0;
    let mbps = match status {
        s if s & (1 << 4) != 0 => 1000,
        s if s & (1 << 3) != 0 => 100,
        s if s & (1 << 2) != 0 => 10,
        _ => 0,
    };
    (up, status & 1 != 0, if up { mbps } else { 0 })
}

// --- The PHY, through the legacy MDIO window (`PHYAR`, § 3.6.4), FreeBSD's way to it. ---

/// `PHYAR`'s flag: a write sets it and the chip clears it once done; a read clears it and the chip
/// sets it once the data is there.
const PHYAR_FLAG: u32 = 1 << 31;
/// FreeBSD's bound on one access, polled every 25 µs, and the wait the hardware asks after one.
const MDIO_POLLS: u32 = 2_000;
const MDIO_POLL_US: u64 = 25;
const MDIO_SETTLE_US: u64 = 20;

/// The PHY did not answer through the MDIO window within its bound.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PhyTimeout;

/// `PHYAR`'s word asking to write `val` to PHY register `reg`, or to read it.
pub fn phyar(reg: u8, write: Option<u16>) -> u32 {
    let reg = ((reg & 0x1F) as u32) << 16;
    match write {
        Some(val) => PHYAR_FLAG | reg | val as u32,
        None => reg,
    }
}

/// Write `val` to PHY register `reg`.
pub(super) fn phy_write<C: Chip>(chip: &C, reg: u8, val: u16) -> Result<(), PhyTimeout> {
    chip.write32(PHYAR, phyar(reg, Some(val)));
    mdio_wait(chip, |word| word & PHYAR_FLAG == 0).map(|_| ())
}

/// PHY register `reg`.
pub(super) fn phy_read<C: Chip>(chip: &C, reg: u8) -> Result<u16, PhyTimeout> {
    chip.write32(PHYAR, phyar(reg, None));
    mdio_wait(chip, |word| word & PHYAR_FLAG != 0).map(|word| word as u16)
}

/// Poll `PHYAR` until `done`, then the settling wait: the word it ended on.
fn mdio_wait<C: Chip>(chip: &C, done: impl Fn(u32) -> bool) -> Result<u32, PhyTimeout> {
    for _ in 0..MDIO_POLLS {
        chip.pause(MDIO_POLL_US);
        let word = chip.read32(PHYAR);
        if done(word) {
            chip.pause(MDIO_SETTLE_US);
            return Ok(word);
        }
    }
    Err(PhyTimeout)
}

/// Clause 22's registers (IEEE 802.3): control, advertisement, and 1000BASE-T control.
pub(super) const BMCR: u8 = 0x00;
pub(super) const ANAR: u8 = 0x04;
pub(super) const GBCR: u8 = 0x09;
pub(super) const BMCR_POWER_DOWN: u16 = 1 << 11;
/// Autonegotiation on and restarted.
pub(super) const BMCR_NEGOTIATE: u16 = (1 << 12) | (1 << 9);
/// 10 and 100 Mbit/s, each duplex, symmetric and asymmetric pause, and the 802.3 selector.
pub(super) const ANAR_ALL: u16 = 0x0DE1;
/// 1000 Mbit/s, each duplex.
pub(super) const GBCR_ALL: u16 = 0x0300;
