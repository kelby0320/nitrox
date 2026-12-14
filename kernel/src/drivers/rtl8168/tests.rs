use core::cell::{Cell, RefCell};
use std::vec::Vec;

use super::bringup::*;
use super::chip::*;
use super::ring::*;
use super::*;
use crate::drivers::net::{Rx, Tx};
use crate::mm::test_support::init_global_heap;

const MAC: [u8; 6] = [0xd8, 0xc4, 0x97, 0x12, 0x34, 0x56];
/// The laptop's transmit config: XID `0x5C8`, with the gap bits set as a chip may hold them.
const RTL8411B: u32 = 0x5C80_0000 | 0x0300_0000;

/// **A chip that records what it is told**, and answers as the description says the RTL8411B does:
/// a reset ends, the MDIO window's flag turns, and the status clears where 1 is written. Each wait
/// can be made to never end.
struct FakeChip {
    regs: RefCell<[u8; 0x100]>,
    phy: RefCell<[u16; 32]>,
    writes: RefCell<Vec<(u64, u32)>>,
    reset_hangs: bool,
    mdio_hangs: bool,
    pauses: Cell<u64>,
}

impl FakeChip {
    fn new() -> FakeChip {
        let chip = FakeChip {
            regs: RefCell::new([0; 0x100]),
            phy: RefCell::new([0; 32]),
            writes: RefCell::new(Vec::new()),
            reset_hangs: false,
            mdio_hangs: false,
            pauses: Cell::new(0),
        };
        chip.set32(TX_CONFIG, RTL8411B);
        chip.regs.borrow_mut()[..6].copy_from_slice(&MAC);
        chip.set32(MISC, RX_GATE | 1);
        chip.phy.borrow_mut()[BMCR as usize] = 0x1940;
        chip
    }

    fn set32(&self, off: u64, val: u32) {
        self.regs.borrow_mut()[off as usize..off as usize + 4].copy_from_slice(&val.to_le_bytes());
    }

    fn raise(&self, bits: u16) {
        let now = Chip::read16(self, ISR) | bits;
        self.regs.borrow_mut()[ISR as usize..ISR as usize + 2].copy_from_slice(&now.to_le_bytes());
    }

    /// Where the first write of `val` to `off` was, if it was made.
    fn wrote(&self, off: u64, val: u32) -> Option<usize> {
        self.writes.borrow().iter().position(|&w| w == (off, val))
    }

    /// Where the first write to `off` that `pick` takes was.
    fn wrote_where(&self, off: u64, pick: impl Fn(u32) -> bool) -> Option<usize> {
        self.writes.borrow().iter().position(|&(o, v)| o == off && pick(v))
    }

    fn store(&self, off: u64, bytes: &[u8]) {
        self.regs.borrow_mut()[off as usize..off as usize + bytes.len()].copy_from_slice(bytes);
    }
}

impl Chip for FakeChip {
    fn read8(&self, off: u64) -> u8 {
        let mut regs = self.regs.borrow_mut();
        if off == COMMAND && regs[off as usize] & RESET != 0 && !self.reset_hangs {
            regs[off as usize] &= !RESET;
        }
        regs[off as usize]
    }
    fn read16(&self, off: u64) -> u16 {
        u16::from_le_bytes([self.read8(off), self.read8(off + 1)])
    }
    fn read32(&self, off: u64) -> u32 {
        let word = u32::from_le_bytes(core::array::from_fn(|i| self.regs.borrow()[off as usize + i]));
        if off != PHYAR || self.mdio_hangs {
            return word;
        }
        let reg = ((word >> 16) & 0x1F) as usize;
        match word & (1 << 31) {
            0 => (1 << 31) | (word & 0x001F_0000) | self.phy.borrow()[reg] as u32,
            _ => word & !(1 << 31),
        }
    }
    fn write8(&self, off: u64, val: u8) {
        self.writes.borrow_mut().push((off, val as u32));
        self.store(off, &[val]);
    }
    fn write16(&self, off: u64, val: u16) {
        self.writes.borrow_mut().push((off, val as u32));
        if off == ISR {
            let now = Chip::read16(self, ISR) & !val;
            return self.store(off, &now.to_le_bytes());
        }
        self.store(off, &val.to_le_bytes());
    }
    fn write32(&self, off: u64, val: u32) {
        self.writes.borrow_mut().push((off, val));
        if off == PHYAR && val & (1 << 31) != 0 {
            self.phy.borrow_mut()[((val >> 16) & 0x1F) as usize] = val as u16;
        }
        self.store(off, &val.to_le_bytes());
    }
    fn pause(&self, us: u64) {
        self.pauses.set(self.pauses.get() + us);
    }
}

