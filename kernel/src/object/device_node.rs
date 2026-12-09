//! The [`DeviceNode`] kernel object — the architecture-independent representation
//! of a discovered device.
//!
//! One node is one device (a PCI(e) function from [`crate::pci`], a char device, a published
//! disk): an identity, a resource descriptor, a class and, for block devices, a geometry. Its
//! hardware-facing fields never cross to userspace, where a handle is an opaque capability.
//! Normative shapes: `docs/spec/device-node.md`.

use crate::io::block::{BlockBackend, Partition, partition_backend};
use crate::io::stats::IoStats;
use crate::libkern::block::{BlockDeviceInfo, BlockKind};
use crate::libkern::{AllocError, KBox};
use crate::object::header::{Header, Ref, Shared, kobject};
use crate::object::{MemoryObject, PendingOperation};
use crate::syscall::error::KError;

/// What a device is, from its PCI configuration header (`docs/spec/device-node.md`).
/// Kernel-internal, like [`ResourceDescriptor`]: not an ABI-hash input.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DeviceIdentity {
    /// PCI vendor id (`0xFFFF` ⇒ no device present).
    pub vendor: u16,
    /// PCI device id.
    pub device: u16,
    /// PCI base class (`0x01` = mass storage).
    pub class: u8,
    /// PCI subclass (`0x06` = SATA).
    pub subclass: u8,
    /// PCI programming interface (`0x01` = AHCI 1.0 under class/subclass above).
    pub prog_if: u8,
    /// PCI revision id.
    pub revision: u8,
}

/// `BarWindow::kind` — no window in this BAR slot.
pub const BAR_NONE: u32 = 0;
/// `BarWindow::kind` — a memory-mapped (MMIO) window.
pub const BAR_MMIO: u32 = 1;
/// `BarWindow::kind` — a port-I/O window.
pub const BAR_IO: u32 = 2;

/// `BarWindow::flags` bit: the BAR is 64-bit (consumed two PCI BAR slots).
pub const BAR_FLAG_64: u32 = 1 << 0;
/// `BarWindow::flags` bit: the BAR is prefetchable.
pub const BAR_FLAG_PREFETCH: u32 = 1 << 1;

/// One PCI base address register, decoded and sized; a 64-bit BAR occupies one window.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BarWindow {
    /// Physical base of the window (`0` if absent).
    pub base: u64,
    /// Size of the window in bytes (`0` if absent).
    pub size: u64,
    /// One of [`BAR_NONE`] / [`BAR_MMIO`] / [`BAR_IO`].
    pub kind: u32,
    /// [`BAR_FLAG_64`] | [`BAR_FLAG_PREFETCH`].
    pub flags: u32,
}

impl BarWindow {
    /// An absent BAR slot, for array initialisation.
    pub const ZERO: BarWindow = BarWindow { base: 0, size: 0, kind: BAR_NONE, flags: 0 };
}

/// The device's interrupt, as far as enumeration can determine it.
///
/// `#[repr(C)]`, 16 bytes. Enumeration knows only the raw `line`/`pin`; the rest is resolved
/// when a driver routes the interrupt. A `pin` of `0` means no legacy interrupt.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct InterruptSpec {
    /// Resolved global system interrupt — `0` and `present == 0` until a driver
    /// routes the pin (`docs/spec/device-node.md`; ACPI `_PRT` routing deferred).
    pub gsi: u32,
    /// `arch::TriggerMode` value, filled at routing (`0` until then).
    pub trigger: u32,
    /// `arch::Polarity` value, filled at routing (`0` until then).
    pub polarity: u32,
    /// Raw PCI interrupt line (config `0x3C`).
    pub line: u8,
    /// Raw PCI interrupt pin: `1..=4` = INTA..INTD, `0` = none (config `0x3D`).
    pub pin: u8,
    /// `1` iff the function asserts a legacy interrupt (`pin != 0`).
    pub present: u8,
    /// Padding to 16 bytes.
    pub _pad: u8,
}

impl InterruptSpec {
    /// A function with no interrupt assigned.
    pub const NONE: InterruptSpec =
        InterruptSpec { gsi: 0, trigger: 0, polarity: 0, line: 0, pin: 0, present: 0, _pad: 0 };
}

