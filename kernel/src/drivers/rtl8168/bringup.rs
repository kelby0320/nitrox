//! **Bringing the chip up**, as FreeBSD brings up this revision (`docs/reference/rtl8411b.md`
//! § 5.2): [`attach`], every step that can fail, in its attach order; then the kernel's memory, its
//! interrupt and the card published; then [`start`], in its init order. A decline at any step
//! leaves the chip reset and quiet: no ring, no receiver, no unmasked interrupt.

use super::chip::*;
use crate::pci::{self, Cfg};

/// Why bring-up stopped.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Declined {
    /// A chip of the family this driver does not describe: its XID.
    Revision(u16),
    /// Any other reason, said as it is.
    Because(&'static str),
}

/// What attach read of the chip.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Attached {
    pub mac: [u8; 6],
    pub xid: u16,
}

/// What a chip brought up is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Up {
    pub attached: Attached,
    pub msi: bool,
    /// The rings' descriptors, receive then transmit.
    pub rings: (u64, u64),
    /// Whether autonegotiation was started; the PHY answered at attach, so it rarely is not.
    pub negotiating: bool,
}

/// **What bring-up asks of the kernel** beyond the chip's registers and config space. A host test's
/// fake refuses each in turn.
pub(super) trait Host {
    type Chip: Chip;
    type Cfg: Cfg;
    fn chip(&self) -> &Self::Chip;
    fn cfg(&self) -> &Self::Cfg;
    /// Memory for both rings, armed: their descriptors' addresses, receive then transmit.
    fn rings(&mut self) -> Result<(u64, u64), &'static str>;
    /// The interrupt, installed while the chip is masked: whether it is MSI.
    fn interrupt(&mut self) -> Result<bool, &'static str>;
    /// The card published and its node registered, `mac` its address.
    fn publish(&mut self, mac: [u8; 6]) -> Result<(), &'static str>;
}

/// **Bring the chip up**, or say why not.
pub(super) fn bring_up<H: Host>(host: &mut H) -> Result<Up, Declined> {
    let attached = attach(host.chip(), host.cfg())?;
    let rings = host.rings().map_err(Declined::Because)?;
    let msi = host.interrupt().map_err(Declined::Because)?;
    interrupt_kind(host.chip(), msi);
    host.publish(attached.mac).map_err(Declined::Because)?;
    let negotiating = start(host.chip(), host.cfg(), rings, attached.mac);
    Ok(Up { attached, msi, rings, negotiating })
}

/// **Attach**: the revision read, the link's power saving off, the chip reset, its wake and jumbo
/// bits cleared, its MAC read and its PHY woken. Each step that can fail declines.
pub(super) fn attach<C: Chip, F: Cfg>(chip: &C, cfg: &F) -> Result<Attached, Declined> {
    let tx_config = chip.read32(TX_CONFIG);
    if tx_config == u32::MAX {
        return Err(Declined::Because("its registers read as all ones"));
    }
    if !is_rtl8411b(tx_config) {
        return Err(Declined::Revision(xid(tx_config)));
    }
    pci::pcie_link_power_saving_off(cfg);
    pci::pcie_set_max_read_request(cfg, 4096);
    chip.write16(IMR, 0);
    chip.write16(ISR, 0xFFFF);
    reset(chip)?;
    chip.write8(UNLOCK, UNLOCKED);
    modify8(chip, CONFIG1, |v| v | CONFIG1_PME);
    modify8(chip, CONFIG5, |v| v & CONFIG5_KEPT);
    modify8(chip, CONFIG3, |v| v & !CONFIG3_JUMBO);
    modify8(chip, CONFIG4, |v| v & !CONFIG4_JUMBO);
    chip.write8(UNLOCK, LOCKED);
    let mac = core::array::from_fn(|i| chip.read8(IDR0 + i as u64));
    if mac == [0; 6] || mac[0] & 1 != 0 {
        return Err(Declined::Because("it holds no MAC address"));
    }
    wake_phy(chip).map_err(|PhyTimeout| Declined::Because("its PHY did not answer through the MDIO window"))?;
    Ok(Attached { mac, xid: xid(tx_config) })
}