/// A config space with a PCI Express capability at `0x70`, its link's power saving on.
struct FakeCfg(RefCell<[u32; 64]>);

impl FakeCfg {
    fn new() -> FakeCfg {
        let mut space = [0u32; 64];
        let mut set = |off: usize, val: u32| space[off / 4] = val;
        set(0x04, (1 << 4) << 16);
        set(0x34, 0x70);
        set(0x70, 0x10);
        set(0x80, 0x0143);
        FakeCfg(RefCell::new(space))
    }
}

impl crate::pci::Cfg for FakeCfg {
    fn read32(&self, off: u16) -> u32 {
        self.0.borrow()[off as usize / 4]
    }
    fn write32(&self, off: u16, val: u32) {
        self.0.borrow_mut()[off as usize / 4] = val;
    }
}

/// The kernel's side, refusing the step `refuse` names.
struct FakeHost {
    chip: FakeChip,
    cfg: FakeCfg,
    refuse: &'static str,
    msi: bool,
}

/// Rings above 4 GiB, so each base's high half says something.
const RINGS: (u64, u64) = (0x1_2345_6000, 0x7_6543_2100);

impl Host for FakeHost {
    type Chip = FakeChip;
    type Cfg = FakeCfg;
    fn chip(&self) -> &FakeChip {
        &self.chip
    }
    fn cfg(&self) -> &FakeCfg {
        &self.cfg
    }
    fn rings(&mut self) -> Result<(u64, u64), &'static str> {
        if self.refuse == "rings" { Err("no memory for its rings") } else { Ok(RINGS) }
    }
    fn interrupt(&mut self) -> Result<bool, &'static str> {
        if self.refuse == "interrupt" { Err("no vector") } else { Ok(self.msi) }
    }
    fn publish(&mut self, _mac: [u8; 6]) -> Result<(), &'static str> {
        if self.refuse == "publish" { Err("no memory for its node") } else { Ok(()) }
    }
}

fn host(chip: FakeChip, refuse: &'static str) -> FakeHost {
    FakeHost { chip, cfg: FakeCfg::new(), refuse, msi: true }
}

#[test]
fn only_the_rtl8411b_is_claimed_and_its_neighbours_declined() {
    assert!(is_rtl8411b(0x5C80_0000) && is_rtl8411b(RTL8411B) && is_rtl8411b(RTL8411B | 1 << 31));
    assert_eq!((xid(0x5C80_0000), xid(RTL8411B | 1 << 31)), (0x5C8, 0xDC8), "bit 31 is the XID's, the gap not");
    for neighbour in [0x4C0, 0x488, 0x541, 0x6C0, 0x509, 0x502] {
        assert!(!is_rtl8411b(neighbour << 20), "{neighbour:#x}");
    }
    for bit in (20..=23).chain(26..=30) {
        assert!(!is_rtl8411b(0x5C80_0000 ^ 1 << bit), "bit {bit} flipped");
    }
}

