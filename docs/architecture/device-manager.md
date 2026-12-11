# The Device Manager

**Status: built — administration Part B, B.1–B.5, 2026-09-24; `block` owned by the storage service
since Part C.5a, 2026-09-25; started and bound by `service-mgr` since Part E.1a, the info-only
endpoint reached through its route since E.1b; the installer session's rebinding gone since Part
G.3; USB devices named since Phase 6 Part A.3, 2026-10-02; the table followed since Phase 6 Part C,
2026-10-05; the `boot` column since Phase 6 Part D, 2026-10-06; `io.tsm` since Phase 6 Part H.2,
2026-10-08; `net` owned by `netstack` since Phase 8 Part B.2, 2026-12-10; last checked 2026-12-10.**
What exists:
- the kernel's device table, readable at `/dev/registry` (B.1);
- `device-mgr`, handing each device to the owner of its class and serving the table as TSM1
  tables (B.2);
- `input-server` as the owner of `input` (B.3);
- `/dev/devices` in every session and application, through an info-only endpoint (B.4);
- every enumeration of block devices reading the registry or its namespace's own bindings (B.5);
- `storage-service` as the owner of `block` ([`storage.md`](storage.md), administration Part C.5a);
- `netstack` as the owner of `net` ([`networking.md`](networking.md), Phase 8 Part B.2);
- **the manager following the table** (Phase 6 Part C): a read waiting on `/dev/registry/changes`,
  a diff of each new snapshot, and a later `Arrived` or a `Departed` to each class's owner;
- **`io.tsm`** (Phase 6 Part H.2): what the disks and the page cache have done since boot, from
  `/dev/registry/io` — § 5.

The design, and why each piece is shaped as it is, is
[`administration.md`](../planning/administration.md) § *Part B in detail*. The contracts are
[`device-node.md`](../spec/device-node.md) § *The registry* and
[`rsproto-devices-ops.md`](../spec/rsproto-devices-ops.md).

## 1. What it is for

**The manager learns what devices the machine has and hands each to the service that owns its
class.** It does not drive them. It gives the keyboard and the mouse to `input-server`, and the
disks to the storage service. Everyone else can read what exists.

Before it, every consumer found its own devices:
- `input-server` opened `/dev/input/raw/0` and `/1` by path, and exited if either was missing;
- three programs probed `/dev/blk/0`, `1`, … until the first miss;
- nothing outside the kernel could list the device table at all.

**Devices move as handles, not paths.** An owner is handed its own duplicate of each device's node,
so an owner that exits cannot take a device from the next one. Phase 6 gives it a real event
source — a notification when the kernel's registry changes
([`phase-6-usb.md`](../planning/phase-6-usb.md) Part C) — and no driver processes: USB's drivers
are Tier 1. Matching a device to a driver module, and handing a driver process a
`Handle<DeviceNode>` the same way, waits with Tier 2 (2026-10-01).

## 2. The pieces

| Piece | Where | What it does |
|---|---|---|
| The device table | `kernel/src/device.rs` | Every `DeviceNode`, with its kind, the index its path serves it at, its parent, and what its driver did |
| `/dev/registry` | `kernel/src/object/kernel_server.rs` (`registry_server`) | Root namespace only. The bare path is a snapshot (a header with the record count, then a 160-byte record per node); `/<id>` is that node |
| The reader | `userspace/libkern/src/device.rs` | Reads a snapshot by its count, not its page-rounded size; `DeviceRecord::block_index` gives a block record's `/dev/blk` index |
| `device-mgr` | `userspace/device-mgr/` | The library decides: names, classes, owners, tables, and what a suffix may ask for where it arrived. The binary is the event loop |
| The `Devices` protocol | `userspace/librsproto/src/devices.rs` | `Arrived`, `Settled` and `Departed`, category `0x0Fxx` |
| The input owner | `userspace/input-server/` | Subscribes to `input`, and reads up to eight devices |
| `/dev/devices` in a session | `userspace/libsession/`, `userspace/desktop-shell/` | Bound at the base `/info`, in every session and every application |

