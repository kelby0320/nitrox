# Drivers and IRPs

Hardware drivers in Nitrox are **kernel** code — but only the mechanism lives in
the kernel. The model is borrowed from Windows NT, which got this part right:
I/O flows through driver stacks as **I/O Request Packets (IRPs)**, work is split
across three execution contexts (IRQ → DPC → thread), and completion is
**asynchronous** — it signals a `PendingOperation` that a thread is waiting on
with `sys_wait`, never a blocking call inside a driver.

This document is design-level (the "what, and how the pieces relate"). The
normative contracts — the `Irp` layout, the driver/MMIO syscall ABIs, the
block-resource-server wire protocol — are `docs/spec/` material that lands with
the implementing slices; this doc cross-links forward to them. Background:
`docs/architecture/overview.md` (§ "Drivers and IRPs"),
`docs/architecture/notifications.md` (async event delivery),
`docs/architecture/handle-system.md` (kernel objects and handles), and the
original design in `docs/archive/os-design-v5.1.md` § "Driver Subsystem".

> **Status.** Implemented (Phase 2, complete). Every component this document once
> listed as unbuilt now exists: the IOAPIC (`kernel/src/arch/x86_64/ioapic.rs`), the
> DPC queue (`kernel/src/dpc.rs`), `PendingOperation`, `InterruptObject` and
> `DeviceNode` (`kernel/src/object/`), and the IRP framework (`kernel/src/io/irp.rs`),
> which carries real block I/O for `fs-server-ext4`. Individual deferrals — IRP
> cancellation, the module loader, driver-process `Handle<DeviceNode>` — are marked
> inline and in `deferred-decisions.md`. The § "Phase 2 scope" table at the end is a
> record of the original plan. Verified 2026-08-05; the DMA section below re-checked
> 2026-09-11, when `BlockBackend` gained `max_frags`, and § "Interrupts" rewritten the
> same day, when Phase 5 Part A made **MSI** the path a PCI driver takes and left INTx
> as the fallback. § "Interrupts" and the ramdisk re-checked 2026-09-14, when Phase 5 Part C
> made a Limine module a block device and gave it a completion interrupt of its own; § "Device
> discovery" the same day, when Part D made drivers report what they did with each function.
> § "Flush" added 2026-09-24, with administration Part C.2; § "Eject" 2026-10-19, with pre-Phase-7
> Part C.4. § "Module tiers" corrected 2026-10-02
> (PR #353 review): its rule still made hot-pluggable drivers Tier 2, which Phase 6's decisions
> reversed. § "A kernel thread that waits" added the same day, with Phase 6 Part A.2's hub thread.
> § "A block driver behind a bus" added 2026-10-06, with Phase 6 Part D's USB disks. § "What a disk
> has done" added 2026-10-08, with Phase 6 Part H.2's counters. The DMA section re-checked
> 2026-10-09, when Part H.4 made the page cache read and write runs of pages sized by `max_frags`,
> and 2026-10-30, when memory a device was given came to be freed only once it stopped.

## Three concepts, kept distinct

- **Kernel module** — a deployable unit of Rust code. *Tier 1* modules are
  compiled into the kernel ELF (selected by Cargo features); *Tier 2* modules
  are loaded at runtime. See § "Module tiers".
- **Device driver** — code that manages specific hardware (AHCI, NVMe, a NIC).
  A driver is delivered *by* a module but is a distinct idea.
- **Kernel resource server** — a subsystem that exposes resources through the
  namespace (e.g. a block device under `/dev`). A driver and a resource server
  often pair up (the AHCI driver registers a block resource server), but the
  driver manages hardware and the resource server speaks the namespace
  protocol.

Filesystem drivers are **not** in this picture at all — they are ordinary
userspace processes (`fs-server-ext4`), regardless of module tier.

## Execution contexts: IRQ > DPC > Thread

All driver work is partitioned across three contexts, in strict precedence
order. This is the foundation everything else rests on.

- **IRQ (interrupt) context** — the interrupt service routine (ISR). Does the
  *minimum*: acknowledge the device, capture status, and queue a **DPC** (or
  signal an `InterruptObject`). No allocation, no blocking; a brief spinlock at
  most. It runs with interrupts effectively masked and must return fast.
- **DPC (Deferred Procedure Call) context** — still cannot block, but runs the
  real completion work: advance or complete an IRP, run completion routines back
  up a driver stack, and signal the IRP's `PendingOperation` and any
  `InterruptObject` waiters. DPCs are drained after the ISR returns, before
  control goes back to the interrupted thread — a software-interrupt ("softirq")
  tier above thread priority. A DPC may take a spinlock briefly but never sleeps.
- **Thread context** — everything else: a thread *initiates* an IRP, then blocks
  in `sys_wait`. The bulk of a driver's logic that *can* block lives here (for a
  userspace driver, this is the driver process's own threads).

A **`Dpc`** is a static, a handler pointer and a queued flag, so queuing one on
the completion fast path allocates nothing; it is not a heap-allocated node per
IRP. An IRP carries none of its own: a completed IRP is linked onto one list,
drained by one static DPC. This matters: per `kernel/CLAUDE.md`, allocation in
IRQ/DPC context is forbidden.

**What a DPC uses but must not drop is a `Handoff`** (`libkern/handoff.rs`): freeing counts as
allocating, and a last reference dropped there reaches the slab's plain lock. Thread context
parks a value (an input read, a finished PS/2 lights write); the DPC is lent it, uses it with no
lock held and gives it back; thread context takes what is owed and drops it outside the lock, as
the next read parks and from `sched::reap_pending`, which runs each driver's reclaim, registered
once at its start. A park never writes over a value lent or owed; a `Loan` dropped instead of
given back, or given back to a `Handoff` that did not lend it, fails a debug build. A USB input
node's slot given to another device keeps its `Handoff`, so a read lent as its device departed is
given back where it was lent. Block IRPs keep their own unbounded list (`io::block`).

> **Reconciliation with Phase 1.** Phase 1 wakes `sys_wait`ers *directly* from
> the timer-tick handler under the rank-1 scheduler lock (see the decision log,
> 2026-06-08). The `phase-2/dpc` item builds the DPC queue described here and
> drains it at the interrupt-dispatch tail; **device ISRs** are its producers.
> The timer's *own* deadline-firing stays inline — it is the timekeeping
> subsystem's tick work, already at the right point (bounded, before the
> reschedule) — rather than migrating onto the queue; the DPC queue serves
> device-ISR deferred work, which is what the IRQ>DPC>Thread model exists for.
> (An earlier draft of this doc said the timer wakeup would migrate onto the
> queue; see the decision log, 2026-06-12.) On a device IRQ the dispatcher runs
> the registered ISR, EOIs, then drains pending DPCs before returning.