#[test]
fn the_link_is_read_from_the_phy_status() {
    assert_eq!(link(0b0001_0011), (true, true, 1000));
    assert_eq!(link(0b0000_1010), (true, false, 100));
    assert_eq!(link(0b0000_0111), (true, true, 10));
    assert_eq!(link(0b0001_0001), (false, true, 0), "a link down has no speed");
}

#[test]
fn the_mdio_window_is_asked_and_answered_by_its_flag() {
    assert_eq!(phyar(0x04, Some(0x0DE1)), 0x8004_0DE1);
    assert_eq!(phyar(0x21, None), 0x0001_0000, "five bits of register");
    let chip = FakeChip::new();
    assert_eq!(phy_read(&chip, BMCR), Ok(0x1940));
    assert_eq!(phy_write(&chip, ANAR, 0x0DE1), Ok(()));
    assert_eq!(phy_read(&chip, ANAR), Ok(0x0DE1));
    let hung = FakeChip { mdio_hangs: true, ..FakeChip::new() };
    assert_eq!(phy_write(&hung, BMCR, 0), Err(PhyTimeout));
    assert_eq!(hung.pauses.get(), 2_000 * 25, "FreeBSD's 2,000 polls of 25 µs, then no more");
}

#[test]
fn a_bring_up_starts_the_chip_in_freebsds_order() {
    let mut fake = host(FakeChip::new(), "");
    let up = bring_up(&mut fake).unwrap();
    assert_eq!((up.attached, up.msi, up.rings, up.negotiating), (Attached { mac: MAC, xid: 0x5C8 }, true, RINGS, true));
    let chip = &fake.chip;
    let at = |off, val| chip.wrote(off, val).unwrap_or_else(|| panic!("{off:#x} = {val:#x} never written"));
    let reset = at(COMMAND, RESET as u32);
    assert!(reset < chip.wrote(CPLUS, CPLUS_ON as u32).unwrap(), "the reset first");
    let cplus = at(CPLUS, CPLUS_ON as u32);
    for (hi, lo, ring) in [(RX_RING_HI, RX_RING_LO, RINGS.0), (TX_RING_HI, TX_RING_LO, RINGS.1)] {
        let (hi, lo) = (at(hi, (ring >> 32) as u32), at(lo, ring as u32));
        assert!(cplus < hi && hi < lo, "C+ first, each base's high half before its low");
    }
    let gate = chip.wrote_where(MISC, |v| v & RX_GATE == 0).unwrap();
    assert_eq!(chip.read32(MISC), 1, "the gate alone cleared");
    let on = at(COMMAND, (RX_ON | TX_ON) as u32);
    assert!(gate < on, "the gate cleared before the receiver and transmitter go on");
    assert!(at(TX_CONFIG, TX_CONFIG_ON) < on && at(RX_CONFIG, RX_CONFIG_ON) < on, "they after their configuration");
    let unmask = at(IMR, irq::MASK as u32);
    assert_eq!(
        (on < unmask, chip.writes.borrow()[unmask + 1]),
        (true, (ISR, 0xFFFF)),
        "the status cleared with the unmask"
    );
    let negotiated = chip.wrote(PHYAR, phyar(BMCR, Some(BMCR_NEGOTIATE))).unwrap();
    assert!(unmask < negotiated, "autonegotiation after the unmask");
    let woken = at(PHYAR, phyar(BMCR, Some(0x1940 & !BMCR_POWER_DOWN)));
    let page = at(PHYAR, phyar(0x1F, Some(0)));
    assert!(page < at(PHYAR, phyar(0x0E, Some(0))) && woken < cplus, "the PHY woken at attach, power-down off");
    assert_eq!(fake.cfg.0.borrow()[0x80 / 4] & 0x0103, 0, "ASPM and clock power management off");
    assert_eq!((fake.cfg.0.borrow()[0x78 / 4] >> 12) & 0b111, 5, "4096-byte read requests");
}

