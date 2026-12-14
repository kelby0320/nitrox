//! **The laptop's Realtek RTL8411B**, `10ec:8168` of XID `5c8`, published as a `Net` node
//! ([`crate::drivers::net`]). Written from `docs/reference/rtl8411b.md` alone, a clean room's
//! description of the chip, and brought up as FreeBSD brings up this revision; no gate can boot it,
//! as QEMU emulates no chip of its family. MSI, with a watch thread once a second for the
//! completions and doorbells this family can lose.

pub mod bringup;
pub mod chip;
pub mod irq;
pub mod ring;

#[cfg(test)]
mod tests;

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::arch::timer::ArchTimer;
use crate::device::{Outcome, Signal};
use crate::dpc::Dpc;
use crate::drivers::net::{self, Nic, State};
use crate::libkern::lockrank::LockRank;
use crate::libkern::{IrqSpinLock, KBox, Published};
use crate::mm::{Mmio, PhysAddr, kvmap};
use crate::object::device_node::{BAR_MMIO, CharBackend, DeviceNode, ResourceDescriptor};
use crate::object::header::Ref;
use crate::object::{InterruptObject, MemoryObject, PendingOperation};
use crate::syscall::error::KError;
use bringup::{Declined, Host};
use chip::{PHY_STATUS, WINDOW};
use ring::{Memory, RxRing, TxRing};

const DRIVER: &str = "rtl8168";
/// The function it drives. The device ID names the whole family; the revision is checked at attach.
pub const ID: (u16, u16) = (0x10ec, 0x8168);
/// The most NICs it serves: the laptop has one.
pub const MAX_NICS: usize = 1;
/// The register window, BAR 2 (`docs/reference/rtl8411b.md` § 2).
const BAR: usize = 2;
/// How often the watch looks.
const WATCH_NS: u64 = 1_000_000_000;

/// One NIC: its registers, its node's state, what its interrupts said, and what was said of it.
struct Card {
    regs: Mmio<'static>,
    nic: IrqSpinLock<Nic<RxRing, TxRing>>,
    causes: AtomicU32,
    /// The interrupt mask in force: [`irq::MASK`], less a system error once one is seen.
    mask: AtomicU32,
    interrupts: AtomicU32,
    phy_status: AtomicU32,
    said_system_error: AtomicBool,
    said_never: AtomicBool,
    said_lost: AtomicBool,
    dpc: Dpc,
    /// What wakes the watch: a DPC the status kept busy.
    wake: Ref<InterruptObject>,
}

impl Card {
    fn mask(&self) -> u16 {
        self.mask.load(Ordering::Acquire) as u16
    }
}

static CARDS: [Published<Card>; MAX_NICS] = [const { Published::new() }; MAX_NICS];
static RECLAIMS: AtomicBool = AtomicBool::new(false);
const ISRS: [extern "C" fn(); MAX_NICS] = [isr::<0>];

/// Whether `(vendor, device)` is a function this driver may take.
pub fn matches(vendor: u16, device: u16) -> bool {
    (vendor, device) == ID
}

fn declined(why: &'static str) -> Outcome {
    Outcome::Declined { driver: DRIVER, why }
}

/// **The kernel's side of bring-up**: the function's registers and config space, and, as bring-up
/// asks for them, its rings' memory, its interrupt, and its card.
struct Probe<'a> {
    regs: Mmio<'static>,
    cfg: crate::pci::Config,
    function: &'a DeviceNode,
    slot: usize,
    mem: Option<(Memory, Memory)>,
    vector: Option<(Signal, crate::arch::DeviceVector)>,
}

