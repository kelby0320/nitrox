# Deferred Decisions

This document tracks design decisions that have been deliberately deferred — known concerns that aren't being addressed in the initial implementation, with the reasoning for why deferral is acceptable. The goal is to make the deferrals explicit rather than implicit, so that future readers (and future-you) understand what's been knowingly omitted versus what's been overlooked.

There's a distinction between **non-goals** (things that won't be done at all) and **deferrals** (things that will be done, but not now). This document covers both, marking which is which.

For the reasoning behind specific architectural choices, see the topical rationale documents (e.g., `why-capabilities.md`, `why-no-signals.md`). This document covers what *isn't* being built, where the previous documents cover what *is*.

## Non-goals (permanent)

These are not going to be done. Architecture is structured to not require them.

**POSIX compatibility as a primary goal.** Nitrox does not aim to be a POSIX-compliant operating system. Programs written for POSIX do not, in general, work on Nitrox without modification. A POSIX compatibility shim may be added later as a pragmatic concession for ported software (see deferrals below), but it's not a constraint on the native interface design. Native Nitrox programs use the handle-based interface with typed data, async-first I/O, and capability discipline.

**Global ambient authority (UID/GID).** Authority is held in handles, never derived from process identity. There is no "user" concept at the kernel level. The session manager and authentication service handle the human-facing user model, but the kernel doesn't know what a user is.

**Unix signals.** The notification queue replaces signals. See [`why-no-signals.md`](why-no-signals.md). There's no plan to add signals later.

**A global VFS tree in the kernel.** The kernel does not maintain a global mount table or filesystem dentry cache. Per-process namespaces and resource servers replace this entirely. There's no plan to add a kernel VFS later.

**A monolithic kernel with filesystem code inside it.** Filesystems are userspace. There's no plan to move them into the kernel.

**Synchronous syscalls that block.** Every potentially-blocking operation returns a `PendingOperation` handle. See [`why-async-syscalls.md`](why-async-syscalls.md).

**KPTI / Meltdown-class speculative execution mitigations.** Nitrox is a hobby OS where the security model is capability-based sandboxing, not "protect against speculative execution side channels in untrusted userspace running on untrusted hardware." This is a reasoned choice for the project's scope, not an oversight. Adding KPTI would significantly impact syscall performance and complicates the higher-half kernel design.

**Legacy (pre-2014) x86 hardware.** There is no requirement to run on old machines. The kernel already requires SMEP and SMAP (it enables and asserts them; the dev loop passes `+smep,+smap`) — SMAP is Broadwell, so the de-facto x86 floor is **≈ 2014**. The baseline is roughly **x86-64-v2 ISA plus SMEP/SMAP**; on any CPU meeting it, an invariant TSC and x2APIC are also guaranteed. This is a deliberate "no legacy" scope choice, not an oversight, and it is what lets the kernel assume modern features rather than carry fallback paths for ancient hardware. (BIOS/legacy-boot is separately out of scope — the project is UEFI + Limine only.)

## Open deferrals

These will eventually be done, but aren't in initial scope. Each entry documents what's
deferred and what triggers it. **Everything below is still open** — resolved entries move
to the [Resolved](#resolved-kept-for-the-record) table at the bottom, so this section can
be read as the list of what is actually owed.

### Hardware support

**aarch64.** The architecture abstraction layer is designed in from the start. Every arch-specific concern (paging, interrupts, FPU, user memory access, power) is behind a trait. The `kernel/src/arch/aarch64/` directory exists as stubs. Initial implementation targets x86_64; aarch64 implementation comes after the x86_64 system is mature. Trigger: when there's a specific aarch64 target system to support, or when the x86_64 implementation is stable enough to make the porting effort worthwhile.

**5-level paging on x86_64 (57-bit virtual addresses).** Ice Lake and later support 5-level paging, allowing virtual address spaces up to 128 PiB. Nitrox uses 4-level paging (canonical 48-bit). The address space is plenty for any conceivable workload. Trigger: a use case that requires it. None foreseen.

**KASLR (kernel image ASLR).** The kernel image is loaded at a fixed higher-half address. User-space ASLR is implemented (28 bits of entropy for ELF, stack, and mmap arena). Kernel ASLR is a defense-in-depth measure against kernel-mode exploits. Not initially. Trigger: a security hardening pass after the system is mature.

**A CPU missing a required feature can die before it can say so — `TODO(cpu-feature-check)`.**
The kernel requires RDTSCP, SMEP and SMAP, and checks SMEP and SMAP only in `paging_init`, after
the console is up, and RDTSCP never. A CPU with neither RDTSCP nor RDPID has no `IA32_TSC_AUX`,
which `kernel_main` writes first thing, and its first RDTSCP is `gdt::init`'s `this_cpu`. QEMU's
`qemu64` takes the write and then #UD at that RDTSCP (mapped from `-d int`, 2026-10-28); real
hardware should take #GP at the write, unverified. Either way there is no IDT yet, and it
triple-faults silently. A check alone cannot help there, as nothing can print before
the console; it needs the console before `init_tables`, which costs the register dump a bad
framebuffer descriptor gives today. Found reproducing an early-fault boot without SMAP
(2026-10-27). Trigger: a report of a silent boot on an older machine, or the arch layer's next
change to the boot order.

### Power management

**Phase 2 ACPI (ACPICA integration via FFI).** Phase 1 (pure Rust ACPI table parsing, no AML) ships first. ACPICA integration is deferred until needed. See [`why-phased-acpi.md`](why-phased-acpi.md). Triggers: laptop targeting, graceful S5 shutdown requirement, AML-only device support, CPU power management beyond `hlt`, GPE handling.

**Full laptop power management.** Battery, lid switch, thermal zones, AC adapter — all gated on Phase 2 ACPI.

**CPU C-state and P-state management.** Power saving via deep CPU sleep states and frequency scaling. Gated on Phase 2 ACPI.

**Suspend-to-RAM (S3), hibernation (S4), runtime device power management.** All gated on Phase 2 ACPI plus additional design work specific to each.

### Kernel module infrastructure

**Module signing.** LKMs are not cryptographically signed in the initial design. `SysCaps::LOAD_MODULE` is required to load modules; the capability is the access control. Signing would add a trust hierarchy on top. Trigger: production deployment scenarios where unsigned modules are unacceptable. Not foreseen for hobby use.

**ABI-compatible module loading across kernel versions.** Modules must be rebuilt against the running kernel. The build-hash ABI version refuses cross-version loading. ABI compatibility would impose stable interface constraints on the kernel that limit evolution. Trigger: a stable kernel release where ABI compatibility is worth the constraint.

**Live kernel patching / hot upgrade.** Not in scope.

### Drivers and interrupts

See `docs/architecture/drivers-and-irps.md` for the framework these defer from.

**The kernel's GPT reader checks no CRC — `TODO(gpt-crc)`.** `drivers/gpt.rs` validates a
table's signature, entry size and bounds, but neither the header's CRC32 nor the entry array's, and
never reads the backup header, so a damaged primary table is trusted as long as its partitions fit
the disk. `libgpt`, which writes tables, computes both. Recorded when the reader's comments were cut
(2026-10-17): its doc had called the check "deferred" with no entry here. Trigger: a disk whose
primary table is damaged, or the kernel publishing a partition from a table it did not write.

**Tier 2 (runtime-loadable) drivers.** Phase 2 ships only Tier 1 drivers
(compiled into the kernel ELF via Cargo features: `pci`, `ahci`, `gpt`). The
userspace driver manager — matching `DeviceNode`s to loadable modules and
handing a driver process a `Handle<DeviceNode>` — needs the kernel-module
loader (`export!` table, ELF relocation, ABI-hash enforcement) which is itself
deferred (see "Kernel module infrastructure" above). Trigger: hot-pluggable or
optional hardware that isn't on the boot path.

> **The trigger fires in Phase 6** (2026-09-10). Every driver Nitrox has is on the boot path;
> USB devices are the first that are not, and they arrive as several consumers at once (HID,
> mass storage, per-device), which is the condition this project builds an abstraction under.
> See [`phase-6-usb.md`](../planning/phase-6-usb.md).
>
> **It did not fire** (2026-10-01, the maintainer's call in Phase 6's scoping). The trigger ran two
> things together: a device that *arrives* needs a driver that can bind when it does, and a
> compiled-in USB driver binding at arrival is exactly that — no code has to arrive with the
> device. Both machines need the same USB drivers, since xHCI is one standard interface, as AHCI
> is. **The trigger is now**: a driver that should not be in every image (Wi-Fi is the likely
> first), a driver that must be restarted without a reboot, or one built outside this tree. Two
> NIC drivers in [Phase 8](../planning/phase-8-networking.md), one per machine, are not enough on
> their own: each can be compiled in and decline where its device is absent, as AHCI declines.
>
> **Which Tier 2 is, is open.** The table in
> [`drivers-and-irps.md`](../architecture/drivers-and-irps.md) § *Module tiers* says modules loaded
> into the kernel at runtime; its § *`InterruptObject`* says userspace drivers that hold an
> interrupt and service the hardware from a process — which also needs their device's registers
> reachable from one, a capability question of its own (`input-subsystem.md` §6). In a capability
> system the second fits: a crashed driver is a process to restart, and the kernel needs no ELF
> linker or ABI hash. It is decided when the trigger fires, before the loader is built.

**MSI-X (table-based message-signalled interrupts).** **MSI** itself landed in Phase 5 Part A
(2026-09-11) and has moved to the Resolved table; MSI-X did not, and it is a different mechanism
wearing a similar name rather than a wider MSI — a vector table and a pending-bit array living
in a device BAR, so it needs a BAR mapping, a policy for allocating the table, and per-vector
masking rules that plain MSI does not have.

It is deferred because **nothing in reach wants it**. A capability walk of both target machines
found MSI-X on neither the laptop's AHCI (`00:17.0`) nor its xHCI (`00:14.0`) — the xHCI's eight
vectors are plain MSI — and those two functions are what Phase 5 and
[Phase 6](../planning/phase-6-usb.md) rest on. The only MSI-X device in the QEMU machine is the
e1000e, which has no driver until [Phase 8](../planning/phase-8-networking.md). Trigger: the
first driver that both advertises MSI-X and wants more vectors than its MSI capability can give.
Phase 8 drives the e1000e over its MSI (2026-12-08), so it is not that driver.

**Shared PCI INTx interrupt chaining.** The "chain of handlers, each returning
*mine* / *not mine*" model for shared legacy interrupt lines is deferred; Phase 2
assumes each handled GSI has one owner. MSI/MSI-X are never shared, so this only
matters for legacy INTx sharing. Trigger: real hardware where INTx lines are
shared across functions.

> **Likely to be closed by removal rather than by building it** (2026-09-10). Phase 5 Part A
> moves PCI devices to MSI, and an MSI vector is never shared — so the population this entry
> covers shrinks to devices that are not MSI-capable. **Part A landed on 2026-09-11** and the
> shrinkage is real: AHCI takes the MSI path on both target machines, and INTx survives only as
> the fallback for a function advertising no capability. Revisit when the first such device
> appears, and if none does, retire this.

> **The first such device has appeared, and a second on its line is refused** (2026-12-09). The
> e1000 driver serves the 82540EM, which has no MSI: two of them on QEMU's `q35` at `00:04.0` and
> `00:05.0` share GSI 10. A second install on a routed line had rewritten its entry to the new
> vector, and the first NIC's interrupts reached the second's handler. Now the router refuses it
> (`InstallError::Shared`), and the second function's driver declines, saying its interrupt line
> is another device's. Trigger, narrowed: a machine whose functions to be served share a line.

**IOMMU programming and userspace drivers.** Granting a `DeviceNode` /
`InterruptObject` to a userspace driver process safely requires programming the
IOMMU (VT-d / AMD-Vi / SMMU) to constrain the device's DMA to memory the driver
legitimately holds. Phase 2 has only in-kernel drivers, so neither the IOMMU
programming nor userspace driver hosting is built. Trigger: a userspace driver
(e.g. a userspace NIC or GPU driver).

**IRP cancellation and the completion timeout.** The IRP framework lands without
request cancellation or the 30-second force-complete timeout. Phase 2 stacks are
shallow and the boot-path block driver completes promptly. `sys_io_cancel` is
defined (number reserved) but returns `Unsupported` until this lands. Trigger:
long-running or cancellable I/O (network, user-abortable operations) and Tier 2
module unload (which drains in-flight IRPs). **Phase 8 met the network half narrowly**
(2026-12-08, Part A.1): a stream char device's parked read that no one can collect, its
`PendingOperation` held by the read alone, is passed over and taken over by the next read
(`io-operation.md` § *Byte-stream and record-stream char devices*). Cancelling an operation someone
still holds stays deferred.
**A shutdown is no longer held by it** (pre-Phase-7
E.7): a mount's flush runs on a kernel thread of its own, which `init` and the storage service
wait for by a deadline, so a disk that stops completing writes costs the shutdown 60 s and leaves
that filesystem not clean. **The thread itself still waits for good**, and keeps its place in the
mount's budget of sixteen: a stuck device holds up its own mount's flushes, and no other.
**So does a request a driver keeps for good**: an AHCI port that will not stop and a USB slot that
will not disable keep their commands, since the device may still write the buffers, and what waits
on one — a filesystem server's write, a flush's thread behind it — waits for good.

**Changing a thread's CPUs after it is made — `TODO(thread-affinity)`.** A thread's affinity is
set by `sys_thread_create` (`ThreadArgs::cpu_affinity`), and placement and stealing honour it.
`sys_thread_set_affinity` changed it after, and had no caller in the tree, so it went in the
syscall surface's pass (2026-11-13, the maintainer's call), with the scheduler's setter that only
it used. Bringing it back is its old body: a `SIGNAL` check, the mask trimmed to `MAX_CPUS` and
refused empty, set under `SCHED`; a thread on a CPU the new mask excludes moves at its next
reschedule. **Trigger**: the `std` port's `sched_setaffinity`, or another caller.

**Cancelling an operation once it is submitted — `TODO(io-cancel)`.** `sys_io_cancel` only ever
answered `Unsupported`, its number reserved for an ABI not yet stable, so it went in the syscall
surface's pass (2026-11-13, the maintainer's call). A waiter can give up its wait (`Op::abandon`),
and the operation runs to its end, its buffer the device's until then. A real cancel needs IRP
cancellation in every driver, and a PO that completes `Cancelled` once the device has let go.
**Trigger**: the `std` port's, or a device whose operations can wait for ever.

