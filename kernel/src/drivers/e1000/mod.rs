//! **Intel's 82574L and 82540EM** (QEMU's `e1000e` and `e1000`), each published as a `Net` node
//! ([`crate::drivers::net`]): one driver, as the two share their registers, from Intel's 8254x
//! manual and 82574 datasheet. MSI where the function offers it, as the 82574L does, else INTx.

pub mod ring;

#[cfg(test)]
mod tests;

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::arch::timer::ArchTimer;
use crate::device::Outcome;
use crate::dpc::Dpc;
use crate::drivers::net::{self, Nic, State};
use crate::libkern::lockrank::LockRank;
use crate::libkern::{IrqSpinLock, KBox, Published};
use crate::mm::{Mmio, PhysAddr, kvmap};
use crate::object::device_node::{BAR_MMIO, CharBackend, DeviceNode, ResourceDescriptor};
use crate::object::header::Ref;
use crate::object::{MemoryObject, PendingOperation};
use crate::syscall::error::KError;
use ring::{Memory, RxRing, TxRing};

const DRIVER: &str = "e1000";
/// The functions it drives, by vendor and device: the 82574L, then the 82540EM.
pub const IDS: [(u16, u16); 2] = [(0x8086, 0x10d3), (0x8086, 0x100e)];
/// The most NICs it serves, each with a slot, an interrupt handler and a device vector.
pub const MAX_NICS: usize = 4;

const CTRL: u64 = 0x0000;
const STATUS: u64 = 0x0008;
const ICR: u64 = 0x00C0;
const IMS: u64 = 0x00D0;
const IMC: u64 = 0x00D8;
const RCTL: u64 = 0x0100;
const TCTL: u64 = 0x0400;
const TIPG: u64 = 0x0410;
const MTA: u64 = 0x5200;
const RAL0: u64 = 0x5400;
const RAH0: u64 = 0x5404;

const CTRL_ASDE: u32 = 1 << 5;
const CTRL_SLU: u32 = 1 << 6;
const CTRL_RST: u32 = 1 << 26;
const RAH_AV: u32 = 1 << 31;
/// Receive: enabled, broadcasts taken, the FCS stripped; 2 KiB buffers, never promiscuous.
const RCTL_ON: u32 = (1 << 1) | (1 << 15) | (1 << 26);
/// Transmit: enabled, short frames padded, the collision threshold and full-duplex distance.
const TCTL_ON: u32 = (1 << 1) | (1 << 3) | (0x0F << 4) | (0x40 << 12);
/// The inter-packet gap the manuals give for copper.
const TIPG_COPPER: u32 = 10 | (8 << 10) | (6 << 20);
const ICR_TXDW: u32 = 1 << 0;
const ICR_LSC: u32 = 1 << 2;
const ICR_RXDMT0: u32 = 1 << 4;
const ICR_RXO: u32 = 1 << 6;
const ICR_RXT0: u32 = 1 << 7;
const ICR_RX: u32 = ICR_RXT0 | ICR_RXO | ICR_RXDMT0;
/// **`ITR` is never written**: QEMU's e1000e takes a small value, 0 among them, as throttling.
const WANTED: u32 = ICR_TXDW | ICR_LSC | ICR_RX;

/// One NIC: its registers, its node's state, and what its interrupts said.
struct Card {
    regs: Mmio<'static>,
    nic: IrqSpinLock<Nic<RxRing, TxRing>>,
    causes: AtomicU32,
    dpc: Dpc,
}

static CARDS: [Published<Card>; MAX_NICS] = [const { Published::new() }; MAX_NICS];
static RECLAIMS: AtomicBool = AtomicBool::new(false);
const ISRS: [extern "C" fn(); MAX_NICS] = [isr::<0>, isr::<1>, isr::<2>, isr::<3>];

/// Whether `(vendor, device)` is a function this driver takes.
pub fn matches(vendor: u16, device: u16) -> bool {
    IDS.contains(&(vendor, device))
}

fn declined(why: &'static str) -> Outcome {
    Outcome::Declined { driver: DRIVER, why }
}

