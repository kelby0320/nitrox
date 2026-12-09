//! A RAM-backed block device: the I/O spine's bring-up disk, and a Limine module's.
//!
//! The ramdisk was the first [`BlockBackend`] producer, proving
//! initiate → DPC → `PendingOperation` → `sys_wait` without hardware; the
//! bring-up disk is a 64 KiB pattern-filled [`KVec`] the I/O self-test reads
//! back. It is also how the live image gets a root: every Limine module after
//! the initramfs is published as a block device over the module's own memory,
//! before `drivers::probe`'s GPT pass, so `init.toml` can mount its partitions
//! like an AHCI disk's.
//!
//! ## Completing where a device completes
//!
//! `submit` does the whole transfer (a `memcpy`) and queues the IRP's completion
//! DPC. DPCs drain only at an interrupt tail and a RAM disk raises no interrupt,
//! so a completion would wait for the next 10 ms timer tick and every block I/O
//! would serialise on it (the fs-server "I/O hang" again: 0.10 s against 4.85 s
//! from mount to greeter). **So the disk raises its own completion interrupt**
//! ([`install_software`](crate::arch::irq_install::ArchIrqInstall::install_software)
//! once, [`raise_on_self`](crate::arch::irq::ArchIrq::raise_on_self) after each
//! enqueue), and the completion runs where AHCI's does: `device_irq_dispatch`
//! drains the DPC in a fresh interrupt lock scope and reschedules an idle CPU.
//! Completing inline in `submit` would run the completion (which takes `SCHED`)
//! in whatever lock context the submitter holds.
//!
//! ## Concurrency
//!
//! A root disk takes submits from the fs-server and page-cache fills on any CPU.
//! Each transfer runs under the disk's lock, so a read racing a write of the same
//! block sees one or the other, never a torn block.
//!
//! **Do not `kprintln!` inside `transfer`**: the lock is `Leaf` and the serial
//! port ranks above it, so the rank tracker panics with `acquiring Serial (rank
//! 70) while holding Leaf (rank 90)` before the line prints.
//!
//! **The completion vector is one of sixteen device vectors** (`DEVICE_IRQ_COUNT`),
//! shared by every ramdisk. `test-qemu`'s boot takes nine: the PIT's self-test, this,
//! two NICs, the xHCI, AHCI, COM1 and the i8042's two. A machine with more controllers
//! could take them all: then the pool answers `PoolFull`, and a RAM disk's completions
//! wait for the tick.

use core::sync::atomic::{AtomicU8, Ordering};

use crate::arch::irq::ArchIrq;
use crate::arch::irq_install::ArchIrqInstall;
use crate::arch::timer::ArchTimer;
use crate::io::block::InFlight;
use crate::io::block::{BlockBackend, BlockDevice};
use crate::io::irp::{IrpOp, IrpStatus, PhysFrag};
use crate::io::stats::Counted;
use crate::libkern::block::{BlockKind, MAX_DEVICE_NAME, NameBuf};
use crate::libkern::lockrank::LockRank;
use crate::libkern::{AllocError, IrqSpinLock, KBox, KVec};
use crate::mm::frame::FrameView;
use crate::mm::{PAGE_SIZE, PhysAddr};
use crate::object::device_node::{
    BarWindow, BlockGeometry, DeviceIdentity, DeviceNode, InterruptSpec, ResourceDescriptor,
};
use crate::object::header::Ref;
use crate::syscall::error::KError;

/// Backing size of the bring-up ramdisk (64 KiB).
pub const RAMDISK_BYTES: usize = 64 * 1024;
/// Logical block size a ramdisk reports.
pub const RAMDISK_BLOCK: u32 = 512;

/// Where a ramdisk's bytes live.
enum Backing {
    /// The device's own, the bring-up disk, reached through `base`, taken from it mutably once.
    Owned { bytes: KVec<u8>, base: *mut u8 },
    /// Memory the bootloader loaded: a Limine module, never reclaimed.
    Borrowed { base: *mut u8, len: usize },
}