## Interrupts

### Routing: GSI → vector → ISR

On x86_64 the local APIC handles the per-CPU timer (Phase 1). A **device**
interrupt reaches a CPU by one of two routes, and a Tier 1 driver asks for one
through [`ArchIrqInstall`](../../kernel/src/arch/irq_install.rs) — a facility of
its own rather than a method on the router or the local controller, because
installing an interrupt spans both plus the handler registry.

- **MSI**, preferred wherever a PCI function advertises the capability. The
  device is handed an address and a value and raises the interrupt by writing
  them itself, so nothing routes it: no IOAPIC entry, no ACPI `_PRT`, and no
  two devices sharing a vector. The **capability's layout** is PCI-SIG and lives
  in [`pci`](../../kernel/src/pci/mod.rs) (`read_msi`, `program_msi`); the
  **message's contents** are architectural and come from `install_msi`. That
  split is why the arch half yields a message rather than programming a device.
- **INTx**, the fallback for a function advertising no MSI capability. The **IOAPIC**, located and
  configured from the ACPI **MADT**, routes a hardware *Global System Interrupt* (GSI) to an IDT
  vector on a chosen CPU; the vector's stub enters a registered kernel ISR. (`phase-2/ioapic`,
  building on `phase-2/acpi-tables`.) The GSI comes from the PCI interrupt-line register, which is
  the part that does not survive contact with real hardware — and the reason MSI is preferred. An
  install the IOAPIC cannot route, for a GSI it has no entry for or a boot CPU whose x2APIC id is
  wider than an entry's eight bits, is refused before it takes a vector, and the driver declines the
  function. **So is one for a line another device's handler has** (`InstallError::Shared`): an
  entry routes to one vector, and a second install would take the line from the first. A line
  given back, masked, may be routed again. A driver of a PCI function asks for either through one copy,
  [`drivers::signal`](../../kernel/src/drivers/signal.rs), MSI first: the AHCI driver and the e1000
  do.

- **A software vector**, for a backend with no hardware of its own whose completions must still
  run where a device's do. `install_software` registers a handler for a fresh device vector that
  nothing routes, and `ArchIrq::raise_on_self` raises it on the current CPU (the x2APIC SELF IPI
  register). The one user is the RAM disk (§ "The RAM disk"): a completion DPC drains only at an
  interrupt tail, so without an interrupt it waited for the timer tick.

**Each install takes a vector from a pool of sixteen** (`0x30..=0x3F`, `arch/x86_64/vectors.rs`),
and a full pool
answers `PoolFull` where it once halted the boot: a driver declines, the RAM disk waits for the
tick. The vector comes back as a `DeviceVector`, which **gives it back when dropped only while
nothing may raise it**: a software vector before its user commits it, and an MSI vector whose
message the capability refused. One a device may have been handed a message for stays taken, as
the device may still write it; one routed to a line is masked, then kept, as an interrupt may be on
its way, whatever its taker asks. A claimed device commits its vector for good.

**Deferred:** MSI-X, and shared PCI INTx (the "chain of handlers, each returns
*mine* / *not mine*" model). Neither MSI nor MSI-X is ever shared, so the second
matters only for a device that has neither, such as the 82540EM: the second of two on one line is
declined.

### `InterruptObject` — an IRQ source as a waitable

A hardware IRQ source is exposed as an **`InterruptObject`** kernel object. It is
a **waitable**: the ISR *signals* it, and a driver thread blocked in `sys_wait`
on its handle wakes. This is the single programming model that works for both
in-kernel (Tier 1) and future userspace (Tier 2) drivers — "hold a handle to the
interrupt, wait on it" — and is why the kernel can hand a userspace driver an
`InterruptObject` and let it service hardware without any in-kernel driver code.

Two usage patterns sit on top of the same ISR→DPC base:

1. **Block-on-`InterruptObject`** (primary, userspace-compatible): a driver
   thread sleeps in `sys_wait`; the ISR signals the object via a DPC, waking the
   thread, which then does the device work in thread context.
2. **DPC completion routine** (in-kernel only): a Tier 1 driver completes an IRP
   directly from the DPC, with no dedicated driver thread — lower latency for the
   boot-path block driver.

Signalling reuses the Phase 1 wait machinery exactly as a `Timer` or
`NotificationChannel` does (see below); `InterruptObject` is simply a new arm in
the scheduler's waitable dispatch. (`InterruptObject` lands with `phase-2/ioapic`
/ the storage slice.)