/// **Bring up the NIC at `function`** and publish its node: every step that can fail before the
/// device is given its rings, which it keeps for good; then the card published, and only then the
/// device let move frames and interrupt.
pub fn init(function: &DeviceNode) -> Outcome {
    let Some(slot) = (0..MAX_NICS).find(|&i| CARDS[i].get().is_none()) else {
        return declined("four NICs are served already");
    };
    let desc = function.descriptor();
    let bar = desc.bars[0];
    if bar.kind != BAR_MMIO || bar.size < 0x8000 {
        return declined("its registers are not a memory window (BAR0)");
    }
    // SAFETY: `bar` is BAR0 of a function no driver has claimed, as this one is probing it: a
    // memory window enumeration sized and placed, reached by nothing else; the registers used lie
    // below 0x8000, which it spans.
    let Ok(regs) = (unsafe { kvmap::map_mmio(PhysAddr(bar.base), bar.size) }) else {
        return declined("its registers could not be mapped");
    };
    let Ok(cfg) = crate::pci::Config::map(desc).map(Some) else {
        return declined("its config space is unreachable");
    };
    if !reset(regs) {
        return declined("it did not come out of reset");
    }
    // TODO(e1000-nvm-load): read only once the NVM's load after the reset is done.
    let Some(mac) = mac(regs.read32(RAL0), regs.read32(RAH0)) else {
        return declined("it holds no MAC address");
    };
    let (Ok(rx), Ok(tx)) = (Memory::alloc(), Memory::alloc()) else {
        return declined("no memory for its rings");
    };
    let backend = CharBackend {
        submit_read,
        submit_write: Some(submit_write),
        ctx: slot as *mut (),
        act: None,
        query: Some(query),
    };
    let Ok(node) = DeviceNode::try_new_net(ResourceDescriptor::ZERO, backend) else {
        return declined("no memory for its node");
    };
    // Its interrupts are masked, and its handler ignores a slot not yet published.
    let (signal, vector) = match super::signal::install(DRIVER, cfg.as_ref(), desc.interrupt.line as u32, ISRS[slot]) {
        Ok(installed) => installed,
        Err(e) => return declined(e.says()),
    };
    for i in 0..128 {
        regs.write32(MTA + i * 4, 0);
    }
    regs.write32(CTRL, regs.read32(CTRL) | CTRL_SLU | CTRL_ASDE);
    let Ok(card) = KBox::try_new_with(|| {
        let (rx, tx) = (RxRing::program(regs, rx), TxRing::program(regs, tx));
        let (up, full, mbps) = link(regs.read32(STATUS));
        let nic = IrqSpinLock::new(LockRank::Leaf, Nic::new(rx, tx, State::new(mac, up, full, mbps)));
        Card { regs, nic, causes: AtomicU32::new(0), dpc: Dpc::new(on_dpc, slot as *mut ()) }
    }) else {
        return declined("no memory for its state");
    };
    // Refused only to a second probe of this slot, which the one probing thread never makes.
    if CARDS[slot].publish(card).is_err() {
        return declined("its slot was taken");
    }
    if !RECLAIMS.swap(true, Ordering::AcqRel) && !crate::sched::register_reclaim(reclaim) {
        crate::kprintln!("e1000: no room to register its reclaim; finished reads wait for an exit's");
    }
    crate::device::register_net(Ref::new(node), desc, DRIVER);
    if let Some(cfg) = &cfg {
        crate::pci::enable_bus_master(cfg);
    }
    regs.write32(TIPG, TIPG_COPPER);
    regs.write32(TCTL, TCTL_ON);
    regs.write32(RCTL, RCTL_ON);
    regs.write32(IMS, WANTED);
    vector.commit();
    let (up, full, mbps) = link(regs.read32(STATUS));
    crate::kprintln!(
        "e1000: {:02x}:{:02x}.{} {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, link {} {} Mbit/s{}",
        desc.bus,
        desc.dev,
        desc.func,
        mac[0],
        mac[1],
        mac[2],
        mac[3],
        mac[4],
        mac[5],
        if up { "up" } else { "down" },
        mbps,
        if full { " full duplex" } else { "" }
    );
    Outcome::Claimed { driver: DRIVER, signal }
}