/// The resource descriptor a driver consumes to drive a device; not an ABI-hash input.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ResourceDescriptor {
    /// What the device is.
    pub identity: DeviceIdentity,
    /// The six PCI BAR slots (a 64-bit BAR's high slot is [`BAR_NONE`]).
    pub bars: [BarWindow; 6],
    /// The device's interrupt.
    pub interrupt: InterruptSpec,
    /// PCIe segment group.
    pub seg: u16,
    /// PCI bus number.
    pub bus: u8,
    /// PCI device number (`0..32`).
    pub dev: u8,
    /// PCI function number (`0..8`).
    pub func: u8,
    /// Padding.
    pub _pad: [u8; 3],
}

impl ResourceDescriptor {
    /// A synthetic, all-zero descriptor (vendor `0xFFFF` = "no PCI device") for a
    /// node that is not a discovered PCI function — e.g. the serial console.
    pub const ZERO: ResourceDescriptor = ResourceDescriptor {
        identity: DeviceIdentity { vendor: 0xFFFF, device: 0, class: 0, subclass: 0, prog_if: 0, revision: 0 },
        bars: [BarWindow::ZERO; 6],
        interrupt: InterruptSpec::NONE,
        seg: 0,
        bus: 0,
        dev: 0,
        func: 0,
        _pad: [0; 3],
    };
}

/// Which operations a device node accepts: block read/write through the I/O core for `Block`,
/// a byte-stream read for `Char`, none of its own for `Other`.
#[repr(u32)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DeviceClass {
    /// A node that accepts no I/O of its own: a PCI function, claimed or not, or a USB device.
    Other = 0,
    /// A block device: accepts block `Read`/`Write` I/O operations.
    Block = 1,
    /// A character/stream device: accepts byte-stream `Read` I/O, with no block alignment.
    Char = 2,
    /// A network interface: records of frames and its state (`io-operation.md` § *Net nodes*).
    Net = 3,
}

impl DeviceClass {
    /// Decode a `u32` discriminant, or `None` if unrecognised.
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Other),
            1 => Some(Self::Block),
            2 => Some(Self::Char),
            3 => Some(Self::Net),
            _ => None,
        }
    }
}

/// A character device's I/O entry point, the char-class analogue of [`BlockBackend`].
/// `submit_read` completes `po` immediately if bytes are buffered, else when they arrive via
/// the device's interrupt; it must **not** block, and returns `Err` only on a hard failure
/// (e.g. a reader already pending).
#[derive(Copy, Clone)]
pub struct CharBackend {
    /// Submit a stream read against the device.
    pub submit_read: CharRead,
    /// **Submit a write to the device**, if it takes one: a keyboard's lights, one byte. `None`
    /// refuses a write as `Unsupported`.
    pub submit_write: Option<CharWrite>,
    /// **A write that acts before any operation is made, and returns only to refuse**, in place of
    /// `submit_write`: a machine that cannot stop for want of memory is the worse outcome.
    pub act: Option<CharAct>,
    /// Device context passed back to `submit_read` and `submit_write` (e.g. the console state).
    pub ctx: *mut (),
    /// What the device is now, for `IoOpcode::Query`; `None` answers `Unsupported`.
    pub query: Option<CharQuery>,
}

/// A device's answer to a query, written into `buffer` at `buf_offset` within `len` bytes.
pub type CharQuery = fn(buffer: &MemoryObject, buf_offset: u64, len: u64, ctx: *mut ()) -> Result<u64, KError>;

/// A char device's read of up to `max_len` bytes into `buffer` at `buf_offset`, completing
/// `po`. **`offset` is the read's own**: a stream ignores it; the registry's change node reads
/// it as the generation the reader holds.
pub type CharRead = fn(
    buffer: &Ref<MemoryObject>,
    po: &Ref<PendingOperation>,
    buf_offset: u64,
    offset: u64,
    max_len: u64,
    ctx: *mut (),
) -> Result<(), KError>;

/// A char device's write that acts within the call ([`CharBackend::act`]), and its refusal.
pub type CharAct = fn(buffer: &MemoryObject, buf_offset: u64, len: u64) -> KError;

/// A char device's write: `len` bytes from `buffer` at `buf_offset`, completing `po`.
pub type CharWrite = fn(
    buffer: &Ref<MemoryObject>,
    po: &Ref<PendingOperation>,
    buf_offset: u64,
    len: u64,
    ctx: *mut (),
) -> Result<(), KError>;