#[test]
fn guarded_registers_are_written_only_unlocked() {
    let mut fake = host(FakeChip::new(), "");
    bring_up(&mut fake).unwrap();
    let mut unlocked = false;
    for &(off, val) in fake.chip.writes.borrow().iter() {
        match off {
            UNLOCK => unlocked = val as u8 == UNLOCKED,
            IDR0 | IDR4 | CONFIG1..=CONFIG5 => assert!(unlocked, "{off:#x} written locked"),
            _ => {}
        }
    }
    assert!(!unlocked, "left locked");
    assert_eq!((fake.chip.read32(IDR0), fake.chip.read32(IDR4)), (0x1297_c4d8, 0x5634));
}

#[test]
fn config2_bit_5_is_set_on_msi_and_cleared_on_intx() {
    for msi in [true, false] {
        let chip = FakeChip::new();
        chip.store(CONFIG2, &[if msi { 0 } else { CONFIG2_MSI | 1 }]);
        let mut fake = FakeHost { msi, ..host(chip, "") };
        bring_up(&mut fake).unwrap();
        assert_eq!(fake.chip.read8(CONFIG2), if msi { CONFIG2_MSI } else { 1 }, "msi {msi}");
    }
}

/// **Each step that can fail, failing in turn**: the chip is given no ring, its receiver and
/// transmitter stay off, and nothing is unmasked.
#[test]
fn a_decline_at_any_step_leaves_the_chip_without_a_ring_or_an_unmask() {
    let other = FakeChip::new();
    other.set32(TX_CONFIG, 0x5400_0000);
    let absent = FakeChip::new();
    absent.set32(TX_CONFIG, u32::MAX);
    let unaddressed = FakeChip::new();
    unaddressed.store(IDR0, &[0; 6]);
    for (fake, why) in [
        (host(other, ""), Declined::Revision(0x540)),
        (host(absent, ""), Declined::Because("its registers read as all ones")),
        (
            host(FakeChip { reset_hangs: true, ..FakeChip::new() }, ""),
            Declined::Because("it did not come out of reset"),
        ),
        (host(unaddressed, ""), Declined::Because("it holds no MAC address")),
        (
            host(FakeChip { mdio_hangs: true, ..FakeChip::new() }, ""),
            Declined::Because("its PHY did not answer through the MDIO window"),
        ),
        (host(FakeChip::new(), "rings"), Declined::Because("no memory for its rings")),
        (host(FakeChip::new(), "interrupt"), Declined::Because("no vector")),
        (host(FakeChip::new(), "publish"), Declined::Because("no memory for its node")),
    ] {
        let mut fake = fake;
        assert_eq!(bring_up(&mut fake), Err(why));
        let chip = &fake.chip;
        for base in [RX_RING_LO, RX_RING_HI, TX_RING_LO, TX_RING_HI] {
            assert_eq!(chip.wrote_where(base, |_| true), None, "{why:?}: a ring base written");
        }
        assert_eq!(chip.wrote_where(COMMAND, |v| v & (RX_ON | TX_ON) as u32 != 0), None, "{why:?}: switched on");
        assert_eq!(chip.wrote_where(IMR, |v| v != 0), None, "{why:?}: unmasked");
    }
}

#[test]
fn the_isr_masks_and_acknowledges_only_what_is_the_chips() {
    let chip = FakeChip::new();
    assert_eq!(irq::take(&chip, irq::MASK), None, "nothing set");
    chip.raise(1 << 7);
    assert_eq!(irq::take(&chip, irq::MASK), None, "a bit outside the mask");
    chip.store(ISR, &[0xFF, 0xFF]);
    assert_eq!(irq::take(&chip, irq::MASK), None, "no device answers");
    chip.store(ISR, &[0, 0]);
    chip.store(IMR, &irq::MASK.to_le_bytes());
    chip.raise(irq::RX_OK | irq::LINK);
    assert_eq!(irq::take(&chip, irq::MASK), Some(irq::RX_OK | irq::LINK));
    assert_eq!((chip.read16(IMR), chip.read16(ISR)), (0, 0), "masked, and acknowledged");
}