**A copy runs in its destination's budget, and waits on its source's device too —
`TODO(copy-two-budgets)`.** A mount runs sixteen file operations at once, so a device that stops
answering holds up its own mount alone. A copy between two mounts is admitted to its
destination's, but reads its source's pages, through fills that wait on the source's device with
no deadline. A source device that keeps its commands for good, an AHCI port that will not stop or
a USB slot that will not disable, could so hold all sixteen of the destination's places, and every
flush of that mount, `init`'s at shutdown among them, would queue behind them. A stick pulled out
fails its reads at once, `PeerClosed`, so it takes a stuck controller. No single budget is right,
as a copy waits on both devices, and a place in each would let two copies the opposite ways each
hold one and wait for the other. Deferred (the maintainer's call, PR #441 review). Trigger: a device
that keeps its commands meeting a copy, or IRP cancellation, which would let a fill be given up.

**A supervisor's flush deadline bounds a whole mount's write-back — `TODO(flush-progress-bound)`.**
`FLUSH_TIMEOUT_NS`, 60 s, is twice the 30 s a device gives one stuck command, but `init` and the
storage service wait that long for every dirty file of a mount, written in turn. A slow device
with a large dirty set runs past it with nothing failed: at shutdown `init` then sends no
`Meta::Unmount` and stops the machine while the flush still writes, so what it had not reached
is lost and the filesystem is left not clean; an eject or unmount is refused, and asked again
finds the running flush holding the files. It was deferred (the maintainer's call, PR #440
review) as the dirty set left at a stop is small: libfs's copy and write flush each file they
write, so what is left is what mapping writers did not flush. A bound that resets on progress
needs a progress signal the operation does not give: a held count that falls as the flush lets
each file go, or a count of IRPs done. Trigger: a writer that leaves more dirty data than its
device writes in 60 s, or a stop that is seen to lose it.

**Async-I/O surface subset.** The [`IoOp`](../spec/io-operation.md) descriptor
ships with only `Read`/`Write` opcodes and no `flags` modifiers; `Flush`/`Trim`,
force-unit-access / no-cache flags, and multi-buffer scatter/gather in one `IoOp`
are deferred to their first consumer (RW filesystems, SSD trim). The block
namespace ships **enumeration-order** whole-disk names (`/dev/blk/0..`);
content-stable `/dev/disk/by-partuuid/*` / `by-partlabel/*` names are slice 6
(they need GPT metadata). The `/dev/blk` binding is **read-only** in Phase 2
(RO `fs-server-ext4`); RW block access lands with RW filesystems (Phase 3).

**Filter drivers.** Transparent insertion of a driver into a stack (encryption,
compression, logging, LUKS, LVM) is part of the IRP design but unimplemented.
Phase 2 has single- and two-layer stacks only (AHCI; GPT-over-block). Trigger:
the first filter use case (encrypted root / LVM, both already deferred under
"Filesystems").

**NVMe.** Phase 2's first storage driver is AHCI (simpler than NVMe). The `nvme`
Tier 1 feature follows. Trigger: NVMe hardware or a faster boot device matters.

**Splitting a block transfer across several commands — `TODO(block-transfer-split)`.** A
transfer needing more physical fragments than one command can describe is **refused**
(`KError::InvalidArgument`) rather than split. The bound is the device's own:
`BlockBackend::max_frags`, which for AHCI is its command table's PRDT capacity — one page, so
248 entries, so ~992 KiB of page-aligned transfer.

**This replaced a hole rather than a limitation.** `sys_io_submit` bounds `buf_offset + length`
against the buffer's size and nothing else, and `build_frags` emits one fragment per page with
no cap — so before 2026-09-11 a caller holding a block `DeviceNode` handle and a large enough
`MemoryObject` made the driver write PRDT entries past the table it owns, and the controller
then DMAed to whatever addresses followed. Nothing in the tree reached it (`fs-server-ext4`
issues one 4 KiB block per submit), which is why it survived.

Splitting is the better answer and is real work: one `PendingOperation` has to outlive several
IRPs, with partial-failure semantics — a second command failing after the first succeeded is a
state the completion path has no way to express today. Trigger: a consumer that wants transfers
larger than a megabyte. `fs-server-ext4`'s 4 KiB blocks are three orders of magnitude below it,
so nothing is waiting.

**A USB disk's bound is 64 fragments** (Phase 6 Part D, 2026-10-06): `xhci::storage::MAX_FRAGS`,
one Normal TRB a fragment, so 256 KiB of page-aligned transfer — exactly the largest any client
submits, `nxinstall`'s copy. The bound is the ring's: a transfer's TRBs are pushed as one TD that
must fit before the Link TRB. A larger one is refused as AHCI's is. Part H, which measures a copy
to a stick, is where a bigger transfer would first pay.

**AHCI driver scope.** The Phase 2 AHCI driver (Part 3) supports a **single
controller, single SATA disk, one command *issued* at a time** (slot 0). Multi-port /
multi-disk, multiple controllers, and port multipliers are deferred to when a
configuration needs them; **a second controller is declined before it is touched**, as
xHCI's is (2026-10-30), since serving both through one static served neither. It
resolves the controller's GSI from the **PCI interrupt-line register**
(firmware-programmed on QEMU); proper ACPI `_PRT` routing
(which needs AML) is deferred — see `device-node.md`. The read self-test brings up
against the existing AHCI boot disk; the dedicated `xtask build-disk` + ext4 test disk
arrive with the fs-server (slice 7).

> **Concurrent submits are queued, not dropped (2026-07-20).** The driver drives one
> command at a time, but *concurrent* block submits from different clients (a page-fault
> fill, a `sys_io_submit`, another CPU) are now serialised through a small software FIFO
> in front of slot 0 (`PendingRing`, `IrqSpinLock`-guarded) — a second submit while slot 0
> is busy queues and issues when the slot retires, rather than clobbering the in-flight
> IRP (which orphaned its waiter → a hang). This was a real correctness bug found bringing
> up the auth/session login chain concurrently with the demo chain. **Full NCQ — letting
> the controller run up to 32 commands at once across the command list — remains a future
> item** (the queue depth is already `PENDING_DEPTH = 32`, so the software queue converts
> to NCQ slots cleanly when we build it; the trigger is a workload that is I/O-latency
> bound, e.g. an SSD or many concurrent readers).

**Concurrent same-page faults — resolved by administration Part C.1 (2026-09-24).** When a
file page fault missed, the fault path reserved the frame (`Loading`), started the producer
fill, and parked the faulting thread on a per-*fault* `PendingOperation`. A *second* thread
faulting the **same** page had no handle on that in-flight fill's PO, so it `yield_now`ed and
retried until the page was `Ready` — a spin, not a block. The fix this entry named is what
landed: the page carries the fill's PO, and a second faulter blocks on it. Whoever wakes first
settles the page.

It was scheduled as B3 of the pre-CLI substrate-hardening pass and did not land there. C.1 made
it a prerequisite. With one object per file, every process running one binary shares its image,
so concurrent faults on a page became ordinary. The spin then stopped a `test-qemu` boot
outright: the fault handler runs with interrupts off, and `yield_now` returns at once when nothing
else is ready, so the spinning CPU acknowledged no TLB shootdown. A faulter that finds the PO's
waiter slots full (`PendingOperation::MAX_WAITERS`) parks for a millisecond and retries. It does
not spin.

**Retired page-cache frames live as long as their object — `TODO(retired-frames)`.** A truncate
of a cached Model A file takes the pages past the new end out of the cache's index. No fault
finds them again and no write-back writes them, but a mapping that faulted one in still points
at its frame, and the kernel keeps no reverse map to say which page tables do. So the frames are
freed only when the object drops. A long-lived object truncated and refilled over and over, a log
rotated in place under a mapping held open, grows by the resident pages each truncate retires.
The fix is a mapping count, which would let a truncate free the frames when nothing maps the
object, or a reverse map, which would let it unmap them. Trigger: a workload that truncates a
file held mapped, repeatedly.

**An IRP in flight across a truncate — `TODO(truncate-inflight-writeback)`.** A truncate frees
blocks in the server and then answers the resolve, and only the answer reaches the kernel. Since
administration Part C.1b a write-back decides each page as it issues the page's IRP, under the
object's lock, so every IRP issued after the kernel resizes the object respects the new size. What
is left is an IRP already in flight when that happens. If the server hands one of the freed blocks
to another file before the IRP lands, the IRP overwrites it. `File::Forget` closes the same window
for a freed file, because the server waits for the kernel's answer before it frees anything. A
truncate needs the same handshake for the blocks it frees, and the plan did not size it. Trigger: a
truncate of a file being synced concurrently, which nothing does today: `libfs` truncates before
it maps.

**Kernel log buffer is keep-early, not keep-recent (slice 9 Part 5).** `klog`
(`/dev/log`) is a **linear append** buffer: it captures kernel `kprint!` output from
boot until its 16 KiB fills, then drops later output. This keeps the early boot /
failure context (what an emergency inspection wants) and comfortably holds a full
boot log. The trade-off: on a long-running or verbose system it stops capturing
recent messages — the opposite of what `dmesg` usually wants for "what just happened."
A keep-recent **ring** (overwrite-oldest, linearised on snapshot) is the refinement;
deferred until the system runs long enough to overflow 16 KiB (eshell/services beyond
boot). The snapshot fill (`klog::copy_into_object`) already handles the segmented copy a
ring would need.

**AHCI NCQ (multiple in-flight commands).** The driver issues **one command at a time**
(slot 0). The *contention* this used to cause is resolved — concurrent submits from
different clients queue in a software FIFO in front of slot 0 (`PendingRing`, 2026-07-20)
instead of clobbering the in-flight IRP, and the demo/login sequencing that worked around
it has been lifted. What remains is **throughput**: letting the controller run up to 32
commands at once across the command list. The software queue's depth is already
`PENDING_DEPTH = 32`, so it converts to NCQ slots cleanly. Trigger: an I/O-latency-bound
workload (an SSD, or many concurrent readers).

**No `FLUSH CACHE` after a write — resolved by administration Part C.2 (2026-09-24).**
`kernel/src/drivers/ahci.rs` issued `IDENTIFY`, `READ DMA EXT` and `WRITE DMA EXT` and nothing
else, so a drive was free to hold written sectors in its volatile cache when a person powered the
machine off. `nxinstall` was the first writer to say "done, remove the medium and restart" with
its last sectors possibly still there. The first real install survived, which proved only that
that drive's cache was write-through or flushed by the firmware's reset.

The trigger that fired was the storage service's unmount, whose last step is this flush. It
landed as `IoOpcode::Flush`, a new opcode after all rather than a driver-internal path. The
unmount runs in userspace and reaches the device only through `sys_io_submit`. AHCI issues it as
a non-data command (`FLUSH CACHE EXT`, or `FLUSH CACHE` if IDENTIFY lacks the 48-bit form), a
partition passes it to its disk, and a RAM disk completes it at once. `nxinstall` flushes the
target before it says "done", and `check-install` asserts the milestone
([`drivers-and-irps.md`](../architecture/drivers-and-irps.md) § *Flush*).

**Stateless `File::ReadRange` fill — Model B only, no shipping consumer.** Every
filesystem shipping today is Model A (the kernel reads the device directly from a block
map), so this costs nothing at present; it applies when a **non-block** filesystem exists —
a network or synthetic server. Recorded because the shape is real when it arrives. A
page-cache fill names its
file by re-sending the path `suffix` on every `ReadRange` (the same suffix the lazy
`Resolve` used), so the fs-server re-resolves the path per fill rather than handing
back an open-file cookie at resolve time. Simple and correct for the milestone; the
re-resolve cost hides behind the IPC round-trip. A server-side open-file handle
(resolve returns a cookie; `ReadRange` carries it) is the obvious Phase-3
optimization — defer until a profiling case or a stateful fs (RW, where the open
handle anchors writeback) forces it. See `docs/spec/rsproto-file-ops.md`.

**Page-cache scope (slice 8).** The first file page cache (slice 8, the **Model-B**
range-read fill — see the decision log, 2026-06-25) is deliberately minimal on three
axes. **(1) Per-file, not global.** Each `FileObject` owns a sparse page table; two
processes that independently resolve the same path get separate caches. Global,
inode-keyed sharing (one physical page shared across every mapping of a file) needs a
stable file identity the fs-server exposes and is deferred — trigger: a workload that
maps the same file hot from many processes. **Resolved for Model A by administration Part C.1
(2026-09-24)**: a block filesystem's resolve reply carries the file's id (its inode, for ext4),
and each registration keeps one object per id, which every resolve shares
([`filesystem-data-path.md`](../architecture/filesystem-data-path.md) § *One object per file*).
The trigger that fired was not a hot workload. Unmount and shutdown have to write back
everything a filesystem handed out, which needs the objects to be enumerable. A Model B file
still gets an object per resolve, since no Model B server exists to give an id. **(2) No
eviction/reclaim.** The cache
grows to the mapped extent and is freed only on unmap / `FileObject` drop; the
clock-algorithm reclaim daemon + `Notification::MemoryPressure` is Phase 3+ — trigger:
caches that can grow past comfortable bounds (large files, many mappings). **(3)
Stateless fill protocol.** `File::ReadRange(suffix, …)` re-sends the path suffix per
range and the fs-server re-resolves suffix→inode each time (cacheable internally); a
stateful `file_id` / open-file table + a `close` op is a later optimization — trigger:
per-fault re-resolution showing up in profiles. The page cache is built behind a
**fill-producer seam** so the **Model-A** extent fill (Phase 3, zero-copy block reads)
slots in *alongside* `ReadRange` without a redesign.

**Demand-fault fill: one page per fault, no read-ahead** — implemented for Model A by Phase 6
Part H.4 (below). The kernel filled **exactly one
4 KiB page per fault** (`FileObject::fault_in_page` reserves a single index). What that
costs depends on which data path the filesystem uses, and the two are very different:

- **Model A — every filesystem shipping today (ext4).** The fs-server hands the kernel the
  file's `BlockRun` map at resolve, and a fault reads the page **zero-copy straight from
  the device** with one block IRP. There is **no fs-server IPC in the fill path at all**.
  Read-ahead here is therefore a *purely kernel-side* change: the run map is already in
  hand, so filling N contiguous pages is one IRP covering N × PAGE bytes (the AHCI driver
  issues a multi-sector transfer as a single command), turning *pages* IRPs and wakes into
  *⌈pages/N⌉*.
- **Model B — no shipping consumer.** A non-block filesystem fills via a stateless
  `File::ReadRange` per page, and the server re-resolves the path per range. That is the
  expensive shape the slice-8/9 notes describe.

**Measured 2026-07-29** (the old ~325 ms-per-page figure was Model B, before the 4 KiB
block batching and the device-IRQ scheduling fix; it does not describe this system). A
whole adjudicated boot performs **43 fills** at **~137–204 µs** each — **0.5 % of boot** —
with **zero** concurrent-faulter spins. Nearly every program is spawned from the initramfs,
which resolves to a `MemoryObject` copy and never touches the page cache; the 43 are the
ext4-backed reads. Read-ahead would therefore optimise half a percent of boot, so it is
**deferred on measurement rather than on assumption**.

The counters behind those numbers are permanent (`file_object::fill_stats`,
`syscall::table::spawn_stats`, printed at the end of a `test-harness` run), so the trigger
is observable: **fill count climbing out of the tens**, which is what large binaries or
file-backed program text would cause. That is the same inflection as CoW and dynamic
linking — see the process-memory-model bundle.

**Two scheduled revisits**, rather than waiting for a profile to volunteer: **after the
typed shell + coreutils subproject** (a shell spawns per pipeline stage and drives real
filesystem traffic from userspace, unlike init's fixed boot sequence), and **after the
desktop UI MVP** (large binaries, many concurrent instances, fonts and images loaded from
files). At each, re-read the counters from a `test-qemu` boot: if fills have climbed out of
the tens, or image materialisation past a few milliseconds, this stops being deferred.

**Re-measured 2026-08-11**, at the second scheduled revisit — and the first thing it found
is that **the trigger had already fired unobserved**. An adjudicated boot on the tree as it
stood *before* this change performs **2,778 fills**, not 43: the 2026-07-29 figure was taken
when nearly every program was initramfs-resident, and the coreutils/store work of 2026-08-03
moved the services and the coreutils onto ext4 without anyone re-reading the counters. The
scheduled revisit is what caught it, which is the argument for scheduling them.

| | before (2026-08-11) | after |
|---|---|---|
| page-cache fills | 2,778 | 3,021 |
| fill time | 307 ms, 3.8 % of boot | 466 ms, 5.2 % of boot |
| spawns | 105 | 105 |
| image materialise | 616 ms for 12.33 MB, 73 % of spawn | 656 ms for 12.37 MB, 83 % of spawn |
| adjudicated boot | 7.89 s | 8.83 s |

(One run each, so the boot-time delta is indicative rather than a measurement — the fill and
byte counts are exact.) This change moved two servers, five test programs and a 343 KiB font
from the initramfs onto ext4, which is +243 fills and +38 KB materialised.

**Still deferred, and the reason has changed.** Fills are 5 % of boot, so read-ahead is worth
something now rather than nothing — but **image materialisation is 83 % of spawn time and the
larger number by far**, and it is not a read-ahead problem: `sys_spawn` copies the whole ELF
eagerly, so a 12 MB boot pays 656 ms whether or not the pages are ever touched. Demand-paged
program text (the CoW/`MAP_PRIVATE` file mapping in the process-memory-model bundle) subsumes
most of what read-ahead would buy here and is the thing to do first. **New trigger for
read-ahead: after demand-paged program text lands**, when what remains is genuinely fill cost.
**New trigger for that:** it is now the largest single line in the boot profile, so it wants
scheduling rather than a trigger. **The copy also capped an image at 4 MiB less a page** (2026-10-22,
`MAX_IMAGE_BYTES`), one kernel allocation, until the loader came to read the image through its
frames (2026-12-14, Phase 9 Part A.2): an image may now be a memory object's 16 MiB.
The shipped binaries are 176–539 KB.

> **Implemented for Model A** (2026-10-09, Phase 6 Part H.4), on Part H's measurement rather than
> boot's: a copy of a 256 MiB file on the laptop read it a page a command, 65,536 of them. A fault
> now reads up to 31 pages ahead of its own in the same IRP — not resident, inside the file, next on
> the device, within the device's fragment limit — each reserved on the fault's `PendingOperation`
> (`FileObject::begin_fill`), and a write-back writes a run of pages an IRP. Model B still fills a
> page a `ReadRange`, and has no consumer.

**A USB stick is held across all its units while it binds — `TODO(usb-bind-hold-per-unit)`.** The
binding holds the device, as a rescan does, so a unit already published takes submits that queue
rather than start under the binding's commands (2026-10-30). It holds it until every unit is bound,
so a card reader whose later slots are slow (TEST UNIT READY retried for up to five seconds a unit)
keeps its first unit's I/O waiting meanwhile, and a 33rd request is refused `IoError` by the
32-deep queue. A hold per unit, taken once nothing is in flight and let go after the unit is
published, would bound the wait by one unit. QEMU's `usb-storage` has one unit, so no gate shows
it. Trigger: a multi-unit reader on a machine, or a bind that refuses a request.

**A departed USB device keeps its record — `TODO(usb-departed-records)`.** Phase 6 Part A registers
a node and a record for every arrival, and a record's id is its place, which `/dev/registry/<id>`
and `device-mgr`'s `usb-<id>` both index by — so removing one would shift every later id. **Part C
retires a record in place instead** (2026-10-05): it is marked departed, and its paths stop
resolving. **An input node's slot is given back** too, under an epoch, so sixteen bound the devices
attached rather than every device ever attached. What remains is **the table's growth**: every
arrival costs a record per node — two for a keyboard or a mouse, its device and its input node —
at 160 bytes each, in every snapshot after it, and the device manager reads the whole snapshot at
each change. A connector whose contact bounces adds them each time. The maintainer's call
(2026-10-05) was to keep them for the boot. Trigger: the snapshot's size being felt — a machine
whose devices come and go thousands of times in one boot.

**Phase 6 Part D adds a USB disk** (2026-10-06). Its **slot is given back**: one of eight under an
epoch (`xhci::storage::Disks`), as an input node's is, so eight bound the sticks attached at once.
What stays is a record for the disk and one per partition, each with its node, and **each
partition's window** (`io::block::Partition`), a 56-byte allocation leaked when the partition is
published because a SATA disk's partitions live for the boot. A stick with four partitions plugged
in a hundred times holds four hundred of them. Same trigger.

**TCP/IP networking.** The architecture is committed: userspace netstack server, network drivers as Tier 1 or Tier 2 modules, sockets as namespace resources. Implementation is deferred. Trigger: a concrete need (wanting to SSH into the system, wanting to download files, etc.). Implementation is a major effort (~15-50K lines depending on whether smoltcp is ported or a stack is written from scratch); deferring keeps the initial system simple while not foreclosing the work.

**Network booting (PXE) by the kernel.** Limine handles PXE before the kernel runs. The kernel itself doesn't need network for PXE. Network-mounted root filesystems can use the same userspace fs-server architecture as local mounts; this is gated on the netstack being implemented.

**virtio-net.** Phase 8 drives QEMU's default NIC, the e1000e, over the MSI the kernel has
(the maintainer's call, 2026-12-08). QEMU's virtio-pci offers MSI-X or INTx, and a virtio driver
would bring a transport, feature negotiation and virtqueues that serve only other virtio devices,
of which Nitrox drives none. Trigger: a measured need for throughput under QEMU, or a second
virtio device worth driving.

**The e1000 reads its MAC as soon as its reset ends — `TODO(e1000-nvm-load)`.** After `CTRL.RST`
clears, the device loads its NVM into `RAL0`/`RAH0` and more; Linux waits 5 ms for the 8254x and
polls `EECD.AUTO_RD` for the 82574 first. QEMU loads at once, so no gate can tell the difference,
and the driver reads at once: a real part could be declined, as holding no MAC address, or publish
one half-loaded. Trigger: an Intel NIC on real hardware.

**The RTL8411B goes without Linux's microcontroller program — `TODO(rtl8168-mcu-program)`.** Linux
loads 111 words into the MAC's microcontroller for this chip, against a receive unit confused after
the PHY powers down. The clean room's description leaves the words out, as they are code from a GPL
file (decision log, 2026-12-13), and FreeBSD runs the revision without them. The driver never powers
the PHY down. Trigger: receive failing on the laptop after a link change or a power state the PHY
went through; then the maintainer decides, as no clean source of the words is known.

**The RTL8411B's offloads — `TODO(rtl8168-offloads)`.** Receive checksum, VLAN stripping,
transmit checksum and segmentation, and FreeBSD's timer moderation of receive are left off. The
description gives their bits (§ 3.5, § 4, § 6.4). Trigger: a measured need for throughput on the
laptop.

**The RTL8411B has no reset path — `TODO(rtl8168-reset)`.** FreeBSD reinitialises the chip on a
system error and on a transmit watchdog; the driver logs a system error once, drops it from the
mask, and never stops the chip. Trigger: a stall or a system error seen on the laptop.

**Descriptors are handed over in x86_64's order — `TODO(dma-ordering)`.** The e1000's rings, the
RTL8411B's, and AHCI's command issue, order their memory writes before a doorbell, and a done bit's read before
what follows it, by x86_64's total store order alone. xHCI's rings fence theirs, but a CPU's fence
orders what other CPUs see, not the device. A weak-memory target needs an architecture barrier at
each handover. Trigger: the aarch64 port.

### Graphics

**The shape of a window's ports — `TODO(port-shape-rework)`.** A port is a path under the window
that owns it (`ui-composition-model.md` §5a), and that much is settled. Nothing else about it is: naming, whether a port carries a stream or a single message,
what a resolve does when nothing is listening, and whether the compositor is the right server for
a path an application defines.

**Filed because its justification changed underneath it.** §5a was written to describe what
durable window-to-window wiring bound into, and revision 3 cut that wiring. What keeps ports is a
different case the wiring story had been obscuring: **the command line addressing a GUI program** —
sending a file to a running editor, reading a selection out of a browser. That is the
everything-is-a-resource claim applied to windows, and it wants a path, since there is nothing for
`QueryCaps` alone to hand a shell. The pressures are not the same ones §5a was drawn against, so
the design is carried forward as an open question rather than as a decision.

**Milestone 10's details pass (2026-08-30) hands this a name and a type without settling it.** A
window declares *named acceptors* — `open-file` accepts `file` — and a drop is delivered as "this
record, for acceptor `open-file`". A port at `/dev/draw/<N>/ports/in/open-file` would then be a
second *carrier* for the same record to the same handler, rather than a second feature. That
removes the reason this entry was hardest to answer — ports were drawn for a mechanism that was
cut and nothing had needed one since — and leaves the smaller questions: stream versus message,
what a resolve does when nothing is listening, and which server owns a path an application
defines.

The marker sits on the compositor's forwarded-resolve arm, which is where such a path would be
served and where `/dev/draw/<N>/ports/…` is currently declined. Trigger: the first client that
wants to address a window from outside it — most likely a coreutil, which is also the case that
would settle the stream-versus-message question fastest.

**GPU driver and compositor.** Architecture is sketched (GPU driver as Tier 2 LKM, compositor as userspace server, client-side rendering, Wayland-influenced protocol). Specific compositor protocol, 3D acceleration scope, window management model — all deferred. Trigger: when the project wants a GUI. Pre-compositor mode (`/dev/framebuffer` as a kernel resource server) is sufficient for early userspace, debug UI, and kernel panic screens.

**Specific compositor/client protocol.** Deferred along with the compositor itself. Likely Wayland-derived but using the resource-server protocol as the wire format. Decision when compositor work begins.

**3D acceleration, OpenGL/Vulkan equivalents, GPU compute.** All deferred. Initial scope is 2D framebuffer rendering.

~~**Text rendering, fonts**~~ — **decided 2026-08-11: `ab_glyph`, real TrueType, built in M4
Part C** (`display-substrate.md` §6). Userspace takes its first external dependencies:
`ab_glyph` + `ab_glyph_rasterizer` + `owned_ttf_parser` + `ttf-parser` + `core_maths` +
`libm`, all permissive, all verified to build for `x86_64-unknown-nitrox`. The bar every
future one has to clear is in `userspace/CLAUDE.md`.

**An application's surface can cover the bars — `TODO(app-covers-panels)`.** A `popup` is never
held for the manager: it is placed where its creator asks, relative to its parent and negative
offsets included, at any size, and pushed on top of the stack, where the topmost window that takes
focus has the keyboard. A probe (administration Part F.4, 2026-09-29) put an application's popup the
size of the screen at (0,0), above the top bar, holding the keyboard. Nothing refuses a `panel` on
an application's connection either. An application can draw anything, then, including a desktop
dimmed behind something asking for a password — though it cannot read another window's pixels or
take a key typed into another window.

**A popup can now ask to stay inside the work area** (pre-Phase-7 Part F.2): its `CreateWindow`
aux16 word, placement `1` or `2`, and `compositor::placement::place`, applied again whenever the
popup commits a new size. Asking is optional, so this closes nothing by itself. The fix's second
bullet is to require a placement other than `0` of every application, and to bound a popup longer
than the work area, which placement leaves running past the far edge.

**Harmless until something depends on the bars being the system's, and the graphical prompt does**
([`graphical-prompt.md`](../design/graphical-prompt.md) Guarantee 2). **Trigger: building it.** The
fix is the prompt's first piece:
- the manager's surface connection opened through `manage`, so the compositor knows it;
- an application's popup kept inside the work area;
- a panel refused on any other connection.

**A popup does not follow its parent — `TODO(popup-follows-parent)`.** A popup's offset is
resolved against its parent's origin once, when it is created (M6 C1); the compositor stores
absolute origins and nothing re-places a child when its parent moves. So a manager that moves a
window leaves that window's open menus behind.

**The first version of this entry justified that by calling tracking "placement policy", and
that was mostly wrong.** Examined properly (2026-08-20): following off-screen just clips, because
the compositor already clips and never slides; a resize does not move a popup at all, because the
offset is from the parent's *origin*; and "during the drag or at the end" stops being a question
if the rule is simply the invariant `popup.origin == parent.origin + offset`. That is geometry,
not policy.

What is actually true is that the case is **narrow**. A click-initiated drag lands on the parent
and dismisses a menu, so the parent moves only when nothing was open. What is left is movement
with no click on the parent — a keyboard move, tiling, a shell rearranging windows — and there a
shell may well prefer to dismiss menus rather than slide them, which it can do by destroying them.
Only `popup` is affected: a `dialog` is not offset from its parent and is not supposed to follow
one.

The **reachable** consequence of resolving once is a different one, and it is fixed differently:
a popup created before its parent has been placed resolves against the default origin and is
composited detached. Holding a popup whose parent is held — releasing both together, so the offset
resolves against the parent's final origin — closes that without any tracking, and is what M6 C3
will do. Trigger for tracking itself: a shell that moves windows without a click on them *and*
wants open menus to survive it.

~~**`libsurface` allows one window per connection.**~~ — **done 2026-08-20, M6 C3.** `Window`
owned its `Transport`, so a client held one usable window per session while the *protocol* had
no such limit: `Connection::owned` is a list, and a popup may only name a parent its own
connection owns. `Session` owns the transport now and lends windows through `WindowRef`, so a
client can hold a parent and its menu at once.

Found by writing C1's gate probe and having the compositor correctly refuse a popup parented
across connections. Closing it also made the *compositor's* limit real: nothing bounded windows
per connection, because the API was the bound — see `MAX_WINDOWS_PER_CONNECTION`.

**The desktop has no menu — `TODO(desktop-menu)`.** A right press on the wallpaper opens nothing
(pre-Phase-7 Part F, the maintainer's call, 2026-11-16). A desktop's menu holds wallpaper settings
and the desktop's own context, a new file or folder or a terminal opened there, and none of that
exists: the theme file names the wallpaper, and the desktop is not a folder. **Trigger: a wallpaper
setting a person can change, or a desktop that is a folder.** The menu would hang from the
wallpaper's surface, a `panel` the shell owns. With no wallpaper there is no surface to press, so
the shell would open its ground as one.

**A window has no menu — `TODO(window-menu)`.** A right press on a title bar or a task button opens
nothing (Part F, the maintainer's call). Its rows would be what the title bar's buttons already do.
**Trigger: something to do to a window that neither its title bar nor the bottom bar offers.** It
would hang from `title_bar`, through `on_context`, which the toolkit has since F.1.

**Buffers per window are unbounded — `TODO(window-buffer-cap)`.** Nothing limits how many
*distinct* buffer ids one window may attach, so a client may keep inventing them and the
compositor maps each. Pre-existing, and not reachable by a well-behaved client: `libsurface`
attaches exactly the count a client asked for at creation, and `ui-testclient`'s churn proves the
mappings are reclaimed on destroy.

**Updated 2026-08-28 (M9 Part D).** This entry used to say the limit was that "`WindowStack::attach`
refuses a duplicate buffer id and nothing else". It no longer refuses one: re-attaching an id
*replaces* the memory behind it, which is how a client resizes, and only the committed buffer is
refused. That makes the resize path bounded — a window that is maximised and restored a hundred
times still holds its original two ids — and leaves this deferral about the case it was always
really about, a client inventing new ids.

Filed now because M6 C3 changed the arithmetic. The argument for
`MAX_WINDOWS_PER_CONNECTION` was that everything else on this server is bounded — and this is
the exception, now multiplied: 29 sessions (`MAX_WAIT_HANDLES - 3`) × 64 windows = 1,856 windows,
each with an unbounded buffer list, where the old API held it to one window per connection.

The bound is not obviously a count: what matters is mapped *bytes*, and a cap on buffers alone
would still admit a few enormous ones. Trigger: the first untrusted client, or a per-connection
memory budget, whichever comes first — the second is the better answer and the reason not to
guess a number now. Raised by the PR #222 review.

~~**`/dev/desktop` is not bound yet — the `desktop-endpoint` deferral.**~~ M7 Part E's plan has
`desktop-session-mgr` binding the shell's endpoint at `/dev/desktop` in the session namespace,
"exactly as `init` binds the tty server's and `session-mgr` binds `/dev/tty`". The *architectural*
half of that box is built and demonstrated: `desktop-shell` **does not bind its own endpoint**,
holds `BIND_NAMESPACE` to construct application namespaces continuously rather than to register
itself once, and `verify_app_namespace` proves what it does bind. The binding itself is deferred.

**Because nothing resolves it, and this milestone has been caught three times by exactly that
shape.** PR #233's title cap was specified, tested in isolation and unreachable on the real path;
`bind_console` sat unexercised for two parts; the two-client claim would have ridden on a process
that did not exist. An endpoint with no consumer is the same thing again, and building it now
would mean asserting a capability nobody exercises.

It also costs more than it looks: the shell would have to send a `Meta::Ready` back to a
supervisor that is blocked reaping it, so `spawn_leader` would need to wait for a ready before
reaping — a change to the shared session core for a graphical-only need.

**That cost is gone, 2026-08-26, because the binding it belonged to is not the one being built.**
It assumed a *supervisor* binding `/dev/desktop` into the session namespace, which is what
`graphical-session.md` §3 specified. Planning M8 Part F found that binding has no consumer — the
session namespace is the shell's own — while the thing that does need to resolve the path is an
application, whose namespace the shell **constructs**. So the shell binds its endpoint there
directly, no handshake is needed, and `spawn_leader` is untouched. The entry's argument is
unchanged and still decides the case; only one of its two costs turned out to be an artefact of
the wrong mechanism.

Trigger: **the first process that resolves `/dev/desktop`** — an application talking to the shell,
which is Part F's `nxterm` or the ports work in
[`ui-composition-model.md`](../architecture/ui-composition-model.md). At that point the consumer and
the binding land together and each can be checked against the other.

**Resolved 2026-08-26 (M8 Part F), with the consumer in the same commit.** `desktop-shell`
serves `/dev/desktop` and binds it into every **application** namespace it constructs — not into
the session namespace, which is its own and where nothing would resolve it. A `desktop` command
in `/bin` lists, switches and names, and `check-login` types it into a real terminal on a release
image, so the binding is proved reachable from where a caller actually stands.

**Two things this entry did not anticipate.** The `Meta::Ready` cost it named is gone, because
the binding it belonged to is not the one that was built. And a shell **cannot verify a binding
of itself by using it**: a resolve is forwarded to whoever serves the path, so
`verify_app_namespace` asking the kernel to resolve the shell's own endpoint blocked the shell
waiting for its own answer. What it checks is that the bind succeeded; the consumer is what
proves reachability — which is the strongest argument this entry could have had for insisting the
two ship together.

**Trigger fired 2026-08-26, and the resolution was scheduled with its consumer attached.** M7 Part
F's `nxterm` did *not* fire it — a launched terminal resolves `/dev/tty`, `/bin` and `/home`, and
never needs to talk to the shell. Milestone 8's details pass does: desktops give `/dev/desktop`
something to serve (`new`, `current`, `N/info`, `N/windows/`), and the plan puts the binding and
its first consumer — a small `desktop` command — in the **same part** (M8 Part F), precisely so
this entry's own argument is honoured rather than merely cited. If that command slips, the
binding slips with it; a bound endpoint nothing resolves is the shape this entry exists to
refuse.

**`/svc/auth` is reachable by every process — `TODO(svc-auth-ungated)`.** M7 Part C bound
`auth-service` at `/svc/auth` so two supervisors can each hold a session, and bound it into the
**root namespace**, which every process inherits. Until then only `session-mgr` held a channel,
couriered to it by `service-mgr`; now anything can resolve the oracle and attempt a password,
against a `DEFAULT_ITERATIONS` of 4096 that `libcrypto` documents as "modest on purpose … not a
production authenticator". `session-mgr`'s two-second pause after a failure — the only throttle
in the system — is a *session-mgr* policy and does not apply to a caller that skips it.

**It is not the exposure it first looks like, and the reason matters more than the entry.**
`auth-service` resolves `/system/users` from that same root namespace, so the salted verifier
database is *already* readable by anything that could reach the oracle. An online guess is
strictly weaker than the offline attack already available, and both have the same fix: a
supervisor that gets a **constructed** namespace instead of an inherited one. That is the same
work that closed `manage-ungated` in M7 Part E. (This also named `init`'s `/subtreetest` binding
as waiting on the same work; that binding closed with Phase 5 Part C.1's `[[bind]]`, which lets
the boot manifest express a bind but constructs no supervisor's namespace — so this entry's fix
is still open.) The precedent is now concrete: a
*constructed* namespace is what made a capability withholdable.

**Availability is the other half, and it is the nearer one.** `open_auth_session` applies no
per-caller cap and frees a slot only when the peer closes, so any holder of the inherited root
namespace can resolve `/svc/auth` up to `MAX_SESSIONS` (30 since administration Part E.4a, when the
control channel took a slot; 31 before) times and keep them; every later resolve then gets
`WouldBlock`, and the caller's symptom is `session-mgr: /svc/auth resolve FAIL; no session can
authenticate`. Not exploitable today — nothing hostile runs, and `session-mgr` resolves at boot
before `service-mgr` starts anything — but `desktop-session-mgr` resolves *later*, in Part D, so the
window widens exactly when a second supervisor arrives. Same fix as the rest of this entry (PR #235
review, finding 8).

**`/svc/views` sits on the same boundary, and costs more there** (administration Part A,
2026-09-23). `init` binds the view broker at `/svc/views` in the root namespace for `auth-service`'s
reason, and its supervisor channel — `/svc/views/session` — **opens a session for any principal
named**, while `/svc/views/s/<id>` speaks as any open session. Anything holding the root namespace
can therefore act as any account to the broker, where for `/svc/auth` it could only guess
passwords. It is the same trusted set — every holder of the unscoped root is a system service — and
the same fix closes both: supervisors given *constructed* namespaces, so that only the two login
supervisors hold `/svc/views/session` and nothing holds the unscoped `/svc/views`. Sessions are not
on this boundary: their namespaces are built, and bind only `/dev/views` at their own base.

**`/svc/devices` sits on it too, with a cost of its own: class ownership is first-come**
(administration Part B, 2026-09-24; PR #333 review, optional 6). `init` binds the device manager at
`/svc/devices` in the root namespace, and resolving `/svc/devices/<class>` makes the resolver that
class's one owner, handed every device of it with write. Each class is taken at boot by the
service declared to own it: `input` by `input-server`, `block` by the storage service
(administration Part C.5a, 2026-09-25), and `net` by `netstack` (Phase 8 Part B.2, 2026-12-10). So
first-come is met by coming first, and what stays exposed is **the class after its owner exits**:
`input` and `block`'s owners are not restarted, and a process holding the root namespace could take
every disk. `netstack` is restarted by design, so `net` is free between its exit and its restart:
a holder of the root namespace that took it then would leave each restart refused, until the
restarts are spent.
It is the same trusted set and the same fix, a constructed namespace for supervisors and services
with `/svc/devices/block` bound only into the storage service's. Sessions are not on this boundary: their
`/dev/devices` is an info-only endpoint the manager answers nothing but tables on
([`device-manager.md`](../architecture/device-manager.md) §6).

**`/svc/storage` sits on it too** (administration Part C.5c, 2026-09-25). Anything holding the root
namespace can resolve `/svc/storage/admin-endpoint`, and so mount and unmount any filesystem the
service can serve. The view broker's `storage` grant (C.6) decides who reaches one from a view, but
the root namespace reaches it without asking. The same fix closes it: supervisors and services
given constructed namespaces, with `/svc/storage` bound whole only into the view broker's.

**`/svc/auth/admin` sits on it too** (administration Part D.1, 2026-09-25). Resolving it opens an
admin session on `auth-service`, which adds, removes and sets the password of any account. The view
broker is the one client meant to hold one, and it fronts every account operation with its guards
(Part D.3). But the root namespace reaches the session without the broker. So do the broker's own
`/svc/views/policy/<id>` and, since Part D.3, `/svc/views/accounts/<id>`: they act as any open
session's `views` or `accounts` grant without a password (Parts D.2 and D.3). **It adds no
authority**: a root holder can already map `/system/users` writable, since `boot-probe` maps
`/system/rwtest` from the same root. The fix is the same: constructed namespaces, with `/svc/auth`
bound whole only into the broker's and the two login supervisors'.

**A throttle in `auth-service` is not the answer, and was rejected on inspection.** It serves
its clients from one loop with a wait set; sleeping to slow an attacker would stall every other
supervisor's login, which is the shape of the `TODO(tty-output-queue)` bug. Doing it properly
needs a timer queue and per-session deferral, which is disproportionate to a hobby OS whose
network reaches nothing but its stack.

**`netstack` parses frames off the wire and holds the root namespace** (Phase 8 Part B.2,
2026-12-10), so a remote peer now reaches a process that reaches everything above. It reaches no
further than smoltcp's parsers and the server's own library, neither of which has `unsafe`: a
crafted frame can make it panic or hang, which its restart covers, not run code, short of a
memory-safety bug beneath them. Judged not yet the remote attack surface this waits for (the
maintainer's call, 2026-12-10). Trigger: a constructed namespace for supervisors, or Phase 8 Part
C, when a socket lets a remote peer reach past smoltcp's parsers into the server's own protocol.

**A supervisor cannot tell its children's exits apart — `TODO(child-exit-attribution)`.**
`KIND_CHILD_EXITED` carries the child's **pid** (body bytes 0–3), and until 2026-12-04 nothing in
the system mapped a process **handle** back to a pid: `sys_process_spawn` returned a handle without
`INSPECT`, `HandleInfo` carried no pid, there is no pid syscall, and `/proc` exposes exactly
`self/status` (the caller's *own* pid) and `sched/stats`. **Since Phase 7 Part D.6 a spawn's handle
states its child's pid** (`HandleInfo.id`, libos's `Process::pid`), which `std::process` pairs its
children's exits by; the supervisors below were built before it, and do not. `KIND_PEER_CLOSED` is declared in both ABIs but **never emitted**, so a control
channel's death is not a notification either.

So a supervisor with two children learns *that* one exited and never *which*. Both supervisors
already assume their way past it: `init`'s `reap_loop` attributes the first `ChildExited` to its
primary child while `parent_h != 0`, without comparing the pid — and init has six or more children
(fs-server, profile-server, compositor, input-server, tty-server, service-mgr) — and `service-mgr`'s `supervise` does the same for its single service. Neither has been
bitten because in both cases only one child is *expected* to exit, which makes this a latent bug
rather than a live one.

**It bit the moment a supervisor gained a second child that exits**, which is exactly what a
declared `boot-probe` is ([`test-path-retrofit.md`](../planning/test-path-retrofit.md) Part A):
the probe exiting was read as the supervised service exiting, closing its handle and firing its
restart policy while the service was still alive. Found on contact 2026-08-21, and demonstrable:
with the pid-blind rule in place the guest prints `'heartbeat' exited code=0` and
`restarting 'heartbeat' (attempt 1 of 3)` for a service that never stopped.

**Reproduce it under `cargo xtask check-terminal`, not `test-qemu`.** Part B made `boot-probe`
the verdict-writer, so under `test-qemu` its last act terminates the machine and `service-mgr`
never sees it exit — there is nothing to misattribute there any more. `check-terminal` boots the
same image without the `isa-debug-exit` device, so the probe runs past the verdict to `exit(0)`
and the bug is visible again. `check_service_attribution` lives on that gate for the same
reason.

**`service-mgr` no longer depends on this, and does not use the pid.** It watches each child's
**control channel** instead: the child's end is destroyed when it exits, the kernel nulls the
survivor's peer pointer and signals it (`sched::ipc_endpoint_closing` → `signal_ipc_endpoint`,
the same wake path `sys_wait` uses), so the control handles sit in the wait set and a
`sys_channel_recv` on the one that woke answers `PeerClosed` (`-13`) rather than `WouldBlock`
(`-11`). A handle cannot be recycled under its holder, so *which* endpoint
closed is never ambiguous — and it needed **no kernel change**: `KIND_PEER_CLOSED` is still
unemitted, and the mechanism turned out not to need it.

**It is exact given a contract the manager cannot verify**: a declared service must hold its
control endpoint until it exits. What the manager observes is the endpoint closing; that is the
child exiting only because nothing else closes it. A service that closes it early is reported
dead while it runs, and under `policy = "always"` gets a second live copy — found that way in
`boot-probe`, which closed the handle as its second instruction (PR #226 review, finding 1). The
contract is now stated in `docs/spec/service-toml-schema.md` under the `control` handle.

**What is still deferred is the exit *code*.** It arrives on `KIND_CHILD_EXITED` beside a pid
`service-mgr` does not match, so it pairs codes with dead services in arrival order. With one
exit per wake — every case the system produces today — that is right; with two in the same wake
the codes can swap, which matters only to `on-failure` (`never` and `always` do not read the
code). A service found dead with no code queued is treated as a failure, since a crash that
outruns its notification is the case worth restarting.

**`libsession::run_leader` gives up on a leader after `LEADER_STOP_NS`**, on a shutdown and when
its setup message fails, and returns with that leader's `ChildExited` still to come. The next
`run_leader` takes the first it sees as its own, so a leader that outlasts its five seconds ends
the next session under a running shell. Reachable only by a leader that ignores both a terminate
and its closed setup channel, which neither `nxsh` nor `desktop-shell` does. A life channel, as
the broker and `service-mgr` hold, would attribute it.

**The view broker lives with the same residual** (administration Part A.3, 2026-09-23), and it
matters a little more there: its programs belong to different sessions, and each code goes to a
different `with`, so a swap would tell one person their elevated command failed when someone else's
did. It does what `service-mgr` does — a *life channel* per program, a handle moved to the program
at spawn that it never learns of, whose close says exactly *which* program exited — and pairs codes
in arrival order. The maintainer took that over closing this entry now (2026-09-23), since two of
the broker's programs exiting in one wake is rare and closing it needs the ABI.

**A close can come before its code, and not only after a crash** (found 2026-09-25,
administration C.7). Since 2026-07-31, `sys_process_exit` closes the exiting process's handle
table in syscall context, before `exit_process` queues `ChildExited`, so that a peer sees
`PeerClosed` promptly. On another CPU, a supervisor can therefore see the channel closed while the
code is still to come.
- **The view broker assumed the opposite.** It queued a closed life again on every wake until the
  code came. A copy left behind took the next program's code and matched nothing, and that
  program's life then never paired. The broker ran out of memory: 3 `test-qemu --kvm` boots in
  19. It now queues a closed life once and stops waiting on it until its code arrives
  (`view_broker::exits`).
- **`service-mgr` reaped such a death with no code**: a normal exit treated as a failure, and
  its code reported a wake later as an unsupervised child's. `check-terminal`, which asserts
  `'boot-probe' exited code=0`, failed that way in 3 runs of 9, under TCG and KVM. A wake that
  finds more deaths than codes now waits for the rest on the notification channel, up to
  `CODE_GRACE_NS`.

**`init` is untouched and still has the original bug**: `reap_loop` attributes the first
`ChildExited` to its primary child without comparing the pid. Its children do not all have control
channels, so `service-mgr`'s fix does not carry over.

**The trigger named Part C has arrived, and the bug is newly *reachable* in a test image.** Part
C2 made `init::supervise` unconditional, so `reap_loop` now runs with `parent_h = service_mgr_h`
where the `selftest` path used to pass `0` — the branch could not fire at all before. It stays
latent because init's remaining children are the servers it binds, none of which is expected to
exit; the graphical clients and the demo chain are `service-mgr`'s children now, not init's (this
entry said "plus the selftest demos" until 2026-08-24). Closing it needs one of the three shapes
above, all of which touch the ABI or the notification path.

The candidate fixes for the code were: **report the pid at spawn**; **emit `KIND_PEER_CLOSED`** with
the exit status folded in; or **carry the parent's handle** on `KIND_CHILD_EXITED` beside the pid.
**The first is built** (2026-12-04, Phase 7 Part D.6, for `std::process`): a spawn's handle has
`INSPECT`, and its stat's `id` is the pid. **What is left is the supervisors'**: `service-mgr` and
the view broker pairing each code with its child by pid, and `init` keeping its children's handles
to compare the pid, which costs it each child's address space while it holds the handle.

**`sys_process_spawn` drops syscaps the parent lacks, silently — `TODO(spawn-syscap-attenuation)`.**
The kernel computes `child = parent & requested` (`kernel/src/syscall/table.rs`), which is the
right rule and the wrong *report*: a spawn asking for more than the parent holds succeeds, and
neither the kernel nor the parent learns which bits went missing. The child then fails at the
point it first tries to use one, somewhere else entirely.

Nothing is broken by it today — `service-mgr` holds `BIND_NAMESPACE` and the only declaration
asking for a capability asks for that one. It became reachable when `syscaps` became declaration
data (retrofit Part C2): before that, every grant was a `SpawnArgs` literal written next to the
spawn, and now it is a name in a file.

**A supervisor cannot check it either.** Nothing reports a process its own capability set —
`/proc/self/status` carries pid, tid and memory, not syscaps — so `service-mgr` cannot verify a
declaration's subset without hardcoding a second copy of what `init` granted it.
`service-manager.md` claimed a parse-time subset check for exactly this reason, and there has never
been one.

Shapes, none chosen: **report the drop** (spawn returns the granted set, or logs the difference),
**refuse the spawn** on any requested bit the parent lacks (a stronger contract, and the one the
schema used to describe), or **expose a process's own syscaps** so a supervisor can check before
asking. Trigger: the first declaration wanting a capability `service-mgr` does not hold — a
device manager with `LOAD_MODULE` is the obvious one.

**An intermittent `#DF`, cause unestablished — `TODO(unexplained-df)`.** A double fault with a
kernel `rip` (`0xffffffff8001e000`), a **user** `rsp`, and the stack pointer reported "not
scannable" — the shape of a fault taken where no fault can be delivered.

**Not new, and previously untracked.** The 2026-05-29 decision log named a residual it believed
was the cause — *"an AP mutating the shared kernel-vmap page tables for its own kstacks leaves
other cores' cached paging structures stale, so init's `RSP0` push faults → `#DF`"* — put the rate
at ~15 % under KVM boot-looping after two partial fixes, and said closing it was the next step. It
never got an open-item entry, so nothing has tracked it for three months; this entry is that.

**That attribution does not survive re-checking, and this entry asserted it before checking.**
The first draft said `KernelStack::new` needs a TLB shootdown because `drop` has one. It does not:
`kstack.rs` argues, beside the install, that adding a mapping needs no cross-CPU invalidation on
x86 — the VA is fresh, or was shot down when its last stack dropped, so no CPU holds a cached
translation for it, stale or otherwise. The premise holds: `kvmap` gives a range's VA back **only
after its shootdown** (before 2026-10-28 it never reclaimed VA at all). x86 does not cache
not-present translations, so there is nothing to invalidate. Linux does
the same. So the install path is **ruled out**, and the earlier draft of this entry — plus a
`TODO` marker placed on that loop — was wrong twice over: wrong about the mechanism, and written
without reading the argument next to it.

**Still live under TCG, and invisible to CI — which is the part that matters.** Measured
2026-08-24:

| Configuration | Boots | `#DF` |
|---|---|---|
| Local, **TCG** (no `--kvm`) | 14 | **2** (~14 %) |
| Local, **KVM** (`--kvm`) | 6 | 0 |
| **CI**, KVM (40 workflow runs) | 83 | 0 |

So the gates cannot see it: every CI job passes `--kvm`, and 83 consecutive clean boots read as
"fine". What it degrades is **local development**, because `cargo xtask check-terminal` with no
flag is TCG — the default a session runs. A one-in-seven red on a gate that is green in CI is
also the most expensive kind of flake to diagnose, since the obvious first move is to re-run and
watch it pass.

The 2026-05-29 figure of ~15 % was attributed to KVM boot-looping. Either the two partial fixes
closed the KVM-visible path and left the TCG one, or that attribution was imprecise; six local
KVM boots is too small a sample to say which, and the CI evidence only bounds it low.

Both failures are the same fault: `#DF`, kernel `rip 0xffffffff8001e000`, a **user** `rsp`, and
the stack pointer reported "not scannable" — the shape of a fault taken where no fault can be
delivered. One landed during the demo chain's rename/move stage, the other after the terminal
interaction. An initial reading of 8 clean runs suggested the rate had dropped far below 15 %;
two more failures said otherwise, and the smaller sample was the wrong one to believe.

**It is not caused by the retrofit** — the plan changed which *process* runs these tests, not the
kernel — but the retrofit is why it is being seen: more of the gate set now boots the same image
through the same paths, so a 15 % fault has more chances to show.

**One window found and closed, and it was not enough.** The `sysretq` exit stub restored the
user `RSP` (`pop rsp`) two instructions before leaving ring 0 **without re-masking interrupts**.
An interrupt arriving there takes no privilege change, so the CPU pushes its frame onto the
*user* stack; under SMAP that push faults, and delivering that fault on the same stack is a
`#DF`. A `cli` before `pop rsp` closes it.

*(This paragraph originally continued "the syscall body runs with `IF` set — a blocked syscall
resumes that way". **Both halves were wrong**, and the second is what sent the next pass looking
in the wrong place: `switch_into` captures a thread's `IF` before the `SCHED` acquire, which
SFMASK has already made false, so a resuming syscall returns masked. What actually left `IF` set
is below.)*

**Proven by widening the window rather than waiting for the flake**: 256 `pause` instructions
between `pop rsp` and `sysretq` turn a ~14 % intermittent into a deterministic `#DF` on the next
boot; the same widened window with `cli` in front of it boots clean. That is a positive control
for the mechanism *and* for the fix, and it took two runs instead of dozens.

**The entry side already knew about this shape.** `idt.rs` puts NMI on IST2 because
"`syscall_entry` has a two-instruction window after `swapgs` where RSP is still the *user* stack",
and describes the same `#PF`-then-`#DF` chain. The hazard was understood on entry — where SFMASK
masks `IF` and IST2 covers NMI — and missed on exit, where neither applied.

**Whether it fully fixed the fault is still open, and the numbers are why.** After the `cli`:
**1 failure in 49 boots (~2 %)**, against **2 in 14 (~14 %)** before — a ~7× reduction, and the
one post-fix failure has not recurred in the 45 boots since. Fisher's exact on 2/14 vs 1/49 gives
p ≈ 0.09: suggestive, not conclusive, and *not* a demonstration that the fault is gone.

The single post-fix failure cannot be decoded retroactively — its build's `LSTAR` was not
recorded, which is exactly the gap the dump now closes. If it was `syscall_entry + 0x5C` in that
build's layout it lands on `pop rsp` (one byte later, with the `cli` in front), which interrupts
cannot reach; if the base had shifted it is something else entirely. The next occurrence will say.

**A methodological correction, and then a correction to the correction.** The `rip` was first
read as the faulting instruction, then dismissed — for `#DF` the pushed instruction pointer is
architecturally **undefined**, and this one was identical across rebuilds while decoding to a
different symbol in each, which looked like the tell.

**Dismissing it was the bigger mistake.** QEMU pushed a meaningful `rip` here; the reason it
"decoded to a different symbol" is that it was being compared against the *wrong build's* symbol
table. Read against the failing build's `IA32_LSTAR` — `0xffffffff8001dfa4` — the value
`0xffffffff8001e000` is `syscall_entry + 0x5C`, which in that layout is exactly the `sysretq`
instruction. The clue had been pointing at the answer the whole time.

So the dump now prints **`LSTAR` alongside `CR2` for vector 8**, and `rip - lstar` decodes itself.
The address is otherwise unrecoverable: every rebuild moves it, and the failing kernel is gone by
the time anyone reads the transcript. `CR2` is still worth having — it holds the address the
first fault could not translate — but for this fault the offset is the field that talks.

**Hypotheses closed with evidence, so they are not re-run.** *SFMASK not masking `IF` on some
CPU* — a runtime probe on every ring-3 descent read `sfmask = 0x40600` (IF | DF | AC): armed
correctly, and armed on APs as well as the BSP. *`enter_user`* — builds its `iretq` frame on the
kernel stack and never loads a user `RSP` in ring 0. *The kstack install path* — ruled out above.

**A dead end worth not repeating: raising the timer rate is not an accelerator.** At 20× (`TICK_NS`
500 µs) five runs were clean; at 100× (100 µs) three of six failed — but with *different*
signatures each time, a `#PF` with `cr2 = 0x10` and a `vector 0x46` with `rsp = 0`, neither
matching the fault being hunted. It manufactures its own faults rather than accelerating the one
you want, and "the probe increased failures" is not the same as "the probe increased failures of
the kind I am hunting".

**The source of the enabled `IF` — found, and it is `tlb::shootdown`.** The `cli` closed the
window; it did not answer *why interrupts were on at a syscall's exit at all*, and that question
turned out to have a specific answer. `shootdown` **enables interrupts itself** and must: it
spins waiting for peer CPUs to acknowledge an IPI, and an `IF`-masked spinner cannot service the
shootdown IPI a peer is simultaneously sending it — mask both sides and they deadlock. Having
enabled them, it restored the state it captured on the way in:

```rust
let prev_if = Cpu::interrupts_enabled();     // false — SFMASK masked IF at syscall entry
unsafe { Cpu::interrupts_enable() };          // required, per above
{ let _guard = LOCK.lock(); /* IPIs; spin for ACKs */ }
unsafe { Cpu::interrupts_restore(prev_if) };  // prev_if == false …
```

…and `interrupts_restore` was `if prev { sti }`, with an `else` arm that was a **no-op**,
commented *"leave IF clear — it already is"*. That comment held for every caller that had reached
it through `interrupts_disable`. It was false for the one caller that had enabled `IF` itself. So
the restore did nothing, and **the entire tail of every SMP `sys_memory_unmap` after the shootdown
ran with interrupts unexpectedly enabled** — through the syscall's return, and out through the
`sysretq` stub's ring-0-on-user-stack window.

**Measured before assuming.** A counter at syscall entry and exit over one boot: of **60,000**
syscalls, **647 returned with `IF` set — and all 647 were `SYS_MEMORY_UNMAP`**. Entry was `IF=0`
on all 60,000, which rules out the entry path and pins the leak to the body. This is a far wider
exposure than the two instructions the `cli` covered, and it is consistent with the `cli` moving
the rate to ~2 % rather than to zero.

**The fix is to delete the precondition, not to patch the caller.** `interrupts_restore` is now
unconditional — `if prev { sti } else { cli }` — so it does what its name says regardless of how
the caller got there. Patching `tlb.rs` alone would have left the same trap armed for the next
caller that enables interrupts on its own; the other four call sites all happen to satisfy the
old precondition, which is precisely why it survived unnoticed.

**A `debug_assert` at syscall exit keeps it closed**, and both polarities were demonstrated
rather than assumed: it fires within two `test-qemu` boots on the unfixed tree, and holds across
8/8 with the fix. (Its first run was silent, because `shootdown` has a fast path that returns
early when no other CPU is online; a forced `interrupts_enable` before the assert confirmed the
instrument worked before that silence was believed.)

Trigger: the entry stays open until a TCG sample large enough to distinguish the post-fix rate
from the ~2 % residual comes back clean. Reproduce with `cargo xtask check-terminal` **without**
`--kvm`, several times.

**A per-backend output queue in the tty server — `TODO(tty-output-queue)`.** `Tty::Output` is
sent with `SENDMODE_BLOCK`, so a terminal emulator that stops draining stalls **the whole
server** — one blocked send holds its single serve loop, so `session-mgr`'s login terminal and
the serial console shell stall with it, not just the wedged emulator's own terminals. (This
entry said "every terminal it serves", which reads as per-backend; it is per-server — PR #194
review.) It is a stall and not a deadlock: the chain is tty-server → emulator → compositor, the
compositor depends on nothing in the tty path, and the emulator's own send back is `NOBLOCK`.

**The input direction is still the un-made half of the same trade.** `Backend::typed` is
`NOBLOCK`, so on a full ring `nxterm` logs a line and drops the keystrokes — `take_outbox` has
already emptied them. It needs the ring's eight messages to back up, so it is far harder to
reach than the output side was, but it is the same silent loss and the queue should cover both
directions. The alternative it replaced was worse and is why this is not simply
left alone: a `NOBLOCK` send onto a full ring **silently discards a program's output** — no
error reaches anyone, the shell believes it printed, and the user sees a line with a hole in
it. `check-terminal` found it as an intermittently-missing character, which is exactly how it
would present in use. The answer that costs neither is a per-backend queue the serve loop
drains alongside everything else. Trigger: a second terminal emulator, or the first time a
stalled client is observed to affect another. Landed 2026-08-13 with M5 Part C
(`userspace/tty-server/src/main.rs`).

**`/dev/tty` inside a graphical application — `TODO(gui-dev-tty)`. The naming question is
ANSWERED 2026-08-25 (M7 Part F); what is left is one attenuation, and it keeps the marker.**
The original question — which of three shapes gives a terminal emulator a `/dev/tty` that means
*its own window* — dissolved rather than resolved. All three shapes assumed `/dev/tty` names a
terminal; it names the tty **server**, which mints them. Application namespaces bind it
uniformly, `nxterm` mints a terminal and attaches its own window as the backend, and `nxsh`
receives that terminal **as a handle** — so two terminals never contend, and no per-application
binding or named terminal group is needed. See
[`graphical-session.md`](../architecture/graphical-session.md) §6.1.

**What remains is the sharp edge below**, unchanged by that answer and now reachable, because
`desktop-shell` launches real applications into namespaces that bind `/dev/tty`: M5 Part C hands `nxterm`'s shell its terminal as a
*handle* at spawn, the way `libstream` already passes streams. A `/dev/tty` resolved inside that
window instead reaches the session's console.

**What changed:** M7 Part D built `desktop-session-mgr`, so the graphical session namespace this
entry was waiting on now exists — and it binds `/dev/tty`, because
`libsession::build_namespace` binds it for both columns whenever a tty endpoint was handed
down.

**The sharp edge, which Part D's own reasoning did not cover.** That session deliberately has
**no `/dev/console`** (governing decision 3), on the argument that "a binding a session holds is
authority it has, and the console is shared with the serial column, which is the recovery path".
That argument applies to `/dev/tty` just as well and was not applied to it: a tty minted through
the tty server sits on the **console backend**, and `drive` hands each completed line to the
first tty on that backend with an outstanding read. So a graphical-session program that called
`Tty::ReadLine` could take a line the serial column's `nxsh` was waiting for — against the
recovery path the console argument is about, and the exact failure the tty server records
("a permanent read here swallowed their keystrokes, and the interactive login test timed out on
a password prompt that never saw its input"). Withholding the console and not the tty was an
incomplete application of the rule rather than a decision (PR #236 review, finding 3).

**Still inert, which is why this is a record and not a fix.** `desktop-shell` never resolves
`/dev/tty`, and it is the only thing in a graphical session. Fixing it in the tty server would
be wrong for the reason this entry always gave — it is a property of how applications get their
namespaces — and the shape belongs to the part that builds them.

**No longer inert, and that is what changed on 2026-08-25.** The sentence above said
"`desktop-shell` never resolves `/dev/tty`, and it is the only thing in a graphical session".
Part F ended that: the applications modal launches `nxterm` into a namespace binding
`/dev/tty`, so a program in a graphical session can now mint a terminal. Nothing *misuses* it —
`nxterm` attaches a backend, which is the whole point of the mechanism — but the gap between
"nothing does this" and "nothing can" is the gap this entry is about.

Trigger now: **the first application in a graphical session that is not a terminal emulator**,
or any second consumer of `/dev/tty` there. The fix is a mint-only `/dev/tty` — an attenuated
endpoint, or a tty-server op that refuses a console-backed open — and it is a capability
mechanism, which is why it is not an edit to `build_app_namespace`. Withholding the binding
instead is not available: minting is how `nxterm` gets its terminal at all.

**Concurrent serial and graphical sessions — ~~deferred~~ ANSWERED 2026-08-21: two independent
sessions.** `session-and-auth.md` deferred "one console, one session at a time"; two supervisors
able to authenticate independently fired it, and Milestone 7's details pass settled it.
`session-mgr` and `desktop-session-mgr` each authenticate and run a session, unaware of each
other — so serial staying available while a graphical session runs is governing decision 3
holding by construction rather than by care. Nothing `logind`-shaped is needed, and nothing built
for two sessions forecloses one later. See
[`graphical-session.md`](../architecture/graphical-session.md) §6.2 for the costs accepted.

**A key held across a focus change is never released — `TODO(focus-change-key-balance)`.** A
press goes to whoever is focused; if focus moves before the release, that release goes to a
different window or to none, and the first is left believing the key is still down. Reachable
since M8 Part A made a desktop switch move focus, and reached routinely by M8 Part B's own
chords: `Super+F1` delivers `meta_l` down to the focused window, empties the current desktop, and
`meta_l` up then arrives with no focus candidate at all.

**Harmless today, and the reason is specific rather than lucky.** `KeyEvent` carries `modifiers`
on **every** record, so no client accumulates held-modifier state of its own — a window that
believes `Super` is down learns otherwise from the next keystroke it receives. It bites the first
time something reads key state rather than per-event modifiers: a game, a chorded shortcut inside
an application, or anything that draws a caret differently while a key is held.

**Named rather than fixed because the answer is a policy question, not an edit.** The compositor
could synthesise a release to the departing window, as it now does for a pointer grab broken by a
window leaving the screen (PR #240 review) — the shapes are identical. But a pointer grab is a
sequence the compositor *granted*, while keyboard focus is a property it merely reports, and
synthesising releases for every key held across every focus change is a larger claim about what
focus means. Trigger: the first client that tracks held keys, or M9's decorations, where a drag
that starts on a title bar will raise the same question for the keyboard. Identified in PR #241
review, answer 4.

~~**Antialiasing is deferred, and it is a `libdraw` item rather than a font one.**~~
**Resolved 2026-08-12, in M5 Part A.** `libdraw` composited opaque XRGB8888 and could not
blend, so glyph coverage was thresholded to 1 bit while the rasterizer produced 8. It blends
now — `Rgb::blend` and `Framebuffer::blend_pixel` — and `Font::draw_str` passes coverage
straight through.

**The trigger fired on its second clause**, "text that looks bad enough to prompt one": a
terminal is entirely text, so M5 is where one-bit coverage stops being tolerable. The first
clause was circular in hindsight ("trigger: `libdraw` growing an alpha-blend path" is the work,
not a reason to do it), which is worth noticing in a file whose value is its triggers.

**The threshold was deleted rather than kept as a fallback**, which the entry, the plan and
`display-substrate.md` §6 all said it would be. A fallback is for a caller that cannot take the
good path; thresholding is not that, it is only worse output. The one caller that could
genuinely want it is a surface that cannot be read back — and such a surface cannot blend
*anything*, so that is a `Framebuffer` capability question rather than a second glyph loop kept
alive against a case nothing has.

**No alpha channel was added**, and that is the shape worth recording: coverage is an argument
to a blend, not a fourth byte in a pixel. Surfaces stay opaque and `compose` stays a copy. What
made the threshold necessary was the absence of the *operation*, not of a channel.

**One was added 2026-09-03** (M13 Part B), and the distinction above is what kept it small.
`PixelFormat::ARGB8888` is opt-in: a *client surface* can carry opacity across a process boundary,
because that is the one place the information cannot be recomputed at the point of use. Glyph
coverage still is recomputed, so text stores nothing and this entry's reasoning stands where it
was aimed. The default stays `XRGB8888` and for it `compose` is still a row copy — which matters
more after Part A than before, since making that copy the fast path is what Part A bought.

**Input methods and accessibility** remain deferred, and accessibility is a **gap rather than
an oversight** — no accessible tree, no screen-reader surface, and retrofitting one is
substantially harder than designing it in (`widget-toolkit.md` §11). Trigger: neither has one
yet; both want a deliberate discussion the way the rasterizer got.

~~**Input: key repeat.**~~ **Decided 2026-08-10: generated compositor-side, built in M4
Part C.** Held keys do not repeat. The record format reserves `value == 2` for it
(`docs/architecture/input-subsystem.md` §3), so no wire change is needed.

**Two corrections to this entry.** It said repeat "wants a timer in `libinput`" — it does
not: `libinput` is pure and has no syscalls, so a timer cannot live there. The compositor
generates repeats, because it knows which window has focus and so can stop them when focus
moves, with no client involvement. The alternative is Wayland's — send clients a repeat
*rate* and let each run its own timer — which is better when clients disagree about what
should repeat, a distinction nothing here makes yet, and costs every client a timer and a
state machine. See [`widget-toolkit.md`](../architecture/widget-toolkit.md) §9.2.

And the trigger said "the first text field — M4's toolkit". **It named the right milestone
and the wrong widget.** M4 has no text field — M5's terminal grid is a custom-drawn widget by
the plan's own decision, so a generic text area would have no user — but holding a key in
that grid must still repeat. A trigger naming the *artifact* expected to embody a need rather
than the need itself reads as un-fired exactly when it has fired. Raised 2026-08-06.

**Input: USB HID, hotplug, multitouch slots, gesture recognition.** None exists; M3 builds
PS/2 only. All of them land in the `input-server` or `libinput` rather than the kernel, which
is the point of the arrangement (`docs/architecture/input-subsystem.md` §1) — so none requires a
kernel change when it arrives. Trigger: hardware, or a laptop touchpad. Multitouch
additionally needs slot semantics on top of `SYN` grouping, as evdev did. Raised 2026-08-06.

> **USB HID and hotplug are scheduled, and not where this said** (2026-10-01, Phase 6's scoping).
> The USB stack is a Tier 1 kernel driver, so a userspace HID parser would need a second record
> format between the kernel and `input-server`. The maintainer's call: **boot protocol, decoded in
> the kernel** into the same `InputEvent` records the PS/2 driver emits, as PS/2 decodes scancodes
> there (Phase 6 Parts B and C). **HID report descriptors** stay deferred, until a device needs one
> — a tablet, extra keys. Multitouch and gestures stay deferred with them.
>
> **Narrowed twice** (Phase 6 Parts B.3 and B.7): a mouse's report descriptor is read for its wheel,
> and since 2026-10-13 a keyboard's for its keys — a Corsair K70 answers boot protocol and sends its
> NKRO bitmap regardless. A tablet's, media keys and extra keys stay deferred.

**Input: `EV_ABS` device-space → screen-space mapping.** Absolute coordinates are meaningless
without knowing the device's resolution and the screen's, and nothing decides who maps them.
Not needed until a touchscreen or a tablet. Raised 2026-08-06.

> **A USB tablet was considered for Phase 6 and deferred** (2026-10-01). QEMU's `usb-tablet` would
> end the `--grab` dance — the guest's pointer would follow the host's — but it needs HID report
> descriptors and this mapping, so it is its own work.

**~~Input: who owns accumulated pointer position.~~ Decided 2026-08-10 — the compositor
owns it.** The `input-server` sees every device; the compositor owns the screen. What settled
it was not a second pointing device but the *clamp*: a position is only meaningful bounded by
a screen, and `input-server` has no screen and no reason to acquire one. M3 Part C3 put the
accumulation in `compositor::input::InputRouter`, which clamps against the framebuffer
geometry the compositor acquired; `libinput` emits deltas only and says so. **A second
pointing device does not reopen this** — it merges into the same stream and moves the same
cursor. What is still open is what a second *screen* means, which is a different question.
Raised 2026-08-06, decided by PR #180.

~~**Back-pressure for compositor→client messages.**~~ **Decided 2026-08-10 (M3 Part D3):
a bounded per-session outbox in the compositor, with motion coalescing.**

Of the three candidates filed, the second was taken — *a per-session outbound queue with a
bound and a policy for overrunning it* — and the two rejected are worth recording. Blocking
the compositor lets one slow client stall every other window, which is the same objection as
before and did not get weaker. Disconnecting the client turns an infinite hang into a
definite error, but it kills a client whose ring was only transiently full, and with input
arriving continuously "transiently full" is the ordinary state of a client rendering a frame.

What changed the answer was **what a real second client did**, which is exactly what the
deferral was waiting for. Part D2's gate lost a keystroke behind twelve cursor movements:
input is a *stream* and a `Release` is not, so on a shared ring the cheap message reliably
evicts the expensive one. That reframes the problem — it was never about depth. No depth is
enough against a stream, it only moves the threshold, and a rarer permanent hang is worse to
diagnose than a reproducible one.

The shape:

- **Every unsolicited message goes through `compositor::outbox`**, releases included, so
  ordering is preserved and a refusal parks the message at the head of the queue instead of
  dropping it. `NOBLOCK`-and-forget is gone.
- **At most one motion per window is queued.** A newer motion removes the older and takes its
  place at the *back*, so a motion that happened after a keystroke is still delivered after
  it. This is what X11 and Wayland do, and it works for the same reason: a motion record
  carries an absolute window-local position, so the newest says everything the older ones did.
- **The queue is flushed every loop iteration**, head-of-line, stopping at the first refusal,
  and the compositor **wakes itself** to retry. A channel endpoint signals only when it has
  something to *read*, so a client draining its ring does not wake the compositor at all —
  a parked message with no wakeup is not "a latency bound, not a loss", it is a permanent
  hang on the one message whose loss is unrecoverable, and a *silent* one where the code it
  replaced at least logged the drop. While anything is parked the serve loop waits on a
  10 ms deadline instead of forever; with every outbox empty the wait is still infinite, so
  an idle compositor does not poll (PR #181 review, finding 1).
- **The ring is 16, not 4** — which is 4× the old threshold and *not* a different kind of
  bound. Coalescing bounds the outbox, not the ring: two motions collapse only while both are
  queued, and a compositor flushing every iteration sends each as its own message. What
  removes the cliff is the retry; the depth only decides how long a stalled client goes before
  its motion starts coalescing (PR #181 review, finding 4). The old value was never chosen —
  a literal copied into every resource server in the tree, and a quarter of the kernel's own
  `IPC_DEFAULT_QUEUE_DEPTH`. Sixteen costs 128 KiB of kernel memory per session, since a slot
  is a whole 4 KiB `IpcMsg` whatever the payload.

**Still open, and smaller than it was:** the Surface protocol has **no loss marker**. If a
session's outbox overflows — which needs a client stalled long enough to accumulate 32
*discrete* events, since motion no longer accumulates — the compositor discards the oldest
and logs it, and the client is never told. `libui` already has `WindowEvent::Dropped` for its
own queue overflowing, so the client-side vocabulary exists; what is missing is a wire record.
Trigger: the first observed outbox overflow that is not a deliberately wedged test client, or
the toolkit (M4) needing to resynchronise held-key state after one. Raised 2026-08-10.

**The `4` in the other resource servers** (`auth-service` and `fs-server-ext4`) is left
alone deliberately: those channels carry request/reply traffic, where the sender is waiting for
an answer and cannot outrun the receiver. They are undersized rather than wrong. Trigger: any of
them growing a server-initiated push stream.

**`input-server` left that list on 2026-08-26, by the trigger this entry named.** Its consumer
channels *are* a server-initiated push stream — that was true when this was written and the
entry did not notice — and they are **16** now (`CONSUMER_QUEUE_DEPTH`); only its control
channel, which is request/reply, is still 4. The depth is not what made input safe, and the
distinction matters for anyone reading this to size a channel: **motion is deferred rather than
dropped**, so the cursor is correct at any depth, and the sixteen buys the *other* half — a key
or a button in an overflowing batch is unrecoverable, and at 4 a real click went missing under a
full-screen repaint. See `rsproto-input-ops.md` § Loss and the decision log for that day.

~~**`KeyEvent` and `PointerEvent` do not say which window they are for.**~~ — **done 2026-08-20,
M6 C3.** Both records carry a `window` at offset 0, as `Release`, `FocusEvent` and `Configure`
already did; `KeyEvent` is 12 bytes and `PointerEvent` 24. `libsurface::Window::apply_event`
filters on it, which is what the widening was for.

The trigger this entry named — "the first client with two windows" — arrived exactly where it
predicted, at Part C's menus. Filed at the PR #184 re-review on 2026-08-11 and closed nine days
later without the intervening milestones having to guess.

**A capture that fails to send leaks its handle — `TODO(capture-refused-leak)`.** `desktop-shell`'s
`capture_window` sends a shared buffer's handle with its request, and a failed send leaves the
handle, since `libsurface::Transport::request` moves one only on a successful send and says nothing
of who closes it otherwise; `Window::attach`, its other caller with a handle, has the same gap. The
mapping goes on every path. Found by reading in PR #380's review (finding 6). **Trigger**: P7's
channel send, which settles `request`'s handle contract (desk-o1): consumed on every path is the
simplest for callers. **libos has it since Part E.1**: its `send` takes the handles from a
`Handles`, which keeps them on a refusal and closes them when it drops, so this ends when
`libsurface`'s transport moves onto it, in E.2.

### Processes and memory

~~**The default user stack is 32 KiB…**~~ **Decided 2026-08-10: 8 MiB plus a guard gap,
built in M4 Part A.**

`DEFAULT_USER_STACK_SIZE` (`kernel/src/arch/x86_64/abi.rs`) **is 8 MiB** as of M4 Part A,
raised from 8 pages, which had itself been raised from 4 for the read-write fs-server. It is
the **only** stack the initial thread gets — `sys_thread_create` makes the caller supply its
own for every other thread — and it now has a 1 MiB guard gap below it, so overrunning it
faults rather than landing silently in whatever is mapped there.

**A correction to this entry, which had a false claim in it.** The original filing said
raising the number costs "eager mapping, which is measurable at spawn". That is wrong: the
stack is mapped with `map_vma_lazy` (`kernel/src/mm/elf.rs`) and there is a kernel test
asserting *"stack must be demand-paged, not eagerly backed"*. Raising it costs **address
space and nothing else** — page tables materialise only for pages actually touched. The
entry was written to inform this decision and asserted a cost the code explicitly does not
have.

**8 MiB, matching Linux**, whose `RLIMIT_STACK` default (`_STK_LIM`) is 8 MiB grown on
demand; glibc gives pthreads the same. That is 8 MiB of a 128 TiB user half, for one stack
per process.

**The guard gap is cheap, and that is a consequence of the lazy mapping.**
`MMAP_MAX` (`kernel/src/mm/addr_space.rs`) **was**
`DEFAULT_USER_STACK_TOP - DEFAULT_USER_STACK_SIZE`, so the mmap arena topped out at exactly
the stack's lowest address — adjacent, with no gap, which is why an overflow landed in mapped
memory instead of faulting. It is now `USER_STACK_GUARD_BOTTOM`, leaving addresses with no VMA
below the stack, and a touch faults cleanly. Linux learned this the hard way: its gap was a single page until
Stack Clash (CVE-2017-1000364) showed a page could be jumped, and the default is now 256
pages. Nitrox takes the post-2017 lesson rather than repeating the experiment.

**It is two changes, not one — an earlier draft of this entry said "arithmetic rather than
machinery" and that was wrong.** `MMAP_MAX` bounds exactly one caller, `find_free_range`,
whose own docstring scopes it to `sys_memory_map(hint = 0)`. The **hinted** path validated
page alignment and `end > USER_VIRT_END` and nothing else, so a hinted mapping could be placed
inside the gap and an overrun would land in mapped memory again — silently, which is the
single property the gap exists to remove.

**So `sys_memory_map` refuses a hinted range intersecting the gap** — implemented as
`AddressSpace::in_stack_guard`. One range check, and it is what makes the gap a *guarantee*
rather than a convention about where the kernel happens to place things. The alternative — document the gap as protecting only against kernel
placement, roughly where Linux lands with `MAP_FIXED` — is coherent, but it keeps the failure
this whole item is about, and keeps it silent. Nothing in userspace passes a non-zero hint
today, so the cost is a check nobody currently trips.

**What made this urgent** was M4, which is one of the triggers this entry named: a toolkit is
recursive by construction — measure, arrange, paint and diff are all tree walks — and `libui`
already documents a ~9 KiB struct held by value being *"enough to run a client off the end of
its stack, which presents as a process that dies in its prologue and prints nothing at all"*.
Silent, at 32 KiB, from one struct. The guard gap is what converts that into a diagnosable
fault, and is worth more than the size.

**Still open, and no longer blocking:** there is no user-side equivalent of the kernel's
`kstack: deepest 6520 B of 16384` watermark, so nobody can say how deep a client actually
goes. At 32 KiB that was load-bearing; at 8 MiB it is curiosity, and the reason to want it is
to notice a client doing something silly rather than to size the stack. **Growth on fault**
also stays deferred — it needs the fault path to distinguish a stack overrun from a stray
access, and 8 MiB of demand-paged reservation makes it much less interesting. Trigger for
either: a client that exhausts 8 MiB, or a stack-depth question that costs debugging time.

**There is no forcible kill — `TODO(forcible-kill)`.** `sys_process_terminate` *asks*: it
enqueues `TerminateRequested` on the target's notification channel, and a process that ignores it
keeps running (`docs/spec/syscall-abi.md`). The kernel reserves the `TERMINATE` right for the day
one is built. That has been fine for a shell's pipeline, whose stages are ordinary programs that
listen.

**The view broker is the first place it costs something** (administration Part A, 2026-09-23).
When a session ends, the broker asks every program it started for that session to exit and
unbinds their grants, as it does when a program exits, so nothing *new* can be resolved through
them by it or by any process sharing its namespace — but a program that ignores
the request keeps running with whatever it had already resolved, since the kernel has no
revocation either. An elevated program can therefore outlive the login that started it. The
maintainer took "asked, not forced" for Part A over building a kill inside it.

**A copy of the view keeps its grants** (found by the review of Part D's group B fixes,
2026-10-22). A copy (`sys_ns_create(from)`) needs only `LOOKUP`, which every program has on its own root, and its
copy is a snapshot (`derive_is_a_snapshot_in_both_directions`): a child started on one resolves
through every grant after the broker unbinds them from the view. `with` run inside a view makes
such a copy for the broker to build the next view in, so a program started that way keeps the
outer view's grants after the outer program exits, or its session closes. The unbind cannot reach
a copy; a kill, or a revocation the kernel does not have, can.

**When it is built, a program that should keep running must be able to ask** (the maintainer,
2026-10-22): outliving a session is something a person may want, as `nohup` gives, so a kill at
a session's end cannot be unconditional. **Authority ends with the session unless keeping it was
asked for**: an explicit request the policy allows per rule, and the broker records, not the
default.

**Trigger: the first program that must not outlive its session** — anything granted authority a
lingering copy could misuse without a person present. Building it means tearing down another
process's threads and address space from outside, which is a substantial kernel feature rather
than a syscall.

**A fault in a program nothing supervises is never ended — `TODO(unsupervised-fault)`.** A ring-3
fault suspends the faulting thread and sends its process a notification; a supervisor holding the
thread resumes or terminates it (`docs/spec/syscall-abi.md`). Nothing supervises an ordinary
program, and the **thirty-second auto-terminate** that would end it is deferred
(`notifications.md`), so its thread stays suspended for the boot, and the shell that ran it waits
on it with nothing to say.

**A pulled stick is the first ordinary way to reach it** (Phase 6 Part D, 2026-10-06). A file on a
USB disk that has left fails its next page-cache fill, `PeerClosed`
([`io-operation.md`](../spec/io-operation.md)), and a failed fill is a fault in the program that
took it. Until then a fault meant a bug in the program. **The answer is the auto-terminate**, not a
special case for a departed device: the program is ended thirty seconds after its fault, and its
waiter learns that it crashed. **Trigger: the first report of a terminal stuck after a stick was
pulled**, or Part F's Files, which reads from sticks as a matter of course.

### Filesystems

**The storage service is up but not serving while it reads its disks —
`TODO(storage-start-unserved)`.** Since 2026-11-24 it answers Ready, and mints sessions'
endpoint, before it reads a disk (sup-1 in [`bug-bash.md`](../planning/bug-bash.md)), so on a slow
stick a session can be running while it reads and mounts. Its control channel is read only by the
main loop, so a shutdown asked meanwhile waits for the reads: past `service-mgr`'s 60 s
`stop_timeout` for it the shutdown goes on, and what it mounts after is not unmounted. Its
endpoints' rings are four deep, so a fifth resolve queued meanwhile is refused `WouldBlock`, and a
caller with no deadline waits. Both are bounded, and only a slow stick at boot meets them, which
before lost the service for the boot (#470's review, finding 5, not booted). The shape: look at
the control channel between devices, and the rings as deep as the kernel's eight forwarded
lookups. Trigger: a slow stick met at boot, or a gate that holds the reads.

**A separate interrupt stack — `TODO(irq-stack)`.** Only `#DF` runs on a dedicated stack
(IST1, per-CPU, set up in `gdt.rs`). Every other interrupt — the timer, the TLB-shootdown
and reschedule IPIs, and every registered device handler — is configured with **IST0, i.e.
no IST**, so it nests onto whichever kernel stack is current. Linux x86_64, at the *same*
16 KiB thread-stack size, keeps interrupts off it entirely with a dedicated 16 KiB IRQ
stack (plus ISTs for NMI/MCE/debug), so Nitrox's 16 KiB is carrying strictly more than the
number it is matched against.

Measurement (2026-07-29, via the stack watermark below): the deepest any kernel stack has
gone during a full integration boot is **6264 B of 16384 — 38%**, leaving ~10 KiB for a
nested interrupt on top of the deepest syscall. That figure is only that comfortable
*because* measuring it immediately found 4 KiB of avoidable stack in the IPC paths — the
first reading was 58%, and 83% once a fourth `KBox::try_new(StoredMsg::zeroed())` landed on
the sync path, each of those materialising a 4 KiB message in the caller's frame before
copying it to the heap. With those converted to `KBox::try_new_zeroed`, the headroom is
real rather than notional. The guard page turns an overflow into a loud fault rather than
corruption either way. The fix here is a **per-CPU** IRQ stack, which
costs 16 KiB × CPUs rather than × threads — much cheaper than growing every thread's stack,
and it is what the precedent actually is. Trigger: the watermark climbing further (device
drivers with real interrupt work are the likely cause — the current device set is thin), or
the first guard-page fault.

**Attributing the watermark to a call path — `TODO(stack-attribution)`.** The watermark
records how deep and *whose* thread, and that was enough to learn something: the pid varies
run to run while the depth is bit-for-bit constant, so the deep path is something every
spawned process does rather than one pathological thread. It does not record *where*, which
is the next question and needs a return-address capture at the moment the record is set.
Trigger: wanting to actually reduce the figure above, rather than just watch it.

**Resource-server fan-out beyond the `sys_wait` width — `TODO(server-fanout)`.** A server
that holds a channel per client waits on its serving endpoint plus one slot per client, so
`MAX_WAIT_HANDLES` is the number of clients it can serve at once — for *every* server, not
one of them. (Since administration Part C.3 a filesystem server whose supervisor keeps its
control channel, for `Meta::Unmount`, spends a slot on that too: 30 directory sessions while
it is open. Since Part E.4a `init` keeps its mounts' too, for a shutdown's unmount, so every
filesystem server has 30 for the whole boot. And the logging service's sources, 26 since Part E.6,
when two read endpoints and two read sessions took four slots.)
Slice C3 (2026-07-29) raised it 8 → 32, taking both fan-out servers
(`fs-server-ext4`'s directory sessions, `logging-service`'s per-principal sources) from 7
concurrent clients to 31, and made both derive their cap from the constant rather than
restate it. That is a bigger number, not a different shape, and three things are unchanged:
the ceiling is still fixed; a client that opens a session and then stalls pins a slot for
as long as it lives, which no cap fixes; and the kernel arrays are on the **kernel stack**,
so the limit cannot simply keep growing (a compile-time budget check in `thread.rs` fails
the build at roughly a quarter of the 16 KiB stack).

The shape that removes the limit is a **readiness mechanism**: register a channel so that
becoming readable posts a notification carrying a server-chosen key, and the server waits
on **one** handle — its notification queue — regardless of client count. The notification
queue already exists and is the architecture's answer to async events, so this is a natural
extension rather than a new concept. The sharp edge is that the queue drops on overflow
(`KIND_NOTIFICATIONS_DROPPED`), and a dropped readiness wakeup is a permanently stuck
client unless the server treats that notification as "rescan everything" — which means the
mechanism has to be designed with the fallback, not have it bolted on.

**The mechanism exists since Phase 9 Part B (2026-12-15), and netstack is on it**: a
`sys_handle_watch` posts `Ready { key }` to the watcher's queue at its handle's next signal, an
eviction counts as a drop, and netstack waits on its queue and 12 fixed handles, its 128 sockets
watched with a slot and a generation as the key, a drop marking every socket asked
(`notifications.md` § Readiness). **This entry stays for the servers below**, each still bounded
by the width. Trigger, for each: the first time a stalled client starving others is observed
rather than theorised — most likely the desktop, where a compositor holds a channel per window
rather than per short-lived listing — or a server's own count met in use. Moving one is netstack's
pattern: watch each client's channel, wait on the queue, and drain and watch everything on a drop.

**The bug bash found the class** (2026-10-20: sec-4, sup-6, and the rest in pre-Phase-7 Part H's
detail). Every server a session reaches is one pool for the machine:
- the view broker's 14 clients;
- the storage service's 9 directory sessions and 2 media sessions;
- device-mgr's 25;
- the root filesystem's and each stick's 30;
- tty-server's 14 terminals;
- the clipboard's 30 and the profile server's 31.

One program holding its channels open takes every slot until it exits: no `with` and no Restart,
no eject, no listing on the machine. Neither finding was run. **A share for each session was
planned and declined** (2026-11-23, the maintainer's call). The servers cannot tell sessions
apart, so it needed an id in every session's bindings, a pool and an eviction protocol in seven
servers, and a session marker for the filesystems. That is a lot of architecture against a
program the user ran, while one process can still take the kernel's threads
(`TODO(deadline-slot-quota)`). The answer is this entry's: limits the machine's resources set.
Two defects were wrong at any load, and are fixed: the profile server keeps an index only once
every package has read, and a media session closes once answered.

**Per-page dirty tracking — `TODO(page-dirty-tracking)`.** `FileObject::writeback` flushes
every *resident* page, not every *modified* one — the kernel keeps no per-page dirty bit,
so it cannot tell the difference. Two consequences, both currently benign. Writeback does
more device I/O than it needs to on a file that was mostly read. And `File::Touch`
(Slice C4) therefore stamps `mtime` on **sync**, not on write: a caller that maps a file
`MAP_WRITE`, changes nothing, and syncs anyway will move the timestamp. In practice the two
coincide — a file's flush requires `MAP_WRITE` and callers reach for it precisely after
writing — so this is a fidelity gap, not a wrong answer. The fix is to harvest the PTE
dirty bits (and re-protect pages read-only after each writeback so re-dirtying is
observable), which is the same machinery a periodic writeback daemon needs. Trigger: a
writeback daemon, a file large enough that flushing clean pages costs real time, or a
consumer that actually depends on `mtime` meaning "content changed".

Since administration Part C.1 (2026-09-24) there is **dirty per object**: a `FileObject` mapped
writable is dirty, and holds a reference to itself, until a write-back that began with no
writable mapping and saw none made. That is what keeps an unsynced writer's pages until a sync.
It is coarser than this entry's fix and does not replace it. A write-back still writes every
resident page of a dirty object.

**Checking and repairing a filesystem left not clean — `TODO(fs-repair)`.** Since
administration Part C.3 a writable mount clears ext4's clean bit and an unmount sets it again, so
a filesystem knows it was left mounted: a crash, a power cut, or, until Part E's shutdown, any
boot of an installed machine. `fs-server-ext4` **reports** that and serves the filesystem
anyway. **Since pre-Phase-7 Part H.1 it stays marked**: an unmount records clean only what its mount
found clean and nothing failed on, as FAT's always has, so an installed root a crash left not
clean is reported so at every boot until something checks it, here or on another machine. There is no `e2fsck` here to run, and refusing would strand a disk that is most likely
fine: this server writes metadata through at once, and a crash leaves at worst what
`rename_path` and the two-phase free already document, an unattached inode that `e2fsck` puts in
`lost+found`. **A FAT has no link count**, so a crash mid-rename leaves one file under two names,
which `fs-server-fat` cannot tell from two files without reading every directory: a rename retried
finishes, but removing either name frees the clusters the other still names. A mount that leaves
them itself, a rename whose undo fails, refuses every change after, as Linux's FAT goes read-only.
Trigger: a filesystem that actually comes back inconsistent, or a journal, which needs a replay
before a mount can trust anything.

**Per-mount write authority in a namespace binding — `TODO(mount-write-authority)`.** A
namespace binding to a userspace filesystem carries the rights of the **endpoint handle**
it was bound with (`sys_ns_bind` takes them from the target), so they describe the IPC
channel, not the files behind it — which is why the forwarding path in `sys_ns_lookup`
ignores `binding_rights` entirely. The consequence: **no mutating resolve is rights-checked
by the kernel.** `RESOLVE_CREATE`/`GROW`/`TRUNCATE`/`RENAME` all gate on nothing but
`LOOKUP` on the namespace handle, so a process that can resolve a path in a mount can
write it. Today that is contained by *namespace construction* — a sandbox that must not
write a filesystem is not given a binding to it at all, which is the architecture's
intended mechanism (`docs/architecture/namespace-and-resource-servers.md`) — so this is a
missing *refinement*, not an open hole. It surfaced writing the rename (2026-07-29),
where an attempt to check `MAP_WRITE` on both bindings failed against a live mount because
the bits are not what the name suggests. Doing it properly means deciding where per-mount
authority lives: rights on the binding independent of the endpoint handle's, a read-only
mount flag, or an explicit attenuation at bind time. Trigger: a read-only mount of a
writable filesystem — the first one is likely a sandboxed profile or a shared `/store`.

**Narrowed by administration Part C.3 (2026-09-24)**, which built the second of those: a
read-only mount flag in the fs-server's setup message. A mount that is read-only is read-only
at its server, whoever resolves through it, and `init.toml`'s `"ro"` sets it. What stays open is
the case the flag cannot express: one writable mount reached read-only by some processes and
writable by others, which needs authority on the binding rather than the server.

**The store is that case today** (2026-10-28). It is on the root filesystem's one writable mount,
so `profile-server` strips the rights that write a file from every lookup it forwards, which keeps
a program read-only through `/bin` and `/applications`; a process holding the root namespace, as a
service spawned with it does, can still resolve `/store/...` with `MAP_WRITE` and map it so.
`/system/manual` is a third projection of the same server (2026-11-17), for the reason below.

**Every session can write `/system/fonts` — `TODO(writable-fonts)`.** `libsession` binds the root
filesystem's server into each session scoped to `/system/fonts`, and the root's one mount is
writable, so a session can add, replace or remove a font that every client of the compositor, in
every session, then draws with: the case above, reached by every session. The manual's pages were
bound the same way until they moved into a store package that `profile-server` projects at
`/system/manual` (2026-11-17), where nothing can write them. The fonts were left as they were, to
keep that change to the manual, though nothing stops them following it: `libdraw::load_font` looks
a font up for `MAP_READ | INSPECT` and maps it, rights a projection passes, as it does a
program's. Either fix closes it: the fonts in a store package projected the same way, or
authority on the binding. Trigger: the next change to how fonts are staged or found.

**A profile's contents are fixed at server startup — `TODO(profile-generation-refresh)`.**
`profile-server` reads its manifest once, at startup, from the initramfs, and never looks
again. Installing a package therefore cannot become visible to a running session: the new
generation's manifest exists on disk, and every process already holding `/bin` keeps
resolving against the old package list until the server is restarted — which in practice
means logging out and back in.

The intended behaviour is the opposite: install a package, bump the profile's generation,
and see it in `/bin` **without** logout/login. Nothing needs it today, so it is not built.

Two halves, and the second is the harder one:

- **The index.** Whatever readdir caches must be *rebuildable and swappable* rather than
  scattered through the resolve path, and must carry the generation it was built from. This
  costs nothing to honour now and is why the readdir work keeps a single owned index serving
  both resolve and readdir.
- **The trigger.** The server has to be *told*. It holds no `BIND_NAMESPACE` and should not
  be watching the filesystem for manifest changes — that would be a resource server
  reaching for authority over its own registration, which is the thing
  `why-supervisor-registration.md` refuses. So the shape is a control op on its endpoint,
  sent by whichever supervisor installed the package. That in turn implies the profile
  server keeps a control channel past startup, which today it does not.

Note the store's immutability does **not** make this stale-cache problem: a package's
contents can never change under a fixed store path, so a cached listing for a given package
is correct forever. What changes is *which packages the profile names* — membership, not
contents.

Trigger: a package manager that can install at runtime, or the first time a user has to log
out to see a program they just installed.
**A crashed fs-server takes the system with it — `TODO(fs-server-restart)`.**
`init` spawns `fs-server-ext4` once and never retains it for supervision, so nothing notices
if it dies and nothing restarts it. Every process holding a forwarded endpoint or an open
directory session would see `PeerClosed` and have no way back.

The **root** fs-server has a bootstrap constraint that is easy to get wrong: its restart
image can only ever come from the initramfs. `/store/<hash>-system-…/bin/fs-server-ext4`
exists and is the right thing for a *non-root* mount, but it is unreadable without the very
server being restarted. That is why the boot image keeps a copy even though the store has
one, and why the initramfs must stay resident (nothing releases it today —
`sys_release_initramfs` is referenced in the docs but does not exist).

Restarting the server is the smaller half. The harder half is that a remount invalidates
every handle derived from the old one: forwarded endpoints, open sessions, mapped file
pages in the page cache. Clients would need to re-resolve, and nothing in the RS protocol
says how. Until that is designed, a restart would hand processes stale handles that fail in
new ways.

Trigger: a second filesystem (where the non-root case is real and the blast radius is
small), or the first time an fs-server crash is observed in practice.

**Shell output bypasses the namespace — `TODO(tty-server)`.**
`/dev/console` is a char `DeviceNode` a process must hold a handle to, so console *input* is a
capability. Output is not: `CharBackend` has only `submit_read`, and every byte any program
prints goes through `SYS_DEBUG_KPRINT`, an ambient debug syscall taking no handle. A process
with an empty namespace can still write to the console, and nothing can redirect, pipe,
capture or log a shell's output because there is no object to redirect.

Three further consequences of the same gap: line editing is implemented separately in
`eshell`, `session-mgr` and `nxsh` (and has already diverged — the `alicepassword:` prompt bug
came from two of them disagreeing about echoing CR/LF); password entry is echo-suppression by a
parameter each caller must remember; and the driver's single-reader assumption is now
maintained only by session-mgr and nxsh happening not to read at the same time.

**Built 2026-08-13, and this entry described it as merely designed until 2026-08-18 (audit
D.5d).** The server exists: `userspace/tty-server` is a workspace member, `init` spawns
`/bin/tty-server` and binds its endpoint at `/dev/tty`
(`userspace/init/src/main.rs`), [console-and-tty.md](../architecture/console-and-tty.md) reads
"**Status: stages 1–4 built (2026-08-13)**", and `cargo xtask check-terminal` drives a real
`nxsh` through it every run. What the entry still said was that this was a design from
2026-08-03 — which is how a reader concludes the whole capability hole is open when half of it
is closed.

**Most of the output half closed 2026-09-17** (Phase 5 Part H.1), and what closed it was the
laptop. A stage's `stderr` was `None`, so every program's diagnostics fell back to `kprint` —
ambient, COM1-only — and `Host::out`, which is `display`'s output, did the same. Under QEMU a
developer read them off the serial port. The laptop has no serial port and its framebuffer
console stops drawing once the compositor holds the screen, so in a graphical session they
reached **nobody**; `nxinstall`'s first run, which is entirely diagnostics, printed a bare exit
status. `nxsh` now creates one shared `stderr` per pipeline, hands each stage a duplicate, and
drains it into the terminal (`userspace/nxsh/src/main.rs`); `check-terminal` asserts a failing
`remove` renders in `nxterm`'s grid.

**What is still owed is the *ambience***, which is the part this entry's headline names: a shell
with no terminal — a script, a Tier-0 stage — still writes to the console through
`SYS_DEBUG_KPRINT`, holding no handle to it, so that output cannot be redirected, piped,
captured or logged because there is still no object to redirect. The three consequences listed
above should be re-measured against the shipped server rather than trusted: they were written
when nothing was built.

Excluded from the design deliberately, and still absent: job control (needs process groups,
which do not exist, and cannot use signals), key events (need a real keyboard driver), and
terminal emulation (belongs to the compositor).

**A script handed a terminal keeps it since 2026-12-10** ([`script-input.md`](../planning/script-input.md),
shell §11i): its `display`, its diagnostics and its `ask` go there, and its stages get siblings of
it. So what is owed narrows to a shell handed **no** terminal, a Tier-0 stage or a script run where
none is, which still writes through `SYS_DEBUG_KPRINT`.

Trigger: moving `nxsh`'s output off `kprint` and onto the `/dev/tty` channel it already holds.
It also gates the rich REPL (§11) and is the trigger for `TODO(session-metadata-server)`.

**`ask` has no secret mode — `TODO(ask-secret)`.** `ask` reads a line with the prompt's editor,
echoed. A password asked for in a script would want echo off, and more: the line becomes a `String`
in the shell, which nothing scrubs, where `libprompt`'s buffers are scrubbed once used. So a secret
mode wants its own value, one the shell scrubs and never shows, not a flag on `ask`. Trigger: a
script that must ask for a secret, which today a program does through `libprompt`.

**A full stage whose write waits on a downed link stops a NIC's reads — `TODO(netstack-stuck-write)`.**
`netstack` reads a NIC again only once every frame of its last read is handed to smoltcp, and
smoltcp is refused a frame to receive while the stage is full, as it must come with a token to
answer. The stage empties when its write completes, and a write waits while the NIC's ring is full.
If that ring does not drain while the link is down, the state record saying so is never read, and
`interfaces.tsm` shows the link up and leased for the outage. DHCP stages a handful of frames, so in
Part B no stage fills. The fix is to tell a ring that will not drain from a slow one: a `Query`,
which takes no read, when a write has waited long, and the stage dropped on a link found down.
Trigger: Phase 8 Part C, whose sockets can fill a stage.

**An answer typed ahead of a script is the prompt's — `TODO(prompt-type-ahead)`.** The prompt reads
its terminal in chunks, so a cursor key's bytes arrive with its `ESC`, and hands a line's `ask` what
it read past that line. A script is a process of its own, so what the prompt read past the line
that runs it, `./ask.nx` and its answer pasted together, stays the prompt's and runs after the
script, while the script's `ask` waits. Reading a byte at a time, as `ask` does, would need another
way to tell a bare `Esc` from a cursor key's first byte. Trigger: a paste that answers a script's
question is wanted to work.

**An operator of one argument ignores any more — `TODO(operator-arity)`.** `ask` and `display` refuse
a second argument, or an argument beside a piped value; `take`, `skip`, `last`, `save` and the
others of one argument use the first and ignore the rest, against the fail-loud rule. The table
could say each operator's arity, as its signature does in words, and the evaluator hold every one to
it. Trigger: the next operator of one argument, or a script bitten by an ignored one.

**Reverse-search shows one match, not a list — `TODO(history-pager)`.**
`Ctrl-R` narrows to a single match and `Ctrl-R` again walks to the next older one, blind:
you cannot see the alternatives, only step through them. That is bash, zsh and PSReadLine's
model. **fish and nushell went the other way** — both present a navigable *list* of matching
entries and let you pick, which is plainly better when several commands share a prefix.

Not built because it needs terminal capabilities we do not have. The current redraw model is
erase-and-rewrite on a dumb terminal (`\x08 \x08` per character, no assumed width); a list
needs multi-line output, cursor addressing, and a way to know the terminal's size. That is
the same capability set the compositor terminal brings, not something the search logic is
missing — `History::search_back` already returns indices and can enumerate every match.

Trigger: the compositor terminal, or any terminal backend that can address the cursor.

**A serial line's size is unknown — `TODO(serial-size)`.** The console backend answers `Tty::Size`
with `0×0`: nothing on a serial line tells the tty server the far terminal's size, as a window's
emulator tells it its grid. So `nxsh` on the serial console edits as a dumb terminal, with
Backspace and text, and a line that fills its row is drawn wrong there as it always was: at
exactly a full row a Backspace lands a column left of the line's end on xterm, which holds a wrap
pending, and past a full row Backspace cannot climb back across the wrap. The completion listing
and `man` draw to 80 columns. The server could ask the far terminal, which a real one answers
(`CSI 18 t`, or the cursor moved far and its report read back) and a log never does, so it would
need a deadline. Trigger: a person who uses the serial console as their terminal.

**A canonical read draws as a dumb terminal — `TODO(canonical-wrap)`.** `Tty::ReadLine` runs the
line discipline in the tty server with no width, so an answer wider than its row is drawn wrong as
on serial, in a window too. The server knows the window's size, but not where its client's prompt
left the cursor; it would have to follow every byte written to the backend to know. The reads are
the login and the prompts `with`, `account` and `nxinstall` put, whose passwords are not echoed and
whose other answers are short. Trigger: a prompt whose answer, echoed, can be wider than a row: a
path, say.

**A line taller than its window is edited short of its rows — `TODO(tall-line)`.** The discipline
moves the cursor by relative steps, and `CSI A` stops at the screen's top, so once a line's first
rows have scrolled away an edit lands on a row too low and the redraw shifts what is shown. At
`nxterm`'s first size, 80 by 20, no line reaches it: 1,600 cells hold the 1,024 bytes of
`LINE_MAX`. A window refitted below that, 60 by 16 say, and a long paste do. `Tty::Size` carries
the rows, so the discipline could see it coming and draw the line afresh below. Trigger: a person
who edits a line longer than their window.

**A size asked, then a prompt, loses a `Ctrl-C` between — `TODO(size-then-prompt)`.**
`libprompt::size_on` steps over an `Interrupt` and does not keep it, as the shell has its own. A
program that asked the size and then prompted would take a `Ctrl-C` typed between for an empty
answer: the server answers the next `ReadLine` empty, and the `Interrupt` that marks it was the
size's. `man` and `terminal` ask and never prompt. Trigger: a program that does both; then
`libprompt` keeps the flag per terminal, or its prompts take one.

**A refit's size can trail a key typed after it — `TODO(resize-unsent)`.** `nxterm` sends a
`Resize` each frame the grid has changed and its input after it, on one backend channel. A send
refused by a full ring is tried next frame, but the frame's input goes regardless, so if the server
drained a slot between the two, a key reaches the shell before the size it was typed at, and its
echo is drawn to the old width. Not seen: it needs the ring full at one send and not the next. A
fix holds the input back while the size is unsent. Trigger: a probe that fills the ring shows it,
or a line drawn to the wrong width after a refit.

**A diagnostic drawn while a page is up goes with it — `TODO(diag-on-alternate)`.** The shell
draws a stage's diagnostics on its own terminal as they come, and a paging stage draws on the
alternate screen through a sibling on the same backend; nothing orders the two. In
`list -r / | page`, a diagnostic `list` sends just before it finishes can reach the server after
`page` has its input and has switched screens: drawn on the page, painted over at the next key,
and gone when `q` gives back the main screen, it leaves a failed status without its reason. Read
from the code, not seen: it needs the shell's draw to trail the stage's switch. A fix holds a
pipeline's diagnostics while its shown stage has the screen, which the shell cannot yet tell.
Trigger: a probe delaying the shell's drain shows it, or a reason missing after a page.

**A stage that ends on the alternate screen leaves the terminal there — `TODO(alt-screen-crash)`.**
Only the stage that wrote `CSI ? 1049 h` writes the `l` that gives the screen back. One that
faults, or panics through its handler's log and exit, leaves the shell prompting on the alternate
screen, with no history and the main screen out of reach, and there is no `reset`. No panic is
reachable while a page is up, as far as has been found. The shell could send `l` after a shown
stage that did not end cleanly: `libterm` takes it on the main screen as nothing, but xterm also
restores a saved cursor, so a serial line's far terminal would put the prompt wherever that was.
Trigger: a paging stage that can fail mid-page.

**A shell reading a file through a mapping is suspended when the fill fails — `TODO(mapped-read-faults)`.**
`nxsh` reads a file by mapping it: `read_file` for a script, a `use` and `open`, and `read_head`
for the first bytes of every program it runs (`userspace/nxsh/src/stage.rs`). A fill that fails —
an I/O error, or a disk gone from under a file that still resolves — is a ring-3 page fault the
kernel cannot satisfy, which suspends the process with a `SegFault` notification
([`memory-management.md`](../architecture/memory-management.md)), so the login shell stops where it
should print an error.

Not built because nothing reads a file and reports a failed fill as an error: files are read
through mappings, and `File::ReadRange` has no shipping consumer.

Trigger: a read that returns a failed fill as an error, or a fault the process is told of and can
recover from.

**A log line assembled from several `kprint`s can be torn — `TODO(atomic-log-lines)`.**
The console is shared and `kprint` is a syscall per call, so a message built from several —
`kprint(b"… exit "); kprint_u64(n); kprint(b")\n")` — can be split down the middle by any
other process that logs in between. It is atomic *per call* and nothing more.

**This is not hypothetical.** `session-mgr`'s session-ended line came back from CI as
`session ended (shell exit tty-server: terminal closed` / `3)` — the tty server logged a
close while the status was being written. It passed locally and failed under KVM on the
runner, which is the timing signature of exactly this class. That one line now assembles
into a `String` and emits once; **the pattern is everywhere else** — roughly 33 call sites
across userspace use `kprint_u64`/`kprint_hex` mid-line, and `service-mgr` builds its
service-declaration lines the same way.

~~The fix is a small `kprintf`-style helper…~~ **Done 2026-08-10 (M3 Part D1).**
`libkern::debug::Line` formats into a 256-byte stack buffer and issues one `kprint`; every
multi-call line in userspace was swept into it, and the three hand-rolled copies of the same
buffer (`compositor`, `test-harness/inputclient`, `service-mgr`'s local `kprint_u64`) are
gone. Both triggers had fired: `check-input` was 40% flaky for a milestone because its
six-call lines arrived shredded — and was misdiagnosed as a guest bug first, which is the
debugging cost the trigger named — and Part D2's gate has to assert on a line carrying a
keycode, modifiers and coordinates together.

A truncated line is marked `...` rather than silently shortened, because these lines are what
the QEMU gates match on and a short line that reads as complete is worse than one that admits
it was cut.

**Control flow inside an expression — `TODO(control-flow-in-expression-position)`.**
`eval` returns a *value*, so a block whose value is being taken has no channel for control
flow to travel back through. Two consequences, one new and one pre-existing:

- **`break`/`continue` in expression position are refused** (Milestone 4 Part A) — `let y =
  if c { break } else { 1 }` errors, with the statement-position form named in the message.
  Legal per §9c (it may well be inside a loop), and still not expressible.
- **`return` in expression position is silently wrong.** `let x = if c { return 1 } else { 2 }`
  binds `1` to `x` and keeps going, instead of leaving the function as §5b says. That
  predates Part A; it is the same missing mechanism, seen from the other side.

Statement position is unaffected and is where these are actually written: `if done { break }`
on its own line works, because `Stmt::If` propagates `Flow`.

The fix for both is the same — a `Flow`-carrying result through expression evaluation —
which is a change to every `eval` arm and wants its own slice. Trigger: **Milestone 4 Part C**
is the one to watch, since `try`/`catch` becoming an expression puts a block in value
position where a `break` is a plausible thing to write; if it does not bite there, wait for
a real script.

**Bitwise operators, and the `0o` literal — `TODO(shell-bitwise)`.**
Shell design §8e admits hex and binary literals and justifies them by
"permissions/flags/addresses" — and the language has no way to test a bit. The gap is real; the
deferral is deliberate for two reasons, both recorded in §8e so the next pass does not rediscover
them. **Every conventional symbol is already taken by something more load-bearing**: `|` is the
pipe, `&` is §11g's background suffix, `^` is §3's force-external prefix (which §3 itself flagged
as an XOR collision when it chose it). So the C spelling is unavailable at any price and the
realistic design is *named* operators — `band`/`bor`/`bxor`/`shl`/`shr` — landing with the `0o`
literal §8e also left out. And **nothing in the system is a bit field yet**: `list` emits `kind`,
not a mode word; capability rights never surface as a number. Designing five operators against a
hypothetical is how a language acquires a vocabulary nobody uses.

Trigger: the first real bit field reaching a `Value` — file modes on `list --long`, or a rights
word made visible to a script.

**Four smaller language deferrals from the v1.2 audit.** Each is in shell design §12 with the same
trigger; recorded here because the canonical-list rule is that a deferral lives in this document,
not only in the doc that decided it.

- **Labelled `break`/`continue` — `TODO(shell-labelled-break)`.** Milestone 4 Part A adds the
  unlabelled pair; labels need their own grammar (`'outer:`) and pay for themselves at a nesting
  depth shell scripts rarely reach, and `return` already covers "get me out of all of this."
  Trigger: real scripts with loops nested deeply enough to need to escape more than one level.
- **Named regex capture groups — `TODO(regex-named-captures)`.** Part F lands positional
  `capture`; names need a name table threaded through the compiler. Trigger: a pattern whose
  groups outlive the line that wrote them — a config parser rather than a one-line filter.
- **Regex-pattern replacement — `TODO(regex-replace)`.** `replace` is literal. The pattern form is
  a separate verb and needs `capture`'s submatch slots to express `$1`-style references at all.
  Trigger: the first script that wants a substitution rather than a whole-value swap.
- **Unicode case folding — `TODO(unicode-case)`.** `upper`/`lower` are ASCII-only, said where a
  user meets it rather than only in the design doc. Trigger: the tables arriving for some other
  reason (text rendering in the compositor is the likely one), since carrying them for two shell
  operators alone is not the trade.
**FAT clusters smaller than a page — `TODO(fat-small-clusters)`.** `fs-server-fat` refuses a FAT
whose clusters are under 4 KiB, saying so (Phase 6 Part E, the maintainer's call). The kernel fills
and writes a page as one device range, and a FAT's data region need not start on a page boundary,
so a page of such a FAT can span two clusters that are not adjacent on the device. **Every Nitrox
ESP is refused this way** — 512-byte clusters on the release disk and what `nxinstall` writes, 1 KiB
on the live stick — as is a small stick formatted with the defaults. A stick of 4 GiB or more
formatted by another system has clusters of 4 to 32 KiB. The ways to serve one: through
`File::ReadRange`, read-only, a second data path in the server; or a page filled from several runs,
real kernel work with a partial-failure case. **`disk --format` remakes such a stick servable**
meanwhile (Phase 6 Part G): its FAT formatter never makes clusters under 4 KiB, and the table's
`note` says why a stick was not mounted. **Trigger**: a stick someone needs that cannot be
reformatted.

**A file in more runs than a reply holds — `TODO(map-range)`.** A block-file reply carries at most
64 runs (`MAX_RUNS` in `libfsserver`), and a file in more fragments is refused `TooLarge`, by both
servers. `MapRange`, which would let the kernel ask for a range's runs as it needs them, is
specified and not built ([`rsproto-block-ops.md`](../spec/rsproto-block-ops.md)). FAT's server
allocates next to a file's last cluster where it can, so a file it writes stays in few runs; a FAT
another system filled first-fit over holes is the likely case. **Trigger**: a file someone needs
that is refused for it.

**A FAT long name over 255 bytes of UTF-8 — `TODO(fat-long-utf8-names)`.** A long name is up to 255
UTF-16 units, which can take 765 bytes of UTF-8, and a listing entry's `name_len` carries 255. Such
a file is **listed by its short name**, and reached by either: a lookup compares long names in
UTF-16, as they are stored (PR #365 review; until then it was left out of the listing, could not be
reached, and its directory could not be removed). What is deferred is listing it by its long name.
**Trigger**: a stick with such a name on it — 86 CJK characters is enough — or a wider listing
entry for another reason.

**`File::Touch` on FAT finds a file through a table — `TODO(fat-touch-table)`.** FAT has no table
from a first cluster to its directory entry, so `fs-server-fat` keeps one: 256 entries, filled as
files are mapped and kept through renames, the oldest dropped first (Phase 6 Part E). A file it no
longer holds misses its `mtime` on an in-place write. The fix, should it matter, is to find the
entry by walking the directories, or to keep the table per open file rather than bounded.
**Trigger**: an `mtime` someone needs that a busy stick lost.

**A session mounting a stick it ejected (`session-remount`).** A session ejects a removable
disk's mount with no grant (Phase 6 Part F), and the stick then stays unmounted until it is plugged
in again or an administrator mounts it with `with admin disk --mount`. A session that could mount a
removable disk would be a second way to mount, beside the admin session's, with its own rules for
what a session may take. **Trigger**: a person who ejected by mistake and could not pull the stick
out to plug it in again.

**Files waiting on the storage service — `TODO(files-storage-wait)`.** Files reads the storage
table after each watch ping, and sends an `Eject` and waits for its answer, on its one thread
(Phase 6 Part F). The service is one thread too, and may be in an unmount chain — a flush, a
server's answer bounded at thirty seconds — so a Files that reads or ejects meanwhile repaints
nothing until it answers. Since PR #367's review a window opens before Files asks the service
anything. The fix is the resolve and the request as pending operations in Files' wait, beside the
compositor's channel and the watch. **Trigger**: an eject or a table read slow enough that a
person sees the window stop.

**Drives in the chooser and the shell's Places menu (`chooser-drives`).** The editor's Save As and
Open reach a stick by Up to `/`, `storage`, then its name, and the shell's Places menu lists Home,
the home folders and Root. Phase 6 Part F kept both as they were — the chooser by the maintainer's
call in its detail pass — and gave the drives to Files' sidebar alone. A chooser listing places and
drives is a toolkit change; a name field taking an absolute path is a smaller one. **Trigger**:
saving to a stick being a thing people do often enough to find the walk slow.

**Several partitions, with sizes (`partition-sizes`).** `disk --partition` writes one partition
spanning the disk, and `disk --format` of a whole disk the same (Phase 6 Part G, the maintainer's
call: one spanning partition for now). Several, each with a size, is the granular path's next step;
the table builders already take several. **Trigger**: a person who wants two filesystems on one
drive.

**Disks of 4096-byte logical sectors (`4k-sectors`).** Some enclosures for large drives present
4096-byte logical sectors. The USB storage driver publishes such a unit but reads no table on it,
`disk` refuses to write one, and both filesystem servers serve 512-byte sectors alone (Phase 6 Part
G). Every count in `libgpt`, the formatters and the kernel's table reader is in 512-byte sectors.
**Trigger**: such a drive.

**Partitioning an internal disk at runtime (`internal-partition`).** Only a USB disk answers
`IoOpcode::Rescan`; AHCI's and a RAM disk's answer `Unsupported`, and `disk` refuses a table on a
disk that is not removable. An internal disk is partitioned by `nxinstall`, which reboots after
(Phase 6 Part G). A second internal disk partitioned while the machine runs needs AHCI to read its
table again, as the hub thread does a stick's. **Trigger**: a second internal disk someone wants to
use without a reboot.

**ext4 with blocks smaller than a page — `TODO(ext4-subpage-runs)`.** The kernel fills a page as one
device range from the page's first block, and writes it back the same way, so a page must lie
within one run. FAT's server makes that so by refusing small clusters; **`fs-server-ext4` does not
check it**. With 4 KiB blocks, which every filesystem Nitrox makes has, it holds by construction.
An ext4 of 1 KiB blocks whose extent ends inside a page would fill that page from the wrong blocks,
and its write-back would overwrite the blocks after the run (safety survey, kmem-d13). Since
2026-10-28 the kernel refuses such a map (`block_map`), so the file fails to open instead. What is
left is the server's: serve such a file some other way, as a `ReadRange` file. Found writing Phase
6 Part E's docs. **Trigger**: an ext4 with smaller blocks someone needs to read.

**Bulk directory creation is O(N²) block reads.** `dir_insert` scans every existing block
of a directory for a record with enough slack before appending a new block, and the server
caches nothing between calls — so filling a directory with N entries re-reads its blocks N
times. Fine at the scales anything currently does (16 entries costs ~2 s of a TCG boot),
but it is quadratic: a sweep of 40 entries plus a lookup per entry pushed a `test-qemu` run
past its 90 s ceiling (2026-07-29), which is what sized the in-guest check down to
crossing the block boundary rather than stressing it. The fixes are the standard ones —
an htree directory index, or simply a per-directory "first block with room" hint carried
across inserts. Trigger: bulk directory creation on a real path — `copy -r` of a large
tree, or unpacking a package into the store.

> **Narrowed** (2026-10-09, Phase 6 Part H.4): the trigger fired — Part H copied 4,096 files into
> one directory — and the re-reads were the cost; the server now caches its metadata
> (`libfsserver::cache`), so a directory's blocks are read from the device once and the scan is
> memory. On the laptop that copy is busy on the device for 37.9 of its 42.3 s, so the scan is no
> longer what dominates; an index or a hint stays the fix for when it is.

**ext4 write-path gaps (`fs-server-ext4`).** The write path is deliberately partial, and
these are the pieces still missing. They were previously recorded only in the crate's
`CLAUDE.md` — which is precisely how three other deferrals went unreviewed (the 2026-07-24
audit) — so they are mirrored here.

- **`metadata_csum` checksums** and **jbd2 journaling + replay.** The fixtures are built
  `^has_journal`; a crash mid-mutation is not recoverable by replay. Trigger: running on
  media where an unclean shutdown matters.

**A grow writes zeroes over what it adds — `TODO(grow-zeroes)`.** Both servers zero every block a
grow allocates, ext4 since administration Part C.1 and FAT from its first version, because a page
the kernel does not hold used to fill from the device, and a new range must read as zero rather than
as whatever those blocks last held. Since Phase 6 Part H.4 a grow's reply marks those blocks
`UNWRITTEN` and the kernel fills them as zero without reading the device, so the zeroes now protect
one thing only: **what a crash between the grow and the write-back leaves in the file** — zeroes,
where without them it would be another file's old bytes. The cost: a copied file's bytes cross the
device twice. On the laptop (2026-10-13) copying `big` to the stick wrote 512.6 MiB for 256, half of
it FAT's zeroes, and took 1.65 times Linux's time where the stick itself wrote faster than Linux
drove it; within the disk a third of what moved was ext4's zeroes. Without them, by the busy times,
`big` to the stick would take about 35 s against Linux's 37. **The remedies differ by filesystem**:
ext4 has **unwritten extents** — allocated, flagged, read as zero and converted at write-back, the
second fix's piece 2 in `phase-6-usb.md` — which keep the crash guarantee; FAT has nothing like
them, so not zeroing there is a choice about what a crash may expose. Linux's `cp` pays none of
this, since it writes a file in order and its filesystems allocate as the bytes arrive. **Trigger**:
a number that needs a big file's copy faster, or a filesystem that should not pay for its bytes
twice.

**ext4 writes its metadata through, a file at a time — `TODO(ext4-metadata-writes)`.** Every change
a create, a grow, a rename or a removal makes — the inode, the bitmaps, the group descriptor, the
superblock, the directory block — is written to the device as it is made, one 4 KiB command each,
and read back through a 1 MiB cache. On the laptop (2026-10-13) copying 4,096 files of 16 KiB within
the disk cost 9.2 reads and 13 writes a file at 0.42 ms each, 4.6 times Linux's time, and removing
them 6.2 reads and 9 writes a file, 6.8 times. Linux keeps that metadata in memory and writes it
back later in large batches, its journal ordering the batches so a crash leaves a consistent
filesystem. **A batch here needs the same ordering**, which without the journal (deferred above,
with `metadata_csum`) means either accepting more of what an unclean shutdown can leave, or building
the journal first. A larger cache would remove some of the reads and none of the writes.
**Trigger**: many small files on a real path — a package unpacked into the store, a large tree
restored — or the journal itself.

**A grow that loses a write midway is not undone — `TODO(ext4-failed-write-undo)`.** A grow
gives back what it took when it fails for want of space or depth, not when the device refuses one
of its writes. `alloc_run` and `alloc_inode` write the bitmap before the group descriptor's and
superblock's counts, and return the error with the bits still set if a count write is lost; and
`grow_file_from`'s last write, the inode's size, has no undo, so a leaf can map blocks past an
unchanged size until the file's next grow cuts them. `e2fsck` reports either and repairs it, and
nothing but free space is lost. **Until pre-Phase-7 Part H.1 a directory lost more** (bug-bash
fs-9): its growth's lost size write left a block mapped past its size, and every later growth was
refused, so nothing more went into the directory until an offline `e2fsck`. A directory's growth
now cuts past its size first, as a file's does, with `i_blocks` counted again from the tree, and a
refused size write is undone; what a crash between an inode's write and its link still leaves is
an unattached empty inode, which no undo can reach without a journal. Found
in PR #380's review (finding 4): losing a grow's first or second write leaves `Block bitmap
differences` and a wrong free count. **Trigger**: Part D's bug bash, or a disk refusing writes in
the field — the fix is an order that can be undone (counts before bits, or the bits given back on
a failed count) and a test failing each write of a grow in turn, as `extent.rs`'s already does for
the extent tree.

**btrfs, NTFS, XFS, ZFS, etc.** Each is a userspace fs-server binary. None are in initial scope. Trigger: specific deployment needs.

**Encrypted root (LUKS).** Architecture accommodates this — LUKS is a block device filter driver in initramfs; init invokes it before spawning fs-server. Not in initial scope. Trigger: encrypted-root deployment.

**LVM / software RAID at early boot.** Same architectural accommodation as LUKS. Initial scope is direct partition mounts.

**`mtime` on an in-place overwrite.** The fs-server stamps inodes on create, grow, mkdir,
unlink, rmdir and rename — every operation that passes through it. It is **not** told about
a plain overwrite: under Model A the kernel writes file data straight to the device, so
editing a file's existing bytes leaves its `mtime` at the last size change. This is the
timestamp gap users actually notice ("I saved the file and the date didn't change"). Needs
a writeback notification to the server — the natural hook is a file's flush, which already
crosses into the kernel with the file's identity in hand, though a notification per sync
has its own cost to weigh. Trigger: a text editor, or anything that rewrites a file in
place without changing its length.

**Runtime reconfiguration of critical-path mounts.** Currently requires a new `init.toml`, which is in the initramfs, and a reboot. Live remounting of `/`, `/home`, etc., is not supported. Trigger: deployment scenarios where it matters.

**Writeback when a `FileObject` is torn down — built for unmount by administration C.1 and C.5c;
shutdown's half still owed.**

**Before C.1 (2026-09-24)**, a file's flush was the only writeback trigger. Unmapping a
`MAP_WRITE` VMA wrote nothing back, and a `FileObject`'s `Drop` freed its cached frames unwritten.
So data written through a mapping and never synced was lost when its writer let go. Nothing lost
data, because every file writer (`libfs`, `nxsh`) synced before letting go. But that was a
convention each writer held, not a property of the system, and `filesystem-data-path.md` claimed
otherwise until 2026-09-22.

**What C.1 built: the data now outlives its writer.** A file its server caches holds a reference to
itself while dirty, so its pages outlive whoever wrote them. Such a file has a nonzero file id,
which is every file `fs-server-ext4` serves. A mount's flush writes every such object under a
registration (`filesystem-data-path.md` § *One object per file*).

**What C.5c built: an unmount syncs first.** The storage service's unmount flushes the mount,
refuses while a file is still held (`RESOLVE_OP_HELD`), and only then has the server record the
filesystem clean ([`rsproto-storage-ops.md`](../spec/rsproto-storage-ops.md) § `Unmount`).
`boot-probe` proves it on every run: a file written through a mapping and never synced is on the
device after the unmount. **C.8's `check-storage` proves it where the host can read the result**: a
real SATA disk, unmounted in the guest and then checked on the host. The file holds its pattern,
`e2fsck -fn` finds the filesystem clean, and the superblock says so.

**`init`'s mounts are unmounted by a shutdown** (administration Part E.4a, paid 2026-09-29): on
the terminal channel's `Finish`, `init` runs the same sync and `Meta::Unmount` on them, last
mounted first, before it asks the kernel to stop the machine. `check-shutdown` proves it on the
host the way `check-storage` does. A machine turned off without a shutdown is still left not
clean.

**What is still owed:**
- **A file its server gives id `0` is uncached.** It has no self-pin and no sync can find it, so
  its unsynced mapped writes are still lost when its writer lets go. No in-tree server sends a
  zero id: `fs-server-ext4` sends the inode number. **Trigger**: the first server that serves a
  writable file without an id.

### Userspace

**tty-server does not ask a refused console read again — `TODO(tty-refused-read)`.** A console read
refused `WouldBlock` while a dead holder's read is still parked, at a restart of tty-server, is
stored as no read, and the serve loop's wait has no deadline: the console is not read until the loop
wakes for something else. Since Phase 8 Part A.1 the kernel takes such a read over once no one holds
it, and `input-server` and `netstack` ask again for a second (`libos::refused`); tty-server does
not, as before. Trigger: tty-server restarted under supervision, or a console found unread after one.

**A control panel — `TODO(control-panel)` <!-- check-deferrals: no-code-site -->.** Desktop
settings a person can drive: the theme file, and the desktops `/dev/desktop` already serves. It
was M11 Part F, "allowed to slip", and slipped — and rather than move it into M12 it became
trigger-gated, because a part deferred twice is a part nobody has needed. **Trigger: the settings
outgrow a hand-edited file.** The maintainer's judgement after living with `theme.toml` for a
milestone: "the file is fine. A control panel will be needed when we have a lot more settings and
the file becomes cumbersome." Its scope and its gate are kept in
[`display-arm-plan.md`](../planning/display-arm-plan.md) M11 Part F.

**This is the first use of the `no-code-site` escape hatch**, which until now had only a unit test
— it belongs to no milestone and has no code to hang a marker on, which is the case that hatch was
written for.

**An icon set — `TODO(icon-set)` <!-- check-deferrals: no-code-site -->.** The window controls are
drawn as shapes (M11 Part E batch 2a): a bar, a square, two strokes. Real icons need a naming
convention, a size convention and a lookup path, which is a second decision after the one that
makes images possible at all. **Trigger: something needs an icon that is not three strokes** — a
toolbar, a file-type glyph in the browser. M12 Part F **built** the PNG decoder (2026-09-02) and
deliberately did not build this on top of it, so what is left here is the second decision rather
than the first.

**Focus-gated clipboard reads — `TODO(clipboard-focus)` <!-- check-deferrals: no-code-site -->.**
M12's clipboard is a resource server whose *binding* is the authority: anything holding the
endpoint can read the ring whenever it likes. Modern desktops instead gate a read on the reader
holding the keyboard, which closes background scraping *within* a session — at the cost of a
dependency between the clipboard server and the compositor, and a read that fails for reasons its
caller cannot see. **Trigger: an application inside a session that the person does not trust**,
which is the day profiles stop being a build-time idea.

**Chunked clipboard transfers — `TODO(clipboard-chunking)` <!-- check-deferrals: no-code-site -->.**
The first cut caps an entry at what one IPC payload carries (4008 bytes — about two screens of
terminal text). **Trigger: the first thing somebody cannot copy.** Recorded as *expected* rather
than hypothetical, on the maintainer's own judgement when the cap was chosen. A shared memory
object was the alternative and was declined: M10 rejected handle transfer for drops because a
refused handle has no clean owner.

**A wallpaper scaled up — `TODO(wallpaper-fill)` <!-- check-deferrals: no-code-site -->.**
M12 Part F fits a too-large picture and centres a smaller one, using the box downscale that exists
and explicitly refuses to scale up. **Narrowed in Phase 5 Part E**, which built `fill` as the second
`wallpaper_mode` the key was designed for — scaling *down* to cover the screen and cropping — so a
16:10 picture fills the laptop's 16:9 screen. What remains is the upscaler, and the decision about
interpolation it needs: a `fill` of a picture smaller than the screen draws it at its own size.
**Trigger: a screen larger than the picture a person wants filling it** — the first 2560×1440
screen with the shipped 1920×1200 picture is one.

**Showing hidden files from `nxedit`'s chooser — `TODO(chooser-hidden)`.** M14 Part D gave
`nxfiles` a `Ctrl+H`, and the chooser hides dotfiles for the same reason on the same day: a
browser that hides them and a chooser that does not are one directory listed two ways by two
windows of one desktop. What the chooser has no way to do is *show* them again. The browser hangs
its toggle on a View menu and the chooser has no menu — so this needs a chooser-level control,
which is a decision about the dialog's shape rather than a line of filtering. **Trigger: a person
who needs to open a dotfile from the editor** — until then the editor still opens one given a
path, by argument or by a drop, which is how the theme file gets edited today.

**Cut and paste in the file browser — built, M14 Part D (2026-09-08).** `CLIP_KIND_PATH` sits
beside `CLIP_KIND_TEXT`, the Edit menu holds Cut, Copy and Paste, and a paste reads the ring. The
third thing this entry asked for — "a decision about what pasting a path into a **text** field
should do" — was answered by not needing one: the payload is UTF-8 and a text consumer that pastes
it gets the path as text, which is what a person typing into a field means by pasting a path. The
kind tag is what lets a *file* consumer treat it as a file instead.

**What the entry did not anticipate is where the verb lives.** A browser that remembered its own
pending cut would move files for itself and copy them for any other window; the verb is a line in
the payload, so a cut in one window and a paste in another is the same gesture as within one.

**Tabs run off the end of a window — `TODO(tab-overflow)`.** `libui`'s `tab_strip` gives every
tab a fixed `TAB_W`, so enough of them are simply not drawn. Sharing the strip out between them
was the alternative and is worse: every tab moves whenever another opens, so the one a person is
reaching for slides away as they reach, and a gate's aim point depends on how many happen to be
open. What overflow needs is a strip that scrolls, which is the same clipping-and-virtualisation
question §8 defers for containers generally. **Trigger: somebody opens more than a window's width
of tabs** — five at the default size.

**Undo keeps whole copies rather than deltas — `TODO(undo-deltas)`.** `TextAreaState`'s history
is `MAX_UNDO` snapshots of the whole buffer, which is the depth bound and the memory bound at
once. A delta stack costs the size of the *change* instead, and costs a separate inverse for every
kind of edit — an insert, a join, a split, and a replace that is two of those at once. Each is a
way to be subtly wrong and none of them is checkable by reading; a copy cannot be wrong about what
it restores. **Trigger: a file where sixty-four copies of it is a number anybody notices.**

**An undone buffer still reads as modified — `TODO(undo-clean-revision)`.** "Modified" is derived
from `TextAreaState::revision`, and undo moves it — so undoing back to exactly what is on disk
leaves the editor saying the buffer has changed, and closing it asks a question with no answer
worth giving. It is the safe direction: the alternative is comparing the whole text against the
file on every keystroke, and over-reporting costs a person one extra dialog where under-reporting
costs them their work. **Trigger: somebody finds the extra question annoying enough to say so.**

**A dialog is not kept above the window it belongs to — `TODO(dialog-stacking)`.** A `dialog` is created on top of the stack and takes
focus, so it starts above its parent; click the parent and the compositor raises it *over* its own
question, which every desktop this borrows from prevents. Nothing is lost — the dialog is still
there and still the only way out of a modified buffer — but it can be hidden behind the thing it is
asking about. The fix is a stacking rule in the compositor (a window's transients ride above it),
which is a change to `raise` and to what `raise_above` may be asked for, and M12 Part A did not
need it: nothing in the gate or in ordinary use clicks *through* a question it has just been asked.
**Trigger: a dialog somebody loses**, or the first application with two of them.

**Modality is not enforced — `TODO(dialog-modality)`.** A
confirmation does not stop its parent accepting input: `nxedit` keeps typing into the buffer while
the question is up, because focus follows the topmost window and nothing prevents a click going
back to the editor. The system has no concept of an input-exclusive window, and adding one is a
compositor rule about routing rather than about drawing. It is survivable by construction here —
the question is re-derived from `modified()` each time it is asked, so an edit made while it is up
is simply part of what is being discarded, and a *save* made while it is up removes the reason to
ask at all. **Trigger: a dialog whose question can be invalidated by what its parent does** — one
that names a file being renamed, say, rather than one that asks about a buffer.
It also covers **the gap before a dialog is placed** (2026-09-23): a dialog is not a focus
candidate until the manager places it, so keys typed between asking for one and its placement go
to the parent. `check-login` hit this as a flake, and a gate that types at a dialog now waits
for its keyboard receipt (`libui::window::Child::took_keyboard`); a person typing that fast still
reaches the parent.

**A confirmation has two answers and not three — `TODO(dialog-save-answer)`.** Discard and keep editing; there is no *save and close*.
The reason is that an untitled buffer has nowhere to save to, so the third answer is not a button
but a second flow — the name field, then the write, then the close — and half of it already exists
as a mode in the status strip. **Trigger: the editor gains a save that cannot fail to have a
destination**, which is what a save-as dialog would be.

**`form` is now eligible and still filed.** Designed since v1 and never built; its own stated
condition was "after the toolkit and the first applications", which M10 and M11 satisfied. It is
left filed rather than scheduled for the same reason the control panel is: nothing has asked for
it. See [`display-arm-plan.md`](../planning/display-arm-plan.md) → "What this unblocks".

**Nothing bounds `Desktop::Open` — `TODO(open-amplification)`.** Before M10 Part D an application
could not cause a spawn at all: its namespace holds no `/bin` and no `BIND_NAMESPACE`, and the
applications modal needs a person to click. `Open` is the **first machine-drivable spawn path**,
and the shell's handler validates the path's shape and then launches. There is no rate limit, no
cap on live openers, and no dedup — a client calling it in a loop makes the shell build a
namespace, resolve `/bin/nxedit`, spawn a process and hand it a setup channel, once per pass, and
each survivor then maps the system font and allocates two window buffers.

**Nothing existing bounds it either, and the near misses are worth naming** so nobody reads one as
the answer. `MAX_DESKTOP_SESSIONS` (4) bounds *concurrent sessions*, not requests — `nxfiles`
opens and closes a session per file, deliberately, so a per-session counter would reset on every
call. The shell serves one request per loop pass, which bounds the *rate* and not the total. And
`desktop-shell` does not reap what it launches, by design (`graphical-session.md` §3: it is not a
supervisor of the applications it starts), so it does not know how many are alive to refuse the
next one.

**What the fix needs is the accounting the shell deliberately does not have**, which is why this
is deferred rather than patched: a cap is a number to argue about, and a real answer is the shell
knowing what it launched and what is still running. The exposure today is one application, in a
namespace this same shell built, spending its own session's resources — the amplification is real
but the blast radius is a session the user is already inside.

> **Trigger: the shell gaining a record of what it launched** — which M12's application work
> implies, since tabs and a document model need it — **or the second unprivileged client of
> `Open`.** Whichever arrives first, the bound goes in with it.

Found in review (PR #259, finding 4).

**A resource server behind `/session/*` — `TODO(session-metadata-server)`.** Nitrox has no kernel
user identity: authority is held in handles, so there is nothing for the kernel to report and
identity is a *session* concept. `session-mgr` authenticates a login and then constructs the
session's namespace, so it is both the component that knows and the component that already tells a
process about its world by construction — the shell does not ask where home is, it sees `/home`.
`whoami` therefore reads `/session/user`, a binding, rather than calling a service (which would be
closer to ambient lookup than to capabilities) or a syscall (which has nothing to return).

**Today that binding is a direct handle to a memory object — a snapshot.** That is correct for a
fact immutable for the session's lifetime, and a session's user qualifies: changing user means a new
session, not a mutated one. It is *silently wrong* for anything mutable, because a client would read
stale bytes with no indication that they are stale. Hence the rule, which is a checkable condition
rather than a judgement call:

> Direct-handle binds are for facts immutable for the session. **The first genuinely mutable
> `/session/*` member is the trigger** to put a resource server behind the prefix.

**The migration does not touch any client.** A userspace-server binding answers a resolve with
`OBJECT_KIND_MEMOBJ`, which the kernel cross-context-installs — so `lookup + map + read` is
byte-identical whether the path is a direct handle or a server. The namespace exists precisely to
hide that difference (it is the same reason `/home` can be a server subtree while `/dev/console` is a
direct handle, and no client cares). The cost of the migration falls entirely on `session-mgr`.

**Watch the coupling with B3 (env), which arrives first.** The shell subproject's open question B3 —
*"env vars as namespace-scoped resources"* — is the same problem one milestone earlier: mutable,
namespace-scoped values, due in Milestone 3 when the interpreter needs env. Whatever mechanism B3
builds for that is very likely what `/session/*` should migrate onto, rather than a bespoke session
server. Designing B3 without `/session/*` in view risks two mechanisms for one problem and two
migrations instead of one.

Expected timing, from the roadmap: the *hard* trigger is the console/tty server and the compositor
terminal (stepping-stones 5-6), where a tty and job control are mutable session state with several
consumers needing one consistent answer — the rich REPL is already recorded as gated on exactly
that. So the snapshot has roughly two milestones of runway, and B3 in Milestone 3 is the design
checkpoint.



**Where a Tier-0 program's output goes — `TODO(tier0-output-sink)`.** A coreutil spawned without a
shell has no `stdout` (stream handles arrive in the setup message, which the shell sends), so it
currently falls back to plain text via `kprint` — i.e. into the **kernel log**. That is fine as
debugging scaffolding and wrong as a design: `kprint` is a kernel *diagnostic* facility, the klog
is a bounded ring (8 KiB boot prefix + 8 KiB recent, Slice D1), and program output written there
**evicts kernel diagnostics**. It is also a layering inversion — a userspace program's normal
output should not travel through a kernel debug path.

Two candidate shapes, and the choice is about whose job it is to supply a sink:

1. **The program falls back to `/dev/console`** instead of `kprint`, opening it through its own
   namespace. Minimal change, keeps "no stdout" as a state programs handle, and the machinery
   already exists — the console is a kernel server bound at `/dev/console` in the root namespace,
   and session-mgr already re-binds it into session namespaces.
2. **The spawner always supplies streams**, so Tier 0 stops meaning "no streams" and starts meaning
   "streams the spawner chose". Init would construct a minimal setup message with `stdout` bound to
   a console handle (or explicitly to nothing, meaning *discard*). This removes the fallback path
   entirely rather than redirecting it, leaving one output path instead of two — at the cost of
   giving every spawner that job.

**Option 2, on the Linux precedent (checked 2026-07-30, empirically and against the kernel source).**
Linux coreutils have **no fallback at all**. `ls` with fd 1 closed prints
`ls: write error: Bad file descriptor` and exits 2 — the same when exec'd directly with 0/1/2 closed
and no shell involved. The program writes to fd 1; if it is not open, `write()` returns `EBADF` and
the program fails loudly. It never invents a destination.

The guarantee lives entirely outside the program, in four places: the kernel opens `/dev/console`
and dups it to 0/1/2 for **PID 1** (`console_on_rootfs()` in `init/main.c`); every other process
**inherits** 0/1/2 across fork/exec; detaching daemons explicitly redirect to `/dev/null`; and for a
**setuid** exec the kernel plugs `/dev/null` into any unallocated 0/1/2. That last one is a security
measure rather than a convenience — a setuid program that opens a file would otherwise be handed
fd 1 and could be tricked into writing to it — and note it plugs `/dev/null`, not a console: the
kernel ensures the descriptor *exists* and never decides the output should be seen.

So the precedent endorses option 2, and pushes it further than "fall back to something better": the
end state is that a stage **has no fallback** and fails when it has no `stdout`, exactly as `ls`
does. "Discard" stays expressible as an explicit `/dev/null` equivalent, which is also the daemon
idiom.

**The one place the analogy breaks, and the actual cost of option 2 here.** Linux gets "the spawner
supplies" almost free, because descriptors are *inherited* — a spawner that does nothing still
passes its own along. Nitrox has no inheritance: authority is explicit handles and a spawned process
gets exactly what the setup message carries. So what Linux obtains by default, init and every future
spawner must do deliberately. That, rather than the choice of sink, is the part to design.

Trigger: raised 2026-07-30 while planning coreutils Milestone 2 — acceptable while init and the test
harness are the only spawners, but it should not survive the shell (Milestone 3), which is the point
at which Tier 0 stops being the common case and the current behaviour would start filling the klog
during ordinary use.

**Shell grammar specification.** The shell's data model is committed (typed structured streams, port-based wiring, the display verb, model-view decomposition). The exact syntax is deferred to shell implementation. Trigger: when shell implementation begins.

**`std` port for Nitrox target (now a Phase 4 target, 2026-07-20).** Reframed from "deferred
indefinitely" to a serious, faithful compatibility target — the portable API for *application*
code, riding the native ABI (libos/libstream stay the capability-native API for system code).
`std::fs` resolves paths through the process's root namespace (bounded ambient, capability-safe);
`std::io` blocking maps to `sys_io_submit` + `block_on`; the kernel stays pure. Placement: **FP/AVX2
+ XSAVE lands early** (also unblocks `no_std + alloc` ecosystem crates); the **full cluster**
(thread-local storage, real `std::thread` → the slice-3b deschedule IPI, the `std::{fs,io,sync,thread}`
subset, `x86_64-unknown-nitrox.json`) is **consumer-driven** — it lands with portable programs / the
browser, not as a desktop-MVP gate. See the decision log (2026-07-20; supersedes 2026-07-13). It is
Phase 7 ([`phase-7-portable-runtime.md`](../planning/phase-7-portable-runtime.md)): thread-local
storage (`sys_thread_set_tls`) landed 2026-11-30.

**Dynamic linking.** Everything is a **static, non-PIE `ET_EXEC`** today: the kernel ELF
loader rejects `ET_DYN` and `PT_INTERP` outright, and each program carries its own copy of
everything it uses. When this was first written that was *right* — the shipping binaries were
13–73 KB (`no_std` + `alloc`, hand-rolled runtime), so a loader would cost complexity and save
nothing.

**It stops being right at the GUI toolkit**, for a reason worth stating precisely: static
linking defeats page sharing exactly where sharing would pay. Shared file-backed text
(planned as B4a) shares pages across *instances of one program*, because it maps the same
`FileObject`. Two different statically-linked apps that both embed the toolkit hold
byte-identical code in **different files**, so they share nothing — not through B4a, not
through CoW, and not through the content-addressed store, which dedupes whole files. Five
apps each embedding a 2–5 MB toolkit is 10–25 MB of duplicated, unshareable text on a
256 MB machine. Dynamic linking is what extends B4a's sharing *across* programs; B4a is
what makes a loaded library shareable at all (without file-backed mapping, loading a `.so`
would eagerly copy it per process — the complexity with none of the benefit).

What it needs, roughly in order:

1. **Thread-local storage first**, a hard prerequisite: the dynamic TLS models need `FS_BASE`, which
   `sys_thread_set_tls` sets (built 2026-11-30).
2. **Kernel: accept `ET_DYN` + `PT_INTERP`** — map the interpreter and enter it instead of
   the program. User-space ASLR already supplies the base randomization PIE wants (28 bits
   for ELF/stack/mmap).
3. **A userspace `ld.so`**: map segments (over B4a's file-backed path), walk the dependency
   graph, process relocations (`RELATIVE` / `GLOB_DAT` / `JUMP_SLOT`), resolve symbols, run
   init/fini arrays.
4. **An ABI answer, because Rust has no stable ABI.** Two viable shapes: a **C ABI seam**
   at the library boundary (`extern "C"`, `#[no_mangle]`) — stable across compiler versions
   but awkward for Rust-to-Rust calls; or **whole-system build coherence** — one pinned
   compiler, everything in a generation rebuilt together, Rust ABI used freely within it.
   The **content-addressed store + generations makes the second genuinely viable here** in a
   way it is not on a conventional distro: a generation already *is* a coherent closure, and
   a toolchain bump is just a new generation. Recommended shape: coherence as the default,
   with a deliberate C seam only where a plugin boundary needs to outlive a rebuild.

The store and profile layers already anticipate this — `content-addressed-store.md` reserves
`lib/<library>` and `profiles-and-namespace-projection.md` designs `/lib`, both explicitly
"once dynamic linking exists".

It was scheduled with the GUI toolkit milestone, its trigger the second or third GUI application,
the point where one library would be resident more than once. The toolkit shipped as Rust
libraries statically linked into five.

**Deferred again at Phase 7's end** (2026-12-07, the maintainer's call; Phase 7 Part G was its
plan). Measured then, the toolkit is not the 2–5 MB the paragraphs above feared: `libui`,
`libdraw`, `libterm` and the font crates come to 81–242 KB of code in each graphical program
(`desktop-shell` 242, `nxedit` 178, `nxterm` 163, `nxfiles` 149, the greeter 81), about 0.8 MB in
all, so sharing it saves some 0.6 MB of a 256 MB machine with every one running. Nor do copies of
one program share their text: a spawn copies its image into frames of its own, so a second terminal
holds its 340 KB of code and read-only data again. B4a's file-backed text would share those, with no
loader. A library's update alone buys little where a generation is rebuilt whole, as point 4
recommends, and nothing planned loads code at run time. **Trigger**: a library of several MB that
several programs link (a browser engine more than one application embeds), memory pressure measured
on the target, a need to load code at run time, or software ported with shared libraries, which
needs the POSIX C shim first. The size of one image was a separate limit, met first: since Phase 9
Part A.2 an image may be 16 MiB, a memory object's largest.

**What a failed run did — `TODO(failed-run-rows)`.** `copy`, `mkdir`, `move`, `remove` and `touch`
act on each operand in turn and write their rows once every operand is done, so a failure part way
ends the program before any row: `remove a b missing` deletes `a` and `b`, and says only that
`missing` is not there. Writing the rows done so far before failing would not reach the person on
its own, as a pipeline with a failed stage raises its error and drops its value
([`shell-language.md`](../spec/shell-language.md) §1), so only a stage downstream would see them.
Two shapes: each program says what it did in notices before its error, which the shell shows on a
failed pipeline; or the shell shows a failed pipeline's value beside its error, and the programs
write the rows they have, a change to the language's fail-loud rule that reaches every program.
Until then the five pages say a failed run writes no rows, and `list` shows what is left. Trigger:
a person losing track of what a failed destructive run did, or the shell's failure display being
reworked.

**Two bugs the laptop showed, never reproduced** (laptop-1 and laptop-2 in
[`bug-bash.md`](../planning/bug-bash.md)): `nxterm`'s output appearing only once the pointer
moves, and the Applications menu's search clearing while it is typed. Deferred past Phase 7, the
maintainer's call (2026-11-24): each needs a way to make it happen first. Trigger: either seen
again, on the laptop or in a gate.

**POSIX compatibility shim.** Optional future. Translates POSIX calls to handle-based equivalents. Enables ported C software without native rewrites. Not a design constraint; the native interface design doesn't bend to accommodate POSIX. Trigger: a must-have C dependency (target the pure-Rust ecosystem first — see the 2026-07-20 std stance).

**A TCP engine of our own.** Phase 8's netstack server runs smoltcp 0.14.0, patched here and
vendored with our fixes (2026-12-09), behind a socket protocol no smoltcp type crosses (the maintainer's call, 2026-12-08;
[`phase-8-networking.md`](../planning/phase-8-networking.md)). As of 0.14.0 smoltcp does not
retransmit by the SACK blocks it receives, has no silly-window avoidance, which RFC 9293 requires,
no listen backlog and buffers fixed at a socket's creation, and holds TIME-WAIT 10 s. Its upstream
closes PRs with LLM-written content, so its fixes are ours to carry. Triggers: Phase 9 measuring a
limit smoltcp sets, a defect we cannot patch, or the patch set outgrowing the crate.

**A NIC's own address looped back — `TODO(net-own-address-loopback)`.** Phase 8 Part D.1's loopback
interface takes `127/8` alone: a connection from the machine to the address its NIC was leased,
`10.0.2.15`, leaves by that NIC, where no peer answers for it, as smoltcp knows no address but an
interface's own. Taking it would mean the loopback answering for every interface's address, kept
as leases change. Trigger: a program that must reach its machine by its leased address.

**What a page's scripts reach is Blitz's script layer's, a thin one.** Phase 9 Part G runs pages'
scripts in `nxweb` through `blitz-vibey-script` on Boa, vendored with changes of ours
([`browser.md`](../architecture/browser.md) § *Scripts*). What it leaves out, each deferred:

- **A script a script inserts — `TODO(script-inserted-scripts)`.** The layer runs the `<script>`
  elements the HTML holds, once; one a script appends is not run. MediaWiki loads its modules so.
  Trigger: a page a person reads whose content a script so loaded builds.
- **`XMLHttpRequest` — `TODO(xhr)`.** The layer has `fetch()` alone. Trigger: a page a person reads
  whose script stops at it.
- **`fetch()`'s other methods and bodies — `TODO(fetch-bodies)`.** `GET` and `HEAD` alone, bodies
  as text. Trigger: a page whose script posts.
- **Navigation by `location` and the history API — `TODO(script-navigation)`.** Assigning
  `location.href` goes nowhere; the layer's `history` is in memory, its `pushState` changing
  `location` alone, never the address shown or the window's history, and no `popstate` comes.
  Trigger: a page whose links are a script's.
- **Another origin's answer a server allows — `TODO(cors)`.** A script's `fetch()`, and a module,
  by `src` or an import, reach the page's origin alone, every hop, with no CORS: a site that allows
  another to read it is refused as one that does not, a library's module on a CDN among them.
  Trigger: a page whose script reads a server that allows it, or runs a module from one.
- **A module's imports fetched ahead — `TODO(imports-ahead)`.** The layer's module loader asks
  for an import as it runs, synchronously, so `nxweb` fetches it while the window waits, no longer
  than the turn's time limit. Trigger: a page of modules measured slow to open.
- **A long built-in under the time limit — `TODO(builtin-time-limit)`.** The deadline is read at
  each call and loop turn, and in `regress`'s backtracking; a built-in that runs long without
  calling back, as `new Array(5e7).fill(0)` (14 s on the host), is not stopped, though memory bounds
  it. Trigger: a page that holds the window so.

### Runtime libraries

**TypedRecord support for enums.** The `#[derive(TypedRecord)]` macro initially supports primitive scalars, `String`, `Vec<T>` of TypedRecord, nested structs, `Option<T>`, and `RawHandle`. Enums (tagged unions) are deferred; they require wire-format extensions and more complex derive code. Trigger: a concrete need; not foreseen as urgent.

**TypedRecord support for generics beyond `Vec<T>`.** Same reasoning. Deferred until a concrete need.

**Lifetimes beyond `'static` in TypedRecord.** Same.

**iovec-style scatter/gather user access.** All current copy primitives operate on contiguous buffers. Scatter/gather (vectored I/O equivalents) isn't initially needed. Trigger: a syscall whose performance benefits from it.

**A `std` file is resized by its path — `TODO(file-resize-by-handle)`.** A file's handle reads
and writes it, but only a resolve of its path grows or cuts it, so `std`'s `File` keeps the path it
was opened by. A file renamed or removed while it is open is grown or cut at its old name: **the
file now there, if any, is grown with zeros or cut**, and the write or `set_len` that asked fails
`NotFound`, as the open file's own handle shows it unchanged. Only a file with no blocks, or one cut
to none, takes the handle the resolve answers, as FAT makes it another object: one put at the old
name since is written in its place. A resize carried by the handle, an I/O operation the kernel
forwards to the file's server, would follow the file. Trigger: a ported program that renames or
replaces a file it holds open, and writes on.

**A `std` child gets a copy of its parent's namespace — `TODO(std-narrower-namespace)`.**
`std::process::Command` spawns a child with a copy of every binding its parent holds, as the
shell gives its stages theirs. Phase 7's call 6 has a `std::os::nitrox` extension hand a child a
narrower one; that needs a public `std` type for a namespace and a way to narrow it, and was
deferred at Part D.6 (the maintainer's call, 2026-12-04): neither ripgrep nor the phase's Definition
of Done starts a child. Trigger: a ported program that starts children and should confine them.

**A `std` child's end the queue dropped is waited for for ever — `TODO(std-child-end-dropped)`.**
`std::process` learns a child's end only from its `ChildExited`, on a queue of 64 that drops what
overflows it, saying `NotificationsDropped`, which the runtime thread cannot pair with a child.
`wait` on a child whose end was dropped then waits for good, and nothing else holds the end: a
process handle is not waitable, and its stat carries no exit. Reachable only by more than 64
notices waiting unread, while the runtime thread, which reads them as they come, cannot run. Found
in the review of Phase 7 Part D.6. Trigger: a program with many children ending at once, or an exit
state on a process handle's stat.

**A spawn that gives a child a terminal waits on a read — `TODO(std-terminal-one-asker)`.** A
program asks its terminal one request at a time, as the replies come on one channel; a thread
reading a line holds it until the line comes, so another thread starting a child that inherits stdin
waits for the line before the child can be given a terminal of its own. Two askers on one channel
need replies sorted to their askers, which the shell, with one, never needed. Found in the review of
Phase 7 Part D.6. Trigger: a program that reads its terminal on one thread and starts children on
another.

**A native child of a `std` program writes the typed stream — `TODO(std-native-child-streams)`.**
A `std` program's streams carry bytes; a native child it starts, inheriting them, writes the typed
stream into them (`program-notes.md`), and its last message, marked the last, ends the stream for
its reader while the parent may still write. The shell will place adapters between bytes and typed
stages (Phase 7 Part E.2 and E.3); `std::process` is to place the same, reading the child's note.
Found in the review of Part D.6. Trigger: Part E's adapters.

**A create's failed grow leaves the file it made — `TODO(create-grow-undo)`.** A resolve carrying
`RESOLVE_CREATE` makes the file, then grows it; a grow that fails gives back its blocks and fails
the resolve, but the name stays, an empty file. A create-new asked again is then refused
`AlreadyExists` for a file its caller never got. Removing it there would free an inode, which only
follows a `File::Forget` the resolve's pure core cannot send. `std` creates at size 0, whose grow
changes nothing. Trigger: a caller of `libos::fs::create_new` with a size that may not fit.

**Per-thread CPU accounting (`ProcessCpu` / `ThreadCpu` clocks) — `TODO(sched-acct)`.**
`sys_clock_read` services `Monotonic` and `Realtime`; the two CPU-time clocks return
`Unsupported` because the scheduler does not accumulate per-thread run time. The natural
home is the context switch (charge elapsed monotonic time to the outgoing thread) plus a
per-`Process` roll-up on reap. Trigger: profiling or accounting that needs CPU time rather
than wall time — a `time` builtin, per-process scheduler statistics beyond the existing
`/proc/sched/stats`, or rlimits (which need CPU-time accounting to enforce a CPU limit).

**A receive's status is an `i64`, not a `KError` — `TODO(recv-kerror)`.** `libkern::channel_recv`
and `channel_recv_raw` return `Result<Received, i64>`, so each caller spells the status it
matches by hand — `KError::PeerClosed.as_i32() as i64`, `KError::PeerClosed as i64`, or a local
`E_PEER_CLOSED` — and a wrong constant compiles. A `KError` would make each a checked match. It
waits for the receive's move to libos, whose wrappers return its typed `Error`, so the forty-odd
callers change once: the move the safety survey's plan, in PR #398, proposes. **libos's `recv`
answers a `KError` since Part E.1**, and the callers move onto it in E.2–E.5. Trigger: that move,
or a status mismatched at a call site. **The same callers read a held receive as nothing queued.**
`OutOfMemory` leaves the message queued, so their wait fires again at once and they spin until
memory returns, which keeps the idle thread's reclamation from freeing any. `control::recv` and
`auth-service` pause on `RecvFailure::Held`; the move gives every other server that. **And a
forwarding endpoint whose peer has gone**: the compositor's, the clipboard server's and the tty
server's stay signalled and `sys_wait` fires again at once, a spin for the rest of the boot, where
`auth-service`'s leaves the wait set and `storage-service`'s and `device-mgr`'s exit. Only the
registration going reaches it, which takes `service-mgr` with it.

**Any process can end a test run — `TODO(test-verdict-authority)`.** `sys_test_exit` checks no
handle and no syscap: a kernel built with the test harness writes the verdict to `isa-debug-exit`
for whichever process asks, and every other kernel refuses it `Unsupported`. So on a test image any
program ends the run with the verdict it likes, a stop of the machine with no authority behind it,
and `libos::system::test_verdict` makes that a safe call for every crate on libos. Only `init` and
`boot-probe` should hold it: a handle, as pre-Phase-7 Part E.10 made the stop and the clock set
`Write`s to nodes (2026-11-15). E.10 left this one, a test build's debug call outside the
numbered surface it changed. Trigger: a verdict node for the test harness, or a test run ended by
a process that should not hold the verdict.

**A resource-server reply's field offsets are literals on both sides — `TODO(rsproto-offsets)`.**
`abi-sync-check` holds the kernel's rsproto constants to `librsproto`'s (the safety survey's
proto-o6), and `put_block_run` writes a block run at the offsets the kernel reads, pinned by bytes.
The fields around it are written at literal offsets by `librsproto` and read at literal offsets by
the kernel: a `FILE_BLOCKS` reply's block size, run count, file id and flags at 8, 12, 16 and 24, a
`SUBNAMESPACE` reply's `consumed` and base length at 8 and 10, and a `ResolveReply`'s `content_len`
at 4. The check compares named values, so naming each on both sides would let it hold them. Part
E.7 of [`syscall-surface.md`](../planning/syscall-surface.md) rewrites the resolve and its replies,
and names them there rather than now and again then. Trigger: E.7.

**vDSO-equivalent for `sys_clock_read`.** On modern Linux, `clock_gettime` is implemented in vDSO — userspace reads TSC directly, no syscall. Nitrox initially does one syscall per `sys_clock_read`. The API shape leaves room for this optimization later (the `ClockId` enum can map to fixed memory locations) without changing call sites.

### Concurrency primitives

**The three handle-validation paths check the same things in different orders —
`TODO(handle-validation-order)`.**
`docs/spec/handle-encoding.md` § "Validation algorithm" gives twelve steps and says "in order".
`lookup` follows it. `close` and `restrict` do not: they fold the segment and slot bound checks
into one test, and they read the object pointer **last**, where `lookup` reads it at step 6 —
before generation and owner rather than after.

Two consequences, neither fixed. The visible one is a **disclosure difference**: for one closed
handle and a caller who is not the owner, `lookup` answers `InvalidHandle` while `close` and
`restrict` answer `NotOwner` — telling a caller holding no capability that the slot is live and
owned by someone else. The other is a trap for anyone testing this file: the input that isolates
`restrict`'s object-null guard does not isolate `lookup`'s generation guard, because `lookup`
answers at step 6 and never reads the generation. A test built on the wrong order passes against
a build with the guard deleted, which is the vacuity PR #208 existed to remove.

Not fixed there because reordering `close`/`restrict` changes observable error codes for
existing callers, and unifying on the spec's order is a bigger change than the PR's scope.
Found in review of PR #208 (2026-08-18). Trigger: the next change to any of the three ladders,
or the first caller that distinguishes `NotOwner` from `InvalidHandle`.

**Explicit grace-tracker quiescence on the syscall path — `TODO(smp)`.** The handle
table's deferred-close reclamation waits for a grace period tracked per *context id*.

**Corrected 2026-08-18 (audit D.5c): this entry rested on a premise that had been false for
seven weeks.** It said `current_ctx_id()` "returns **0 in production builds** — every CPU
shares one context", and named "a real per-CPU context id, where one CPU's quiescence no
longer implies another's" as the *future* case that would break things. That is the current
implementation. `kernel/src/handle/mod.rs` returns the running CPU's dense index, and has
since `ef47861` (2026-06-29, Phase 3 slice 0) — while this entry was still being revised as
late as 2026-07-24, citing that date's exit-time reclamation sweep. So the hazard it sent a
reader looking for had already arrived, and the entry read as reassurance.

What remains true is the argument that does not depend on the premise: every handle syscall
routes through a `HandleTable` method that takes and drops a read guard, marking that
context quiescent on drop, so deferred closes are reclaimed on the next allocate/close. What
would break it is a syscall path touching the table *without* such a method. Audit A.5
enumerated the syscalls against exactly that question and `restrict` came out as the one that
mutates an entry outside the read guard — its guards are now pinned (PR #208) but the
enumeration is the thing to redo when a new writer appears.

Trigger: a non-method table access, or a `ctx_id` that stops being the CPU id (the Process
slice intends `Process::current().ctx_id()`).

**`ArchSmp::cpu_count` reports `1` — `TODO(smp-cpu-count)`.** The x86_64 port returns a
constant `1` on every CPU, however many bring-up starts: the count was to be learned from Limine's
SMP response and never was. Its one caller is the boot line `smp: cpu 0 online …, N of max …`,
printed before any AP starts, which is why nothing noticed. The per-CPU bound everything relies on
is `MAX_CPUS`, which dense indices never reach, not this. Found cutting the arch layer's comments
(2026-10-17). Trigger: the first caller that needs the count — a per-CPU structure sized by it, or
a report of the machine's CPUs.

**Priority inheritance for userspace synchronization.** Userspace mutex/condvar implementations built on `sys_wait` don't initially address priority inversion: a wait on a word names no owner, and a wake takes the longest waiting, whatever its class. Trigger: a real-time workload where priority inversion is a problem.

**Deadline scheduling (EDF) as a fourth scheduler class.** RealTime class uses fixed priority, not EDF. Adding EDF is possible without architectural changes — fourth scheduler class. Trigger: a workload that benefits.

**Endpoints holding each other through a namespace are never freed —
`TODO(ipc-handle-cycles)`.** A send refuses the endpoint it is for and any endpoint already holding
one (2026-10-22, the bug bash's kobj-6 and PR #391's review), which closes every cycle made of
endpoints alone: its last move is always one of the two. A namespace holds endpoints too, through
its bindings, so an endpoint bound into a namespace, and the namespace sent into that endpoint's
ring, hold each other: their rings, up to 4 MiB each at the deepest queue, and whatever they hold.
Binding needs `BIND_NAMESPACE`, which only the supervisors hold. Linux collects in-flight
descriptors for the same shape (`SCM_RIGHTS`). Fix shape: a collector run when an endpoint
holding objects closes, or the send rule extended to whatever can hold an endpoint. Trigger: a
binder outside the supervisors, or the first report of kernel memory lost this way.

### Memory management

**A copy's page the kernel has no memory to back reads as a bad address — `TODO(copy-fault-oom)`.**
A kernel copy that meets a page not yet faulted in, when no frame or page table can be had for it,
fails `FaultFromUser`, which the caller cannot tell from its own bad pointer, where `OutOfMemory`
would say a retry might help. The copy's recovery path carries no reason, and nothing can force the
allocation inside the `#PF` handler to fail: frames fail on demand only in host tests, which reach
no handler. A ring-3 touch of that page is a fatal fault, so the copy is no blunter. Trigger: a
boot hook that fails a frame allocation, or a caller that retries under memory pressure.

**A kernel copy from a file's page not resident fails — `TODO(copy-from-unread-file)`.** A copy of
user memory that meets a page not yet faulted in is served in the `#PF` handler where nothing has
to wait: an anonymous page is zeroed, and a file's page the cache holds is mapped. A file's page
the cache does not hold fails the copy at once, `FaultFromUser`. Fetching it would stop the thread
on a device inside a syscall, with no `PendingOperation` and no deadline, which async-first does
not allow, and a `sys_wait` could not then bound even the copy of its own results. A program that
passes a buffer in a file it mapped touches its pages first. A `sys_wait` whose word is on such a
page ends at once, unread, for its caller's look at the word to read it. Trigger: a consumer that
cannot, which would want the copy to answer through a `PendingOperation` of its own.

**The process memory model — one pass, four parts.** These extend the same AS/fault
machinery and should land together rather than as four independent entries each waiting on
the others:

1. **Copy-on-write, private file-backed data.** `MappingKind` has only
   `Anonymous`/`FileBacked` — no private/CoW kind — so a writable `PT_LOAD` cannot be
   mapped from the image. Needs a CoW fault path plus refcounted shared frames.
2. **Lazy `MemoryObject` backing.** `sys_memory_create` allocates and zeroes **every**
   frame eagerly, which is why `MemoryObject::MAX_SIZE` (16 MiB) exists at all — a DoS
   guard, not a designed ceiling. The `#PF` half of the gate is already closed
   (`AddressSpace::fault_in` + `map_vma_lazy`, 2026-06-12); what remains is a sparse
   per-page frame table allocated on fault. **And commit points** (found 2026-12-14, detailing
   Phase 9, which kept objects committed): a memory object is shared where a mapping is not.
   An I/O submission must commit its range in thread context, so no DPC allocates and no DMA
   list meets a page without a frame; a mapping into another process must commit the object,
   the mapper refused at map time, so the compositor never faults on a client's buffer; and
   native heaps must commit what they hand out, so init still meets a null. Trigger: a program
   image or a window buffer past 16 MiB, a 4K screen's among them.
3. **Per-process resource limits (rlimits).** CPU time, process count, committed memory —
   none are bounded today. Lifting `MAX_SIZE` *requires* this: the cap is what currently
   stands in for accounting.
4. **User-stack guard page + grow-down stacks.** The loader reserves a fixed 4-page stack
   with **no guard page**, so an overflow runs into whatever VMA sits beneath it. Kernel
   thread stacks already have the discipline (vmap: 16 KiB + 1 guard page); this is the
   userspace counterpart.

**Shared read-only text is *not* in this bundle** — it needs no CoW (the existing
`FileBacked` kind suffices) and is scheduled as **B4a of the pre-CLI substrate-hardening
pass** (`docs/planning/phase-4-desktop.md`). One design constraint it exposed: every resolve
minted a **fresh `FileObject` with its own page cache**, so sharing across instances required
the spawner to reuse one image handle per program, or inode-keyed caching. The second arrived with
administration Part C.1 (2026-09-24), for files on a block filesystem: every resolve of a binary
now shares one object.

**Trigger for the bundle:** the GUI toolkit / desktop-apps milestone — several apps linking
one toolkit, with real `.data`/`.bss` and enough concurrent instances that private copies
and eager allocation start to matter — or, earlier, a profile showing spawn latency or RSS
bound. Without `fork`, CoW's only consumer is the ELF data segment, which after B4a is a
few KB per process; that is why this is scheduled rather than urgent.

**NUMA-aware scheduling and memory allocation.** Architecture does not preclude NUMA but does not exploit topology. Single buddy allocator zones, scheduler treats all CPUs as uniform, work stealing ignores topology. Trigger: NUMA hardware where the lack of awareness is producing measurable problems.

**Per-CPU slab caching.** Phase 1's slab allocator uses a single global spinlock per
cache. SLUB's per-CPU optimisation (a `current_slab` pointer per CPU, the cache lock taken
only on slow paths) is structurally compatible with the existing state machine. **Its
original trigger — "SMP bring-up introduces per-CPU areas" — has fired** (SMP landed in
Phase 3 and per-CPU areas exist), and it was not done, so this is now carried on a
performance trigger instead: allocator contention showing up in a profile, or a workload
where several CPUs allocate hard concurrently.

**Empty-slab reclamation back to the buddy.** Once a slab cache grows by one page, that page stays with the cache forever. Production kernels reclaim wholly-empty slabs after a watermark; Nitrox doesn't yet. Trigger: long-running workloads where slab churn produces visible memory bloat, or memory-pressure handling (the OOM daemon) needs a hook to drain caches.

**DMA / Normal zone split in the buddy.** The buddy treats every Usable frame above 1 MiB as a single pool — `DmaBuffer` returns whatever block the buddy gives, with no address-range constraint. A below-16 MiB (ISA-DMA) or below-4 GiB (32-bit-only PCI) zone would only matter for a device that **cannot** do 64-bit DMA, which the project's **no-legacy ≈2014 / x86-64-v2 baseline excludes** (modern AHCI advertises `CAP.S64A`); the dev loop's 256 MiB of RAM is sub-4 GiB regardless. Trigger: a real driver that genuinely needs an address-constrained zone (none foreseen). When it lands, `DmaBuffer::alloc` grows a max-physical-address (DMA-mask) parameter and the buddy a zoned free-list. See the `TODO:` comment in `kernel/src/mm/buddy.rs`.

**Partial / splitting `sys_memory_unmap` — `TODO(mm)`.** The syscall takes `(addr, size)`
but **ignores `size`**: it unmaps the whole VMA covering `addr`. So an unmap of part of a
mapping silently unmaps all of it — the caller asked for less and got more, with no error.
Every caller today maps and unmaps whole objects, so it has not bitten, but it is a
footgun rather than a limitation. Honouring `size` means splitting a VMA (and, for a
file-backed one, adjusting the cache-page range), which the VMA tree does not do yet.
Trigger: any caller that unmaps a sub-range — an allocator returning part of an arena, or a
`std`-style `munmap`. Until then the argument should arguably be rejected when it does not
cover the whole VMA, rather than ignored.

**Reclaiming empty intermediate page tables on unmap.** `ArchPaging::unmap_page` clears the leaf entry but leaves the PDPT/PD/PT frames it walked through allocated, even when an unmap empties one. Reclaiming them needs a per-table populated-entry count (or a 512-slot scan on every unmap). Phase 1 runs a single address space with little mapping churn, so the leak is negligible. See the `TODO:` comment in `kernel/src/arch/x86_64/paging.rs`. Trigger: address-space teardown (process exit) or `munmap`-heavy workloads make the retained tables a measurable cost. **Reclaiming one under a loaded root breaks `ArchPaging::translate`'s contract**, which safe code relies on for the active root (`MemoryTypes::of_mapping`, the page-fault diagnostics in `idt.rs`): the reclaim then waits for the TLB shootdown and for no walk to be in flight.

**Range TLB invalidation (`flush_tlb_range`).** `ArchPaging` exposes `flush_tlb_page`
(one page) and `flush_tlb_all` (a CR3 reload), so a bulk unmapper issues one
`flush_tlb_page` per page. The **cross-CPU shootdown is built** (substrate hardening Parts
B/C, 2026-07-21: `tlb::shootdown`, IF-robust, broadcast on user-page unmap) — only the
*range* form is missing. Trigger: an unmap path whose per-page flush loop is measurable
(large `munmap`, address-space teardown).

### Testing and CI

**Per-case QEMU test framework (`tests/qemu-tests/`).** `cargo xtask test-qemu` adjudicates
the *whole boot* from one `isa-debug-exit` verdict — the self-test payload is the suite, and
CI runs it (2026-07-24). A per-case framework, where an individual test asserts something
the boot chain does not already exercise, remains deferred. Trigger: a case that cannot be
expressed as "the boot completes and the harness agrees". See
`docs/conventions/qemu-integration-tests.md`.

**One process can take every deadline-heap slot — `TODO(deadline-slot-quota)`.** A timer brings one
slot and an IPC endpoint four (2026-10-25), and the heap grows to cover them, to one buddy block:
about 131,000 slots. A process creating some 32,000 endpoints or 131,000 timers takes them all,
and every other process's `sys_timer_create` and `sys_channel_create` then fail `OutOfMemory`. It
is the quota question the 512-thread cap left (2026-10-22): one process can take every thread
too. Part H of the work before Phase 7 left it here (the maintainer's call, 2026-11-19), and on
2026-11-23 the servers' slots with it: no share a session there either (`TODO(server-fanout)`).
Trigger: per-process accounting (the rlimits item above), or a report of the refusal.

**Removing a deadline is a scan of the heap — `TODO(deadline-heap-scan)`.** `deadline::remove` finds an
entry by its target, linearly, under `SCHED` with interrupts masked, and a debug build's
`push_promised` counts a kind the same way. While the heap held 16 that cost nothing; it now
holds what is promised, so a process holding tens of thousands of armed timers slows every timed
`sys_wait`'s resume and every re-arm: about 46 µs a push and remove at 66,000 entries, as PR
#396's review measured on the host, against 19 ns at 16. The fix keeps each entry's index in its owner, for an O(log n)
removal. Trigger: a measured stall, or a workload holding thousands of armed timers.

**Every device interrupt is pinned to the BSP, so a BSP park kills all I/O.**
`install_isa_irq` (`kernel/src/arch/x86_64/ioapic.rs:370`) routes each GSI to `Irq::id()` —
the boot CPU — in physical destination mode. `sched::leave_online` (2026-08-13) keeps the
scheduler correct when a CPU parks, but nothing re-routes its interrupts, so a ring-0 fault on
the BSP silently ends disk, serial and PS/2 I/O while the APs keep scheduling. Measured
2026-08-14: parking CPU 3 mid-boot leaves `test-qemu` passing; parking the BSP at the same
tick leaves the machine running — it completes the UI and input self-tests and prints
`init: harness passed` — and then stalls at the login chain, which needs the filesystem. The
parked CPU was running its *idle* thread, so this is interrupt routing and not a stranded
thread. Fix shape when taken: route to a live CPU, and re-route (or broadcast) on park; that
is an interrupt-architecture change, not a scheduler one. Trigger: real-hardware bring-up,
CPU hot-unplug, or any work that makes a ring-0 fault on the BSP something the system should
survive rather than merely diagnose.

**CI's wall clock is past six minutes.** Measured 2026-11-24 over the last 59 green runs: a median
of 7.6 minutes, and 6.8 on the 25 where the runners' install of QEMU took under two minutes (it
took over two on the other 34). The build job alone has a median of 6.7, its host tests 3.5 to 5
of it, where B.3 left the whole at 5.7. The Definition of done's "about 6 minutes"
([`pre-phase-7.md`](../planning/pre-phase-7.md)) is deferred past Phase 7, the maintainer's call
(2026-11-24). Trigger: a run's wall clock past ten minutes as a rule, or CI's next pass.

~~**`libkern` mock-syscall test mode.**~~ **Built 2026-11-03, in libos rather than libkern**
(pre-Phase-7 Part E.2): libos's `sys` seam selects a model of the kernel under its own tests, and
under its `mock` feature in a test build, so a crate above it takes the model as a dev-dependency
and its paths through libos run in host tests. It answers as the kernel does rather than replaying
a record (`docs/architecture/libos.md` § *The host-test syscall seam*). A crate that calls
`libkern` directly still has none, which the move onto libos ends.

### Auditing and observability

**Comprehensive systemwide tracing infrastructure (DTrace/eBPF equivalent).** Per-CPU ring buffers for kernel tracing exist in concept. A full programmable tracing facility (DTrace probes, eBPF-style filters, etc.) is out of scope initially. Trigger: deep performance analysis needs that exceed what `kprintln!` and basic tracing handles.

### Documentation

**`docs/reference/` catalogues (`docs-reference-catalogues`).** The root `CLAUDE.md` once described `reference/` as holding catalogues for kernel objects, syscalls, errors and syscaps; only `error-codes.md` was ever written, and three documents linked to a `kernel-objects-catalogue.md` that did not exist. <!-- check-docs: allow-missing --> Those links now point at the architecture docs that actually carry the material (`handle-system.md` § "Rights model" for per-type rights, `syscall-abi.md` for the syscall set), and `CLAUDE.md` describes what is really there. A genuine per-object catalogue is still worth having — and unlike the prose docs it could be **generated from source and gated**, which is the one form of reference material that cannot drift. Trigger: the syscall or object set becoming large enough that reading `kernel/src/syscall/table.rs` stops being the faster answer, or the v1.0 ABI freeze, whichever comes first.

## Resolved (kept for the record)

Entries that have been **done**, listed here rather than left in the open sections above —
scanning "what is still owed" has to be reliable. The reasoning for each lives in the
decision log entry for the date shown.

| What was deferred | Resolved | How |
|---|---|---|
| A spawn copied its image into one buffer for the loader (`spawn-image-kvec`) | 2026-12-14 | Phase 9 Part A.2: the loader reads through an `Image`, a slice or the memory object spawn takes, each header read once; no copy, an image to 16 MiB, segments to 256 MiB, lazy past their file bytes, the pages made at load bounded by the image's. |
| A program run through `with` read as typed (`with-program-kinds`) | 2026-12-07 | Phase 7 Part F.5. `with`'s `stdio` note says `as-program`: its streams are those of the program its second argument names. The shell reads that program's note from `/bin`, where the view broker finds it too (`libstream::notes::of_stage`), so `with admin rg … \| count` places `lines`. `with` reads the same note, and says its one warning there without a level byte where the program's stderr is bytes. |
| Per-stage attribution in `PipelineStatus` (`pipeline-stage-attribution`) | 2026-12-04 | Phase 7 Part E.3. A spawn's handle states its child's pid since D.6 (`HandleInfo.id`); `nxsh` keeps each stage's pid as it spawns it and pairs each `ChildExited` with its stage by pid, so every entry of a longer chain is its own stage's, an adapter the shell placed among them, and an exit that is none of the chain's is left alone. Pressing once adapters made a chain's exits more than the stages typed. |
| `std`'s stdin on Nitrox (`std-stdin`) | 2026-12-04 | Phase 7 Part D.2. stdin reads the raw bytes of the channel the setup message feeds a stage, a message at a time, and when it is fed nothing, the terminal the message hands it, a `ReadLine` at a time with its newline put back, `Ctrl-D` its end. `is_terminal` answers from the message: stdin when it reads the terminal, stdout when the shell shows it. boot-probe feeds `std-stdin` from a channel and from a terminal it plays. |
| `std`'s randomness on Nitrox (`std-random`) | 2026-12-04 | Phase 7 Part D.5. `fill_bytes` and `HashMap`'s keys read the kernel's generator through the `/dev/entropy` the program's namespace binds. In a namespace with none, `fill_bytes` panics and the keys come from addresses, as `std`'s `unsupported` arm's do: a map must be made either way. boot-probe requires two runs of `std-random` to hash one string differently, which keys from addresses do not. |
| `std` starting a program on Nitrox (`std-start`) | 2026-12-03 | Phase 7 Part B.3. The platform layer's `_start` builds the main thread's TLS block from the program's `PT_TLS`, found through `__ehdr_start`, takes the setup message's arguments, environment, stdout and stderr, starts a runtime thread that owns the notification queue, and calls `main`, whose return is the exit. An abort, a panic's among them, ends the process `Crashed` with `CRASH_ABORTED`, through `sys_process_exit`'s new kind, rather than trapping: on Nitrox a trap suspends its thread for good. boot-probe runs four `std` programs from the test image, one printing, one panicking, one overflowing its stack and one asked to stop. |
| A click that lands near its point, taken for a miss (`click-near-miss`) | 2026-12-01 | **Gates failed on it twice more**, on one PR. QEMU held more motion than one packet carries: it sent 127 px of it with the press and the rest after, so the press landed short, acted, and was clicked again. `Qmp::send_button` now waits until QEMU's own trace shows nothing held, before the press and after it, and a click that lands off its point fails its gate. `check-input` builds three states, without the wait and with it. |
| A line that fills its row edited wrong (`tty-size`) | 2026-11-17 | **Pre-Phase-7 G.2**: a window's emulator tells the tty server its grid with the attach and at every refit, and `Tty::Size` answers it. `nxsh` asks after every read and its line discipline draws by row and column where the width is known, a write that fills a row exactly ending at the next row's start, so Backspace and the cursor keys cross a wrap; the completion listing and `man` draw to the width. Where it is unknown nothing changed: `TODO(serial-size)`, and canonical reads, `TODO(canonical-wrap)`. |
| libos written to the surface Part E ends with, over the calls before it (`surface-shape`) | 2026-11-15 | **Pre-Phase-7 E.7 to E.10**: the flushes became a resolve and an `io_submit` (E.7), `Spawn` read a file image into memory first (E.8), entropy became a node read through the caller's namespace, so `entropy::fill` takes it, libos holding none (E.9), and a stop and a clock set became writes to the power and clock nodes (E.10): every caller kept its shape but `entropy::fill`'s. |
| A direct bind, a copy that needed no `DUPLICATE` (`direct-bind-copy`) | 2026-11-13 | **Pre-Phase-7 E.9**: `sys_ns_bind` asks `TRANSFER` and `DUPLICATE` of a direct handle, once every in-tree direct bind was checked: five now ask their source for `DUPLICATE` too, `libsession`'s console, generator, `/session/user` and a disk's info leaf, and the view broker's kernel log. A binding so carries `DUPLICATE`, which grants a resolver nothing a second resolve would not. |
| A copy of a file over 8 MiB (`copy-limit`) | 2026-11-13 | **Pre-Phase-7 E.8**: a copy is `sys_io_submit(destination, Write, buffer = source file)`, a window of 16 MiB at a time with `IO_NOCACHE`, which lets each window's pages go once it is on the device, so `libfs` copies a file of any size the wire carries, 4 GiB less a byte, holding two windows at most. `check-copy` copies 512 MiB in a machine of 256 MiB. Widening the 32-bit size is a change of its own: a 5 GiB file answers `TooLarge` at the destination's create. |
| A thread's stack with no guard below it (`thread-stack-guard`) | 2026-11-13 | **Pre-Phase-7 E.6**: a mapping placed without a hint keeps an unmapped page below itself, and below the mapping above it, so a `libos::thread::Stack` that overruns faults rather than write the mapping beneath. A hinted mapping is not held off that page. |
| A handle's rights checked against the tag its caller passes (`handle-install-tag`) | 2026-11-06 | **`HandleTable::install(pid, ObjectRef, rights)`, pre-Phase-7 J.3**: the tag is the reference's own, its object's header's, and the reference comes back with a refusal. `allocate`, which took a tag beside a raw pointer, is private to the table and `unsafe`, so no caller writes a tag. |
| A library's raw-handle functions beside its typed ones (`raw-handle-shims`) | 2026-11-05 | **Their last callers moved**: the test harness and the two filesystem servers' entry, in pre-Phase-7 Part E.5, and the thirty-three shims went with them, and with them what only they used: `librsproto`'s raw `Dir` session and libstream's raw `Bootstrap`. Each library's only form is its typed one. |
| Five provenance tests that only Miri can fail (`miri-provenance-tests`) | 2026-11-01 | **The Miri job**, `cargo xtask miri`, nightly and by hand: each pins a pointer's provenance, which the hardware cannot see, so natively it passes on the old code as on the new, and half of a sixth, a fill answered with the wrong kind of object, reads uninitialised bytes that happen to refuse. All of them now run in that job. |
| `REAP_RESERVE`, a userspace-reachable cap that aborts when crossed | 2026-10-25 | The sweep it capped is gone: a process's exit only marks its threads, and each parks itself on the reap list of the CPU it ends on, as a lone thread's exit always did. The reap lists hold `MAX_THREADS` since 2026-10-22, and nothing pushes more than one thread at a time. |
| `copy` and `remove` slow on a real disk (`fs-throughput`) | 2026-10-13 | **Phase 6 Part H**, measured on the laptop beside Linux on the same machine and fixed until it was not the bottleneck: ext4 allocating and freeing in runs, a grow's blocks not read back, each server caching its metadata, and more than a page a command — 6.7 times Linux's time to 0.73 over fifteen runs. The number went into Phase 6's Definition of Done (Part H.5, the maintainer's call); the two costs left are `TODO(grow-zeroes)` and `TODO(ext4-metadata-writes)`, above. |
| Extent-tree splitting and index nodes (`fs-server-ext4`) | 2026-10-08 | **Phase 6 Part H.1**, `userspace/fs-server-ext4/src/extent.rs`: a tree appended to, split and deepened as ext4's own appends leave one, cut and folded back into the inode, and freed whole, at any depth; held to `debugfs`' reading of every map and to `e2fsck -fn`. **The trigger arrived on review**: the entry said creating *files* in one directory was unbounded, which held for empty files only — with data, the PR #370 review's probe and its author's stopped at about the 815th, and Part H's tree to copy holds 4,096. Checking it found four more in the same code, fixed with it: a removed file with a tree freed nothing, a failed grow kept every block it took, a 32,768-block extent read as a hole, and an unwritten extent as its blocks' old contents ([`ext4-fs-server-rw.md`](../architecture/ext4-fs-server-rw.md) § *The extent tree*). |
| Saying why a stick did not mount (`unmounted-why`) | 2026-10-07 | **The storage table's `note` column, Phase 6 Part G** — why a filesystem found is not mounted, in the words of the service's log line, which comes from the same function; `disk --list` shows it. Files does not: its Drives lists mounts, and a stick that needs formatting is formatted with `with admin disk --format`. [`storage.md`](../architecture/storage.md) §9. |
| Read-write FAT | 2026-10-06 | **`fs-server-fat`, Phase 6 Part E** — FAT12, FAT16 and FAT32 read-write with long names, on `libfsserver`'s protocol beside `fs-server-ext4`. The trigger arrived from another direction than the one the entry named, a USB stick rather than an ESP update (2026-09-10), and the read-only first step was skipped, since a stick is written to. Files are mapped in 512-byte sectors and named by their first cluster; clusters under a page are refused, so no Nitrox ESP is served (`TODO(fat-small-clusters)`); the storage service mounts a FAT on a removable disk alone. [`fat-fs-server.md`](../architecture/fat-fs-server.md). |
| A grace period for `with` (`view-grace`) | 2026-10-01 | **Remembered per session, terminal and view, for five minutes** — the laptop polish's Part A. `with` sends a one-time `Tty::Token` from its terminal and the broker redeems it with `tty-server` over its own channel, so a caller cannot claim another terminal; a refused password, `with --forget` and the session's end forget it. `boot-probe` holds the forgery control. |
| A new user's folders (`home-folders`) | 2026-09-30 | **Whoever makes a home makes its folders**, from `libfs::HOME_FOLDERS`, the list `nxfiles`' sidebar and the shell's Places menu read — the maintainer's call in administration Part D's detail pass, over a session making missing folders at each login and over a skeleton directory. The view broker made them for every account `account --add` adds from Part D.3, and **Part G.2's installer makes them for the first**: it writes the new machine's one account, its policy and `/home/<name>` with the three folders onto the installed root, where it used to copy the build's demo home. `check-install` reads them off the installed disk on the host. |
| A press whose release never arrives (`lost-release`) | 2026-09-23 | **QEMU held it.** Its PS/2 queue is sixteen bytes, and a packet that will not fit stays in the device's state until the next injected event (`ps2_mouse_send_packet`, the same in 8.2 and 11.0). A gate injects a click's release last and then waits, so after a walk that filled the queue the press went and the release waited for ever. Proven by a guest probe that held the i8042 drain for a 3-step walk and a click: ten releases held of ten, and QEMU's trace showed no button-up packet until the next event. The gates now flush — an event that moves nothing, which can only deliver what was injected — after a click's press receipt and while waiting after any other release (`expect_after_pointer`): ten of ten through the real `click_at`, none without its flush. **Guarded since PR #331's review**: the `ps2-hold-gate` kernel feature, which `test-harness` implies, holds the i8042 drain after F9, and `check-input` builds the held release with it on every run — asserting the release is held, then that each flush delivers it. The entry's reasoning ruled out everything *in* the guest correctly, and said a fix had to be below the gate; the loss was below the guest, in the injector, so the gate — the one thing that knows it has stopped injecting — is where the fix belongs. **Since 2026-12-01** the gates wait for QEMU's trace instead of flushing blind (`click-near-miss`, above). |
| An account that can see more than one user's own (`admin-visibility`) | 2026-09-23 | Administration Part A answered the three questions the entry asked. **An administrator is a mode, not a second account**: a *view* — the caller's own namespace plus a profile's grants — that a person reaches with `with`, proved by their own password, when `/system/views.toml` lets them. What such a view may do is what its profile grants (`disks`, first). The symptom the entry opened with — application namespaces omit `/applications` — was never the deferral's to fix: it stands on its own, because nothing in an application reads it, and `desktop-shell` now says so without the tag. |
| Cross-group inode/block allocation (`fs-server-ext4`) | 2026-09-17 | Both allocators scan every block group — `alloc_block` from the goal's group outward, `alloc_inode` from the first with a free one — clamped to the last group's short tail. The trigger fired exactly as written: `nxinstall` made a root the size of a 931 GiB disk and it held about 112 MiB. Phase 5 Part H.2. |
| A cache attribute on a mapped device aperture (`framebuffer-cache-attr`) | 2026-09-16 | Phase 5 Part G, and **the entry above was wrong about what it would cost**: it called a write-back mapping of a PCI BAR a *correctness* problem — writes left in cache, reordered — and on the laptop nothing was ever cached, because the firmware's range registers call the graphics aperture uncacheable and the stronger of the two wins. It was a performance problem, and a 45x one: a full screen took 72930 us through a `/dev/framebuffer` mapping against 1368 through the bootloader's mapping of the same pixels. **The bootloader had already asked for write-combining**; this kernel dropped the attribute at the namespace boundary, where `protection_to_page_flags` gave every user mapping no attribute at all. The fix is `mm::Caching` on the `MemoryObject` and the VMA, `PageFlags::WRITE_COMBINING` selecting entry 5 of a table the kernel now programs itself on every CPU (keeping the bootloader's exact values, because two entries were already live in mappings it made), and the framebuffer aperture recording its answer once for the object and the boot's own measurement to read. "A way for the namespace server to set it" was **not** needed and is not built: the aperture the kernel mints is the only device object userspace maps, so the attribute is the object's. A compositor with no shadow buffer now refuses to serve rather than composing into the display, because composing into write-combining memory reads it back. Measured after: 1632 us, 2451 MiB/s. **Two of this part's own instruments lied before they worked** — the measurement built its second mapping with the attribute written into the measurement, and the handout line printed the aperture's value instead of the object's — each caught by a control that should have failed and did not. |
| MSI (message-signalled interrupts) | 2026-09-11 | Phase 5 Part A, and **the trigger this entry carried was the wrong one** — it was filed as performance work ("NVMe, multi-queue NICs, or performance work on interrupt-heavy devices") when on real hardware it is a correctness unblocker: the AHCI driver took its GSI from the PCI interrupt-line register, which QEMU's firmware programs and real UEFI frequently leaves meaningless, the authoritative routing being the DSDT's `_PRT` — which needs AML, which means ACPICA. MSI needs none of it. `pci::read_msi` and `pci::program_msi` decode and program the capability, `ArchIrqInstall::install_msi` composes the x86 message, and AHCI prefers MSI while keeping INTx as the fallback for a function that advertises no capability. **Message Control bit 7 selects the structure, not the address width**: Message Data sits at `+0x0C` when the address is 64-bit and `+0x08` when it is not, and the two target controllers disagree — QEMU's ICH9 AHCI is 64-bit, the laptop's Sunrise Point-LP is not — so the branch the target machine takes is the one no QEMU boot can exercise. Host tests carry both shapes, built from the real captures, and are negative-controlled by forcing the offset to `+0x0C` unconditionally, which is the driver the emulator alone would have produced. Bus mastering and the INTx-disable bit came with it, being the same config-space plumbing: nothing in Nitrox had ever set either, and DMA worked only because the firmware did. MSI-X stays deferred with a consumer-based trigger of its own. |
| A dedicated arch trait for the device-interrupt *installation* facility (`msi`) | 2026-09-11 | Built in Phase 5 Part A **at the second consumer**, which is what this entry asked for. `ArchIrqInstall` carries `install_intx` — the old neutral `install_pci_irq` free function, moved verbatim — and `install_msi`, in `kernel/src/arch/irq_install.rs` with the x86 half in `kernel/src/arch/x86_64/irq_install.rs`: a module of its own rather than more of `ioapic.rs`, because only the INTx half is the IOAPIC's business at all. The MSI half yields a **message** rather than programming a device, which is where the arch boundary falls — the address and data are architectural, the PCI capability they are written into is not. It also refuses rather than truncates when a destination will not fit the compatibility format's eight bits, a narrowing the dense-index binding already assumed and nothing had written down. **Closing this exposed a hole in `check-deferrals` itself**: the last `TODO(msi)` marker in the tree was the gate's own doc comment illustrating the tag syntax, so the entry was backed by an example rather than by a code site, and would have stayed green with its real marker deleted. The illustration is a placeholder now, and the gate fails correctly on an unbacked entry again. |
| A call cannot be nested in an argument list (`shell-nested-call`) | 2026-09-10 | Reported from using the shell — `let x = age_plus_n(my_age(), 3)` did not compile, because `my_age()` was never parsed. **The entry named two causes and prescribed a fix for each; there was one cause and neither fix was needed.** `paren_args` has to see the token *after* an identifier to tell `f(name: v)` from `f(name.field)`, which is one more than the lexer caches — so it consumed the identifier and resumed in a hand-written copy of the expression tiers. Everything wrong followed from the copy existing: no `(` arm (both reported shapes), and a binary tier that folded flat. **That last one nobody had found**: `format("{}", a + b * c)` parsed as `(a + b) * c` while `format("{}", 1 + 2 * 3)` and `let z = a + b * c` were both right, so an argument list silently changed the meaning of arithmetic whenever the argument began with a name. The fix is a **rewind** — `Lexer` is `Clone`, `paren_args` marks, looks for the `:`, and puts the lexer back if there is none — after which an argument is parsed by `expr` like every other expression and the 82-line copy is deleted. Cloning the whole lexer rather than a chosen subset of its fields is the point: a hand-picked snapshot is what goes stale when the struct gains a field, and it would fail as a mis-parse rather than as a compile error. `test-interactive` step 7's two-line workaround is gone. |
| A scrollbar's grab offset (`scroll-grab`) | 2026-09-09 | M14 Part I, taken while the wheel was already in this code — the entry's own framing was "a question of where it lives rather than whether it is allowed", and the answer is `libui::widget::ScrollGrab`, a value the **application** holds. The same shape as `libui::click::Clicks` and for the same reason: the toolkit's widgets are rebuilt every frame and have nowhere to keep state that outlives an event. `ScrollState` gained `offset_for_thumb_top`, the inverse `offset_at` should always have been expressed in terms of — `offset_at` remains, because centring is exactly right for a press on the **track**, and `ScrollGrab` is what tells the two presses apart. A press on the thumb now returns the offset *unchanged* rather than one recomputed from the thumb's position, which keeps a grab exact where the position arithmetic truncates. `ListState::drag_to` became `ListState::bar`, since what the caller now needs from the widget is the `ScrollState`, not the conversion. Two consumers: `nxterm`'s grid bar and `nxfiles`' listing. **M9's drag-to-move, the trigger this entry finally acquired, had already solved its own half separately** — the compositor's `grab_at` records the pointer at the press for exactly this reason (PR #247 review, finding 4), which is the same idea one layer down and stays where it is. |
| A press time on the wire (`press-time`) | 2026-09-09 | M14 Part I, folded into the scroll wheel's change at the maintainer's direction: the wheel wanted an *axis* on `PointerEvent` and this wanted a *timestamp*, which is one pass over the wire format, its spec doc and its construction sites rather than two. `libinput::Logical` carries the kernel's `time_ns` on **every** variant, `Dropped` included — a loss is a moment too, and the compositor synthesises crossings on one that have to be stamped with something. The router mirrors it beside `buttons` and `modifiers`, for the reason those are mirrored: enter and leave are generated rather than received, so they have no event of their own to read. `PointerEvent` carries **milliseconds**, divided once at `emit` — a client that had to divide is a client that can forget to, and nanoseconds fed to an interval expressed in milliseconds fails silently, as a desktop where double click stopped working. **On the event rather than beside it**: passing the time as a second argument to `route` costs no field and hands the next edit the `now` already in scope, which is the bug this closes. `nxterm` and `nxfiles` both lost their `clock_ms()`. |
| A click the compositor delivers that its client never acts on (`click-not-acted-on`) | 2026-09-04 | Filed and fixed the same day, and the filing was wrong about where to look — it guessed the compositor or IPC. The loss was in `libui::route`. `Router::capture` stored the id `hit_test` returns, which is the **deepest** node under the cursor: a button's *label*, not the button. A press is also what establishes hover, so the next frame draws that control lit — and a lit `menu_item` or `button` has three layers where a resting one has one, so positional matching gives every child a fresh id and the captured node stops existing. `path_to_id` then fails and the release dispatches **nothing**: not misrouted, silently gone. Intermittent only because it needs the two halves in different frames, which is exactly what a click on an *unfocused* window guarantees — the raise costs a recompose between them — so it read as random and hit KVM far more than TCG. **The fix is to capture the node carrying the handler**, searched from the hit outwards, which is what dispatch already walked up to find; it is the same kind of node lit or not, so `reconcile` keeps its id. (Applications do key that node and that is not the mechanism — removing the key from the regression test leaves it passing.) Click-to-focus had to stop using `target` in the same change, or it would land on the outer `Stack` that PR #223 exists to keep focus off. Six KVM `check-login` runs went from retrying in three of four to zero. **Two workarounds were removed with it** — a receipt-retried click and a retried drag — because a retry hides the regression it was written for. What stays is the compositor logging *releases* beside presses, which is what turned "we cannot tell whether the click was delivered" into an answer. |
| `/dev/draw/manage` gates nothing | 2026-08-25 | Closed **by binding**, which is what the entry always said it would be. `desktop-shell` builds a namespace per application and binds `/dev/draw/new` **as its own path** with subtree base `/new`, not the `/dev/draw` subtree: the exact resolve matches and forwards `new`, while `/dev/draw/manage` is not a component-boundary prefix match against it (`match_suffix_offset`) and resolves to nothing. No protocol change and no second endpoint — a first draft specified one, reasoning that the compositor classifies by suffix with no caller identity; both premises are true and the conclusion does not follow, because what a namespace can *reach* is decided by what it **binds**. The shell's own session namespace binds the subtree unscoped and gets both. **Verified rather than asserted**: the shell checks the namespace it built before launching into it and refuses if `manage` is reachable, `check-login` asserts that verdict, and swapping the narrow bind for a subtree one makes the guest print `REACHES /dev/draw/manage -- refusing` and fails the gate. **Two caveats carried forward**: a narrow bind cannot express "the subtree *minus* `manage`", so the first application needing `/dev/draw/<id>/info` for unknown ids forces a subtree bind and `manage` returns — the second endpoint is the fallback and that is its trigger; and anything spawned with `namespace: 0` still inherits root, where `/dev/draw` is bound unscoped, so the selftest path stays ungated whatever session namespaces do. |
| Window titles: `Surface::SetTitle` and `WindowTitle` | 2026-08-25 | Built in M7 Part A, whose window list is the trigger the entry named. The two ops share the protocol's **first variable-length Surface record**: a 4-byte window id then UTF-8 bytes, with **no length field** — the body's own length gives it, and a second one would only be a way for the two to disagree. Over `MAX_TITLE` (256 bytes) is **truncated on a character boundary, not refused** (decided 2026-08-25): `SetTitle` is silent on success and has no reply a client reads, so refusing would need an error path built for the op specified not to have one. The boundary is the load-bearing part — cutting at 256 *bytes* can land inside a character, so a cap meant to bound memory would leave the title not UTF-8 at all. The compositor logs the first truncation and then stays quiet, for the reason a per-event log cost `check-input` on 2026-08-24. **The 256 was very nearly a lie**: the serve loop copied request bodies into a 64-byte buffer, so the real cap was 60 and a title whose 61st byte began a multi-byte character came back `Malformed` instead of shortened — the exact corruption `truncate_title` exists to prevent, reintroduced one frame up the stack, with `truncate_title`'s walk-back unreachable in the shipped binary. Caught in review because every truncation test called `dispatch` directly with a body no client could deliver; the buffer is now sized from `MAX_TITLE` with a `const` assertion tying them together. Not-UTF-8 or too short is `Malformed`; another connection's window is `NotFound`; an unchanged title produces no manager event, because that queue is bounded. |
| Thread placement still targets a CPU that has parked | 2026-08-14 | `pick_target_cpu` and `pick_wake_cpu` now require the lock-free `online_mask` bit as well as `cpu_online[]`, so a core that parked forever is never *given* work. **Not applied to the stealing paths**, deliberately: `steal_one`/`steal_available` choose whom to take work *from*, and a parked CPU is exactly the queue you want drained — gating those would strand the threads it already holds. Demonstrated end-to-end by parking a CPU mid-boot: with the fix `test-qemu` passes, without it the boot self-test fails. |
| `tlb::shootdown` waits on a CPU count that can go stale | 2026-08-14 | The countdown became a per-CPU acknowledgement **bitmask**, and the initiator stops waiting once every outstanding target has left `online_mask`. Sound because a bit is cleared only by `leave_online`, whose only caller is `halt_loop` — after which that CPU executes nothing but the halt loop forever and cannot use a stale translation. Not a timeout: a live but slow CPU stays in the mask and is still waited for. The mask also removes the count's own hazard, where a late decrement could silently satisfy the *next* request. |
| `Ctrl-C` does not reach a running pipeline stage (`interrupt-reaches-a-stage`) | 2026-08-04 | **Two bugs, and my first diagnosis was wrong about both.** I had reported that the tty server never emitted the interrupt event for a line that starts a pipeline; re-probing showed it emits it every time. The event was reaching the shell's channel *before* the shell began waiting on it — and a channel signals its waiters at the moment a message is enqueued, so a waiter that arrives afterwards never sees that edge. The shell slept on a message already sitting in its queue. Both blocking points (the capture read of the tail, and `reap`) now **poll before blocking**. The second bug was `run_line`: the interrupt checkpoint lived only in `exec_block`, so a line typed at a prompt was checked inside its loops and never between its statements — the third time that same rule has been learned in this file, after `hoist_defs` and the stale `cd` guard. |
| `try`/`catch` in expression position (`try-in-expression-position`) | 2026-08-04 | Milestone 4 Part C. The fix was the one the entry predicted — `try` joins `primary` alongside `if` and `match` — and the trigger arrived from two directions at once: Milestone 4 *is* the considered pass over §9c the entry asked to wait for, and retiring the `?` propagation operator left no way to default on failure in expression position, so the recovery form had to land in the same part. It is strictly more than `?` offered: the catch branch sees the error, so the fallback can vary by `kind`, log first, or re-raise. **One node, two entry points** — `exec_try` returns `Flow`, so statement position keeps propagating `break`/`continue`/`return` out of a `try` body (a real regression risk, now a test) while expression position reduces it and refuses control flow. Writing it also turned up that §8c's `primary` production never listed `block`, `if` or `match` either, which is why `try`'s absence had looked deliberate. |
| The shell's console loop has no automated cover (`nxsh-console-tests`) | 2026-08-03 | Resolved by testing the *whole* interactive path rather than extracting the loop. `cargo xtask test-interactive` boots the **release image** — which nothing else boots — and drives login, a wrong password, a shell prompt, a spawned program, a failing stage, cross-line interpreter state, and `exit` → log in again. (It was written because `test-qemu` ran a build in which `session-mgr` auto-logged-in and the interactive path was compiled out; retrofit Part B removed that substitution on 2026-08-21, and the gate is now what exercises the one login path there is.) Expect-driven, so the guest paces it. The rejected alternative was extracting the byte loop into the library half: the continuation *decision* is already host-tested, leaving only ~60 lines of stable byte handling, and a refactor of the critical interactive path is its own risk — while the two bugs it could never have caught (console-lookup rights, session wiring) are precisely the ones that hurt. Non-vacuity checked by reverting the login-echo fix: the run fails at `\npassword:`. |
| The initramfs carries more than boot needs (`initramfs-minimisation`) | 2026-08-03, **re-done 2026-08-11** | The boot image now carries only what is required to reach a mounted root: `init` (the kernel boot-loads it), `fs-server-ext4` (it *is* the mount, and is the only possible restart image for root), `eshell` (the recovery path *for a failed mount*, so it must not live on the filesystem it recovers), and `profile-server` — the one the original rule missed, because `/bin` does not exist until it runs. Everything else moved into a `system` store package and is spawned through `/bin` like any other program: service-mgr, session-mgr, auth-service, logging-service, heartbeat. 1,506,596 → 206,360 bytes, an 86% cut in memory held for the machine's uptime. The recovery path was verified deliberately rather than assumed — a forced mount failure still reaches `eshell>`. **It regressed within the week** and was re-done on 2026-08-11: the display arm put `compositor` and `input-server` back in, and the test build carried five more. The re-do also moved the test programs out, so the initramfs now carries **the same program list in every build mode** (680,068 test / 323 KB release → 232,668 test / 223,888 release, the remaining difference being `init`'s own selftest feature), and added two things the first pass lacked — a list of `(program, why it cannot come from the filesystem)` pairs rather than a list of names, and a size ceiling that fails the build. See the 2026-08-11 decision-log entry. |
| Process teardown deferred wholesale (`exit-context-teardown`) | 2026-07-31 | `sys_process_exit` now closes the calling process's handle table in its own syscall context — Linux's `do_exit` → `exit_files` position: no locks held, free to allocate and drop. `exit_process` cannot, because it takes `SCHED` and never returns from `finish_exit`. Closing a handle is what other processes wait on (dropping an IPC endpoint's last reference nulls its peer and wakes whoever is blocked there), so this moves `PeerClosed` from "the reaper's next turn" to the moment of exit. The reaper still queues and closes the pid afterwards, finding an empty table: that path stays for processes killed externally, which never run the syscall. Measured rather than assumed — `exit_closed=` in `/proc/sched/stats`, 421 handles per self-test boot against 89 pids the reaper now finds already empty. |
| No regression cover for reclamation starvation (`idle-starvation-test`) | 2026-07-31 | Built, after the first attempt was thrown away for passing with the bug reinstated. The failed version asserted a low **switch rate**; a lone spinner is preempted back to itself, which barely moves that counter. The working version asserts **occupancy** — `/proc/sched/stats` reports `idle=` per CPU, and a spin permanently costs one. Sampled ten times across a second, taking the best sample (one busy instant is not a spin), and compared against `cpus_online - 1` because the sampling thread's own CPU never reads idle. Verified both ways: 3 of 4 CPUs idle with the fix on three consecutive runs, 2 of 4 and a failed run with the fix disabled. |
| A login session can see no programs (`session-program-namespace`) | 2026-07-31 | Both halves, because either alone is inert. The store gained a `coreutils` package (the ten coreutils plus `nxsh`) and the system profile a second `[[package]]` — before that `/bin` was bound and projected exactly `heartbeat`. Then init retains the profile server's endpoint and hands it down to session-mgr, which binds it at `/bin` in each session namespace, sharing init's registration exactly as `/home` shares the fs-server's. Binding `/initramfs/sbin` was the quick alternative and was refused: it hands a session the boot image instead of a profile. Handing a *second* endpoint down needed a channel — only `handles[0]` reaches a child — so service-mgr's `rdx` is now a handoff channel rather than one endpoint. |
| `nxsh` could not parse `list /` | 2026-07-31 | Found by typing it at a real prompt, one command after the `/bin` bind made programs reachable. A lone `/` after a command head was read as division; `/system` was never affected because it lexes as a single path word, which is why every test passed. A lone `Slash` in argument position means the next thing is whitespace or a closer, so there is no right operand and division is impossible — the root path is the only reading left. |
| Cross-mount `move` of a directory, and the missing second mount (`cross-mount-move`) | 2026-07-30 | The blocker was the fixture, not the feature: with one writable mount, no cross-mount move could be exercised end to end at all, so the recursive case was refused rather than written blind. Binding the one fs-server a second time with base `/scratch` gives a destination the kernel classifies as another mount while staying writable — the kernel's rename test is `same server && same subtree base`. The recursive case then landed on shared `fs::copy_tree`/`fs::remove_tree` walks, hoisted out of `copy` and `remove` so there is one of each rather than three. |
| `cd` as a shell-state builtin (`shell-cwd`) | 2026-07-31 | Milestone 3.5. The answer was not a shell-side string: the kernel gives every child a **LOOKUP-only** namespace handle unconditionally, so no non-supervisor can rebind its own root, and `cd`-as-rebinding was never possible. `PWD` is a conventional entry in the environment `Record`, carried on the Tier-1 setup message; relative paths are expanded by `librsproto::path::resolve` before any syscall, and the kernel still refuses `.`/`..` by name. The shell does not rewrite a spawned stage's arguments — it hands over the same `PWD`, so both sides resolve identically. **Closing the tag is what found the rest of it:** `check-deferrals` failed on two `TODO(shell-cwd)` markers still in `nxsh`'s REPL loop, guarding a hardcoded refusal of `cd` that predated the implementation. Scripts called `run_line` and worked; the interactive path never reached it, so `cd` at a prompt answered "`cd` is not implemented" while `cd` in a script changed directory. Driving it after the deletion then found `cd` refused every *binding* — `cd /` and `cd /bin` both — because `Host::exists` knew only two of the three ways a namespace path can be real: it resolves to an object, or a directory session opens it. The third is that it names a binding or sits above one, which is what `list` walks (`SYS_NS_ENUMERATE`) and what makes `/` and `/bin` visible in the first place. `cd` now asks the namespace the same question `list` does. |
| Filesystem errors collapsed into `InvalidArgument` (`fs-error-granularity`) | 2026-07-30 | `KError` gained `AlreadyExists` (-14) and `NotEmpty` (-15), and the batched ABI pass found the collapse was not the fs-server's alone: `sys_ns_bind` on an occupied path had the identical one, which is what makes these kernel errors rather than filesystem ones. Three further arms of `fs_kerror` were also reaching for a vaguer error than existed — `TooLarge`→`OutOfMemory`, `Io`→`KernelError`. Separately, `libkern`'s `from_i32` had never decoded `IoError`, so every device error read as `KernelError`; `abi-sync-check` now derives the decode table from the kernel's enum. See [error-codes.md](../reference/error-codes.md). |
| `cargo xtask abi-sync-check` | 2026-07-29 | Built (Slice D2) and wired into CI. Compares the four hand-mirrored ABI families — syscall numbers, `KError`/`KObjectType` discriminants, `Rights` bits — plus individually-paired shared limits (`MAX_WAIT_HANDLES`, `IPC_HANDLE_MAX`), 91 values in all. `#[repr(C)]` layouts stay out of it: both sides already assert their own offsets and sizes at compile time, which is stronger and fails earlier. |
| A listable `/dev` (`/dev` directory stub) | 2026-07-29 | Phase 4 D3: `list` takes the **union** of the filesystem under a path and the namespace bindings beneath it, so `/dev` lists like any directory of mount points and `sys_ns_enumerate` found its consumer. **One limitation stays open, and is now carried by the administration plan's Part B**: a kernel server owning a subtree is one binding, so `/dev/blk` lists as empty until the device registry can be enumerated. (Moved here 2026-09-22; the entry had read as open for two months — PR #326 review.) **Part B's detail pass (2026-09-23) answers it differently**: `/dev/blk` stays unlistable in the root namespace, the only one where it lists empty, and the device table is read through `/dev/registry` there and through `/dev/devices` everywhere else. **Built 2026-09-24** (Part B.1–B.5): `/dev/registry`, the device manager's `/dev/devices` in every session, and every enumeration that probed `/dev/blk/0`, `1`, … for the first miss now reads the registry or the namespace's own bindings. |
| x2APIC | 2026-06-26 | Built — and **x2APIC-only**, not dual-mode: the ≈2014 baseline guarantees it, so no xAPIC fallback is carried. The dev loop runs QEMU ≥ 9.0. |
| Concurrent direct-block + forwarded-lookup hang | 2026-07-20 | Not the block/forwarding path — a missing cross-CPU wake; fixed by the reschedule IPI. |
| Writeback IRPs | Phase 3 | Dirty-page writeback landed with read-write `fs-server-ext4` (`FileObject::writeback` / a file's flush). |
| File-size discovery via `sys_handle_stat` | 2026-06-27 | `HandleInfo` gained `size: u64`; the lazy resolve grants `INSPECT`. |
| Forwarded-lookup concurrency (N = 1) | Phase 2/3 | `US_PENDING_MAX = 8` outstanding forwarded lookups, correlated by `request_id`. |
| File truncate | 2026-07-24 | `RESOLVE_OP_TRUNCATE` → `RESOLVE_TRUNCATE` → `ext4::truncate_file`, kernel-forwarded so the page cache stays coherent. |
| Reclaiming a process's handles at exit | 2026-07-24 | Marked thread + a batched sweep in `reap_pending`; `next_owned` stays unbuilt (the sweep scans). |
| Wall-clock time | 2026-07-24 | `CLOCK_REALTIME` anchored from the CMOS RTC at boot; the fs-server stamps inodes. Setting the clock stayed unbuilt; this row pointed at an open entry for it that did not exist, until the row below (2026-09-29). |
| Setting the clock | 2026-09-29 | Administration Part E.5: `sys_clock_set` needed `SYSTEM_CLOCK` (a write to the clock node since 2026-11-15), steps the offset, and writes the RTC in the chip's own encoding, read back; the `clock` grant and `date --set`. `check-shutdown` proves the time survives a reboot. No time-sync service: nothing sets the clock but a person. |
| Numeric `/proc/self/{pid,tid}` | Phase 3 | The capture → format → synthesize primitive landed with `/proc/sched/stats`; `/proc/self/status` was its second consumer. |
| General deferred object reclamation from `SCHED`/IRQ context | 2026-07-21 | `SchedState::deferred_drops`, drained by `reap_pending` in thread context (review fix F2). |
| `kmalloc` alignment > `SLAB_SIZE` | 2026-06-12 | Resolved by taking the other path: `mm::dma::DmaBuffer` allocates from the buddy. No remaining client wants it from `kmalloc`. |
| Kernel host-side unit tests | Phase 1 | The kernel is `lib + bin`; `cargo xtask test` runs the host suite (780+ tests across kernel and userspace). |
| `cargo xtask test` subcommand | Phase 1 | Exists and runs the whole host suite. |
| fs-server block I/O in 4 KiB blocks | 2026-07-23 | `DiskReader`'s transfer unit is the 4 KiB block — ~8× fewer device round trips. |
| Image assembly + QEMU smoke in CI | 2026-07-24 | A second CI job runs `xtask test-qemu` (which builds the image), with OVMF/gdisk/mtools/e2fsprogs installed. It had been deferred "until there is meaningful regression surface"; every Milestone 1 regression was caught by this gate and none would have failed the other jobs. |
| Per-interrupt-context lock-order tracking | 2026-07-29 | `lockrank::enter_interrupt` gives every interrupt handler a fresh view of the held-rank stack, so the order restarts at an interrupt boundary as it actually does. This was a *prerequisite* for the tracker, not a refinement — flat ranking panicked about one boot in three. `tlb::LOCK` is now ranked normally and needs no exemption; `cargo xtask check-irq-scope` keeps every entry stub scoped. |
| `Tty`/`Surface` rsproto category collision | 2026-08-06 | Fixed in the same slice that found it: `Tty` moved from `0x09xx` to `0x0Bxx` and gained a registry row, `Surface` kept `0x09xx`, `Input` took `0x0Axx`. It was filed for about an hour before the maintainer said to fix it rather than carry it. |
| Console DPC freeing in DPC context | 2026-08-06 | Fixed with the PS/2 driver, which turned out to have the same hazard: the DPC now signals through a *borrowed* pointer and marks the parked read `spent`, leaving its `ObjectRef`s owned by the driver until `reap_pending` drops them in thread context. The "needs a bounded parking home and an overflow policy" objection that deferred it was an artifact of assuming the DPC had to own the refs. |
| `test-qemu`'s intermittent hang | 2026-08-06 | Root-caused and fixed: `irp_complete_dpc` freed its `IrpBox` in DPC context, so a completion interrupt landing on a CPU that already held the `SlabCache` lock self-deadlocked against the frame beneath it. The box is now handed to thread context through an intrusive list drained by `reap_pending`. 64 consecutive clean boots against a ~6% base rate. Found by the QMP state dump `cmd_test_qemu` now takes on timeout. |
| `xtask test-qemu` integration harness | 2026-07-14 | Boots the `test-harness` build headless and adjudicates from `isa-debug-exit`. A per-case framework under `tests/qemu-tests/` is still open (below). |
| SMP panic path: no stop-IPI (review F8) | 2026-08-19 | `Cpu::stop_the_machine` sends an **NMI** to every other online CPU, then halts. NMI rather than a fixed vector because the CPUs most in need of stopping are the ones spinning on a lock the faulting CPU holds, and an `IrqSpinLock` holder spins with interrupts masked — a Fixed-delivery IPI reaches every CPU *except* those. Wired to `dump_and_halt` and the panic handler. Measured with a ring-0 fault injected on CPU 2 during boot: `halt_loop` leaves `test-qemu` **PASSED** (the machine boots on without that core), `stop_the_machine` leaves it with no verdict at all. The other half of F8 — interleaved emergency serial output — is **not** fixed and is now narrower: output is exclusive once the others are stopped, but the window between the fault and the NMIs landing is still shared. Decision log, 2026-08-19. |
| A deterministic gate for the i8042 recovery sweep | 2026-08-19 | `cargo xtask check-input --no-ps2-irq` boots the same image with the kernel's `no-ps2-irq` feature, which skips only the `CONFIG_KBD_IRQ \| CONFIG_AUX_IRQ` write in `arch::ps2::arm` — the controller never asserts either line, so `drivers::ps2::poll` is the only path a byte can take, and the gate's assertions are unchanged. Measured with the sweep deleted: this fails on the first injected key while `check-input`, `check-terminal`, `check-display` and `test-qemu` all still pass, so it is the only gate in the tree that can. Runs in the input workflow. Decision log, 2026-08-19. |
| Promote `check-terminal` to CI | 2026-08-18 | Runs as `check-terminal --kvm` in the QEMU integration job, unconditional — its coverage is the compositor-to-shell round trip, which `check-input` (stops at the client's event log) and `check-display` (never types) do not reach, so there is no useful path filter. The stated trigger was ~10 consecutive passes; it had 64. The blocker was never the count but the **one unreproduced failure** the audit logged at the click step: it is still unexplained, and what made promotion defensible is that the gate now asserts *where* the press landed before asserting that `nxterm` received it, so a recurrence reports coordinates rather than a bare timeout. That assertion also closed a blind spot — the old gate passed with a motion packet dropped, having never checked the cursor reached the point its arithmetic named. Decision log, 2026-08-18. |
| Debug-build lock-ordering enforcement | 2026-07-29 | `kernel/src/libkern/lockrank.rs` is the rank tracker `kernel/CLAUDE.md` promised — 777 lines, live in every image `xtask` builds, gated in CI by `cargo xtask check-irq-scope`, and (since PR #202) covered by tests that fail when its arithmetic is broken. The open entry claiming "the mechanism doesn't yet exist" was written 2026-05-19 (`b1a71f7`) and never revisited — so it outlived the mechanism (`e93d52c`, 2026-07-29) by **three weeks**, sitting 100 lines above the row below it, which only makes sense as a refinement *of the tracker it said was missing*. Found by the 2026-08 audit, D.5(a). |

## How to use this document

When you encounter something that seems unimplemented or absent, check this document first. If it's listed here, the absence is intentional; the reasoning is preserved. If it's not listed here and you think it should be, consider adding an entry — the document is append-only-with-revisions, not a static snapshot.

If you're triggering a deferred item (starting work on TCP/IP, beginning aarch64 port, etc.), update this document at the same time. The deferred entry should **move to the Resolved table**, not be left in place with a status note appended — an open section that mixes finished work with owed work cannot be scanned, which is how three deferrals went unnoticed until a consumer tripped over them (the 2026-07-24 audit).

**A deferral only exists if it is in this document.** The three gaps that cost the most to
rediscover — exit-time handle reclamation, the wall clock, file truncate — were each
"recorded" somewhere else: a sentence in an architecture doc promising a later slice, a
`TODO(...)` in the syscall table, a bullet in a crate's `CLAUDE.md`. None was in this list,
so none was ever reviewed. If you write a stub, a `TODO`, or prose that promises future
work, mirror it here.

`cargo xtask check-deferrals` enforces **both directions** of that, since 2026-08-18:

- every `TODO(<tag>)` in `kernel/src`, `userspace`, `tools/xtask/src`, `tools/std` (the lines
  its diffs add) or `ports` names an entry here;
- every tagged entry in the **open** section above has a marker somewhere in that code.

Until then it asked only the first question, and the second is where the rot was — 9 of the 28
open entries bound to no marker at all (`atomic-log-lines`, `history-pager`,
`regex-named-captures`, `regex-replace`, `shell-bitwise`, `shell-labelled-break`,
`stack-attribution`, `tty-server`, `unicode-case`), four of them appearing nowhere else in the
repository. So for a third of the tagged entries the enforcement this paragraph advertised was
an empty set, failing silently in the direction that matters: a deferral whose marker is gone is
one nobody trips over while editing the code. All nine now have markers, placed where the
limitation actually lives rather than where it was convenient.

**Open section only, and that boundary is the point.** A resolved entry has no marker *because
closing it deleted the marker* — that is the lifecycle working, and the first attempt at this
measurement got it wrong: a whole-file scrape counts the prose `TODO(<tag>)` in this section,
and counts tags named narratively inside Resolved rows. `shell-cwd` is one, in a row that
records how closing that deferral found two stale `TODO(shell-cwd)` markers in `nxsh` and
deleted them. Counting that as rot would have sent this very change to reinstate the marker
whose removal the row describes.

**If a deferral genuinely has no code site yet**, mark the entry
`<!-- check-deferrals: no-code-site -->` on the same line as its tag and the gate will accept
it. Nothing uses that today — every open entry turned out to have somewhere honest to put a
marker — so it is covered by a unit test rather than by a live example, deliberately: an escape
hatch nobody has opened is exactly the thing that does not work the first time it is needed.
Reach for it only when the alternative is a marker nobody would ever edit past; a note at the
place someone *would* change is worth more than a clean gate.

That per-entry question — *where would the marker go for a feature that does not exist yet?* —
was the reason the reverse direction was filed separately from the audit that found it. The
answer turned out to be that every one of the nine had somewhere honest: the prose describing
each limitation already existed, and only the searchable tag was missing.

The decision log (`docs/decision-log.md`) is the place to record the actual decision when a deferred item moves into active work — what triggered it, what the implementation approach is, when the decision was made.