// SAFETY: `ctx` points at a device structure that lives for the kernel's lifetime, or is a value
// naming one, and each device synchronises its own state on whichever CPU reads or writes; these
// impls let a `DeviceNode` holding one be `Send`/`Sync`.
unsafe impl Send for CharBackend {}
// SAFETY: as above.
unsafe impl Sync for CharBackend {}

/// A block device's addressable geometry; zeroed for other classes, set by the claiming driver.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BlockGeometry {
    /// Bytes per logical block (512 or 4096); `0` if not a block device.
    pub logical_block_size: u32,
    /// Total addressable logical blocks.
    pub block_count: u64,
}

impl BlockGeometry {
    /// Zero geometry, for a non-block node.
    pub const ZERO: BlockGeometry = BlockGeometry { logical_block_size: 0, block_count: 0 };
}

/// A discovered device: `#[repr(C)]` with [`KObjectHeader`] first (see [`crate::object::header`]).
#[repr(C)]
pub struct DeviceNode {
    header: Header<Self>,
    /// Self-check sentinel.
    magic: u64,
    /// Device class, fixed when the node is made: a driver claiming a device publishes a new
    /// `Block` node for its disk rather than reclassing the device's.
    class: DeviceClass,
    /// The hardware resource descriptor (immutable after enumeration).
    descriptor: ResourceDescriptor,
    /// Block geometry; zero for a node that is not a block device.
    geometry: BlockGeometry,
    /// What kind of block device this is and what to call it — the facts a program choosing a
    /// device needs. Default for a non-block node.
    block_info: BlockDeviceInfo,
    /// The block I/O entry point, present iff this is a `Block` node.
    block_backend: Option<BlockBackend>,
    /// **The window a partition's node is over**, which a rescan of its disk retires.
    window: Option<&'static Partition>,
    /// The character I/O entry point, present iff this is a `Char` node (the console).
    char_backend: Option<CharBackend>,
    /// **What the device has done**, served by `/dev/registry/io`. On the node, since a node is
    /// never reused and a driver's slot is ([`crate::io::stats`]).
    io: IoStats,
}

kobject!(DeviceNode);
// SAFETY: a `DeviceNode` changes once shared only in its counters, which are atomics.
unsafe impl Shared for DeviceNode {}

impl DeviceNode {
    /// Sentinel written into [`DeviceNode::magic`] at construction.
    pub const MAGIC: u64 = 0x4465_7669_6365_4e21; // "DeviceN!"

    /// Allocate a device node with a refcount of one and no backend; a driver claims it later.
    pub fn try_new(
        class: DeviceClass,
        descriptor: ResourceDescriptor,
        geometry: BlockGeometry,
    ) -> Result<KBox<Self>, AllocError> {
        KBox::try_new(Self {
            header: Header::new(),
            magic: Self::MAGIC,
            class,
            descriptor,
            geometry,
            block_info: BlockDeviceInfo::default(),
            block_backend: None,
            window: None,
            char_backend: None,
            io: IoStats::new(),
        })
    }

    /// Allocate a [`DeviceClass::Char`] node backed by `backend`, with zeroed geometry.
    pub fn try_new_char(descriptor: ResourceDescriptor, backend: CharBackend) -> Result<KBox<Self>, AllocError> {
        KBox::try_new(Self {
            header: Header::new(),
            magic: Self::MAGIC,
            class: DeviceClass::Char,
            descriptor,
            geometry: BlockGeometry::ZERO,
            block_info: BlockDeviceInfo::default(),
            block_backend: None,
            window: None,
            char_backend: Some(backend),
            io: IoStats::new(),
        })
    }

    /// Allocate a [`DeviceClass::Net`] node backed by `backend`, for a NIC's driver: its stream is
    /// read and written through the char entry points, and it answers a query.
    pub fn try_new_net(descriptor: ResourceDescriptor, backend: CharBackend) -> Result<KBox<Self>, AllocError> {
        let mut node = Self::try_new_char(descriptor, backend)?;
        node.class = DeviceClass::Net;
        Ok(node)
    }