## The IRP model

An **`Irp`** (I/O Request Packet) is the unit of I/O. It is **kernel-internal** —
not a handle-accessible kernel object — like a VMA or a page-table entry. Shape
(normative layout lands in `docs/spec/` with the framework):

```rust
struct Irp {
    operation:  IrpOp,             // Read, Write, ...
    initiator:  ProcessId,
    completion: PendingOperation,  // signalled when the IRP completes
    buffer:     /* KBox<[u8]> or a MemoryObject reference for bulk data */,
    offset:     u64,
    params:     IrpParams,
    stack:      IrpStack,          // the driver stack this IRP descends
    status:     IrpStatus,
    next:       *mut Irp,          // the completed-IRP list's link — no heap alloc to complete
}
```

**Lifecycle:**

1. A thread (or an upper-layer driver) **initiates** an IRP and gets back the
   IRP's `PendingOperation` handle.
2. The IRP flows **down** the driver stack. Each layer either completes it
   immediately or forwards it to the layer below. The bottom layer programs the
   hardware and returns *Pending*.
3. The thread `sys_wait`s on the `PendingOperation` (alongside any other
   waitables) — it does **not** block inside the I/O call.
4. The completion **IRQ** fires; the ISR acknowledges the device and completes the IRP
   (`InFlight::complete`, over `io::irp::complete`), which links it for the completion DPC.
5. The **DPC** runs the IRP's `on_complete`, which signals its
   `PendingOperation`. The stack's per-frame completion routines, which would run
   **up** from the bottom before it, have a slot in the layout and no runner yet:
   no layer sets one.
6. The initiator's `sys_wait` returns; it reads the result.

Phase 2 stacks are shallow: AHCI is a single layer (request → hardware → done),
and the GPT partition driver over the block device is the first real two-layer
stack (GPT translates a partition-relative request into a disk-absolute one and
forwards). **As built** (slice 6), that two-layer stack is realised by
**`BlockBackend` delegation** — a partition's backend rebases the IRP's offset and
forwards to the disk's backend (`io::block::Partition`) — rather than by walking
the `Irp`'s `stack_index`/`IrpStackFrame` array frame-by-frame. The frame array +
per-frame completion routines remain part of the (hashed) `Irp` layout, designed
ahead for the case that needs them. **Deferred:** transparent **filter drivers**
(encryption, compression, logging inserted into a stack) — the first genuine user
of formal multi-frame descent — IRP **cancellation**, and the 30-second completion
**timeout**.

**A backend pairs a context with its driver's functions.** `BlockBackend::new` takes a
`BlockDevice`: a reference to the device's state (a partition, a RAM disk), or a value naming it
(AHCI's published port, a USB disk's slot, unit and epoch). Only that type's `submit` and `poll`
read it back, so no code can hand one backend's context to another's functions.

**A driver holds a block IRP as an `InFlight`** (`io/block/in_flight.rs`), which `io::block`'s
dispatch alone mints, once the IRP's fragments are checked to sum to its length: its fields and
fragments are read through it, a partition rebases it, and a driver gives it up once, by
`complete`, or by `keep` for a command a stuck device may still move (AHCI's port that will not
stop, a USB slot kept). **One dropped unfinished panics a debug build**, as its waiter would wait
for good.

## Async completion and `sys_wait`

The driver framework is the archetype of the system's async-first rule (see
`docs/rationale/why-async-syscalls.md`): every potentially-blocking operation
returns a **`PendingOperation`** handle, and a thread blocks only by calling
`sys_wait` on it. The same `sys_wait` waits on timers, IPC, child-exit
notifications, and I/O completion — there is no blocking `read()`.

For I/O, the `PendingOperation` is owned by the `Irp`; completing the IRP
signals it. A `PendingOperation` is a **waitable**, added to the scheduler's
dispatch like every other.

**Synchronous fast path:** an operation that completes immediately (a cache hit,
a zero-length request) still returns a `PendingOperation` — but a **pre-signalled**
one, so the caller's next `sys_wait` returns without ever blocking. Callers thus
have one code path regardless of whether the work was sync or async.

> **Reconciliation with Phase 1.** The wait mechanism is the one Phase 1
> actually built — an inline **waiter list per waitable** (`WaitQueue`) plus a fixed
> wait array on each `Thread` (`MAX_WAIT_HANDLES`, 32 slots since 2026-07-29), dispatched by
> `match` on `KObjectType` in `kernel/src/sched/objects.rs` (`obj_already_signaled` /
> `obj_add_waiter` / `obj_remove_waiter`; the `_ => …` arms are the extension
> seam). It is **not** the intrusive `WaitNode` list the v5.1 doc sketched.
> Adding `PendingOperation` and `InterruptObject` as waitables meant adding arms
> to those three match sites plus a signal path — no new wait infrastructure — and so did
> `Thread`, whose handle signals once the thread has ended. The waitable kinds today are
> `Timer`, `NotificationChannel`, `IpcChannel`, `PendingOperation`, `InterruptObject` and
> `Thread`. (`PendingOperation` lands with `phase-2/pending-operation`.)

### A kernel thread that waits (Phase 6 Part A.2)