/// A RAM-backed block device. It lives for the kernel's lifetime, like real hardware.
pub struct RamDisk {
    backing: Backing,
    block_size: u32,
    /// Held across each transfer. See the module docs § Concurrency.
    busy: IrqSpinLock<()>,
    /// The disk node's counters, attached once it is registered.
    counted: Counted,
}

// SAFETY: the backing is either owned by this device or bootloader memory handed to it
// exclusively for the kernel's lifetime (`over_memory`'s contract), and every access to its bytes
// goes through `transfer`, under `busy`.
unsafe impl Send for RamDisk {}
// SAFETY: as above.
unsafe impl Sync for RamDisk {}

impl RamDisk {
    /// The deterministic backing byte at offset `i` — the pattern a read should
    /// return, so a test can predict it.
    pub fn pattern_byte(i: usize) -> u8 {
        (i as u8).wrapping_mul(31).wrapping_add(7)
    }

    /// Allocate a ramdisk with its backing filled with [`pattern_byte`], built by
    /// appending into a [`KVec`] (a large stack temporary would overflow the
    /// kernel stack).
    ///
    /// [`pattern_byte`]: RamDisk::pattern_byte
    pub fn try_new() -> Result<KBox<Self>, AllocError> {
        let mut backing: KVec<u8> = KVec::new();
        backing.try_reserve(RAMDISK_BYTES)?;
        for i in 0..RAMDISK_BYTES {
            backing.try_push(Self::pattern_byte(i)).expect("within reserved ramdisk capacity");
        }
        let base = backing.as_mut_ptr();
        KBox::try_new(RamDisk {
            backing: Backing::Owned { bytes: backing, base },
            block_size: RAMDISK_BLOCK,
            busy: IrqSpinLock::new(LockRank::Leaf, ()),
            counted: Counted::new(),
        })
    }

    /// A ramdisk over `len` bytes the caller already has — a Limine module. Nothing is copied:
    /// reads and writes go straight to that memory.
    ///
    /// # Safety
    ///
    /// `base..base + len` must be readable and writable for the kernel's lifetime and used by
    /// nothing else from now on.
    pub unsafe fn over_memory(base: *mut u8, len: usize) -> Result<KBox<Self>, AllocError> {
        KBox::try_new(RamDisk {
            backing: Backing::Borrowed { base, len },
            block_size: RAMDISK_BLOCK,
            busy: IrqSpinLock::new(LockRank::Leaf, ()),
            counted: Counted::new(),
        })
    }

    fn base(&self) -> *mut u8 {
        match &self.backing {
            Backing::Owned { base, .. } | Backing::Borrowed { base, .. } => *base,
        }
    }

    /// Capacity in bytes.
    pub fn capacity(&self) -> usize {
        match &self.backing {
            Backing::Owned { bytes, .. } => bytes.len(),
            Backing::Borrowed { len, .. } => *len,
        }
    }

    /// Logical block size.
    pub fn block_size(&self) -> u32 {
        self.block_size
    }

    /// **Serve one IRP, counted**: the transfer, timed by `clock` in nanoseconds
    /// (a RAM disk's command is a copy, so its time on the device is the copy's)
    /// and recorded into the node's counters. Returns `(status, transferred)`, as
    /// [`transfer`](Self::transfer).
    fn serve(&self, op: u32, offset: u64, len: u64, frags: &[PhysFrag], clock: impl Fn() -> u64) -> (i32, u64) {
        let started = clock();
        let (status, transferred) = self.transfer(op, offset, len, frags);
        self.counted.record(op, status == IrpStatus::Success as i32, transferred, clock() - started);
        (status, transferred)
    }

    /// The disk's hold on its node's counters, for whoever registers the node to attach.
    pub fn counted(&self) -> &Counted {
        &self.counted
    }