## 3. A boot, end to end

1. **The drivers register their nodes.** The PCI functions come first, then each controller's
   disks, then the RAM disks, then every block device's partitions — the GPT pass runs after the
   RAM disks are published, so it scans them too — then the console and the i8042's keyboard and
   mouse, then the USB devices of the hub thread's first round, which the boot waits for. The table
   is append-only, and a block node's served index is the number of block nodes
   before it ([`device-node.md`](../spec/device-node.md) § *The registry* has the order whole).
2. **`service-mgr` spawns `device-mgr`**, after the view broker and before the display arm (`init`
   did until administration Part E.1a). The manager reads `/dev/registry`. Every node present at
   boot registers before userspace starts, so the first read is complete coldplug — and a USB device
   still enumerating when the boot's two-second wait runs out, or plugged in later, reaches it as a
   change (§3a). It then takes each class device's node from `/dev/registry/<id>` and answers
   `Meta::Ready`. A manager with no registry to read refuses instead, and `service-mgr` prints its
   reason.
3. **`service-mgr` binds `/svc/devices`** — the manager's endpoint in its registry, the root path
   to the manager's route — then resolves `info-endpoint` in the registry, binds what it gets there
   too, and hands the sessions a route to it (§5).
4. **`service-mgr` spawns `input-server`, which resolves `/svc/devices/input`.** The manager has
   already queued the whole replay on the channel it answers with: an `Arrived` per keyboard and
   mouse, each carrying the owner's duplicate of its node, then `Settled`. So `input-server` holds
   every device the moment its resolve completes. It arms a read on each, answers `Meta::Ready`, and
   `service-mgr` binds `/dev/input/new`. **The storage service** is spawned before it, straight
   after the manager, and takes `block` the same way ([`storage.md`](storage.md)).
5. **A person types `list /dev/devices`**, or opens `/dev/devices/all.tsm` and filters it. The
   resolve reaches the manager as `info` or `info/all.tsm`, and the shell decodes the table with no
   device code of its own.

### 3a. Following the table

*(Phase 6 Part C.)* **After its first read the manager keeps a read waiting on
`/dev/registry/changes`**, at the generation of the snapshot it holds
([`device-node.md`](../spec/device-node.md) § *The change node*). When it is answered the manager
reads the table again, diffs it against the records it holds (`device_mgr::follow::diff`), and
waits again past the new generation:
- **a record new and present is an arrival**: the manager takes its node from
  `/dev/registry/<id>` and sends the class's owner an `Arrived` with a duplicate of it — or, with
  no owner yet, keeps it for the replay;