A driver whose work is a sequence with waits in it can run it on **a kernel thread** instead of
as a state machine of DPCs: `sched::spawn` makes the thread, and `sched::wait_on` — the primitive
under `sys_wait` — blocks it with a deadline on the same waitables. The USB hub thread
([`usb.md`](usb.md)) is the first long-lived one, and its waits are the pattern:
- **A `PendingOperation` per operation**, armed (`drivers/xhci/armed.rs`): the thread hands it to
  an `Armed`, which owns it and is waited through, and the record the DPC takes holds a
  `Completer`, which completes it by address, as the `Armed` lets go of it once it sees the
  completion, which can be before the DPC's call returns. An `Armed` forgotten leaks the operation
  rather than free it under the `Completer`. **A record is armed one at a time**, a second refused.
  The thread arms *before* the hardware can answer, so no completion arrives first.
- **The DPC completes outside its locks.** It takes the matching record out under the driver's
  leaf lock and completes the operation after releasing it, since completing takes the scheduler's
  lock.
- **A timeout takes the record back**, as an `Armed` dropped unwaited does — its own `Completer`
  only, never another wait's armed since. If the DPC already took it, its completion is imminent
  and is waited for, so a DPC never completes an object the thread has dropped — and a DPC drops
  none itself, since freeing counts as allocating there. A `Completer` dropped unspent fails a debug
  build.
- **An `InterruptObject` for events that are not answers**, signalled by the DPC with
  `sched::signal_interrupt`. It latches, so an event that lands while the thread is busy is
  counted; a kernel thread consumes one with `sched::interrupt_consume`, which `sys_wait` does for
  a process.
- **A wait on nothing with a deadline sleeps**, which is how the thread takes the delays a
  protocol requires without spinning.
- **What needs no wait stays in the DPC** (Phase 6 Part B.2): a HID report is decoded, delivered
  and its transfer queued again there, since none of that waits on the device. The thread comes
  back only for what needs a command and its answer — a halted endpoint's reset — signalled through
  the same `InterruptObject`.

### A block driver behind a bus (Phase 6 Part D)

A USB disk is a block `DeviceNode` like a SATA one, and its partitions the same `Partition` windows
over it, but **its driver owns no interrupt**: its commands are TRBs on the xHCI controller's rings,
and their completions are Transfer Events the controller's DPC reads off its event ring
([`usb.md`](usb.md) § *Mass storage*). So the work splits three ways:
- **`submit` queues.** The backend's `submit` checks the IRP against the disk and the fragment
  bound, and either starts it or queues it behind the one in flight, since bulk-only runs one
  command at a time. A start only writes TRBs and rings a doorbell, which may be done under the
  device's leaf lock from any context.
- **The controller's DPC drives it.** A Transfer Event for a storage endpoint goes to the storage
  driver before the HID one. It moves the command a stage on, completes the IRP at its status, and
  starts the next queued — the same path AHCI's interrupt takes, one layer further from the
  hardware.
- **The hub thread takes what waits**: a stall's recovery, a command past its thirty-second
  deadline, and the device's departure. The DPC marks the device and wakes it; the thread runs the
  commands with waits in them, as [above](#a-kernel-thread-that-waits-phase-6-part-a2). It sleeps
  until the earliest deadline of a command in flight, and **never longer than a deadline's length
  while a disk is bound**, so a command started meanwhile is seen by its own deadline and a submit
  never has to wake it — a submit may come from a page fault's fill, where waking a thread is not
  the driver's to do.

**Its `poll` does nothing.** A USB disk exists only once the scheduler runs, so the boot's polled
`read_blocking` never reaches one; its partition table is read by the hub thread before the disk is
published, through the same parser as a SATA disk's (`drivers::partitions`).

**Its device can leave with IRPs outstanding.** Every one is completed `PeerClosed` — the queue at
once, the one in flight only after the controller has disabled the slot and can no longer touch its
memory — and every later submit is refused the same way
([`io-operation.md`](../spec/io-operation.md) § *Device classes*). A SATA disk does not leave.

## Device discovery and enumeration

Hardware is discovered through firmware tables and represented uniformly:

- **ACPI MCFG** locates PCIe ECAM, and the kernel enumerates the PCI(e) bus,
  reading each function's config space (vendor/device id, class, BARs, interrupt
  line/pin). **ACPI MADT** provides the interrupt-routing topology (IOAPICs,
  GSIs). Both come from `phase-2/acpi-tables`; PCI enumeration is part of the
  storage slice.
- Each discovered device becomes a **`DeviceNode`** kernel object —
  architecture-independent (on aarch64 the same nodes would come from a Device
  Tree Blob). A `DeviceNode` carries a **resource descriptor**: its MMIO regions
  (BARs), its interrupt (GSI), and identity.

**Driver matching.** Phase 2 matches in-kernel: a built-in table maps a
`DeviceNode`'s identity/class to a compiled-in **Tier 1** driver, which claims
the node. The userspace **driver manager** — matching nodes to Tier 2 modules
and handing a driver process a `Handle<DeviceNode>` — is **deferred** (it needs
the Tier 2 loader). **Its other half exists** (administration Part B, 2026-09-24): the device
table is readable at `/dev/registry`, and `device-mgr` hands each node, as a handle, to the service
that owns its class. Driver processes would extend that shape, if Tier 2 turns out to mean them
rather than kernel modules — an open question (§ *Module tiers*); Phase 6's USB drivers are
Tier 1 ([`usb.md`](usb.md)). See [`device-manager.md`](device-manager.md).

**A matched driver reports what it did, and the device table keeps it** (Phase 5 Part D,
2026-09-14). A driver's bring-up returns a
[`device::Outcome`](../../kernel/src/device.rs) — **claimed**, with how its interrupts arrive,
or **declined**, with why — which `drivers::probe` records against the function, and once
every driver has run it logs a line per enumerated function in one of three states:

```
drivers: 00:1f.2 claimed by ahci, MSI vec 0x32
drivers: 00:1f.2 declined by ahci: no SATA disk on any implemented port
drivers: 00:14.0 no driver
```