    /// Perform the IRP's transfer against the backing, returning `(status, transferred)`: a copy
    /// either way across the buffer's fragments, under the disk's lock, through views of their
    /// frames, as its copies are the CPU's. No blocking, no allocation.
    fn transfer(&self, op: u32, dev_off: u64, len: u64, frags: &[PhysFrag]) -> (i32, u64) {
        // **Every op by name**: inferring a write from "not a read" is how a flush, which
        // carries no range, would be taken for one.
        let is_read = match op {
            op if op == IrpOp::Read as u32 => true,
            op if op == IrpOp::Write as u32 => false,
            // A RAM disk's memory is its medium: nothing is cached, so a flush is done.
            op if op == IrpOp::Flush as u32 => return (IrpStatus::Success as i32, 0),
            // A RAM disk's table is the bootloader's module, read once, and nothing ejects it.
            op if op == IrpOp::Rescan as u32 || op == IrpOp::Eject as u32 => return (KError::Unsupported as i32, 0),
            _ => return (KError::InvalidArgument as i32, 0),
        };
        if dev_off.checked_add(len).is_none_or(|end| end > self.capacity() as u64) {
            return (KError::InvalidArgument as i32, 0);
        }
        let _busy = self.busy.lock();
        let base = self.base();
        // **The fragments must hold `len`, and only `len` moves**: a fragment's length bounds no disk.
        if frags.iter().try_fold(0u64, |sum, f| sum.checked_add(f.len)).is_none_or(|sum| sum < len) {
            return (KError::InvalidArgument as i32, 0);
        }
        let (mut dev_pos, mut left) = (dev_off, len);
        for f in frags {
            let n = f.len.min(left);
            let (mut pos, mut done) = (f.base, 0);
            while done < n {
                let at = pos % PAGE_SIZE as u64;
                let k = (PAGE_SIZE as u64 - at).min(n - done);
                // SAFETY: `dev_pos + n <= dev_off + len`, bounds-checked against the capacity: the
                // disk's own memory, which only a transfer reaches, under `busy`. And a frame of the
                // IRP's buffer, which the object it holds keeps, its owner lending it to views alone.
                let (dev, page) = unsafe {
                    let dev = core::slice::from_raw_parts_mut(base.add((dev_pos + done) as usize), k as usize);
                    (dev, FrameView::new(PhysAddr::new(pos - at)))
                };
                match is_read {
                    true => page.write(at as usize, dev),
                    false => page.read(at as usize, dev),
                }
                (pos, done) = (pos + k, done + k);
            }
            dev_pos += n;
            left -= n;
        }
        (IrpStatus::Success as i32, len)
    }
}

/// The vector every ramdisk raises to complete an IRP, or 0 before the first device exists.
static COMPLETION_VECTOR: AtomicU8 = AtomicU8::new(0);

/// The completion interrupt's handler. **Empty on purpose**: the work is the device-interrupt
/// tail's — drain the DPC `submit` queued, then reschedule an idle CPU — and this vector exists
/// only so that tail runs.
extern "C" fn ramdisk_completion_isr() {}

impl BlockDevice for &'static RamDisk {
    fn submit(self, irp: InFlight) {
        ramdisk_submit(self, irp);
    }

    /// Its `submit` already queued the completion DPC, so a synchronous read just drains it.
    fn poll(self) {
        crate::dpc::run_pending();
    }
}

/// The ramdisk's [`BlockDevice::submit`]: transfer now (a ramdisk has no DMA engine), complete the
/// IRP, and raise the completion interrupt so its DPC drains at once rather than at the next timer
/// tick.
fn ramdisk_submit(rd: &RamDisk, irp: InFlight) {
    let read_ns = crate::arch::Timer::read_ns;
    let (status, transferred) = rd.serve(irp.op(), irp.offset(), irp.length(), irp.frags(), read_ns);
    irp.complete(status, transferred);
    let vector = COMPLETION_VECTOR.load(Ordering::Acquire);
    if vector != 0 {
        // SAFETY: ring 0, and this CPU's local controller is up. The first submits come from
        // `drivers::probe`'s GPT pass on the BSP, sound **only because `kernel_main` runs
        // `Irq::init` before `drivers::probe`** (earlier, this MSR write `#GP`s with x2APIC
        // off); every later submit runs on a CPU `ap_cpu_init` or `Irq::init` has brought up.
        // `vector` was installed with `ramdisk_completion_isr` by `try_new_device`.
        unsafe { crate::arch::Irq::raise_on_self(vector) };
    }
}

