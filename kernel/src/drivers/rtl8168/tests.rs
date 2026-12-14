use core::cell::{Cell, RefCell};
use std::vec::Vec;

use super::bringup::*;
use super::chip::*;
use super::ring::*;
use super::*;
use crate::drivers::net::{Rx, Tx};
use crate::mm::PAGE_SIZE;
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
    /// Polls of the command register the reset takes to end.
    reset_polls: Cell<u32>,
    mdio_hangs: bool,
    pauses: Cell<u64>,
    /// Status bits a write of 1 does not clear: an event that sets again at once.
    sticky: Cell<u16>,
    /// A status bit raised as the chip is unmasked, once.
    at_unmask: Cell<u16>,
}

impl FakeChip {
    fn new() -> FakeChip {
        let chip = FakeChip {
            regs: RefCell::new([0; 0x100]),
            phy: RefCell::new([0; 32]),
            writes: RefCell::new(Vec::new()),
            reset_hangs: false,
            reset_polls: Cell::new(1),
            mdio_hangs: false,
            pauses: Cell::new(0),
            sticky: Cell::new(0),
            at_unmask: Cell::new(0),
        };
        chip.set32(TX_CONFIG, RTL8411B);
        chip.regs.borrow_mut()[..6].copy_from_slice(&MAC);
        chip.set32(MISC, RX_GATE | 1);
        chip.phy.borrow_mut()[BMCR as usize] = 0x1940;
        for (config, bits) in [(CONFIG3, 0xFF), (CONFIG4, 0xFF), (CONFIG5, 0xFF)] {
            chip.store(config, &[bits]);
        }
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
            self.reset_polls.set(self.reset_polls.get().saturating_sub(1));
            if self.reset_polls.get() == 0 {
                regs[off as usize] &= !RESET;
            }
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
            let now = Chip::read16(self, ISR) & !(val & !self.sticky.get());
            return self.store(off, &now.to_le_bytes());
        }
        if off == IMR && val != 0 {
            self.raise(self.at_unmask.replace(0));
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
    assert_ne!(fake.cfg.0.borrow()[0x04 / 4] & (1 << 2), 0, "bus mastering on");
    let (masked, cleared) = (at(IMR, 0), at(ISR, 0xFFFF));
    assert!(masked < cleared && cleared < reset, "masked and cleared before the reset");
    let configs = [(CONFIG1, CONFIG1_PME), (CONFIG3, 0xFB), (CONFIG4, 0xFD), (CONFIG5, 0x01)];
    for (config, val) in configs {
        assert!(at(config, val as u32) < cplus, "{config:#x} = {val:#x} at attach");
    }
    for (off, val) in [(MAR0, 0), (MAR4, 0), (EARLY_TX, 16), (MITIGATION, 0x5100)] {
        assert!(cplus < at(off, val) && at(off, val) < on, "{off:#x} = {val:#x} before the receiver goes on");
    }
    for (off, val) in [(MISSED, 0), (TIMER_INT, 0), (RX_MAX, 2048)] {
        assert!(unmask < at(off, val) && at(off, val) < negotiated, "{off:#x} = {val:#x} after the unmask");
    }
    let (anar, gbcr) = (at(PHYAR, phyar(ANAR, Some(0x0DE1))), at(PHYAR, phyar(GBCR, Some(0x0300))));
    assert!(unmask < anar && anar < negotiated && gbcr < negotiated, "every speed and pause advertised first");
}

/// **The reset is waited out 1,000 times, 10 µs apart**: one ending on the last poll is taken, one a
/// poll later declined.
#[test]
fn a_reset_ending_on_its_last_poll_is_taken_and_one_later_declined() {
    for (polls, up) in [(1_000, true), (1_001, false)] {
        let chip = FakeChip::new();
        chip.reset_polls.set(polls);
        let mut fake = host(chip, "");
        assert_eq!(bring_up(&mut fake).is_ok(), up, "{polls} polls");
        assert!(fake.chip.pauses.get() >= 10 * polls.min(1_000) as u64, "10 µs a poll");
    }
}

#[test]
fn a_group_address_is_no_mac() {
    let chip = FakeChip::new();
    chip.store(IDR0, &[0x01, 0x00, 0x5e, 0x00, 0x00, 0x01]);
    assert_eq!(bring_up(&mut host(chip, "")), Err(Declined::Because("it holds no MAC address")));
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
fn a_device_that_reads_all_ones_asks_for_no_round_and_no_word_from_the_watch() {
    let chip = FakeChip::new();
    chip.store(ISR, &[0xFF, 0xFF]);
    assert!(!irq::unmask(&chip, irq::MASK), "no round asked of a device gone");
    assert_eq!(irq::unannounced(&chip, irq::MASK, 7, 7), None);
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

/// **A test's ring, its memory freed when the test is done with it**: a `Programmed` buffer is
/// otherwise kept for good, as a device's may be, and every test's would drain the host's heap.
struct Kept<T: Release>(T);

trait Release {
    fn release(&mut self);
}

impl Release for RxRing {
    fn release(&mut self) {
        RxRing::release(self)
    }
}

impl Release for TxRing {
    fn release(&mut self) {
        TxRing::release(self)
    }
}

impl<T: Release> Drop for Kept<T> {
    fn drop(&mut self) {
        self.0.release();
    }
}

impl<T: Release> core::ops::Deref for Kept<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Release> core::ops::DerefMut for Kept<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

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
    let ring = Kept(RxRing::given(mem));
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
    let mut ring = Kept(RxRing::given(Memory::receive().unwrap()));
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
    let mut ring = Kept(TxRing::given(regs, Memory::transmit().unwrap()));
    assert!(ring.place(&[9u8; 42]));
    let (descs, bufs) = ring.memory();
    assert_eq!(descs.read::<u32>(0), (1 << 31) | WHOLE | 42, "owned, first and last, its length");
    let mut out = [0u8; 42];
    bufs.copy_out(0, &mut out);
    assert_eq!((out, regs.read8(TX_POLL)), ([9; 42], POLL_NORMAL));
    assert!(!ring.place(&[0u8; BUF_LEN + 1]), "too long for a buffer");
}

#[test]
fn frames_placed_in_turn_each_go_in_their_own_buffer() {
    init_global_heap();
    let mut ring = Kept(TxRing::given(doorbell_regs(), Memory::transmit().unwrap()));
    ring.memory().0.write::<u32>(16 + 4, 0xDEAD_BEEF);
    assert!(ring.place(&[1u8; 42]) && ring.place(&[2u8; 50]));
    let (descs, bufs) = ring.memory();
    let (mut first, mut second) = ([0u8; 42], [0u8; 50]);
    bufs.copy_out(0, &mut first);
    bufs.copy_out(BUF_LEN, &mut second);
    assert_eq!((first, second), ([1; 42], [2; 50]));
    assert_eq!(
        (descs.read::<u32>(16), descs.read::<u32>(16 + 4)),
        ((1 << 31) | WHOLE | 50, 0),
        "its second word cleared"
    );
}

#[test]
fn a_transmit_ring_is_made_with_its_end_marked_and_a_given_back_descriptor_clean() {
    init_global_heap();
    let ring = Kept(TxRing::given(doorbell_regs(), Memory::transmit().unwrap()));
    let (descs, _) = ring.memory();
    assert_eq!((descs.read::<u32>((RING_LEN - 1) * 16), descs.read::<u32>(0)), (1 << 30, 0), "the end, unowned");
    let mut rx = Kept(RxRing::given(Memory::receive().unwrap()));
    arrive(&rx, 0, 64, WHOLE, 5);
    rx.memory().0.write::<u32>(4, 0x0001_0000 | 0x1234);
    assert_eq!(rx.next_len(), Some(60));
    rx.take(&mut [0u8; 60]);
    assert_eq!(rx.memory().0.read::<u32>(4), 0, "a stripped tag's word cleared as it is given back");
}

#[test]
fn a_received_lengths_status_bits_are_not_its_length() {
    assert_eq!(frame_len(WHOLE | (1 << 14) | 64), Some(60), "a checksum flag, not a longer frame");
}

#[test]
fn a_full_transmit_ring_keeps_one_free_and_reclaim_rings_again_while_any_is_out() {
    init_global_heap();
    let regs = doorbell_regs();
    let mut ring = Kept(TxRing::given(regs, Memory::transmit().unwrap()));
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

// --- The DPC's rounds (`irq::rounds`), which the DPC is glue around. ---

fn mask() -> AtomicU32 {
    AtomicU32::new(irq::MASK as u32)
}

#[test]
fn rounds_end_unmasked_once_nothing_is_set() {
    let chip = FakeChip::new();
    let mut handled = Vec::new();
    assert_eq!(irq::rounds(&chip, &mask(), irq::RX_OK, |c| handled.push(c)), irq::Rounds::Done);
    assert_eq!((handled, chip.read16(IMR)), (std::vec![irq::RX_OK], irq::MASK), "one round, then unmasked");
}

/// **A bit already set at the unmask raises no MSI**: it is taken as the next round's, in this DPC.
#[test]
fn a_bit_set_at_the_unmask_is_the_next_rounds() {
    let chip = FakeChip::new();
    chip.at_unmask.set(irq::TX_OK);
    let mut handled = Vec::new();
    assert_eq!(irq::rounds(&chip, &mask(), irq::RX_OK, |c| handled.push(c)), irq::Rounds::Done);
    assert_eq!(handled, [irq::RX_OK, irq::TX_OK]);
    assert_eq!((chip.read16(IMR), chip.read16(ISR)), (irq::MASK, 0), "unmasked, nothing left set");
}

/// **A status that keeps setting gets at most `ROUNDS` rounds**: the chip is left masked and what the
/// last round acknowledged is owed, never lost.
#[test]
fn a_status_that_keeps_setting_gets_its_rounds_and_is_owed() {
    let chip = FakeChip::new();
    chip.sticky.set(irq::RX_OK);
    chip.raise(irq::RX_OK);
    let mut rounds = 0;
    let ended = irq::rounds(&chip, &mask(), irq::LINK, |_| {
        rounds += 1;
        chip.raise(irq::TX_OK);
    });
    assert_eq!((ended, rounds), (irq::Rounds::Busy(irq::RX_OK | irq::TX_OK), irq::ROUNDS));
    assert_eq!(chip.read16(IMR), 0, "left masked for the watch to come back to");
}

#[test]
fn a_system_error_is_dropped_from_the_mask_the_rounds_unmask_with() {
    let chip = FakeChip::new();
    let mask = mask();
    irq::rounds(&chip, &mask, irq::SYSTEM_ERROR | irq::RX_OK, |_| {});
    let left = irq::MASK & !irq::SYSTEM_ERROR;
    assert_eq!((mask.load(Ordering::Relaxed) as u16, chip.read16(IMR)), (left, left));
}

#[test]
fn each_cause_asks_its_own_work() {
    assert_eq!(irq::work(irq::LINK), (true, false, false));
    for rx in [irq::RX_OK, irq::RX_ERROR, irq::RX_OVERFLOW, irq::RX_FIFO_OVERFLOW] {
        assert_eq!(irq::work(rx), (false, true, false), "{rx:#x}");
    }
    for tx in [irq::TX_OK, irq::TX_ERROR] {
        assert_eq!(irq::work(tx), (false, false, true), "{tx:#x}");
    }
    assert_eq!(irq::work(irq::SYSTEM_ERROR), (false, false, false));
}

/// A card over `regs`, its rings fresh, published nowhere.
fn card_over(regs: Mmio<'static>) -> Card {
    let rx = RxRing::given(Memory::receive().unwrap());
    let tx = TxRing::given(regs, Memory::transmit().unwrap());
    Card {
        regs,
        nic: IrqSpinLock::new(LockRank::Leaf, Nic::new(rx, tx, State::new(MAC, false, false, 0))),
        causes: AtomicU32::new(0),
        mask: mask(),
        interrupts: AtomicU32::new(0),
        phy_status: AtomicU32::new(0),
        said_system_error: AtomicBool::new(false),
        said_never: AtomicBool::new(false),
        said_lost: AtomicBool::new(false),
        dpc: Dpc::new(on_dpc, core::ptr::null_mut()),
        wake: Ref::new(InterruptObject::try_new().unwrap()),
    }
}

/// **What a round's causes ask, done on a card**: the link read and kept, a read parked before a
/// frame came served it, and the doorbell rung for a frame still out.
#[test]
fn a_rounds_causes_are_handled_on_the_card() {
    init_global_heap();
    let _exclusive = crate::dpc::exclusive();
    let regs = doorbell_regs();
    let card = card_over(regs);
    regs.write8(PHY_STATUS, 0b0001_0011);
    assert_eq!(handle(&card, irq::LINK), Said { link: Some(0b0001_0011), system_error: false }, "a change said");
    assert_eq!(handle(&card, irq::LINK).link, None, "the same link said once");
    let first = handle(&card, irq::SYSTEM_ERROR);
    assert_eq!((first.system_error, handle(&card, irq::SYSTEM_ERROR).system_error), (true, false));
    let read = || (Ref::new(MemoryObject::try_new(PAGE_SIZE).unwrap()), Ref::new(PendingOperation::try_new().unwrap()));
    let (state, parked) = (read(), read());
    net::read(&card.nic, &state.0, &state.1, 0, PAGE_SIZE as u64).unwrap();
    net::read(&card.nic, &parked.0, &parked.1, 0, PAGE_SIZE as u64).unwrap();
    assert!(crate::sched::pending_op_is_signaled(&state.1) && !crate::sched::pending_op_is_signaled(&parked.1));
    arrive(card.nic.lock().reader.ring.rx_mut(), 0, 64, WHOLE, 9);
    handle(&card, irq::RX_OK);
    assert!(crate::sched::pending_op_is_signaled(&parked.1), "the parked read served the frame");
    assert!(card.nic.lock().tx.place(&[0u8; 60]));
    regs.write8(TX_POLL, 0);
    handle(&card, irq::TX_OK);
    assert_eq!(regs.read8(TX_POLL), POLL_NORMAL, "rung again for the frame still out");
    let mut nic = card.nic.lock();
    nic.tx.release();
    nic.reader.ring.rx_mut().release();
}

/// **The review's probe, kept**: a card whose status sets again at once, its DPC drained. It must
/// give the CPU back, owe what it could not finish, and wake its watch, rather than queue itself into
/// the same drain for good.
#[test]
fn a_card_whose_status_keeps_setting_gives_the_drain_back() {
    init_global_heap();
    let regs = doorbell_regs();
    regs.write16(ISR, irq::RX_OK);
    assert!(CARDS[0].publish(KBox::try_new(card_over(regs)).ok().unwrap()).is_ok());
    let card = CARDS[0].get().unwrap();
    crate::dpc::enqueue(&card.dpc);
    let drained = std::sync::Arc::new(AtomicBool::new(false));
    let done = drained.clone();
    std::thread::spawn(move || {
        let _exclusive = crate::dpc::exclusive();
        crate::dpc::run_pending();
        done.store(true, Ordering::SeqCst);
    });
    let started = std::time::Instant::now();
    while !drained.load(Ordering::SeqCst) && started.elapsed() < std::time::Duration::from_secs(2) {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(drained.load(Ordering::SeqCst), "the drain did not return: the DPC queued itself into it");
    assert_eq!(card.causes.load(Ordering::SeqCst) as u16 & irq::RX_OK, irq::RX_OK, "the rest owed");
    assert!(crate::sched::interrupt_pending(&card.wake), "the watch woken to come back to it");
    assert_eq!(regs.read16(IMR), 0, "left masked meanwhile");
}

/// **Where the description puts each register and bit** (`docs/reference/rtl8411b.md` § 3, § 4 and
/// § 6, and clause 22 of IEEE 802.3 for the PHY's), as literals: a constant wrong where it is
/// defined would otherwise agree with every test that names it.
#[test]
fn the_registers_are_where_the_description_puts_them() {
    let offsets = [
        (IDR0, 0x00),
        (IDR4, 0x04),
        (MAR0, 0x08),
        (MAR4, 0x0C),
        (TX_RING_LO, 0x20),
        (TX_RING_HI, 0x24),
        (COMMAND, 0x37),
        (TX_POLL, 0x38),
        (IMR, 0x3C),
        (ISR, 0x3E),
        (TX_CONFIG, 0x40),
        (RX_CONFIG, 0x44),
        (MISSED, 0x4C),
        (UNLOCK, 0x50),
        (CONFIG1, 0x52),
        (CONFIG2, 0x53),
        (CONFIG3, 0x54),
        (CONFIG4, 0x55),
        (CONFIG5, 0x56),
        (TIMER_INT, 0x58),
        (PHYAR, 0x60),
        (PHY_STATUS, 0x6C),
        (RX_MAX, 0xDA),
        (CPLUS, 0xE0),
        (MITIGATION, 0xE2),
        (RX_RING_LO, 0xE4),
        (RX_RING_HI, 0xE8),
        (EARLY_TX, 0xEC),
        (MISC, 0xF0),
    ];
    for (off, want) in offsets {
        assert_eq!(off, want);
    }
    let bytes = [
        (RESET, 0x10),
        (RX_ON, 0x08),
        (TX_ON, 0x04),
        (POLL_NORMAL, 0x40),
        (UNLOCKED, 0xC0),
        (LOCKED, 0x00),
        (CONFIG1_PME, 0x01),
        (CONFIG2_MSI, 0x20),
        (CONFIG3_JUMBO, 0x04),
        (CONFIG4_JUMBO, 0x02),
        (CONFIG5_KEPT, 0x01),
        (EARLY_TX_ON, 16),
    ];
    for (bits, want) in bytes {
        assert_eq!(bits, want);
    }
    assert_eq!((RX_GATE, TX_CONFIG_ON, RX_CONFIG_ON), (1 << 19, 0x0300_0700, 0x0000_FF0A));
    assert_eq!((CPLUS_ON, 0x00E9 & !0x0060), (0x0089, 0x0089), "FreeBSD's, less checksum and VLAN stripping");
    assert_eq!(MITIGATION_ON, 0x5100);
    let status = [
        (irq::RX_OK, 1 << 0),
        (irq::RX_ERROR, 1 << 1),
        (irq::TX_OK, 1 << 2),
        (irq::TX_ERROR, 1 << 3),
        (irq::RX_OVERFLOW, 1 << 4),
        (irq::LINK, 1 << 5),
        (irq::RX_FIFO_OVERFLOW, 1 << 6),
        (irq::SYSTEM_ERROR, 1 << 15),
        (irq::MASK, 0x807F),
    ];
    for (bit, want) in status {
        assert_eq!(bit, want);
    }
    let phy = [(BMCR_POWER_DOWN, 1 << 11), (BMCR_NEGOTIATE, 0x1200), (ANAR_ALL, 0x0DE1), (GBCR_ALL, 0x0300)];
    for (bits, want) in phy {
        assert_eq!(bits, want);
    }
    assert_eq!((BMCR, ANAR, GBCR), (0, 4, 9));
}