/// **A bit set while the chip was masked raises no MSI when it is unmasked**: the DPC's end finds
/// it, masks again and runs again.
#[test]
fn a_bit_left_set_at_the_unmask_has_the_dpc_run_again() {
    let chip = FakeChip::new();
    assert!(!irq::unmask(&chip, irq::MASK), "nothing set");
    assert_eq!(chip.read16(IMR), irq::MASK);
    chip.store(IMR, &[0, 0]);
    chip.raise(irq::TX_OK);
    assert!(irq::unmask(&chip, irq::MASK), "set between the acknowledgement and the unmask");
    assert_eq!(chip.read16(IMR), 0, "masked again for the DPC");
    assert_eq!(irq::acknowledged(&chip, irq::MASK), irq::TX_OK);
    assert_eq!(chip.read16(ISR), 0);
}

#[test]
fn a_system_error_is_dropped_from_the_mask() {
    assert_eq!(irq::after(irq::MASK, irq::RX_OK), irq::MASK);
    assert_eq!(irq::after(irq::MASK, irq::SYSTEM_ERROR | irq::RX_OK), irq::MASK & !irq::SYSTEM_ERROR);
}

#[test]
fn the_watch_names_work_no_interrupt_announced() {
    let chip = FakeChip::new();
    chip.store(IMR, &irq::MASK.to_le_bytes());
    assert_eq!(irq::unannounced(&chip, irq::MASK, 0, 0), None, "nothing pending");
    chip.raise(irq::RX_OK);
    assert_eq!(irq::unannounced(&chip, irq::MASK, 0, 0), Some(irq::Unannounced::NeverAnInterrupt));
    assert_eq!(irq::unannounced(&chip, irq::MASK, 7, 7), Some(irq::Unannounced::Lost));
    assert_eq!(irq::unannounced(&chip, irq::MASK, 8, 7), None, "an interrupt came since");
    chip.store(IMR, &[0, 0]);
    assert_eq!(irq::unannounced(&chip, irq::MASK, 7, 7), None, "masked: a DPC's, mid-run");
}

// --- The rings, over the descriptor format (§ 4). ---

/// The chip writing a received frame of `raw` bytes, CRC included, into descriptor `i`.
fn arrive(ring: &RxRing, i: usize, raw: u32, flags: u32, fill: u8) {
    let (descs, bufs) = ring.memory();
    bufs.copy_in(i * BUF_LEN, &std::vec![fill; raw as usize]);
    let eor = descs.read::<u32>(i * 16) & (1 << 30);
    descs.write::<u32>(i * 16, eor | flags | raw);
}

const WHOLE: u32 = (1 << 29) | (1 << 28);

#[test]
fn a_received_length_is_bounded_before_its_crc_comes_off() {
    for (raw, len) in [(3, None), (17, None), (18, Some(14)), (1522, Some(1518)), (1523, None)] {
        assert_eq!(frame_len(WHOLE | raw), len, "{raw}");
    }
    assert_eq!(frame_len(WHOLE | 1 << 21 | 64), None, "marked in error");
    assert_eq!(frame_len((1 << 29) | 64), None, "no last segment: a fragment");
    assert_eq!(frame_len((1 << 28) | 64), None, "no first segment");
}

#[test]
fn a_receive_ring_is_armed_the_chips_with_the_end_marked() {
    init_global_heap();
    let mem = Memory::receive().unwrap();
    let at = mem.at();
    let ring = RxRing::given(mem);
    let (descs, bufs) = ring.memory();
    assert_eq!(descs.phys().as_u64(), at);
    for i in [0, 1, RING_LEN - 1] {
        let eor = if i == RING_LEN - 1 { 1 << 30 } else { 0 };
        assert_eq!(descs.read::<u32>(i * 16), (1 << 31) | eor | BUF_LEN as u32, "{i}");
        assert_eq!(descs.read::<u64>(i * 16 + 8), bufs.phys().as_u64() + (i * BUF_LEN) as u64);
    }
    assert!(!ring.waiting(), "nothing received");
}