/// **A reset**, polled every 10 µs, at most 1,000 times, as FreeBSD waits.
fn reset<C: Chip>(chip: &C) -> Result<(), Declined> {
    chip.write8(COMMAND, RESET);
    for _ in 0..1_000 {
        chip.pause(10);
        if chip.read8(COMMAND) & RESET == 0 {
            return Ok(());
        }
    }
    Err(Declined::Because("it did not come out of reset"))
}

/// **The PHY woken**: page 0, register `0x0E` 0, as FreeBSD does, then clause 22's power-down off.
fn wake_phy<C: Chip>(chip: &C) -> Result<(), PhyTimeout> {
    phy_write(chip, 0x1F, 0)?;
    phy_write(chip, 0x0E, 0)?;
    let control = phy_read(chip, BMCR)?;
    phy_write(chip, BMCR, control & !BMCR_POWER_DOWN)
}

/// **Config2 bit 5 as the interrupt is**: set for MSI, cleared for INTx, as FreeBSD leaves it.
pub(super) fn interrupt_kind<C: Chip>(chip: &C, msi: bool) {
    chip.write8(UNLOCK, UNLOCKED);
    modify8(chip, CONFIG2, |v| if msi { v | CONFIG2_MSI } else { v & !CONFIG2_MSI });
    chip.write8(UNLOCK, LOCKED);
}

/// **Start**, in FreeBSD's init order: the rings given, the gate opened, the receiver and
/// transmitter on after their configuration, the mask with the status cleared, then
/// autonegotiation, so a link coming up is announced. Whether autonegotiation started.
pub(super) fn start<C: Chip, F: Cfg>(chip: &C, cfg: &F, (rx, tx): (u64, u64), mac: [u8; 6]) -> bool {
    pci::enable_bus_master(cfg);
    chip.write16(CPLUS, CPLUS_ON);
    chip.write8(UNLOCK, UNLOCKED);
    chip.write32(IDR0, u32::from_le_bytes([mac[0], mac[1], mac[2], mac[3]]));
    chip.write32(IDR4, u32::from_le_bytes([mac[4], mac[5], 0, 0]));
    chip.write8(UNLOCK, LOCKED);
    chip.write32(RX_RING_HI, (rx >> 32) as u32);
    chip.write32(RX_RING_LO, rx as u32);
    chip.write32(TX_RING_HI, (tx >> 32) as u32);
    chip.write32(TX_RING_LO, tx as u32);
    chip.write32(MISC, chip.read32(MISC) & !RX_GATE);
    chip.write32(TX_CONFIG, TX_CONFIG_ON);
    chip.write8(EARLY_TX, EARLY_TX_ON);
    chip.write32(MAR0, 0);
    chip.write32(MAR4, 0);
    chip.write32(RX_CONFIG, RX_CONFIG_ON);
    chip.write16(MITIGATION, MITIGATION_ON);
    chip.write8(COMMAND, RX_ON | TX_ON);
    // TODO(rtl8168-mcu-program): Linux loads its microcontroller program before this point; the
    // clean room leaves it out, and the PHY is never powered down.
    // Unmasked before the clear: a bit left set while masked raises no MSI on this chip (§ 6.1).
    chip.write16(IMR, super::irq::MASK);
    chip.write16(ISR, 0xFFFF);
    chip.write32(MISSED, 0);
    chip.write32(TIMER_INT, 0);
    chip.write16(RX_MAX, super::ring::BUF_LEN as u16);
    negotiate(chip).is_ok()
}

/// **Autonegotiation**: every speed and pause advertised, then restarted.
fn negotiate<C: Chip>(chip: &C) -> Result<(), PhyTimeout> {
    phy_write(chip, ANAR, ANAR_ALL)?;
    phy_write(chip, GBCR, GBCR_ALL)?;
    phy_write(chip, BMCR, BMCR_NEGOTIATE)
}