    /// Allocate a [`DeviceClass::Block`] node backed by `backend`, for a driver publishing a disk.
    pub fn try_new_block(
        descriptor: ResourceDescriptor,
        geometry: BlockGeometry,
        kind: BlockKind,
        name: &[u8],
        backend: BlockBackend,
    ) -> Result<KBox<Self>, AllocError> {
        KBox::try_new(Self {
            header: Header::new(),
            magic: Self::MAGIC,
            class: DeviceClass::Block,
            descriptor,
            geometry,
            // **The driver says what it published**: the registry mixes whole disks, partitions
            // and memory published as a disk, and a program that cannot tell them apart writes a
            // partition table over a mounted root.
            block_info: BlockDeviceInfo::new(kind, geometry.logical_block_size, geometry.block_count, name),
            block_backend: Some(backend),
            window: None,
            char_backend: None,
            io: IoStats::new(),
        })
    }

    /// Allocate a partition's node over `window` on its disk, the one way a node gets a window.
    pub fn try_new_partition(
        descriptor: ResourceDescriptor,
        geometry: BlockGeometry,
        name: &[u8],
        window: &'static Partition,
    ) -> Result<KBox<Self>, AllocError> {
        let mut node =
            Self::try_new_block(descriptor, geometry, BlockKind::Partition, name, partition_backend(window))?;
        node.window = Some(window);
        Ok(node)
    }

    /// The window a partition's node is over; `None` for any other node.
    pub fn window(&self) -> Option<&'static Partition> {
        self.window
    }

    /// `true` iff the self-check sentinel is intact.
    pub fn magic_ok(&self) -> bool {
        self.magic == Self::MAGIC
    }

    /// The device's class.
    pub fn class(&self) -> DeviceClass {
        self.class
    }

    /// The device's resource descriptor.
    pub fn descriptor(&self) -> &ResourceDescriptor {
        &self.descriptor
    }

    /// The device's block geometry (zeroed for non-block nodes).
    pub fn geometry(&self) -> BlockGeometry {
        self.geometry
    }

    /// What this device is and what to call it (defaulted for non-block nodes).
    pub fn block_info(&self) -> BlockDeviceInfo {
        self.block_info
    }

    /// What the device has done, for its driver to record into and the registry to read.
    pub fn io(&self) -> &IoStats {
        &self.io
    }

    /// The block I/O backend, if this is a claimed block device.
    pub fn block_backend(&self) -> Option<BlockBackend> {
        self.block_backend
    }

    /// The character I/O backend, if this is a char device (the console).
    pub fn char_backend(&self) -> Option<CharBackend> {
        self.char_backend
    }
}

// No `Drop`: the node owns no out-of-line resources (MMIO windows are not owned).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::test_support::init_global_heap;
    use crate::object::ObjectRef;
    use crate::object::header::test_probe;

    fn sample_descriptor() -> ResourceDescriptor {
        ResourceDescriptor {
            identity: DeviceIdentity {
                vendor: 0x8086,
                device: 0x2922,
                class: 0x01,
                subclass: 0x06,
                prog_if: 0x01,
                revision: 0x02,
            },
            bars: [BarWindow::ZERO; 6],
            interrupt: InterruptSpec::NONE,
            seg: 0,
            bus: 0,
            dev: 0x1f,
            func: 2,
            _pad: [0; 3],
        }
    }

    #[test]
    fn try_new_has_magic_and_fields() {
        init_global_heap();
        let n = DeviceNode::try_new(DeviceClass::Other, sample_descriptor(), BlockGeometry::ZERO).unwrap();
        assert!(n.magic_ok());
        assert_eq!(n.class(), DeviceClass::Other);
        assert_eq!(n.descriptor().identity.vendor, 0x8086);
        assert_eq!(n.descriptor().dev, 0x1f);
    }

    #[test]
    fn device_class_round_trips() {
        assert_eq!(DeviceClass::from_u32(0), Some(DeviceClass::Other));
        assert_eq!(DeviceClass::from_u32(1), Some(DeviceClass::Block));
        assert_eq!(DeviceClass::from_u32(2), Some(DeviceClass::Char));
        assert_eq!(DeviceClass::from_u32(3), Some(DeviceClass::Net));
        assert_eq!(DeviceClass::from_u32(4), None, "the first value no class has");
    }

    #[test]
    fn dropping_last_objectref_routes_through_dispatch_destroy() {
        init_global_heap();
        test_probe::reset();
        let r =
            ObjectRef::new(DeviceNode::try_new(DeviceClass::Other, sample_descriptor(), BlockGeometry::ZERO).unwrap());
        assert_eq!(test_probe::device_node_destroys(), 0);
        drop(r);
        assert_eq!(test_probe::device_node_destroys(), 1);
    }
}