Three, not two, because a controller that matched and was given up is a different finding
from one nothing matched: on a machine whose disk does not appear, the first points at port
detection and the second at the match table. `ahci::init` returns an `Outcome` from every exit,
so a matched controller cannot read as having no driver. The enumeration line for each function
also names its capabilities (`caps msi64 msix pcie +1`: MSI's form, MSI-X, PCI Express, and a
count of the rest), from the same capability walk `find_capability` uses.

**A Tier 1 driver's registers are an `Mmio`** (`mm/mmio.rs`), mapped by `kvmap::map_mmio`
for good: each access a byte, a halfword or a dword, at the register's own width, naturally aligned
and held to the window. Its windows inside the BAR are made
once, at bring-up, from what the device says: the xHCI's operational, runtime and doorbell
registers from CAPLENGTH, RTSOFF and DBOFF, held to MaxPorts and MaxSlots; AHCI's ports, each
held to the ABAR; PCI's configuration space, 4 KiB.

**MMIO mapping.** A userspace driver would map a device's register window with

```rust
sys_device_map_mmio(device: RawHandle, region_idx: u32, flags: MmioFlags) -> RawHandle
```

which consults the `DeviceNode`'s resource descriptor and returns a
`MemoryObject` over the BAR (mapped uncached). For a userspace driver the kernel
would simultaneously program the IOMMU — **deferred**, since Phase 2 has no
userspace drivers.

**DMA.** Bus-mastering devices need physically-contiguous, suitably-aligned
buffers (AHCI command lists and PRDTs, for example) and their **physical
address**. That path exists: [`mm::dma::DmaBuffer`](../../kernel/src/mm/dma.rs)
(the `phase-2/dma-alloc` item) — a zeroed, page-aligned contiguous block from the
buddy allocator that exposes `phys()` and **bounded volatile accessors**, `read`, `write`,
`copy_in`, `copy_out` and `fill`, each stopping an access past the buffer's end or unaligned
for its type, and never a reference to bytes the device may write meanwhile. They write through
`&self`, so a buffer is not `Sync`: one shared between CPUs sits behind the lock that serialises
its writers, as AHCI's command list and table do in its port lock's state. (x86 DMA is
snoop-coherent, so no cache maintenance; a non-coherent arch will add an `ArchDma`
clean/invalidate hook.) IOMMU-constrained DMA (so a userspace driver can only
touch memory it legitimately holds) is **deferred** with userspace drivers.

**A bus-mastering device has to be *told* it may master the bus** — PCI command
register bit 2 — and the driver sets it ([`pci::enable_bus_master`](../../kernel/src/pci/mod.rs)).
Until Phase 5 Part A nothing did, and DMA worked anyway because every firmware we
had booted under leaves the bit set; that is a property of those firmwares rather
than of the machine, so the driver no longer inherits it. It reports which
happened, because "already enabled by firmware" and "enabled by the driver" are
different facts about a new machine.

**It has to be set before the driver's own bring-up DMAs**, which is narrower than
it sounds: AHCI starts FIS receive and runs `IDENTIFY DEVICE` before it has a disk
to publish, and both are bus-master transactions. Setting the bit after them works
on every machine whose firmware had already set it and on no other — so it would
pass every gate we own and lose the disk on the first machine that needed it. It
is set immediately after the controller's port is chosen, ahead of every
allocation and every register write that starts the port.

**A `DmaBuffer` is for the driver's own structures, not for the data.** The transfer
itself DMAs straight into the client's `MemoryObject` frames: `io::block::build_frags`
describes the requested byte range as a physical fragment list, one fragment per page
touched, and the driver turns that into the device's scatter-gather form (for AHCI, a
PRDT). No bounce buffer, no copy.

**Memory a device was given is freed only once the device has stopped with it.** A driver wraps
each such buffer in [`mm::dma::Programmed`](../../kernel/src/mm/dma.rs) before writing its address
to the device. Dropped, a `Programmed` is leaked unless it was released first with a `Quiesced`,
the proof minted where a stop is seen to take: an AHCI port's command list and FIS receive seen
stopped, or the one command that held the memory seen to retire; an xHCI controller seen halted; a
USB slot disabled. Nothing hands out a `&mut DmaBuffer` through one, so replacing a buffer or
clearing a list of them leaks it too. A disk or controller declined after it started, and a slot
that would not disable, keep their memory for good, and an allocation that fails cannot free memory
a device writes: AHCI makes every allocation, IDENTIFY's page included, before it starts its port.

**A command succeeds only if it moved its whole length**, since a page-cache fill marks every
page of a successful IRP filled, and a page the device skipped would be read as data holding
whatever its frame held before. AHCI checks the byte count the HBA writes back into the command
header (PRDBC). Bulk-only USB needs a data stage that did not come up short and a zero residue
([usb.md](usb.md)). Anything less fails `IoError`.