/// Build a block [`DeviceNode`] for `rd`, which must outlive every IRP submitted
/// to it (a ramdisk is leaked `'static`). The first call installs the completion
/// vector; boot-time only, since two first calls racing would each take a vector.
pub fn try_new_device(rd: &'static RamDisk, name: &[u8]) -> Result<KBox<DeviceNode>, AllocError> {
    if COMPLETION_VECTOR.load(Ordering::Acquire) == 0 {
        // SAFETY: ring 0 at boot, after the interrupt table; the handler is a `'static` fn.
        match unsafe { crate::arch::IrqInstall::install_software(ramdisk_completion_isr) } {
            Ok(vector) => COMPLETION_VECTOR.store(vector.commit(), Ordering::Release),
            Err(e) => crate::kprintln!("ramdisk: no completion vector ({}); its completions wait for a tick", e.says()),
        }
    }
    // **No hardware limit to inherit**: the ramdisk copies fragment by fragment
    // with nothing fixed-size to overrun, and a limit nothing enforces would be
    // a number to maintain.
    let backend = BlockBackend::new(rd, u32::MAX);
    let geometry = BlockGeometry {
        logical_block_size: rd.block_size(),
        block_count: (rd.capacity() / rd.block_size() as usize) as u64,
    };
    let descriptor = ResourceDescriptor {
        identity: DeviceIdentity { vendor: 0, device: 0, class: 0, subclass: 0, prog_if: 0, revision: 0 },
        bars: [BarWindow::ZERO; 6],
        interrupt: InterruptSpec::NONE,
        seg: 0,
        bus: 0,
        dev: 0,
        func: 0,
        _pad: [0; 3],
    };
    // **A RAM disk says so**: it is memory and disappears at power-off, so an
    // installer writing to one would install onto something that will not be there.
    DeviceNode::try_new_block(descriptor, geometry, BlockKind::RamDisk, name, backend)
}

/// Most modules after the initramfs the kernel will publish. The live image uses one.
pub const MAX_MODULE_DISKS: usize = 4;

/// Longest module path kept for the log line; a longer one is cut.
const PATH_BYTES: usize = 64;

#[derive(Clone, Copy)]
struct ModuleDisk {
    base: usize,
    len: usize,
    /// Which module this was in Limine's list (1 is the first after the initramfs).
    index: usize,
    path: [u8; PATH_BYTES],
    path_len: usize,
}

static MODULE_DISKS: IrqSpinLock<[Option<ModuleDisk>; MAX_MODULE_DISKS]> =
    IrqSpinLock::new(LockRank::Leaf, [None; MAX_MODULE_DISKS]);

/// Remember Limine module `index` (at `base`, `len` bytes, loaded from `path`) to be published as
/// a block device by [`publish_modules`]. Recorded at boot before the device table and the
/// interrupt table exist; published once they do. Returns `false` when the table is full.
///
/// # Safety
///
/// `base..base + len` must be the module's memory — never reclaimed, reachable through the HHDM,
/// and used by nothing else.
pub unsafe fn record_module(index: usize, base: *mut u8, len: usize, path: &[u8]) -> bool {
    let mut slots = MODULE_DISKS.lock();
    let Some(slot) = slots.iter_mut().find(|s| s.is_none()) else {
        return false;
    };
    let mut kept = [0u8; PATH_BYTES];
    let path_len = path.len().min(PATH_BYTES);
    kept[..path_len].copy_from_slice(&path[..path_len]);
    *slot = Some(ModuleDisk { base: base as usize, len, index, path: kept, path_len });
    true
}