- **a record held present and departed now is a departure**: the manager lets its own handle to
  the node go, and sends a `Departed` to the owner **if the owner was handed it** — by its replay
  or an `Arrived` that sent (`Owners::handed`, PR #361 review);
- **a record that arrived and departed between two reads is told to no one**: it was never handed
  over, so there is nothing to take back. Nor is one whose node had gone by the time the manager
  asked for it, or whose `Arrived` did not send.

Since a change between the snapshot and the wait answers the wait at once, none is missed, which
closes the race Phase 6 Part A.3 recorded: a device plugged in during the manager's start used to
be in the registry and never in `/dev/devices`. **A table that does not read after a change** —
its snapshot's allocation or mapping failing — is said, and the manager waits past the generation
the node answered with, not the one it holds, which the node would answer at once and so spin; the
next change's diff tells what this one missed. A refused wait, or one that completes with an error,
ends the following, and the manager serves what it has. The replay, the tables and the start leave
departed devices out. Each change is logged: `device-mgr: input-2 arrived, sent to input`,
`… departed, sent to input`, or `… arrived, for the replay` when the class has no owner yet.

## 4. Classes and owners

**The classes are the manager's**, derived from a record's kind, because the kernel's `DeviceClass`
calls the console, the keyboard and the mouse all `Char`:

| Class | Kinds | Owner |
|---|---|---|
| `input` | keyboard, mouse | `input-server`, from boot on |
| `block` | disk, partition, RAM disk | `storage-service`, from boot on (Part C.5a) |
| `net` | network | `netstack`, from boot on (Phase 8 Part B.2) |

A console, a PCI function or a USB device is in no class, and is only ever information. (A USB
keyboard, mouse or disk is to be a record of its own, under its device, when Phase 6's class drivers
bind.)

**A class has one owner at a time.** While an owner's channel is open, a second subscription is
refused with `AlreadyExists`, and the class is free once the channel closes. This is the kernel's
rule kept at the manager: each raw input device has one ring and one parked reader, so a second
reader would drain events meant for the first. The manager learns of a close from its own wait, so
a subscription sent straight after one may still be refused, and the caller retries.

**Settling is part of subscribing.** The manager queues the replay and its `Settled` *before* it
answers the resolve. A completed subscription is therefore whole, and `Settled`'s count never
depends on how soon the owner reads. The first version replied first, and a probe that closed at
once was counted as having been sent nothing. The channel is sized from the replay (its devices, the
`Settled`, and 32 spare, up to `IPC_MAX_QUEUE_DEPTH`), because the sends do not block. A fixed
depth would have cut a large class's replay short, and `Settled` would have counted only what fit.

**`input-server` serves from `Settled` with whatever arrived.** That includes none, or a keyboard
alone, where it used to exit. It keeps up to eight devices in slots, merges them by group start,
and forwards a wakeup's merge as batches that end on group boundaries. A device arriving after
`Settled` takes a free slot. **A slot is retired once its node has answered `PeerClosed` and the
manager has said `Departed`**, in either order, so the releases still in a departed keyboard's ring
are read (Phase 6 Part C; [`input-subsystem.md`](input-subsystem.md) §4c). **There is no fallback
to the raw paths**, since a path that runs only when the first is broken is a path nobody tests.
[`input-subsystem.md`](input-subsystem.md) §5 has the input side.

## 5. The information side

`info` is a directory of TSM1 tables: `all.tsm` with every device a row in registry order, then one
`<name>.tsm` per device. **A device's name is its path's**, so a name says which binding would
reach it:
- disks, partitions and RAM disks are `blk-<n>` for `/dev/blk/<n>`;
- keyboards and mice are `input-<n>` for `/dev/input/raw/<n>`;
- the console is `console`;
- a PCI function is `pci-<bus>.<dev>.<fn>`;
- a network interface is `net-<id>`, after its registry id, with no path (Phase 8 Part A);
- a USB device is `usb-<id>`, after its registry id (Phase 6 Part A.3). It has no path, and **not
  its port**: a port goes to the next device when one leaves, while the record stays, and a
  connector has two port numbers, a USB 2 one and a USB 3 one. The id is never reused.

The `<n>` is the record's served index, never a count within a class: the console registers first,
so counting within `Char` would have called the keyboard `input-1`. A USB device's description is
its name, IDs, class, port and speed — `QEMU USB Keyboard (…), 0627:0001 class 03/01/01, port 9,
high-speed` — and its parent is the controller's `pci-` name.

The columns are `name`, `kind`, `path`, `size`, `description`, `parent`, `driver` and `boot`.
**What a device does not have is `Null`, not zero**, because a keyboard has no size, which is
different from a size of nothing. `boot` is true of the disk the machine started from, which the
kernel flags by the GPT GUID Limine loaded the modules from (Phase 6 Part D,
[`device-node.md`](../spec/device-node.md) § *Partition tables*) — and of a copy of it beside it,
which shares the GUID — not of their partitions. A USB disk's `driver` is `usb-storage` and its
`parent` its USB device's name; an MBR partition's `driver` is `mbr`. A table is minted as a fresh
read-only memory object per resolve and is page-sized, and `Table::decode` stops at its terminator.

**`io.tsm` is what the disks and the page cache have done** (Phase 6 Part H.2), read from
`/dev/registry/io` afresh at each resolve, since the counts move with every command: a row per
present disk and RAM disk, named as above, then one named `page-cache`. Its columns are `name`;
`reads`, `writes`, `flushes` and `errors`, the commands a disk's driver issued and saw retire —
a partition's I/O is its disk's, so a partition has no row; `read_bytes` and `written_bytes`;
`busy_ns`, the time commands were on the device, which one command at a time makes the device's
busy time; and the page cache's own `hits` and `holes`, `Null` for a disk. **The page cache's row**
counts its fills as `reads` — an IRP each, since Phase 6 Part H.4 a page and those read ahead of
it — and their pages as `read_bytes`, its write-back IRPs as `writes` and their pages as
`written_bytes`, and the time both took as `busy_ns` — waiting on the devices, so
it overlaps their time rather than adding to it. `nxsh`'s `time` reads it before and after a
pipeline and prints the difference ([`shell-language.md`](../spec/shell-language.md) § 3); `open
/dev/devices/io.tsm | save` takes it off the machine whole. The directory lists it after `all.tsm`.

**A session reaches the tables through an info-only endpoint.** Resolving
`/svc/devices/info-endpoint` answers a channel that is itself a forwarding endpoint, and on it the
manager answers the directory and the tables and nothing else, whatever suffix arrives.
`service-mgr` resolves one each time the manager comes up and binds it in its registry, and a
**route** of its own to that is what travels the view broker's chain: both login supervisors, then
`desktop-shell` (administration Part E.1b; the endpoint itself travelled until then, resolved by
`init` until Part E.1a). Each binds it at `/dev/devices` with the base `/info`.

**The endpoint, not the base, is the boundary.** The base keeps an ordinary session's suffixes under
`info`. But `desktop-shell` holds what is couriered, and `BIND_NAMESPACE`, so it could bind it with
no base. The route reaches the info-only endpoint and nothing else. On the endpoint bound at
`/svc/devices`, a bare `block` is a subscription to every disk: raw write access to the ESP and
every partition, which nothing else the shell holds gives. On the info-only endpoint it is
`NotFound`, however it is bound.
[`namespace-and-resource-servers.md`](namespace-and-resource-servers.md) § *Userspace Servers*
records the shape: attenuation by construction, for authority no right on a handle can express.

## 6. Who can reach what

| Holder | Reaches |
|---|---|
| The root namespace: `init`, `service-mgr`, both login supervisors, the view broker, declared services | `/svc/devices` whole, which is every class to subscribe to, and `/dev/registry` |
| `input-server` | the `input` class, which it owns |
| `storage-service` | the `block` class, which it owns |
| `netstack` | the `net` class, which it owns |
| A session, an application, and `desktop-shell` | the tables, through the info-only endpoint; never a class, never the registry |

The first row is the same ungated boundary `/svc/auth` and `/svc/views` have
(`TODO(svc-auth-ungated)` in [`deferred-decisions.md`](../rationale/deferred-decisions.md)), with
the same fix to come. The manager holds no syscaps and binds nothing; `service-mgr` binds it.

## 7. The rest of the system reads the table, not a probe

- **`eshell`'s `lsblk`** reads `/dev/registry`, since the recovery shell runs in the root
  namespace. It prints each block device's path, kind, size and name.
- **`libsession::share_block_devices`** hands disks to a view: the broker's `disks` grant,
  and since administration Part G.3 the only way a disk reaches a program. It reads the registry of
  its source, the root namespace, where `/dev/blk` is one kernel-server binding whose children no
  enumeration can see. Until G.3 it also read a session's own `/dev/blk/<n>` bindings, for
  `desktop-shell` to pass an installer session's disks on; no session holds one now.
- **`nxinstall`** lists its own namespace, in which what it may write is exactly what is bound.
  Since administration Part G.2 it also reads `/dev/devices/all.tsm` beside the storage service's
  table, to say why a disk the machine has is not in its view: which partitions are the disk's, and
  where one is mounted, by whom.

None of them stops at a gap, and each takes its indices from what exists rather than from a
counter. `libfs::bindings_under` still reports a kernel server's subtree as one binding, and says that
`/dev/devices` is what lists the devices.

## 8. What the gates prove

| Gate | What it asserts |
|---|---|
| `test-qemu` (`boot-probe`) | The registry decodes, and its ids, sizes, names and served indices match the paths that serve them. `block` and `input` are held, by the storage service and `input-server`. The storage service's `all.tsm` has a row per block record, which is the replay reaching its owner whole. An info-only endpoint refuses `block`. Once the manager has caught up — re-read within a bound, since the hot-plug may still be landing — its directory names every present device and no departed one, `all.tsm` has a row each, and each present USB device is `usb-<id>.tsm` (Phase 6 Part C). A departed record's paths answer `NotFound`. A `UsbDevice` record is under the claimed xHCI function, with the port, IDs, class, speed and name the kernel logged. A view's `nxinstall` finds its granted disks. Until Part C.5a the probe took `block` itself, to see it settle before its resolve completed, a second owner refused, and the class taken again once closed; those are the host tests' now, since taking the class would take the disks from their owner |
| `test-interactive` | The manager mints the info-only endpoint before the first login. In a serial session, `list /dev/devices` names the disk and both input devices, a `filter kind == "disk"` prints the disk's model, and `/dev/devices/block` and `/dev/registry` open nothing |
| `check-login` | The graphical session has `/dev/devices`, and each application namespace the shell builds reaches it |
| `check-live` | `/dev/devices` lists the live image's module as a `ramdisk`, the one RAM disk any gate has |
| `check-install` | The view broker's `disks` grant hands `with admin nxinstall` the devices not in use — the pristine root and the ESP module, and the target once it is unmounted — and `nxinstall` finds them by listing its namespace. The session itself holds none (administration Part G.3) |
| `check-input`, with and without `--no-ps2-irq` | Unchanged — and every key and click in them is now read from a node the manager handed over; the events themselves never pass through it |
| `check-input --usb` | **The manager following the table** (Phase 6 Part C): the boot keyboard unplugged is a `Departed` to `input-server`; a keyboard plugged in is an `Arrived`, read and typed on; and one unplugged with a key held is a `Departed` after its release. A manager that does not follow fails at the first, where `test-qemu`'s check can pass it when the hot-plug comes and goes before the manager's read |

`eshell` is reached only when the critical path fails, so no gate runs `lsblk`. It was checked on a
one-off boot of a release disk whose root would not mount.

## 9. Not built, and what that costs

- **Block devices that come and go** reach the storage service as `Arrived` and `Departed`, which
  it logs and ignores after `Settled` until Phase 6 Part D. Nothing yet makes one: mass storage is
  Part D.
- **Supervision.** `service-mgr` keeps the manager's process handle, and nothing restarts it: its
  policy is `never`, and it is `essential`, so `service --stop` refuses it. If it exited, an owner
  would keep the devices it holds (`input-server` logs that the manager has gone and keeps
  reading), and every `/dev/devices` resolve would fail. (`init` kept the handle until
  administration Part E.1a; this said so until 2026-09-29.)

## Where to read more

- [`administration.md`](../planning/administration.md) § *Part B in detail* — the design and its
  reasons
- [`device-node.md`](../spec/device-node.md) — the `DeviceNode`, the registry, the record
- [`rsproto-devices-ops.md`](../spec/rsproto-devices-ops.md) — the protocol and the tables
- [`input-subsystem.md`](input-subsystem.md) — the input owner
- [`session-and-auth.md`](session-and-auth.md) — what a session namespace holds
- [`drivers-and-irps.md`](drivers-and-irps.md) — how the table is filled