**A request is whole blocks within the device**, checked once by the block layer for every driver
(`io::block::dispatch_block_irp`, and the page cache's `_into_frames`): part of a block is refused
`InvalidArgument` before an IRP exists, and a range past the end completes its operation
`InvalidArgument` ([`io-operation.md`](../spec/io-operation.md)), so no driver sees either. AHCI
divides both by its sector, and took a length of 100 as a count of 0, which ATA reads as 65,536.

**A command that fails, or never finishes, is recovered, not left waiting.** An error stops an
AHCI port, and the HBA keeps the command's bit in PxCI until software clears ST (AHCI 1.3.1
§6.2.2.1), so the interrupt retires nothing then: it reports the fault to AHCI's **watch thread**,
started with the USB hub thread. The thread stops the port, clears its errors, resets the link if
the device is still busy, starts the port, fails the command `IoError` and issues the next. It also
wakes at the command in flight's deadline, 30 s as Linux's `sd` and USB storage give one, and
sleeps no longer than a deadline, so a command issued while it sleeps needs no wake of its own. The
boot's polled wait, before the thread runs, recovers the same way when it gives up on a command,
which it retired as done before, and runs every completion queued; `read_blocking` counts a read
only once it completed. While a port is faulted or recovered, what is submitted waits in the queue.
**A port that will not stop** may still move its command's data: that command is kept
(`InFlight::keep`), never completed, and the disk refuses everything else. **What waits on a kept
command waits for good**, as nothing in the kernel cancels a request: a filesystem server's write,
and a mount's flush behind it (deferred: *IRP cancellation and the completion timeout*). QEMU clears
PxCI on an error, so the kept bit is a host test's (`drivers/ahci/tests.rs`); QEMU's `blkdebug`,
failing a sector `test-qemu`'s probe reads, showed the recovery, and every probe after it passing.

**How many fragments one command can describe is a device property, and the device
publishes it** — [`BlockBackend::max_frags`](../../kernel/src/io/block.rs). AHCI's is
its command table's PRDT capacity: one page, 128 bytes of command FIS, 16 bytes per
entry, so **248** entries ≈ 992 KiB of page-aligned transfer. `dispatch_block_irp`
refuses a larger request with `InvalidArgument`, and so does
`dispatch_block_irp_into_frames`, the page cache's — whose fills and write-backs read
the limit (`io::block::max_frags`) to size their runs of pages, a page a fragment, at
most 256, since Phase 6 Part H.4. A partition inherits its disk's limit rather than
declaring one; the ramdisk declares none (`u32::MAX`), having nothing fixed-size to
overrun; USB storage's is 64.

### The RAM disk

[`io::ramdisk`](../../kernel/src/io/ramdisk.rs) began as bring-up scaffolding — a 64 KiB
pattern-filled buffer the I/O self-test reads back — and since Phase 5 Part C it is also a real
block device: **every Limine module after the initramfs is published as one**, over the module's
own memory with no copy, before `drivers::probe`'s GPT pass, so its partitions get
`/dev/disk/by-partlabel/` names from the same code as a SATA disk's. The live image's root arrives
this way.

- **Completion.** `submit` performs the transfer and completes the IRP, which queues the completion
  DPC, then raises the RAM disk's software vector on its own CPU, so the DPC drains at the
  device-interrupt tail and `resched_if_idle` runs — exactly AHCI's path. Without the interrupt every completion waited for
  the 10 ms tick: mount to greeter on the live image took 3,082 ms under KVM against 39 ms with it
  (`cargo xtask check-live` bounds it).
- **Concurrency.** A lock around each transfer, so a read racing a write of the same block sees one
  or the other and never a torn block.
- **Writes** land in the module's memory and are gone at power-off.

### Flush

*(Administration Part C.2, 2026-09-24.)* `IoOpcode::Flush` asks a device to write what it holds
in a volatile cache to its medium, and its PO completes once it has. It is an IRP with no buffer
and no range (`IrpOp::Flush`, `count` `0`), built by `io::block::dispatch_block_flush`.
- **A partition passes it to its disk unchanged.** The cache is the disk's, not the partition's
  blocks, so there is no offset to re-base.
- **A RAM disk completes it at once**: its memory is its medium.
- **AHCI issues it as a non-data command**: a command FIS with no LBA, no count and no PRDT,
  completed by the D2H register FIS interrupt the port already enables. The command is `FLUSH
  CACHE EXT` (`0xEA`), or `FLUSH CACHE` (`0xE7`) on a drive whose IDENTIFY word 83 lacks bit 13,
  and the boot log names which (`ahci: port N flushes with …`).

**Every driver names each op it handles, and refuses the rest.** AHCI used to read "a write,
else a read", which would have issued a flush as `READ DMA EXT` with a count of `0`, which LBA48
reads as 65,536 sectors, and no PRDT to receive them. The RAM disk read "a read, else a write".
`ata_command` and the RAM disk's `transfer` now match every op, and an op with no command is
failed outside the port lock, where every completion here happens. A flush's first boot also
found both drivers building their fragment slice from the IRP's null buffer pointer, which
`slice::from_raw_parts` forbids at any length. An empty buffer is an empty slice now.

`test-qemu`'s probe flushes the root partition, which reaches the AHCI disk. A one-off QEMU trace
of that boot (`-trace ide_bus_exec_cmd`) showed the drive executing exactly one `0xEA`.

### Rescan, and a retired window

*(Phase 6 Part G, 2026-10-07.)* `IoOpcode::Rescan` asks a disk to read its partition table again,
after a holder of the disk has rewritten it ([`io-operation.md`](../spec/io-operation.md)). It is
an IRP with no buffer and no range, as a flush is, built by `io::block::dispatch_block_control`,
which builds both.
- **A USB disk answers it on its hub thread** ([`usb.md`](usb.md) § *Mass storage*): the disk
  waited quiet, its partitions' windows retired and their records departed, the table read and
  what it holds published.
- **A partition's window answers it itself, `Unsupported`**, before anything reaches its disk —
  where a flush passes through. Forwarded, it would let the holder of one partition, which every
  filesystem server is, retire its siblings' windows (PR #368 review).