impl Host for Probe<'_> {
    type Chip = Mmio<'static>;
    type Cfg = crate::pci::Config;

    fn chip(&self) -> &Mmio<'static> {
        &self.regs
    }

    fn cfg(&self) -> &crate::pci::Config {
        &self.cfg
    }

    fn rings(&mut self) -> Result<(u64, u64), &'static str> {
        let (Ok(rx), Ok(tx)) = (Memory::receive(), Memory::transmit()) else {
            return Err("no memory for its rings");
        };
        let at = (rx.at(), tx.at());
        self.mem = Some((rx, tx));
        Ok(at)
    }

    fn interrupt(&mut self) -> Result<bool, &'static str> {
        let line = self.function.descriptor().interrupt.line as u32;
        let installed = super::signal::install(DRIVER, Some(&self.cfg), line, ISRS[self.slot]);
        let (signal, vector) = installed.map_err(|e| e.says())?;
        let msi = matches!(signal, Signal::Msi { .. });
        self.vector = Some((signal, vector));
        Ok(msi)
    }

    fn publish(&mut self, mac: [u8; 6]) -> Result<(), &'static str> {
        let backend = CharBackend {
            submit_read,
            submit_write: Some(submit_write),
            ctx: self.slot as *mut (),
            act: None,
            query: Some(query),
        };
        let node = DeviceNode::try_new_net(ResourceDescriptor::ZERO, backend).map_err(|_| "no memory for its node")?;
        let wake = InterruptObject::try_new().map_err(|_| "no memory for its watch's wake")?;
        let (rx, tx) = self.mem.take().ok_or("its rings were not made")?;
        let regs = self.regs;
        let slot = self.slot;
        let card = KBox::try_new_with(|| {
            let state = State::new(mac, false, false, 0);
            let nic = IrqSpinLock::new(LockRank::Leaf, Nic::new(RxRing::given(rx), TxRing::given(regs, tx), state));
            Card {
                regs,
                nic,
                causes: AtomicU32::new(0),
                mask: AtomicU32::new(irq::MASK as u32),
                interrupts: AtomicU32::new(0),
                phy_status: AtomicU32::new(0),
                said_system_error: AtomicBool::new(false),
                said_never: AtomicBool::new(false),
                said_lost: AtomicBool::new(false),
                dpc: Dpc::new(on_dpc, slot as *mut ()),
                wake: Ref::new(wake),
            }
        })
        .map_err(|_| "no memory for its state")?;
        // Refused only to a second probe of this slot, which the one probing thread never makes.
        CARDS[self.slot].publish(card).map_err(|_| "its slot was taken")?;
        if !RECLAIMS.swap(true, Ordering::AcqRel) && !crate::sched::register_reclaim(reclaim) {
            crate::kprintln!("rtl8168: no room to register its reclaim; finished reads wait for an exit's");
        }
        crate::device::register_net(Ref::new(node), self.function.descriptor(), DRIVER);
        Ok(())
    }
}

/// **Bring up the NIC at `function`** and publish its node, or decline saying why: every step that
/// can fail comes before the chip is given a ring (`bringup`).
pub fn init(function: &DeviceNode) -> Outcome {
    let Some(slot) = (0..MAX_NICS).find(|&i| CARDS[i].get().is_none()) else {
        return declined("a NIC is served already");
    };
    let desc = function.descriptor();
    let bar = desc.bars[BAR];
    if bar.kind != BAR_MMIO || bar.size < WINDOW {
        return declined("its registers are not a memory window (BAR 2)");
    }
    // SAFETY: `bar` is BAR 2 of a function no driver has claimed, as this one is probing it: a
    // memory window enumeration sized and placed, reached by nothing else; every register the
    // driver reaches lies below `WINDOW`, which it spans.
    let Ok(regs) = (unsafe { kvmap::map_mmio(PhysAddr(bar.base), bar.size) }) else {
        return declined("its registers could not be mapped");
    };
    let Ok(cfg) = crate::pci::Config::map(desc) else {
        return declined("its config space is unreachable");
    };
    let at = (desc.bus, desc.dev, desc.func);
    let mut probe = Probe { regs, cfg, function, slot, mem: None, vector: None };
    match bringup::bring_up(&mut probe) {
        Err(Declined::Revision(xid)) => {
            crate::kprintln!("rtl8168: {:02x}:{:02x}.{} XID {xid:03x}, a revision it does not know", at.0, at.1, at.2);
            declined("an RTL8168-family chip of another revision")
        }
        Err(Declined::Because(why)) => {
            crate::kprintln!("rtl8168: {:02x}:{:02x}.{} declined: {why}", at.0, at.1, at.2);
            declined(why)
        }
        Ok(up) => {
            let Some((signal, vector)) = probe.vector.take() else { return declined("no interrupt") };
            vector.commit();
            let m = up.attached.mac;
            crate::kprintln!(
                "rtl8168: {:02x}:{:02x}.{} RTL8411B, XID {:03x}, {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, rings at {:#x} \
                 and {:#x}, link down{}",
                at.0,
                at.1,
                at.2,
                up.attached.xid,
                m[0],
                m[1],
                m[2],
                m[3],
                m[4],
                m[5],
                up.rings.0,
                up.rings.1,
                if up.negotiating { "" } else { "; autonegotiation not started, as the PHY did not answer" }
            );
            Outcome::Claimed { driver: DRIVER, signal }
        }
    }
}

extern "C" fn isr<const SLOT: usize>() {
    let Some(card) = CARDS[SLOT].get() else { return };
    if let Some(causes) = irq::take(&card.regs, card.mask()) {
        card.interrupts.fetch_add(1, Ordering::Relaxed);
        card.causes.fetch_or(causes as u32, Ordering::AcqRel);
        crate::dpc::enqueue(&card.dpc);
    }
}