/// **A reset**, waited out for at most 10 ms, with interrupts masked before and after: whether
/// the device came out of it.
fn reset(regs: Mmio<'static>) -> bool {
    regs.write32(IMC, u32::MAX);
    regs.write32(CTRL, regs.read32(CTRL) | CTRL_RST);
    let start = crate::arch::Timer::read_ns();
    while regs.read32(CTRL) & CTRL_RST != 0 {
        if crate::arch::Timer::read_ns().wrapping_sub(start) > 10_000_000 {
            return false;
        }
        core::hint::spin_loop();
    }
    regs.write32(IMC, u32::MAX);
    regs.read32(ICR);
    true
}

/// The MAC address a reset loaded from the EEPROM into `RAL0` and `RAH0`, if the device holds one.
/// Never `EERD`, whose layout the two parts differ in.
pub fn mac(ral: u32, rah: u32) -> Option<[u8; 6]> {
    let [a, b, c, d] = ral.to_le_bytes();
    let [e, f, ..] = rah.to_le_bytes();
    (rah & RAH_AV != 0).then_some([a, b, c, d, e, f])
}

/// The link `STATUS` reports: up, full duplex, and its speed in Mbit/s (`0` while down).
pub fn link(status: u32) -> (bool, bool, u16) {
    let up = status & (1 << 1) != 0;
    let mbps = match (status >> 6) & 0b11 {
        0b00 => 10,
        0b01 => 100,
        _ => 1000,
    };
    (up, status & 1 != 0, if up { mbps } else { 0 })
}

extern "C" fn isr<const SLOT: usize>() {
    on_interrupt(SLOT);
}

/// **A card's interrupt**: `ICR` read, which clears it, its causes kept for the DPC. Nothing
/// read is a shared line's other device.
fn on_interrupt(slot: usize) {
    let Some(card) = CARDS[slot].get() else { return };
    let causes = card.regs.read32(ICR);
    if causes != 0 {
        card.causes.fetch_or(causes, Ordering::AcqRel);
        crate::dpc::enqueue(&card.dpc);
    }
}

/// **A card's DPC**: a link change reported, then frames received and sent.
fn on_dpc(ctx: *mut ()) {
    let Some(card) = CARDS.get(ctx as usize).and_then(Published::get) else { return };
    let causes = card.causes.swap(0, Ordering::AcqRel);
    if causes & ICR_LSC != 0 {
        net::link(&card.nic, || link(card.regs.read32(STATUS)));
    }
    if causes & ICR_RX != 0 {
        net::on_rx(&card.nic);
    }
    if causes & ICR_TXDW != 0 {
        net::on_tx(&card.nic);
    }
}

fn card(ctx: *mut ()) -> Result<&'static Card, KError> {
    CARDS.get(ctx as usize).and_then(Published::get).ok_or(KError::PeerClosed)
}

fn submit_read(
    buffer: &Ref<MemoryObject>,
    po: &Ref<PendingOperation>,
    buf_offset: u64,
    _offset: u64,
    max_len: u64,
    ctx: *mut (),
) -> Result<(), KError> {
    net::read(&card(ctx)?.nic, buffer, po, buf_offset, max_len)
}

fn submit_write(
    buffer: &Ref<MemoryObject>,
    po: &Ref<PendingOperation>,
    buf_offset: u64,
    len: u64,
    ctx: *mut (),
) -> Result<(), KError> {
    net::write(&card(ctx)?.nic, buffer, po, buf_offset, len)
}

fn query(buffer: &MemoryObject, buf_offset: u64, len: u64, ctx: *mut ()) -> Result<u64, KError> {
    net::query(&card(ctx)?.nic, buffer, buf_offset, len)
}

/// Drop what every card's DPC finished with: thread context.
fn reclaim() {
    for card in CARDS.iter().filter_map(Published::get) {
        net::reclaim(&card.nic);
    }
}