- **AHCI and the RAM disk refuse it**, `Unsupported`, as named ops they do not do: an internal
  disk is partitioned by `nxinstall`, which reboots after.

### Eject

*(Pre-Phase-7 Part C.4, 2026-10-19.)* `IoOpcode::Eject` stops a removable disk's medium once nothing
on it is mounted ([`io-operation.md`](../spec/io-operation.md)): an IRP with no buffer and no range,
built by `io::block::dispatch_block_control` as a flush and a rescan are.
- **A USB disk sends `START STOP UNIT`** with LoEj, on the path a flush takes ([`usb.md`](usb.md)
  § *Mass storage*), and refuses every later request on the unit `PeerClosed` until it arrives
  again, those queued behind the eject included; a flush completes at once, with nothing to write.
- **A partition's window answers it itself, `Unsupported`**, as it does a rescan: forwarded, the
  holder of one partition could stop its siblings' disk.
- **AHCI and the RAM disk refuse it**, `Unsupported`, as named ops they do not do.

**A retired window refuses everything**, `PeerClosed`, at its own submit: a read, a write, a flush,
a rescan or an eject. A window is a start and a length over its disk (`io::block::Partition`), so one left
forwarding after its table changed would read and write where the old table said, which on a
repartitioned stick is the middle of the new partition. Retiring is a flag the window checks before
it forwards (`io::block::retire_window`); a handle to it stays valid, and answers nothing. The
records depart as an unplugged device's do, so the storage service drops the device and its node.

**A submit is counted through the window**, in before the flag's check and out after its forward,
and a rescan waits for the count to reach zero after retiring (`io::block::window_busy`), with each
side `SeqCst`: either a submit sees the window retired, or the rescan sees the submit and waits for
it to reach the disk. **The rescan then lets the disk drain before it takes the device**, so every
IRP a window let through is issued at the old table's offsets before the new table is published,
never after (PR #369 review). Both halves are host-tested through the window's own node — its
backend's submit and `retire_window` driven, not only the predicate they consult — and
`boot-probe` holds a partition's node across a rescan in `test-qemu`.

**This is a bound, not a policy, and it was once absent.** `sys_io_submit` bounds
`buf_offset + length` against the buffer's size and nothing else, so before 2026-09-11
a caller holding a block `DeviceNode` handle could make the driver write PRDT entries
past its own command table — after which the controller read descriptors from whatever
followed and DMAed to the addresses it found there. Splitting a large transfer across
several commands is the better answer and is `TODO(block-transfer-split)`.

### What a disk has done

*(Phase 6 Part H.2, 2026-10-08.)* **Each disk driver counts the commands it runs** into the counters
on its disk's node (`kernel/src/io/stats.rs`): reads, writes and flushes that succeeded, commands
that failed, the bytes moved, and the time each command was on the device — stamped where the
driver issues it and taken where it retires, so the time an IRP waited in the driver's queue is
not in it, and with one command at a time the sum is the device's busy time.
- **AHCI** stamps slot 0's command as it issues it, and counts it where it retires, in the ISR and
  in the boot's polled path alike.
- **USB storage** stamps a command as it goes on the rings and counts it at its status wrapper; a
  command the hub thread recovers counts as its outcome, with none of the recovery's time, which is
  the hub thread's own commands.
- **The RAM disk** times its copy.

A partition's I/O is its disk's: the window forwards to the disk's driver, which counts it there.
**The counters are on the node, not in the driver** — a driver holds its node's (`Counted`),
attached once the node is registered — because a USB driver's slot goes to the next device to
arrive and a node never does. `/dev/registry/io` serves them, with the page cache's
([`device-node.md`](../spec/device-node.md) § *What the disks have done*).

### A NIC

*(Phase 8 Part A, 2026-12-09.)* The **e1000** driver takes Intel's 82574L and 82540EM (QEMU's
`e1000e` and `e1000`), up to four NICs, and publishes each as a `Net` node under its PCI function
([`io-operation.md`](../spec/io-operation.md) § *Net nodes*). What a node does with reads, writes
and queries is every NIC driver's, in [`drivers::net`](../../kernel/src/drivers/net/mod.rs); a
driver brings its rings:
- **receive**: 128 legacy descriptors with 2 KiB buffers. The ring is the queue: a frame waits in
  its buffer until a read drains it, and a bad one is given back unread;
- **transmit**: 128 descriptors, one kept empty, given back as the device reports them sent.

The ISR reads `ICR`, which clears it, and queues the card's DPC, which reports a link change, then
serves a parked read and places more of a parked write. The link is read under the node's lock, so
of two instances of the DPC the later read is applied last. **`ITR` is never written**: QEMU's
e1000e takes a small value, 0 among them, as throttling.

**Bring-up gives the device its rings last**, as memory a device was given is never freed: every
step that can fail comes first, the interrupt's install among them, and the card's state is
allocated before the rings are made (`KBox::try_new_with`). Bus mastering is turned on only as
receive and transmit are.

*(Phase 8 Part F, 2026-12-13.)* The **rtl8168** driver takes the laptop's Realtek RTL8411B,
`10ec:8168` of XID `5c8` alone, and publishes it as the e1000 publishes its NICs. It is written from
[`rtl8411b.md`](../reference/rtl8411b.md), a clean room's description of the chip. No gate can
boot it, as QEMU emulates no chip of its family. The laptop ran it on 2026-12-14: a link, a lease and
a page fetched over HTTPS.
- **Bring-up is in two halves, as FreeBSD brings up this revision** (`drivers/rtl8168/bringup.rs`):
  - **attach**, every step that can fail, any of which declines saying which: the revision, the
    link's power saving off, the reset, the MAC, and the PHY woken through the MDIO window;
  - **then** the rings, the interrupt and the card;
  - **then the start**: the receiver and transmitter on after their configuration, the mask with
    the status cleared, and autonegotiation last.

  It runs over a `Chip` trait and a `Host` trait, so a host test records every write and refuses
  each step in turn.