/// **A card's DPC**, with the chip masked: its rounds (`irq::rounds`). One the status kept busy
/// through every round leaves its causes owed and wakes the watch, which queues it again from a
/// thread: queued from here, it would run again in the same drain, and the CPU never leave it.
fn on_dpc(ctx: *mut ()) {
    let Some(card) = CARDS.get(ctx as usize).and_then(Published::get) else { return };
    let first = card.causes.swap(0, Ordering::AcqRel) as u16 | irq::acknowledged(&card.regs, card.mask());
    let mut said = Said::default();
    let ended = irq::rounds(&card.regs, &card.mask, first, |causes| said.and(handle(card, causes)));
    said.say();
    if let irq::Rounds::Busy(owed) = ended {
        card.causes.fetch_or(owed as u32, Ordering::AcqRel);
        crate::sched::signal_interrupt(&card.wake);
    }
}

/// What rounds found worth saying: the PHY status a link change left, and a first system error.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct Said {
    link: Option<u8>,
    system_error: bool,
}

impl Said {
    fn and(&mut self, later: Said) {
        self.link = later.link.or(self.link);
        self.system_error |= later.system_error;
    }

    /// Said here, in the DPC, and never in `handle`, which host tests drive: a print there reaches
    /// the serial port once a test has set it up.
    fn say(self) {
        if self.system_error {
            // TODO(rtl8168-reset): FreeBSD reinitialises the chip on one; nothing stops it.
            crate::kprintln!("rtl8168: a system error; it is no longer asked to interrupt for one");
        }
        match self.link.map(chip::link) {
            Some((true, full, mbps)) => {
                crate::kprintln!("rtl8168: link up, {mbps} Mbit/s{}", if full { " full duplex" } else { "" })
            }
            Some((false, ..)) => crate::kprintln!("rtl8168: link down"),
            None => {}
        }
    }
}

/// What one round's causes ask of the card, and what is worth saying of it.
fn handle(card: &Card, causes: u16) -> Said {
    let system_error = causes & irq::SYSTEM_ERROR != 0 && !card.said_system_error.swap(true, Ordering::Relaxed);
    let (link, rx, tx) = irq::work(causes);
    let mut changed = None;
    if link {
        let mut status = 0;
        net::link(&card.nic, || {
            status = card.regs.read8(PHY_STATUS);
            chip::link(status)
        });
        if card.phy_status.swap(status as u32, Ordering::Relaxed) != status as u32 {
            changed = Some(status);
        }
    }
    if rx {
        net::on_rx(&card.nic);
    }
    if tx {
        net::on_tx(&card.nic);
    }
    Said { link: changed, system_error }
}

/// **The watch**, the card's thread: it queues the DPC whenever a busy DPC wakes it, and once a
/// second to read the link, drain receive and reclaim transmit, which rings the doorbell again; and
/// it says once of a status bit no interrupt announced. One card, as `MAX_NICS` is.
extern "C" fn watch(_arg: usize) {
    const _: () = assert!(MAX_NICS == 1, "the watch waits on one card's wake");
    let Some(card) = CARDS[0].get() else { return };
    let (mut seen, mut look_at) = (0, crate::arch::Timer::read_ns().saturating_add(WATCH_NS));
    loop {
        let now = crate::arch::Timer::read_ns();
        let woke = crate::sched::wait_on(&[card.wake.as_object()], look_at, now);
        if let crate::sched::WaitResult::Signaled(_) = woke {
            crate::sched::interrupt_consume(&card.wake);
        }
        let now = crate::arch::Timer::read_ns();
        if now >= look_at {
            look_at = now.saturating_add(WATCH_NS);
            let taken = card.interrupts.load(Ordering::Relaxed);
            match irq::unannounced(&card.regs, card.mask(), taken, seen) {
                Some(irq::Unannounced::NeverAnInterrupt) if !card.said_never.swap(true, Ordering::Relaxed) => {
                    crate::kprintln!(
                        "rtl8168: work pending and no interrupt ever taken; MSI may not fire on this chip"
                    );
                }
                Some(irq::Unannounced::Lost) if !card.said_lost.swap(true, Ordering::Relaxed) => {
                    crate::kprintln!("rtl8168: work pending that no interrupt announced; an interrupt was lost");
                }
                _ => {}
            }
            seen = taken;
            card.causes.fetch_or((irq::LINK | irq::RX | irq::TX) as u32, Ordering::AcqRel);
        }
        crate::dpc::enqueue(&card.dpc);
    }
}

/// **Start the watch thread**, if a card was published: after the scheduler and the APs are up.
pub fn start() {
    if CARDS.iter().all(|c| c.get().is_none()) {
        return;
    }
    if crate::sched::spawn(watch, 0).is_err() {
        crate::kprintln!("rtl8168: no watch thread; a lost doorbell or completion is not recovered");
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