#[test]
fn bad_frames_are_given_back_and_a_good_one_taken_across_the_wrap() {
    init_global_heap();
    let mut ring = RxRing::given(Memory::receive().unwrap());
    for i in 0..RING_LEN - 1 {
        arrive(&ring, i, 64, WHOLE, 1);
        assert_eq!(ring.next_len(), Some(60));
        ring.take(&mut [0u8; 60]);
    }
    arrive(&ring, RING_LEN - 1, 64, WHOLE | 1 << 21, 1);
    arrive(&ring, 0, 64, 1 << 29, 2);
    arrive(&ring, 1, 72, WHOLE, 3);
    assert_eq!(ring.next_len(), Some(68), "an error frame and a fragment passed over, across the end");
    let mut out = [0u8; 68];
    ring.take(&mut out);
    assert_eq!(out, [3; 68]);
    let (descs, _) = ring.memory();
    assert_eq!(descs.read::<u32>((RING_LEN - 1) * 16), (1 << 31) | (1 << 30) | BUF_LEN as u32, "the end kept");
    assert_eq!(descs.read::<u32>(0), (1 << 31) | BUF_LEN as u32, "the fragment's given back");
    assert!(!ring.waiting());
}

/// A register file for the transmit ring's doorbell.
fn doorbell_regs() -> Mmio<'static> {
    Mmio::over(std::boxed::Box::leak(std::vec![0u32; WINDOW as usize / 4].into_boxed_slice()))
}

#[test]
fn a_frame_is_placed_whole_and_the_doorbell_rung() {
    init_global_heap();
    let regs = doorbell_regs();
    let mut ring = TxRing::given(regs, Memory::transmit().unwrap());
    assert!(ring.place(&[9u8; 42]));
    let (descs, bufs) = ring.memory();
    assert_eq!(descs.read::<u32>(0), (1 << 31) | WHOLE | 42, "owned, first and last, its length");
    let mut out = [0u8; 42];
    bufs.copy_out(0, &mut out);
    assert_eq!((out, regs.read8(TX_POLL)), ([9; 42], POLL_NORMAL));
    assert!(!ring.place(&[0u8; BUF_LEN + 1]), "too long for a buffer");
}

#[test]
fn a_full_transmit_ring_keeps_one_free_and_reclaim_rings_again_while_any_is_out() {
    init_global_heap();
    let regs = doorbell_regs();
    let mut ring = TxRing::given(regs, Memory::transmit().unwrap());
    for _ in 0..RING_LEN - 1 {
        assert!(ring.place(&[0u8; 60]));
    }
    assert!(!ring.place(&[0u8; 60]), "one descriptor stays free");
    let word = |ring: &TxRing, i: usize| ring.memory().0.read::<u32>(i * 16);
    assert_eq!(word(&ring, RING_LEN - 2) >> 30 & 1, 0, "the end mark only on the last slot");
    let sent = |ring: &TxRing, n: usize| {
        (0..n).for_each(|i| ring.memory().0.write::<u32>(i * 16, ring.memory().0.read::<u32>(i * 16) & !(1 << 31)))
    };
    sent(&ring, RING_LEN - 2);
    regs.write8(TX_POLL, 0);
    ring.reclaim();
    assert_eq!(regs.read8(TX_POLL), POLL_NORMAL, "rung again: one is still out");
    assert!(ring.place(&[0u8; 60]), "room again");
    assert_eq!(word(&ring, RING_LEN - 1) >> 30 & 1, 1, "the last slot's end mark");
    sent(&ring, RING_LEN);
    regs.write8(TX_POLL, 0);
    ring.reclaim();
    assert_eq!(regs.read8(TX_POLL), 0, "nothing out, nothing rung");
}