- **Its rings** are 256 descriptors of 16 bytes, each with a 2 KiB buffer.
  - Ownership is a bit the chip clears, not a register.
  - A received length carries the CRC and is bounded before it comes off.
  - The doorbell is rung again on reclaim while frames are outstanding, as the chip can lose one.
- **Interrupts**: MSI, or INTx where MSI cannot be had, with the chip masked while one is handled.
  - The ISR masks and acknowledges.
  - **The DPC makes at most four rounds** (`irq::rounds`): it handles what is set, unmasks, and reads
    the status once more, as a bit already set at the unmask raises no MSI on this chip, and is the
    next round's.
  - **A status still setting after the last round leaves the chip masked** and its causes owed, and
    wakes the watch thread. The DPC never queues itself: a drain runs what is queued until nothing
    is, so a chip that kept its status busy would hold the CPU, interrupts off, for as long as it
    did.
  - **The watch thread queues the DPC** whenever it is woken so, and once a second regardless. It
    says once if it finds work no interrupt announced, telling MSI never firing from an interrupt
    lost.

## Module tiers

| Tier | Where | Examples | Phase 2 |
|---|---|---|---|
| **Tier 1** | compiled into the kernel ELF, gated by Cargo features | `pci` (always on), `ahci`, `gpt` (always on), `e1000`, `rtl8168`, `nvme` (later) | **yes** |
| **Tier 2** | loaded at runtime by a userspace driver manager (`SysCaps::LOAD_MODULE`) | a driver not every image should carry (Wi-Fi is the likely first), debug tools | **deferred** |

**Rule:** a driver every image needs is Tier 1, whether its devices are there at boot or arrive
later; Tier 2 is for one that should not be in every image, one restarted without a reboot, or
one built outside this tree. (Until 2026-10-01 the rule said hot-pluggable drivers were Tier 2,
which ran "a device that arrives" together with "code that arrives with it".) Tier 2 requires the
kernel-module loader — an `export!` table, ELF
relocation, and **ABI-hash** enforcement so a module is refused unless it was
built against this exact kernel (see `docs/spec/abi-version-hash.md`). That
machinery is **deferred**; everything Phase 2 needs (PCI, AHCI, GPT) is Tier 1.

**What Tier 2 is, is open** (2026-10-01). This table says modules loaded into the kernel at
runtime; § *`InterruptObject`* above anticipates "future userspace (Tier 2) drivers" that hold an
interrupt. Reaching their device's registers from a process is a capability question of its own
([`input-subsystem.md`](input-subsystem.md) §6). Phase 6's USB drivers are Tier 1 — a device that
arrives needs a driver that binds when it does, not code that arrives with it — so neither is built
yet. See the Tier 2 entry in [`deferred-decisions.md`](../rationale/deferred-decisions.md).

## Block-device drivers as resource servers

A Tier 1 block driver does two things: it drives the controller (IRPs to
hardware), and it **registers a block-device resource server** so the rest of
the system can issue reads without knowing about AHCI. The GPT partition driver
sits above it (translating partition-relative offsets), and `fs-server-ext4`
(userspace) ultimately reads file data through the same path:

```
fs-server-ext4 (userspace)  →  block resource server  →  GPT  →  AHCI  →  disk
        ↑ rsproto over IPC            ↑ namespace             ↑ IRP stack
```

The block resource server's wire protocol and namespace binding belong to the
namespace / resource-server slice; this doc only fixes the relationship.

## Phase 2 scope vs deferred

| Lands in Phase 2 | Deferred (and to where) |
|---|---|
| IRQ → DPC → Thread context model | Tier 2 / LKM loading + ABI-hash enforcement |
| IOAPIC-routed, non-shared interrupts | MSI / MSI-X; shared PCI INTx chaining |
| `InterruptObject` (waitable) | IOMMU + userspace drivers |
| The DPC queue (timer-tick migrates onto it) | IRP cancellation; 30 s completion timeout |
| The IRP framework (shallow stacks) | Filter drivers (encryption / compression / logging) |
| `PendingOperation` + `sys_wait` integration | NVMe (AHCI first) |
| PCI(e) ECAM enumeration; `DeviceNode` | Writeback IRPs (Phase 3, with RW fs) |
| AHCI (Tier 1); GPT; block resource server | — |
| `sys_device_map_mmio`; DMA allocation | — |

All deferrals are tracked in `docs/rationale/deferred-decisions.md`.

## Cross-references

- `phase-2/acpi-tables` — RSDP → XSDT/RSDT → **MADT** (interrupt routing) +
  **MCFG** (PCIe ECAM); the table layer this whole doc depends on.
- `phase-2/ioapic` — implements § "Interrupts" (GSI routing, the ISR path,
  `InterruptObject`).
- `phase-2/dpc` — implements § "Execution contexts" and the DPC half of
  interrupts and IRP completion.
- `phase-2/pending-operation` — implements § "Async completion".
- The **storage slice** — implements § "The IRP model", § "Device discovery",
  and § "Block-device drivers as resource servers" (PCI, AHCI, GPT, `DeviceNode`,
  the block resource server).
- `docs/decision-log.md` (2026-06-11) — the decisions recorded here.
- `docs/planning/implementation-plan.md` (Phase 2) — slice ordering and the
  prerequisite band.
