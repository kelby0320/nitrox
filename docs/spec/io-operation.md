# IoOp — `sys_io_submit` operation descriptor

This document specifies `IoOp`, the `#[repr(C)]` block a caller passes to
[`sys_io_submit`](syscall-abi.md) by `UserPtr<IoOp>` to describe one
asynchronous I/O operation, and `IoOpcode`, the operation selector. Both are
**kernel-ABI version-hash inputs** (`abi-version-hash.md` § "IoOp and IoResult
layouts").

**Status:** Pre-stabilization. Introduced with the storage slice (Phase 2
slice 5). The layout below is the Phase 2 form. `Flush` joined `Read`/`Write` with
administration Part C.2 (2026-09-24), `Rescan` with Phase 6 Part G (2026-10-07), and `Eject` with
pre-Phase-7 Part C.4 (2026-10-19); other opcodes are reserved (see § Deferred).

## The async I/O core

`sys_io_submit` is the system's single generic asynchronous-I/O entry point. It
is the archetype of the async-first rule (`docs/rationale/why-async-syscalls.md`):
it **never blocks**. It validates the request, initiates an
[`Irp`](irp-layout.md) down the target's driver stack, and returns a
`PendingOperation` handle. The caller blocks — if it chooses — by passing that
handle to `sys_wait`, alongside any other waitables. The same `IoOp` is what the
high-throughput [`IoRing`](syscall-abi.md#high-throughput-ring-additive-optimization) submits per
entry, so the descriptor is defined once here and reused by both paths.

```rust
fn sys_io_submit(resource: RawHandle, op: UserPtr<IoOp>) -> isize
```

`resource` is the handle the operation targets. In Phase 2 this is a **block
[`DeviceNode`](device-node.md)** (a whole disk, or — slice 6 — a partition); the
opcode set is block read, write, flush, rescan and eject. The descriptor and syscall are deliberately
resource-agnostic so future resource kinds (char devices, sockets) reuse them.

- **Returns** a `PendingOperation` handle (a positive value) on a successfully
  *initiated* operation. The operation's outcome is delivered through that PO:
  `sys_wait` writes `IoResult.status` (`0` = success, negative = a `KError`) and
  `IoResult.result` (the **bytes transferred**). A synchronous fast path (a
  zero-length request, a cache hit) still returns a PO — **pre-signalled** — so
  the caller has one code path regardless.
- **Returns a negative `KError` synchronously**, with **no** PO created, for
  *argument*, *permission*, and *allocation* failures: a bad `resource` handle or
  one lacking the required right, a malformed `IoOp` (unknown opcode, reserved
  flag set, misaligned `offset`/`length` or an odd `buf_offset` for a block device, a `length` below one
  record for a **record-stream** char device), a `buffer` that is not a
  `MemoryObject` or is too small for `buf_offset + length`, **a block request
  needing more physical fragments than the device can describe in one command**
  (see `length` below), or PO/handle exhaustion. *Device/medium* failures (the disk NAKs, a bad sector) are
  **operation** outcomes and are delivered through the PO, not synchronously —
  the same split the namespace lookup uses (`syscall-abi.md` § Namespace).

**Nothing cancels an operation once it is submitted** (`io-cancel` in
`deferred-decisions.md`): a waiter may give up its wait, and the operation runs to its end. **One
exception**: a stream char device's read that no one can collect is passed over and taken over
(§ *Byte-stream and record-stream char devices*).

## Layout

```rust
#[repr(C)]
pub struct IoOp {
    pub opcode:     u32,        // offset 0  — IoOpcode discriminant
    pub flags:      u32,        // offset 4  — IO_NOCACHE on a file's Read or Write, else 0
    pub buffer:     RawHandle,  // offset 8  — MemoryObject, or a copy's source file (u64)
    pub buf_offset: u64,        // offset 16 — byte offset within `buffer`
    pub offset:     u64,        // offset 24 — byte offset within the resource
    pub length:     u64,        // offset 32 — bytes to transfer
}                               // total 40 bytes, 8-byte aligned, no padding
```

Total size 40 bytes, 8-byte aligned, no interior padding. The offsets are pinned
by compile-time `offset_of!`/`size_of` asserts on both the kernel
(`kernel/src/libkern/io_op.rs`) and `libkern` sides.

## Fields

- **`opcode`** — an [`IoOpcode`](#ioopcode). An unrecognised value returns
  `InvalidArgument` synchronously. **A `Flush` names no buffer and no range**:
  `buffer`, `buf_offset`, `offset` and `length` must all be `0`, else
  `InvalidArgument`. It covers the whole device, and a descriptor that seemed to
  cover less would promise something it does not do. It is not a zero-length
  transfer, so the pre-signalled no-op below does not apply to it. **Nor does a
  `Rescan` or an `Eject`**, for the same reason, **nor a `Query`**, whose `length` bounds an answer
  rather than a transfer: a zero-length one is refused like any buffer too small for its answer.
- **`flags`** — per-operation modifiers. One is defined, **`IO_NOCACHE`** (`1 << 0`), on a
  file's `Read` or `Write` alone ([A file as the resource](#a-file-as-the-resource)); every other
  bit, and any bit on a device's request, returns `InvalidArgument`.
- **`buffer`** — a `MemoryObject` handle providing the data buffer: the
  destination for `Read`, the source for `Write`; for a `Write` on a file, another file
  ([A file as the resource](#a-file-as-the-resource)). The handle must carry the
  matching `MAP_*` right (`MAP_WRITE` for `Read` — the kernel writes device data
  into it; `MAP_READ` for `Write`). The kernel addresses the object's frames
  directly for DMA; the caller need not have it mapped. A borrowed object, one
  over a device aperture such as `/dev/framebuffer`, is refused with
  `InvalidArgument`: its frames are only for mapping. A `buffer` of
  `RawHandle::NULL` is valid only for a zero-`length` request.
- **`buf_offset`** — byte offset into `buffer` where the transfer begins.
  `buf_offset + length` must not exceed the object's size, else
  `InvalidArgument`. For a block device it must be even, else `InvalidArgument`:
  a disk moves 16-bit words, and AHCI's scatter-gather list takes neither an odd
  address nor an odd count.
- **`offset`** — byte offset **within the resource** (the device) at which to
  read or write. For a block device it must be a multiple of the device's
  logical block size (a range, `offset + length`, past the device's end completes
  the PO with `InvalidArgument`); the block layer is byte-addressed at the ABI and
  converts to LBA internally, so the descriptor stays resource-agnostic.
- **`length`** — number of bytes to transfer. For a block device it must be a
  multiple of the logical block size. `0` is a legal no-op that completes a
  pre-signalled PO with `result = 0` (lets a caller probe a resource's
  readiness/rights cheaply). The per-call ceiling is `MAX_USER_COPY_SIZE`
  (16 MiB), matching the rest of the syscall surface.

  **A block device has a second, lower ceiling: what one command can describe.**
  The transfer DMAs directly into the buffer's frames, so the kernel hands the
  device a scatter-gather list with **one entry per page the range touches**, and
  every device has a limit on how many entries one command carries. A request over
  that limit is refused synchronously with `InvalidArgument` — it is not split, and
  not truncated. For the AHCI driver the limit is **248 fragments**, its command
  table's PRDT capacity, so ≈ **992 KiB** of page-aligned transfer.

  **It is a fragment count, not a byte count**, which matters at the boundary: a
  `buf_offset` that is not page-aligned makes the first page a partial fragment and
  costs one extra entry, so the largest accepted `length` is one page smaller than
  for an aligned start. A caller wanting more than this must issue several requests.
  Splitting them in the kernel instead is `TODO(block-transfer-split)`
  (`../rationale/deferred-decisions.md`); nothing is waiting on it —
  `fs-server-ext4` transfers one 4 KiB block per call.

## Device classes (block vs. char)

`sys_io_submit` dispatches on the resource's **device class**
([`device-node.md`](device-node.md)):

- **Block** devices (disks, partitions) follow the rules above: `offset`/`length`
  are logical-block multiples, translated into an [`Irp`](#relationship-to-the-irp).

  **A USB disk that has departed** (Phase 6 Part D), and every partition on it, completes a
  request `PeerClosed`: one waiting behind another when the device went, the one in flight once
  the controller has let go of its memory, and every one submitted after. Nothing comes back:
  `result` is `0`. The kernel's write-back takes the same answer as final for a file on that
  disk ([`filesystem-data-path.md`](../architecture/filesystem-data-path.md)).
- **Char/stream** devices accept a `Read` (input). The block-alignment rules
  **do not apply**: `offset` is ignored (a stream has no addressable position) — by
  every char node but the registry's change node, which reads it as the generation the
  reader holds ([`device-node.md`](device-node.md), Phase 6 Part C) — and
  `length` is the **maximum** bytes to read — the PO completes with `result` = the
  bytes actually delivered (≥ 1, ≤ `length`, but for `/dev/entropy`'s waited read, below),
  which arrive when the device's RX interrupt fires (or immediately, if bytes are already
  buffered). The bytes land in
  `buffer` exactly as for a block read.
  The `buffer` is still a `MemoryObject` with `MAP_WRITE`, and
  `buf_offset + length <= buffer.size()` still holds. The completion is delivered
  through the same `PendingOperation`; no device-specific syscall exists.

  **A char device takes a `Write` only where its driver does** — today a keyboard's raw node,
  for its lights ([Keyboard lights](#keyboard-lights)), the power node
  ([below](#the-power-node)) and the clock node ([below](#the-clock-node)). Every other char
  node refuses one, `Unsupported`, synchronously and with no PO: the console's output stays on
  the kernel log path, and a mouse has nothing to set. **A zero-length `Write` is the exception**, to this and
  to everything below: like every zero-length request it completes at once, `result` `0`,
  before any device's rule is asked (`length` above).

  A NIC's node is a char node's kind as well, of its own class ([Net nodes](#net-nodes)).

  Today's char nodes are the serial console at `/dev/console`, the raw input devices at
  `/dev/input/raw/<n>`, the registry's change node at `/dev/registry/changes`, the kernel
  generator at `/dev/entropy`, the power node, which is bound nowhere, and the clock node, which
  is bound nowhere at boot.

  **`/dev/entropy` answers at most 256 bytes a read, and may answer none.** A read before the
  generator is seeded, which only a CPU with neither `RDSEED` nor `RDRAND` sees, waits for the
  seeding and completes with `status` `0` and **`result` `0`, which means read again**, not the
  end of a stream: the generator never ends, and a read after the seeding fills. A read past the
  four that may wait at once is refused `WouldBlock`, synchronously. A reader that takes `0` as an
  end, as a byte stream's `read_exact` would, must treat this node apart
  ([`entropy.md`](../architecture/entropy.md)).

### Keyboard lights

*(Phase 6 Part B.5.)* A `Write` to a keyboard's raw node sets its lights. `length` must be
**exactly 1**, and the byte at `buf_offset` is the lights in HID's order — `LIGHT_NUM` (`0x01`),
`LIGHT_CAPS` (`0x02`) and `LIGHT_SCROLL` (`0x04`), mirrored in `kernel/src/libkern/input.rs` and
`userspace/libkern/src/abi.rs`. Another nonzero length or another bit is refused synchronously,
`InvalidArgument`; a zero-length write completes at once, as every zero-length request does. The
byte is read when the write is submitted, so the caller may reuse its buffer at once.

The PO completes once the keyboard has taken the lights — `status` `0`, `result` `1` — or failed
to:
- **an i8042 keyboard**: `TimedOut` when it did not answer, or kept asking for a byte again, and
  `IoError` when the controller would not take a byte for it;
- **a USB keyboard**: `IoError` when it refused or did not answer its `SET_REPORT`, and
  `PeerClosed` when it left while the write waited.

A write to a USB keyboard that has left is refused at once, `PeerClosed`; and to one that takes no
more lights, `IoError` — one whose default endpoint may still hold a request that never finished,
during its binding or a lights request before. **A write that arrives while another is in flight
waits behind it, and replaces one already waiting**, which is completed as done: the lights it
would have set are older than the ones that will be. A mouse's node refuses a write,
`Unsupported`.

The input server is the one writer — `input-subsystem.md` §4c has why — and the `WRITE` right it
needs comes with the nodes the device manager hands it.

### Byte-stream and record-stream char devices

Char devices come in two flavours, and the difference is visible to a caller:

- **Byte streams** — `/dev/console`. Exactly as above: any `length ≥ 1` is legal and
  any `result` in `1..=length` is a normal completion. `/dev/entropy` is one too, but for its
  waited read's `0`, above.
- **Record streams** — `/dev/input/raw/<n>`, which carry fixed-size
  [`InputEvent`](../architecture/input-subsystem.md) records. `length` is **floored to a
  whole number of records**, and `result` is always a whole multiple of the record
  size. A `length` smaller than one record is **rejected synchronously** with
  `InvalidArgument` and creates no PO.

  This is not the block devices' alignment rule wearing a different hat. A block
  device rejects a misaligned request because the medium is addressed in blocks; a
  record stream truncates because **a partial record is unrecoverable**: the record
  carries no sync word, so a reader that received half of one would misinterpret
  every byte after it (`input-subsystem.md` §3a). Splitting a *read* across records
  is fine — the reader buffers the remainder — but never splitting a record is what
  makes that true.

  A caller that does not know which flavour it holds should pass a `length` that is a
  multiple of the largest record it expects; a byte stream ignores the alignment and a
  record stream honours it.

  **One read waits at a time** on a stream char device: a read that finds another waiting is
  refused `WouldBlock`, synchronously. **Unless no one can collect the one waiting**
  (2026-12-08): once its `PendingOperation` has no handle and no waiter, which its process's
  exit or a close of the handle leaves, no handle to it can be made again. The device then
  delivers nothing into it, keeping its bytes for the next reader, and the next read takes its
  place. So a reader restarted is not refused until an event happens to complete the dead one's
  read. A process ended by a fault, or by its last thread's own exit, is reported to its parent
  before its handles close (one that calls `sys_process_exit` closes them first), so a holder
  restarted at once may meet the old read for a moment. `input-server` asks a read refused
  `WouldBlock` again for a second; `tty-server` does not yet (`tty-refused-read` in
  `deferred-decisions.md`).

  **A USB input node whose device has departed** (Phase 6 Part C) answers a read with what its
  ring still holds — the releases its driver pushed for every key and button the device held —
  and, once the ring is empty, **refuses a read at submission, `PeerClosed`**, with no PO. A read
  already waiting when the device went is answered with the releases, or completed `PeerClosed`
  if there were none. A reader therefore learns of the departure from one answer, and cannot spin
  on reads that each complete with an error.

### Net nodes

*(Phase 8 Part A, 2026-12-08.)* A NIC's driver, the e1000 the first, publishes a `Net` node,
`DeviceClass` 3, whose registry kind is `Network` (9), under its PCI function. **Its stream is
records**, back to back, every `u16` in them little-endian, and every offset below a `libkern::net`
constant on both sides of the boundary:
- **the header**, 4 bytes: the payload's length (`u16`, at 0), its kind (`u8`, at 2) and a flags
  byte of zero (at 3), then the payload;
- **a frame** (kind 0): an Ethernet frame without its FCS, 14 to 1,518 bytes;
- **the state** (kind 1), 12 bytes: the MAC address (at 0), link up, `1`, or not (at 6), full duplex
  or not (at 7), the speed in Mbit/s (`u16`, at 8), and the link's changes since bring-up (`u16`,
  wrapping, at 10).

**A read** takes at least 1,522 bytes, the longest record, or is refused `InvalidArgument`: a read
floored to whole records must never come to nothing while a frame waits. It takes at most 64 KiB.
It is answered at once with the whole records that fit, if frames wait, else held until one
arrives, one read at a time (§ above). **One state record is owed at a time**, the latest: at
bring-up, and after a link change, which replaces one not yet read. It heads the next read, before
the frames, and its count of changes shows a bounce read late. **The receive ring is the queue**:
frames wait in the device's buffers, and a full ring drops them at the device.

**A write** carries whole frame records, at most 64 KiB. A record not a frame's, a length outside a
frame's, a flag set or a record cut short refuses it `InvalidArgument` at submission. **It is read
once, at submission**: what its writer changes after changes nothing sent. It completes, `result`
all its bytes, once every frame is on the device's transmit ring. While the ring is full it waits;
a write beside one waiting is refused `WouldBlock`, unless no one can collect that one, whose frames
not yet on the ring are then not sent.

**A `Query`** ([below](#ioopcode)) writes one state record, 16 bytes, at once.

### The power node

*(2026-11-15.)* **The power node is `init`'s alone**: one char node, made at boot and handed to
`init` in `rdx` with `WRITE` and `INSPECT` and neither `DUPLICATE` nor `TRANSFER`, and bound in no
namespace ([`power.md`](../architecture/power.md)). It is written, never read. A `Write` of
**exactly one byte**, `POWER_HALT` (`0`) or `POWER_REBOOT` (`1`), flushes every disk, stops every
processor and halts or resets the machine, **within `sys_io_submit`**, and never returns. Any other
length or byte is refused `InvalidArgument`, synchronously, with no PO made; a zero-length write
completes at once, as every one does.

**This is the one write that acts before an operation is made.** Every other write makes its PO
first and completes it later. The machine is stopping, so there is no PO to hand to anyone, and a
machine that cannot stop for want of memory to make one is the worse outcome. It is also the one
write that may wait inside the call, on its flush, which is bounded. A write needs `WRITE` on the
node and `MAP_READ` on the buffer, as any write does.

### The clock node

*(2026-11-15.)* **Setting the wall clock is a `Write` to the clock node.** One char node, made at
boot and handed to `init` in `rcx` with `WRITE`, `INSPECT`, `TRANSFER` and `DUPLICATE`, and bound
in no namespace at boot. It moves on, a hop at a time, to `service-mgr` and then the view broker,
whose `clock` grant binds it at `/dev/clock` in a program's view. A `Write` of **exactly eight
bytes**, little-endian nanoseconds since the Unix epoch, **in 2000-01-01 to 2099-12-31**, steps
`Realtime` and writes the RTC under it. Any other length, or a time outside the range, is refused
`InvalidArgument`. **A read is refused `NoAccess`**: the node's handle never carries `READ`, and
`sys_io_submit` checks it before the node is asked. **A zero-length write sets nothing**, and
completes at once with `result` `0`, as every zero-length request does: no answer of the clock's
is `0`.

**It is an ordinary write**: a PO is made, and completes at once. Its **`result` is the clock's
answer, not a byte count**: `CLOCK_SET_KEPT` (`1`) when the RTC read back what was written, or
`CLOCK_SET_THIS_BOOT` (`2`) when it did not, and the clock then lasts until the next boot. The
kernel logs each set (`wall clock: set to <secs> (Unix epoch seconds, UTC); …`). A write needs
`WRITE` on the node and `MAP_READ` on the buffer, as any write does.

### The registry's change node

*(Phase 6 Part C.)* `/dev/registry/changes` is a char node whose `Read` **waits until the
registry's generation is past the read's `offset`**, then completes with the current generation:
eight little-endian bytes, `result` 8. A read whose `offset` is already behind is answered at
once. `length` below 8 is refused synchronously, `InvalidArgument`; a fifth read waiting at once
is refused, `WouldBlock`. [`device-node.md`](device-node.md) § *The change node* has why.

## A file as the resource

**A `FileObject` takes `Read` and `Write`** (pre-Phase-7 E.8), the first resource that is not a
device. A file's rights are its `MAP_READ`, to read it, and its `MAP_WRITE`, to write it; no right
is new. **`offset` and `length` are bytes**, with none of a block device's alignment, and a call
moves at most `MAX_USER_COPY_SIZE`, 16 MiB (`kernel/src/libkern/io_op.rs`). The op runs on a
kernel thread of its own in its mount's budget, as a file's `Flush` does
([`syscall-abi.md`](syscall-abi.md) § `sys_ns_lookup`): one past its process's share is refused
`WouldBlock`.

- **A `Read`** lands the file's bytes in `buffer`, a `MemoryObject` with `MAP_WRITE`, through the
  page cache, filling a page not resident. **It is short at the file's end**: `status` `0` and
  `result` the bytes read, `0` from the end or past it.
- **A `Write`** puts `buffer`'s bytes in the page cache, where they are **dirty until a `Flush`**, as
  a store through a mapping is. It counts as a writable mapping while it runs, so a flush beside
  it leaves the file dirty rather than cleaning it under the write. A whole page is written
  without first being read. **It is refused past the file's end**, `InvalidArgument`, as growth is
  a resolve's; **and over a hole**, an ext4 unwritten extent among them, **or on a file with no
  blocks or one its server has forgotten**, `Unsupported`, since write-back would skip the page
  and the count would claim bytes no block took. Both are checked when the op is submitted, and
  again a page at a time.
- **A copy** is a `Write` whose `buffer` is another file, with `MAP_READ`: `buf_offset` is where
  in it to read from, and the range must lie inside it. Each page of the source is read in before
  the destination's is touched, so two copies opposite ways never each hold a page the other waits
  for, and the source counts as in use until the copy ends, so no other op lets its pages go under
  it. **A copy of a file onto itself whose ranges overlap is refused** `InvalidArgument`, as it
  would read bytes it had just written; onto the same range it copies nothing.
- **An op stops at the first page that fails**, or that a truncate has put past the end: `status`
  is the error and `result` the bytes done, which stay in the cache.
- **`IO_NOCACHE` lets the window's pages go once the op succeeds.** After a `Write` the file is
  written back first, and a failed write-back is the op's `status`, its bytes in the cache but not
  on the device. A `Read`'s file, and a copy's source, let a window go only if the file is clean:
  their holder may hold `MAP_READ` alone, which has no file written, and a file whose dirt is not
  tracked, one its server named with no id, keeps its pages. A copy a window at a time so holds
  two windows at most, however large the file. **It is a hint**: the pages stay unless nothing
  maps the file, no other read, write, write-back or copy from it is running, and no write began
  since the mark the write-back was measured from. A page over blocks the file's server marked
  unwritten stays too, unless a write-back has written them since: a fill would read it as zero.

## IoOpcode

```rust
#[repr(u32)]
pub enum IoOpcode {
    Read  = 0,   // device → buffer
    Write = 1,   // buffer → device
    Flush = 2,   // a device's volatile write cache → its medium; a file's pages → its device
    Rescan = 3,  // a disk's partition table, read again (Phase 6 Part G)
    Eject = 4,   // a removable disk's medium stopped and ejected (pre-Phase-7 Part C.4)
    Query = 5,   // what a device is now, written at once (Phase 8 Part A)
}
```

Defined in `kernel/src/libkern/io_op.rs` (mirrored in `libkern`, and paired by
`cargo xtask abi-sync-check`: the kernel states each value once as an `IO_OPCODE_*`
constant, which the variants take). The discriminant set is part of the ABI version
hash; adding a variant changes the hash.

**`Flush`** completes its PO once the device has written what it holds in a volatile
cache to its medium: what was written before it is durable when it completes. `result`
is `0`. A partition passes it to its disk; a RAM disk, whose memory is its medium,
completes it at once; an AHCI disk issues `FLUSH CACHE EXT`, or `FLUSH CACHE` on a drive
IDENTIFY does not list the 48-bit form for. *(Administration Part C.2; it resolved
`TODO(ahci-flush)`.)*

**One opcode, two meanings a resource apart.** On a **file**, a `FileObject`, `Flush` puts every
page of the file on its device: the page cache's write-back, as a writable mapping's writes need.
It does not empty the device's volatile cache, which stays the device's own `Flush`: the storage
service sends that at an unmount and the power node's write at a stop. A file's flush runs on a kernel
thread of its own and takes its turn in its mount's budget, as a mount's flush does, forgotten or
not ([`syscall-abi.md`](syscall-abi.md) § `sys_ns_lookup`); one past its process's share is refused
`WouldBlock`. A file with no device behind it has nothing to write: its flush completes `IoError`
at once.

**`Rescan`** *(Phase 6 Part G)* **reads a disk's partition table again**, after a holder of the
disk has rewritten it: the disk's partitions depart, and those its table now holds are published,
as a disk's are when it arrives. It names no buffer and no range, as `Flush` does, and its PO
completes, `result` the number of partitions published, once the new ones are in the registry.
- **A USB disk answers it**: its hub thread **retires each partition's window** — a retired window
  refuses I/O, `PeerClosed` — lets what the windows forwarded before drain to the disk, takes the
  device, departs their records, reads the table through SCSI and publishes what it finds
  ([`usb.md`](../architecture/usb.md)). Nothing that came through an old window reaches the disk
  after the new table is published. A table that will not read completes it `IoError`; a disk
  departing meanwhile, `PeerClosed`.
- **A partition answers it itself, `Unsupported`**, where it passes a `Flush` down: forwarded, it
  would let a holder of one partition — every filesystem server holds one — retire its siblings'
  windows (PR #368 review).
- **Every other disk answers `Unsupported`**: AHCI's and a RAM disk's. An internal disk is
  partitioned by `nxinstall`, which reboots after.

**No new right guards it**: `WRITE`, as for `Flush`. It reaches only a holder of the writable disk,
who can already overwrite every byte on it, and the storage service sends it — `Reread`
([`rsproto-storage-ops.md`](rsproto-storage-ops.md)) — once nothing on the disk is mounted.

**`Eject`** *(pre-Phase-7 Part C.4)* **stops a removable disk's medium and ejects it**, once nothing
on it is mounted: the storage service submits it at the end of an eject's unmount chain. It names no
buffer and no range, needs `WRITE`, and its PO completes, `result` `0`, once the disk has answered.
- **A USB disk is sent `START STOP UNIT`** with LoEj set and Start clear (`1B 00 00 00 02 00`), as
  util-linux's `eject` does, and once it answers **every later request on that unit is refused
  `PeerClosed`**, as a pulled stick's are, until it is plugged in again and arrives as new: those
  queued behind the eject and a waiting rescan with it. **A `Flush` completes at once instead**: a
  stopped unit has nothing left to write, and a shutdown flushes every disk. A stick that answers
  `ILLEGAL REQUEST` completes it `Unsupported` and keeps running; another failure, `IoError`; a
  stick that departs, `PeerClosed`.
- **A partition answers it itself, `Unsupported`**, as it does a rescan, and for the same reason.
- **Every other disk answers `Unsupported`**: nothing ejects AHCI's or a RAM disk's.

**`Query`** *(Phase 8 Part A)* **writes what a device is now into the buffer, at once**, and its PO
completes with the bytes written. Today a `Net` node answers it, with one state record ([Net
nodes](#net-nodes)). `offset` and `flags` are `0`. Refused at submission, with no PO: a buffer too
small for the answer, 16 bytes for a `Net` node, a zero-length one among them, `InvalidArgument`;
a device with nothing to say, every other, `Unsupported`. **A general opcode, not a verb for one
kind**: a disk or a keyboard may answer it later.

## Rights

`Read` and `Query` require the `READ` right on `resource`; `Write`, `Flush`, `Rescan` and `Eject`
require `WRITE` — only a writer has anything to make durable, a table to have rewritten, or a medium
to stop. A file's `Flush` requires `MAP_WRITE`, the right a writable mapping of it needs. A block
`DeviceNode` bound read-only into a namespace (the Phase 2 default — see
[`device-node.md`](device-node.md)) therefore rejects `Write` at the lookup-rights gate, before any
IRP is built. The buffer-side rights (`MAP_READ`/`MAP_WRITE` on `buffer`) are checked independently,
as above.

## Relationship to the IRP

`sys_io_submit` translates an `IoOp` into an [`Irp`](irp-layout.md): `opcode` →
`IrpOp`, `offset`/`length` → the IRP's `offset`/`length`, and `buffer` (resolved
to its physical frames) → the IRP's data reference. The IRP descends the target
`DeviceNode`'s driver stack; its completion DPC signals the PO this syscall
returned. The `IoOp` is the **userspace-facing** request; the `Irp` is its
**kernel-internal** realisation.

## Deferred

- Opcodes beyond `Read`/`Write`/`Flush`/`Rescan`/`Eject` — `Trim`/`Discard`, device-specific
  control. Added with a consumer (SSD trim). A per-write force-unit-access bit is a
  `flags` modifier, below, not an opcode.
- The `flags` modifier force-unit-access; `IO_NOCACHE` is built.
- Cancelling a submitted operation (`io-cancel`), with IRP cancellation.
- Scatter/gather over multiple buffers in one `IoOp` (Phase 2 is single-buffer;
  the IRP's PRDT already supports multiple physical fragments of one object).

## Where to read more

- [Syscall ABI](syscall-abi.md) (§ "I/O Core")
- [IRP layout](irp-layout.md)
- [DeviceNode](device-node.md)
- [Why async-first syscalls](../rationale/why-async-syscalls.md)
- [Drivers and IRPs](../architecture/drivers-and-irps.md)