/// Publish every recorded module as a block device in the device table, so the GPT pass that
/// follows scans it. Called once, from `drivers::probe`, before that pass.
pub fn publish_modules() {
    let recorded = *MODULE_DISKS.lock();
    for disk in recorded.iter().flatten() {
        let path = &disk.path[..disk.path_len];
        let path = core::str::from_utf8(path).unwrap_or("?");
        // SAFETY: `record_module`'s contract: the module's own memory, for the kernel's lifetime.
        let rd = match unsafe { RamDisk::over_memory(disk.base as *mut u8, disk.len) } {
            // SAFETY: leaked to `'static` — a device lives for the kernel's lifetime.
            Ok(rd) => unsafe { &*(KBox::into_raw(rd).as_ptr()) },
            Err(_) => {
                crate::kprintln!("ramdisk: module {} ({}): out of memory", disk.index, path);
                continue;
            }
        };
        let mut name = [0u8; MAX_DEVICE_NAME];
        let mut w = NameBuf::new(&mut name);
        let _ = core::fmt::Write::write_fmt(&mut w, format_args!("module {} ({})", disk.index, path));
        let name_len = w.len();
        let node = match try_new_device(rd, &name[..name_len]) {
            Ok(n) => n,
            Err(_) => {
                crate::kprintln!("ramdisk: module {} ({}): out of memory", disk.index, path);
                continue;
            }
        };
        let node_ref = Ref::new(node);
        crate::device::register(node_ref.clone(), "ramdisk");
        rd.counted().attach(&node_ref);
        crate::kprintln!("ramdisk: module {} ({}), {} bytes, as a block device", disk.index, path, disk.len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::irp::{IRP_BUF_FRAGS, Irp, IrpBuffer};
    use crate::mm::test_support::init_global_heap;
    use crate::object::MemoryObject;

    /// An IRP's parts as a driver hands them over, its fragments a raw slice of its buffer's.
    impl RamDisk {
        fn transfer_irp(&self, irp: &Irp) -> (i32, u64) {
            self.transfer(irp.op, irp.offset, irp.length, raw_frags(irp))
        }

        fn serve_irp(&self, irp: &Irp, clock: impl Fn() -> u64) -> (i32, u64) {
            self.serve(irp.op, irp.offset, irp.length, raw_frags(irp), clock)
        }
    }

    fn raw_frags(irp: &Irp) -> &[PhysFrag] {
        match irp.buffer.count {
            0 => &[],
            // SAFETY: the test's fragments, which outlive the IRP it reads them through.
            n => unsafe { core::slice::from_raw_parts(irp.buffer.frags as *const PhysFrag, n as usize) },
        }
    }

    /// An IRP over host memory: on the host the HHDM offset is 0, so a fragment's "physical" base
    /// is simply a host address.
    fn irp(op: IrpOp, offset: u64, frags: &[PhysFrag]) -> Irp {
        let length = frags.iter().map(|f| f.len).sum();
        let buffer = IrpBuffer { kind: IRP_BUF_FRAGS, count: frags.len() as u32, frags: frags.as_ptr() as u64 };
        Irp::new_block(op, core::ptr::null(), offset, length, buffer, core::ptr::null_mut(), 0)
    }

    /// A buffer of whole frames holding `bytes`, as an I/O request's is.
    fn frames_of(bytes: &[u8]) -> KBox<MemoryObject> {
        MemoryObject::try_new_filled(bytes).unwrap()
    }

    /// The fragment of `len` bytes from `at` in `m`, inside one frame.
    fn frag(m: &MemoryObject, at: usize, len: usize) -> PhysFrag {
        PhysFrag { base: m.frames()[at / PAGE_SIZE].phys().as_u64() + (at % PAGE_SIZE) as u64, len: len as u64 }
    }

    fn bytes(m: &MemoryObject, len: usize) -> std::vec::Vec<u8> {
        let mut v = std::vec![0; len];
        m.copy_out(0, &mut v);
        v
    }

    #[test]
    fn a_disk_over_borrowed_memory_writes_through_to_it_and_reads_it_back() {
        init_global_heap();
        let mut module = vec![0u8; 4 * 512];
        // SAFETY: `module` outlives `rd` and nothing else touches it while `rd` is used.
        let rd = unsafe { RamDisk::over_memory(module.as_mut_ptr(), module.len()) }.unwrap();
        assert_eq!(rd.capacity(), 2048);

        let out = frames_of(&[0xAB; 512]);
        let (status, n) = rd.transfer_irp(&irp(IrpOp::Write, 512, &[frag(&out, 0, 512)]));
        assert_eq!((status, n), (IrpStatus::Success as i32, 512));

        let back = frames_of(&[0; 512]);
        let (status, n) = rd.transfer_irp(&irp(IrpOp::Read, 512, &[frag(&back, 0, 100), frag(&back, 100, 412)]));
        assert_eq!((status, n), (IrpStatus::Success as i32, 512));
        assert!(bytes(&back, 512).iter().all(|&x| x == 0xAB));
        drop(rd);
        assert!(module[512..1024].iter().all(|&x| x == 0xAB), "the write landed in the module");
        assert!(module[..512].iter().all(|&x| x == 0), "and nowhere else");
    }

    /// **A transfer moves its IRP's length and no more**: a write at the last block through one
    /// fragment twice its length overran the disk. Fragments short of it are refused.
    #[test]
    fn a_transfer_moves_its_length_whatever_its_fragments_hold() {
        init_global_heap();
        let mut module = vec![0xCD_u8; 2560];
        // SAFETY: `module` outlives `rd`, which is over its first 2048 bytes alone.
        let rd = unsafe { RamDisk::over_memory(module.as_mut_ptr(), 2048) }.unwrap();
        let long = frames_of(&[0xAB; 1024]);
        let buffer =
            IrpBuffer { kind: IRP_BUF_FRAGS, count: 1, frags: &frag(&long, 0, 1024) as *const PhysFrag as u64 };
        let write = Irp::new_block(IrpOp::Write, core::ptr::null(), 1536, 512, buffer, core::ptr::null_mut(), 0);
        assert_eq!(rd.transfer_irp(&write), (IrpStatus::Success as i32, 512));
        let short = frames_of(&[0; 256]);
        let buffer =
            IrpBuffer { kind: IRP_BUF_FRAGS, count: 1, frags: &frag(&short, 0, 256) as *const PhysFrag as u64 };
        let read = Irp::new_block(IrpOp::Read, core::ptr::null(), 0, 512, buffer, core::ptr::null_mut(), 0);
        assert_eq!(rd.transfer_irp(&read), (KError::InvalidArgument as i32, 0), "fragments short of it");
        drop(rd);
        assert!(module[1536..2048].iter().all(|&x| x == 0xAB), "the last block written");
        assert!(module[2048..].iter().all(|&x| x == 0xCD), "and not a byte past the disk");
    }

    /// **A request submitted is completed with its status and the bytes it moved**, through the
    /// token's fragments: a write, then a read past the disk's end.
    #[test]
    fn a_submitted_request_completes_with_its_status_and_what_it_moved() {
        let _exclusive = crate::dpc::exclusive();
        init_global_heap();
        let mut module = vec![0_u8; 2048];
        // SAFETY: `module` outlives `rd`.
        let rd = unsafe { RamDisk::over_memory(module.as_mut_ptr(), 2048) }.unwrap();
        let out = frames_of(&[0xAB; 512]);
        let frags = [frag(&out, 0, 512)];
        let (mut write, mut past) = (irp(IrpOp::Write, 512, &frags), irp(IrpOp::Read, 2048, &frags));
        for r in [&mut write as *mut Irp, &mut past] {
            // SAFETY: the test's IRPs and fragments, which outlive the requests.
            ramdisk_submit(&rd, unsafe { InFlight::for_test(r) });
        }
        crate::dpc::run_pending();
        assert_eq!((write.status, write.transferred), (IrpStatus::Success as i32, 512));
        assert_eq!((past.status, past.transferred), (KError::InvalidArgument as i32, 0));
        drop(rd);
        assert!(module[512..1024].iter().all(|&x| x == 0xAB), "written through the token's fragments");
    }

    /// **The disk it owns takes writes**, through a pointer that may write.
    #[test]
    fn a_disk_over_its_own_bytes_writes_and_reads_them_back() {
        init_global_heap();
        let rd = RamDisk::try_new().unwrap();
        let out = frames_of(&[0x5A; 512]);
        assert_eq!(rd.transfer_irp(&irp(IrpOp::Write, 1024, &[frag(&out, 0, 512)])), (IrpStatus::Success as i32, 512));
        let back = frames_of(&[0; 512]);
        assert_eq!(rd.transfer_irp(&irp(IrpOp::Read, 1024, &[frag(&back, 0, 512)])), (IrpStatus::Success as i32, 512));
        assert_eq!(bytes(&back, 512), [0x5A; 512]);
        let before = frames_of(&[0; 512]);
        rd.transfer_irp(&irp(IrpOp::Read, 512, &[frag(&before, 0, 512)]));
        assert!(
            bytes(&before, 512).iter().enumerate().all(|(i, &b)| b == RamDisk::pattern_byte(512 + i)),
            "and nowhere else"
        );
    }

    /// A RAM disk counts what it serves: each transfer by its op, the bytes it
    /// moved and the clock's time across the copy; a transfer past the end as an
    /// error; a rescan, which is no command, not at all.
    #[test]
    fn a_ram_disk_counts_what_it_serves() {
        static IO: crate::io::stats::IoStats = crate::io::stats::IoStats::new();
        init_global_heap();
        let mut module = vec![0u8; 4 * 512];
        // SAFETY: `module` outlives `rd` and nothing else touches it while `rd` is used.
        let rd = unsafe { RamDisk::over_memory(module.as_mut_ptr(), module.len()) }.unwrap();
        rd.counted().attach_static(&IO);
        let ticks = core::cell::Cell::new(0u64);
        let clock = || {
            ticks.set(ticks.get() + 5);
            ticks.get()
        };
        let buf = frames_of(&[0; 1024]);
        assert_eq!(
            rd.serve_irp(&irp(IrpOp::Write, 0, &[frag(&buf, 0, 1024)]), clock),
            (IrpStatus::Success as i32, 1024)
        );
        assert_eq!(rd.serve_irp(&irp(IrpOp::Read, 512, &[frag(&buf, 0, 512)]), clock).1, 512);
        assert_eq!(rd.serve_irp(&irp(IrpOp::Read, 2048, &[frag(&buf, 0, 512)]), clock).1, 0, "past the end");
        rd.serve_irp(&irp(IrpOp::Rescan, 0, &[]), clock);
        let r = IO.record_for(0, 0);
        assert_eq!((r.writes, r.written_bytes, r.reads, r.read_bytes), (1, 1024, 1, 512));
        assert_eq!((r.errors, r.busy_ns), (1, 15), "three commands of 5 ticks each; the rescan none");
    }

    /// A flush completes at once and writes nothing (memory is the medium), even
    /// handed a buffer a write would have copied in; an unknown op is refused
    /// rather than taken for a write.
    #[test]
    fn a_flush_is_done_at_once_and_an_unknown_op_is_not_a_write() {
        init_global_heap();
        let mut module = vec![7u8; 1024];
        // SAFETY: as above.
        let rd = unsafe { RamDisk::over_memory(module.as_mut_ptr(), module.len()) }.unwrap();
        assert_eq!(rd.transfer_irp(&irp(IrpOp::Flush, 0, &[])), (IrpStatus::Success as i32, 0));
        let out = frames_of(&[0xCD; 512]);
        assert_eq!(rd.transfer_irp(&irp(IrpOp::Flush, 0, &[frag(&out, 0, 512)])), (IrpStatus::Success as i32, 0));
        let out = [frag(&out, 0, 512)];
        let mut unknown = irp(IrpOp::Write, 0, &out);
        unknown.op = 7;
        assert_eq!(rd.transfer_irp(&unknown).0, KError::InvalidArgument as i32);
        assert_eq!(rd.transfer_irp(&irp(IrpOp::Eject, 0, &[])).0, KError::Unsupported as i32, "nothing ejects it");
        drop(rd);
        assert!(module.iter().all(|&x| x == 7), "nothing written");
    }

    #[test]
    fn a_transfer_past_the_end_is_refused_and_touches_nothing() {
        init_global_heap();
        let mut module = vec![7u8; 1024];
        // SAFETY: as above.
        let rd = unsafe { RamDisk::over_memory(module.as_mut_ptr(), module.len()) }.unwrap();
        let out = frames_of(&[0; 512]);
        let (status, n) = rd.transfer_irp(&irp(IrpOp::Write, 768, &[frag(&out, 0, 512)]));
        assert_eq!((status, n), (KError::InvalidArgument as i32, 0), "ends 256 bytes past the disk");
        let (status, _) = rd.transfer_irp(&irp(IrpOp::Read, u64::MAX - 10, &[frag(&out, 0, 512)]));
        assert_eq!(status, KError::InvalidArgument as i32, "an offset that overflows");
        drop(rd);
        assert!(module.iter().all(|&x| x == 7));
    }

    #[test]
    fn the_bring_up_disk_still_reads_its_pattern() {
        init_global_heap();
        let rd = RamDisk::try_new().unwrap();
        let out = frames_of(&[0; 64]);
        rd.transfer_irp(&irp(IrpOp::Read, 1000, &[frag(&out, 0, 64)]));
        assert!(bytes(&out, 64).iter().enumerate().all(|(i, &x)| x == RamDisk::pattern_byte(1000 + i)));
    }

    #[test]
    fn modules_are_recorded_until_the_table_is_full_with_their_paths_cut_to_fit() {
        let long = [b'p'; 100];
        for i in 0..MAX_MODULE_DISKS {
            // SAFETY: never published — `publish_modules` is not called here.
            assert!(unsafe { record_module(i + 1, core::ptr::null_mut(), 512, &long) });
        }
        // SAFETY: as above.
        assert!(!unsafe { record_module(9, core::ptr::null_mut(), 512, b"x") }, "a full table refuses");
        let slots = *MODULE_DISKS.lock();
        let first = slots[0].unwrap();
        assert_eq!((first.index, first.path_len), (1, PATH_BYTES));
    }

    /// **A transfer to or from a buffer another thread writes is no race**, which Miri tells: the
    /// disk's copies are the CPU's, so they reach the buffer's frames as its owner's views do.
    #[test]
    fn a_transfer_beside_a_writer_to_its_buffer_is_no_race() {
        init_global_heap();
        let mut module = vec![0u8; 2048];
        // SAFETY: `module` outlives `rd` and nothing else touches it while `rd` is used.
        let rd = unsafe { RamDisk::over_memory(module.as_mut_ptr(), module.len()) }.unwrap();
        let m = MemoryObject::try_new(PAGE_SIZE).unwrap();
        let frags = [PhysFrag { base: m.frames()[0].phys().as_u64(), len: 512 }];
        for op in [IrpOp::Write, IrpOp::Read] {
            std::thread::scope(|s| {
                s.spawn(|| m.copy_in(0, &[1; 512]));
                assert_eq!(rd.transfer_irp(&irp(op, 0, &frags)), (IrpStatus::Success as i32, 512));
            });
        }
        drop(rd);
    }
}
