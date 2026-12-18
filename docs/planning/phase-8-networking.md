# Nitrox Implementation Plan — Phase 8 — Networking

Part of the [Nitrox Implementation Plan index](implementation-plan.md), which holds the
current status, the full phase list, and the cross-cutting workstreams. This phase is
**complete**; as a plan, nothing below describes current behaviour.

**Status: agreed 2026-08-25; detailed 2026-12-08, on `main` at #487's merge (`0d6b6fe0`): seven
parts, A–G, a PR each; Part A detailed 2026-12-08, A.1 built 2026-12-08, A.2 to A.4 built
2026-12-09 — Part A built; Part B detailed 2026-12-09, B.1 built 2026-12-10, B.2, B.3 and their
gate built 2026-12-10 — Part B built; Part C detailed 2026-12-11, C.1 to C.3 built 2026-12-11 —
Part C built; Part D detailed 2026-12-12, D.1 to D.3 and the gate built 2026-12-12 — Part D
built; Part E detailed 2026-12-13, E.1 to E.3 built 2026-12-13 — Part E built; Part F detailed
2026-12-13, F.3 built 2026-12-13, F.4 done 2026-12-14 — Part F built; Part G's Miri run triaged
2026-12-14; the Definition of Done checked 2026-12-14 — Phase 8 complete.**

---

## Phase 8: Networking

**Goal:** a Nitrox program fetches something over HTTPS.

**Agreed 2026-08-25 as "Phase 6"** and renumbered (decision log, 2026-09-10). It was kept
separate from [the portable runtime](phase-7-portable-runtime.md) deliberately: networking is a
driver-and-protocol project and the runtime is a loader-and-ABI project, and interleaving them
in one plan would mean two half-finished things for longer.

### The calls (2026-12-08, the maintainer's)

1. **The QEMU driver is the e1000e**, an 82574L, q35's default NIC and already in every gate's
   machine. It is driven over the plain MSI the kernel has, with INTx as the fallback. Its legacy
   descriptors are the 8254x family's, so one driver may take the 82540EM too. Its registers, PHY,
   link interrupt and 16-byte descriptors the hardware writes back are the shape the laptop's
   Realtek has, so the first driver teaches the second.
   **virtio-net is out of this phase**: its PCI transport offers MSI-X, which the kernel lacks, or
   INTx, and its virtqueues would serve only other virtio devices, of which Nitrox drives none.
2. **The laptop's driver is for its Realtek**, by every public dump of the Aspire A315-51 an
   **RTL8411B**: `10ec:8168` rev 12 at `02:00.1`, Linux's XID `5c8`, beside the `10ec:5287` card
   reader. It is confirmed on the laptop before it is written (F.1). QEMU emulates no chip of the
   RTL8168 family, so a check on the laptop holds it, not CI.
3. **The stack is smoltcp 0.14.0, behind a socket protocol entirely ours.** The netstack server
   runs it as its engine, and no smoltcp type crosses IPC, so the engine can be replaced.
   - **Patched here, vendored in the repository with our fixes** (B.1, the maintainer's call,
     2026-12-09): ripgrep's way, a diff applied in the build cache, does not reach a dependency of
     a workspace's crate. Its upstream closes a PR with LLM-written content (its PR template,
     2026-11-13), so our fixes stay ours. The first are the three defects of its
     #1266 (2026-12-07): two panics on crafted segments and a `poll` that never returns.
   - **Our own TCP engine is deferred**, with triggers (§ *Deferred*). Writing it now would put
     TCP's long tail of correctness, and a harness to hold it, before the first fetch.
   - **netstack3, Fuchsia's, was the third way.** It builds only in Fuchsia's tree, its support
     crates are not published, and it reportedly needs nightly features.
   - **Motor OS is the nearest case**, a Rust `std` port over a userspace stack. It ran on smoltcp
     until it knew what it needed, then grew its own: SACK and RACK-TLP recovery, timestamps.
4. **TLS is rustls 0.23 with `rustls-graviola`.** rustls's own providers, ring and aws-lc-rs,
   compile C.
   - **graviola is Rust with in-crate assembly**: its assembly, s2n-bignum's formally proven
     routines among it, is `asm!` in `.rs` files, with no build script. It supports x86_64 and
     aarch64, the two architectures Nitrox is designed for, and other platforms only in part.
   - **It needs CPU features**: AES, PCLMULQDQ, BMI1, BMI2, ADX, AVX and AVX2 on x86_64 (SSSE3
     implied by AVX), which the laptop's i5-7200U has; AES, SHA2, PMULL and NEON on aarch64. Its
     own assert names six, not BMI2, whose `mulx` its P-256 code runs without asking (Part E).
   - **`rustls-rustcrypto`** is plain Rust, "not for production" by its README: the fallback a
     program may choose where a CPU lacks them, as rustls takes its provider at run time.
   - **TLS 1.2 stays on**: about one site in eighteen of the busiest million offers nothing newer.
5. **The roots are `webpki-roots`**, compiled in, under CDLA-Permissive-2.0: an update is a
   rebuild, as every other part of an image's is. curl's `cacert.pem` is MPL-2.0. Part E takes
   the same set as certificates, `webpki-root-certs`, which is what `ureq` can add an authority to.

### Where things stand

Measured on `main` at `0d6b6fe0`:
- **The QEMU machine already has the NIC**: every boot enumerates `00:02.0 8086:10d3 class
  02.00.00 pin 1 caps msi64 msix pcie`, the e1000e. Nothing drives it.
- **Interrupts**: MSI, 32- and 64-bit, since Phase 5 Part A; INTx through the IOAPIC, at the line
  the firmware programmed (`_PRT` deferred); **no MSI-X**, deferred for want of a consumer.
- **Devices reach userspace as `DeviceNode`s**, `Other`, `Block` or `Char`, and `device-node.md`
  says `Net` arrives with its first driver. The device manager hands each class's devices to the
  service that owns the class.
  - **A record-stream char device** (`/dev/input/raw/<n>`) answers a read with whole records and
    holds it until one comes: the shape a received frame needs, though a frame's length varies.
- **Nothing cancels an IRP** once submitted (`io-cancel`, deferred, its trigger naming network
  I/O); a waiter may only give up its wait.
- **`std::net` answers `Unsupported`**: our `std` has no `net` arm, so `std`'s own `unsupported`
  one is built.
- **What TLS stands on**: `SystemTime` from the realtime clock, for a certificate's validity, and
  random bytes from `/dev/entropy`, which our `std` reads. `libcrypto`'s SHA-256, HMAC and PBKDF2
  serve credentials and are not what TLS uses.
- **QEMU's user-mode network**: CI's QEMU, Ubuntu's 8.2.2, has the `user` backend (slirp), which
  gives a guest DHCP, DNS, and the host's loopback at `10.0.2.2`. The local 11.0.2, built without
  libslirp, has not; it offers `passt`.
- **The laptop's NIC** was never capability-walked, and the boot log prints no PCI revision.
- **`getrandom` 0.4**, which graviola takes, fails to build for an OS it does not know, unless
  built with `--cfg getrandom_backend="custom"` and given a function that provides the bytes.
  Part E vendors it instead, with an arm of ours (E.1).

---

## Part A — The e1000e, and frames to userspace

**Detailed 2026-12-08**, on `main` at #488's merge (`953b9760`). Kernel and ABI: `DeviceClass`,
`DeviceKind` and `IoOpcode` gain a value each, and the ABI hash moves with them.

### A.1 A node for a NIC

- **`DeviceClass::Net` (3) and `DeviceKind::Network` (9)**: a NIC driver publishes a `Net` node for
  each NIC, a child of its PCI function in the registry. The device manager gives the class no
  owner until Part B's server takes it.
- **Its stream is records**, back to back. Each has a 4-byte header: the payload's length (`u16`),
  the record's kind (`u8`) and a flags byte kept zero. Then comes the payload:
  - **a frame** (kind 0): an Ethernet frame without its FCS, 14 to 1,518 bytes;
  - **the state** (kind 1): the MAC address, link up or not, full duplex or not, the speed in
    Mbit/s, and the count of link changes since bring-up, 12 bytes.
- **A read** is a record stream, as an input node's is:
  - **at least the largest record, 1,522 bytes, or refused `InvalidArgument`**. A read floored to
    whole records must never come to nothing while a frame waits: it would look like an end, and
    leave the frame in the ring;
  - floored to whole records, never splitting one, and at most 64 KiB;
  - parked until frames arrive; a second read while one is parked is refused `WouldBlock`.
- **The state is one pending record, the latest.** A link change replaces a state record not yet
  read, and its count of changes says how many there were, so a bounce shows though coalesced. It
  heads the next read, before the frames.
- **A write is read once, at its submission, in thread context.** Each record is checked, and its
  frame copied into a staging buffer the write owns, so nothing reads the writer's memory again.
  - A malformed or split record refuses the write `InvalidArgument` at submission.
  - The DPC moves staged frames onto the transmit ring as descriptors free. The write completes,
    with all its bytes, once its last frame is on the ring.
  - A second write while one is parked is refused `WouldBlock`. Thread context drops a staging
    buffer, as it drops an owed read.
- **`IoOpcode::Query` (5)**: what a device is now, written into the buffer at once: for a `Net`
  node, one state record, so a buffer under 16 bytes is refused `InvalidArgument`. Other nodes
  refuse it `Unsupported`. A reader starting mid-stream learns the state from it without waiting
  for a change: a general opcode, not a verb for one kind.
- **A read nobody can collect is abandoned.** This is the decision on `io-cancel`:
  - A parked read's `PendingOperation` is held only by its driver once the reader's process has
    exited or closed the handle. No handle to it can be made again, so it can never be collected.
    The count that says so is read outside tests, where the header's is test-only now.
  - The DPC delivers nothing into such a read, and leaves the frames for the next reader.
  - A read that finds one parked takes its place, and thread context drops the old one, as an owed
    read is dropped now.
  - **The rule lives in the reader input nodes and `/dev/console` share**, which moves where every
    kind reaches it. So neither a restarted `input-server` nor the console's next reader waits for
    an event to complete the dead read. The console gets a test of its own.
  - **A refused first read is retried.** A process whose last thread exits, or which a fault ends,
    is reported `ChildExited` before its handles close, so a holder restarted at once may still
    meet the dead read for a moment. Part B's server retries a first read refused `WouldBlock`.
    `input-server`, which today logs the refusal and stops reading, does too.
  - The same holds for a parked write. Cancellation in general stays deferred.
  - **It changes two docs**: `io-operation.md`, where an operation submitted runs to its end, and
    the `io-cancel` deferral, whose network trigger this answers.
- **Tests**:
  - the record codec;
  - a read of 1,521 bytes refused, and one of 1,522 taken;
  - state records coalesced, and their count;
  - a write whose records change after submission, sending what was staged;
  - a read parked beside a live read and beside an abandoned one, on a `Net` node and on the
    console;
  - the DPC passing over an abandoned read;
  - a write parked for room.

**Built 2026-12-08** ([`io-operation.md`](../spec/io-operation.md) § *Net nodes*). Where it departs:
- **No staging buffer**: a `MemoryObject`'s frames are reached without a lock, so a read drains in
  place, under the driver's lock, straight into the reader's buffer, through one record's bounce on
  the stack. A read that finds frames waiting is served at once, as an input node's is.
- **A read given only bad frames stays parked**, as a completion of 0 bytes reads as an end: the DPC
  drains into a read while it is parked, and lends it only with bytes to deliver.
- **`drivers::net` is every NIC driver's**, generic over its receive and transmit rings, and
  host-tested over fakes; the shared reader moved to `drivers::reader` for it.
- **`input-server` asks a refused read again every 10 ms for a second**, however often its loop
  runs, then says once that it gave up; `tty-server` does not yet (`TODO(tty-refused-read)`).
- **The registry change node takes over a dead reader's place** among its four, the same rule.

### A.2 The driver

- **Tier 1, matched by vendor and device**: the 82574L (`8086:10d3`, QEMU's `e1000e`) and the
  82540EM (`8086:100e`, QEMU's `e1000`). It serves up to four NICs, each with a node of its own.
- **Bring-up**, from Intel's 8254x manual and 82574 datasheet:
  - BAR0 mapped as an `Mmio` and bus mastering on. Interrupts are masked (`IMC`), the device reset
    (`CTRL.RST`) and waited out, and interrupts masked again.
  - The MAC is read from `RAL0`/`RAH0`, which a reset loads from the EEPROM, so the two parts'
    different `EERD` layouts are never read. The multicast table is zeroed.
  - Link set up (`CTRL.SLU`), and `STATUS` read for link, duplex and speed.
  - Receive: 128 legacy descriptors (`RFCTL.EXTEN` clear), each with a 2 KiB buffer, in
    `DmaBuffer`s. `RCTL` takes broadcasts and strips the FCS, and is never promiscuous.
  - Transmit: 128 descriptors, each with a 2 KiB buffer the DPC copies a staged frame into, `TCTL`
    and `TIPG` as the manuals give them, and each frame sent `EOP | IFCS | RS`.
  - Interrupts unmasked (`IMS`): the receive timer, a receive overrun, receive descriptors low, a
    link change, and transmit descriptors written back.
- **The receive ring is the queue.** A frame stays in its descriptor's buffer until a read drains
  it, and the descriptor goes back to the device (`RDT`) once copied. A full ring drops frames at
  the device, which counts them (`MPC`).
- **Reads are staged in one 64 KiB buffer a NIC, allocated at bring-up**, never on a stack: a
  kernel stack is 16 KiB, and a DPC runs on the one it interrupted. The DPC alone drains, one at a
  time (`OneAtATime`), and a read that finds frames waiting parks and queues it. The copy into the
  read's `MemoryObject` is made with no lock held, as input's is.
- **Interrupts**: MSI where the function offers it, as the 82574L does; INTx otherwise, which is
  the 82540EM's only way.
  - The ISR reads `ICR`, which clears it, and queues the DPC.
  - The DPC drains into the parked read, frees transmitted descriptors and places a parked write's
    staged frames, and replaces the pending state record on a link change.
  - **`ITR` is never written**: QEMU's e1000e takes a small value, 0 among them, as throttling.
- **The device vector pool grows from 8 to 16** (`0x30..=0x3F`, below the TLB shootdown's `0x40`).
  A `test-qemu` boot takes seven today: the timer, the RAM disk's, the xHCI, AHCI, the console and
  the i8042's two. Two NICs, probed before the console and the i8042, would leave the i8042's aux
  port none, and polled, with nothing saying so.
- **The rings and buffers stay `Programmed` for the device's life**: nothing stops a NIC.
- **Tests**: the rings' bookkeeping on the host, over the descriptor format: a wrap, a full ring,
  `DD` and `EOP`, and a frame too long for a record.

### A.3 The gates' network

- **QEMU's `user` network (slirp) on every machine.** CI's QEMU, Ubuntu's 8.2.2, has it, and the
  local 11.0.2 is rebuilt with libslirp (the maintainer's call). xtask checks QEMU's `-netdev
  help` before a gate that needs it, and says why it stops.
- **`test-qemu` boots two NICs**, each on a `user` network of its own: the e1000e over MSI, and an
  e1000 over INTx, so each of the driver's interrupt paths is booted. Other gates keep QEMU's
  default NIC, the e1000e.

### A.4 The PCI line's revision

- **The kernel's `pci` line ends with the function's revision** (`rev 12`). Then the laptop's own
  boot can answer F.1, read on its screen or by `log --kernel`. The two `test-qemu` checks that
  match the line's start still match it.

### Gate

boot-probe, in `test-qemu`, finds each `Net` node in the registry, and on each:
- queries its state: the MAC QEMU gave it, and the link up;
- writes an ARP request for `10.0.2.2`, and reads until slirp's reply;
- writes a DHCP discover, and reads until an offer of `10.0.2.15`;
- parks a read beside a parked one and is refused `WouldBlock`; then closes the parked read's
  handle, and its next read parks.

`test-qemu` also requires the i8042's `armed` line, so a vector pool run dry fails it rather than
leaving a device polled. Each check is controlled against its mutation.

**A.2 to A.4 built 2026-12-09** ([`drivers-and-irps.md`](../architecture/drivers-and-irps.md)
§ *A NIC*). Where they depart:
- **AHCI's interrupt install is every PCI driver's**, moved to `drivers::signal`, its lines the
  driver's name's, as a gate matches `ahci: irq via MSI`.
- **`test-qemu`'s NICs are known by their MACs**, `52:54:00:4e:58:01` and `:02`: boot-probe
  exchanges frames on those alone and queries any other, as every gate's machine has QEMU's default
  NIC and only `test-qemu`'s network is known to answer. Their slots are given, `02.0` and `04.0`, so
  the xHCI keeps `00:03.0`.
- **Each exchange parks a read first, on an empty ring, then sends**, so its answer is served by
  the device's interrupt: a read sent after the request found the reply waiting, and passed with
  the ISR queueing no DPC.
- **`test-qemu` sets each NIC's link down, then up**, over QMP, as boot-probe asks on the serial
  line, so a link change's path through the DPC is held too.

## Part B — The netstack server

**Detailed 2026-12-09**, on `main` at #491's merge (`6f3f85bb`). No kernel or ABI change: a device
class in device-mgr, smoltcp vendored with our fixes, the server, and the gate moved onto it. One
spec changes, `rsproto-devices-ops.md`, which gains the `net` class: a path, with no new constant
on the wire. **The
maintainer's calls: smoltcp is vendored in the repository, and the server drives every NIC.**

### Where B starts

Measured on `main` at `6f3f85bb`, and in smoltcp's source at its `v0.14.0` tag:
- **A NIC is no class's.** device-mgr's classes are `Input` and `Block`, and it maps `Network` to
  none. A class's owner is whoever subscribes to `/svc/devices/<class>` first: it is handed each
  device's node in an `Arrived`, then a `Settled`.
- **A NIC's node opens to anyone with the root namespace**, and takes one read at a time.
  `test-qemu`'s boot-probe reads both its NICs raw today, so a server driving them takes those
  frames.
- **A patched crate cannot sit in the build cache, as ripgrep's does**: ripgrep builds in a
  workspace of its own there. A `[patch]` from `userspace/` into the cache would break CI's clippy,
  `cargo xtask test` and Miri on a fresh runner, which run before anything fills it. And the licence
  check counts only crates with a registry source, so a path crate's licence would not ship.
- **service-mgr routes at most 14 endpoints** (`MAX_ROUTES`), servers' and those derived for
  sessions: a release image uses 11 and a test image 12, and the server makes them 12 and 13. A
  `WaitSet` holds at most 32 handles.
- **smoltcp 0.14.0** was published 2026-08-17, under 0BSD, for edition 2024 and Rust 1.91
  (userspace's nightly is 1.99). It builds `no_std` with `alloc`, and denies `unsafe_code`.
  - With its default features off it takes `managed` (0BSD), `byteorder`, `bitflags` 1, `cfg-if`
    and `heapless` 0.9, which takes `hash32` and `stable_deref_trait`: each MIT, Apache-2.0 or the
    Unlicense.
  - **It answers a ping only with `auto-icmp-echo-reply`**, and controls congestion only with
    `socket-tcp-reno` or `socket-tcp-cubic`; CUBIC does not build `no_std` at 0.14.0.
  - **Its DHCP client hands the lease to its caller**, who installs the address and the default
    route. It copies the router option unchecked.
  - **Remote panics and a hang in 0.14.0**:
    - #1266's three, reported 2026-12-07, which no upstream change touches;
    - #1223's, in a window computed at a FIN, fixed on upstream's `main` since, though in no
      release;
    - #1225's two, in DHCP: a router not unicast, and a server answering from `0.0.0.0`;
    - #1261's, at a segment exactly 2^31 from the window;
    - #1227's, with a receive buffer of 64 KiB or more and a peer that scales its window: a
      buffer of 65,536 bytes makes smoltcp's window shift 1, and 65,535 bytes make it 0.

### B.1 smoltcp, vendored with our fixes

- **`third_party/smoltcp/` holds 0.14.0 as crates.io published it**, in one commit, with the
  `.crate`'s SHA-256 recorded. Each fix is a commit of its own on top.
  `third_party/smoltcp/PATCHES.md` lists them: what each fixes, upstream's issue, and the test that
  holds it.
  - `userspace/Cargo.toml` points `[patch.crates-io]` at it, so the server names
    `smoltcp = "0.14.0"` as any crate would.
  - It is not a workspace member: its own tests and dev-dependencies stay out of our lock, and
    clippy and `cargo fmt` reach only our crates.
  - **xtask's checks of our code pass over `third_party/`**: sizes, comments, docs, deferrals,
    nightly features. Our changes inside it are read in review, and held by their tests.
  - **Its licence ships**: the licence check counts a vendored crate from a list, as it counts
    ripgrep's, and `assets/licenses/smoltcp/` holds its 0BSD text. The registry crates under it get
    theirs, as every crate does.
- **Features**: `alloc`, `medium-ethernet`, `proto-ipv4`, `proto-dhcpv4`, `socket-dhcpv4` and
  `auto-icmp-echo-reply`; for Part C, `socket-tcp`, `socket-tcp-reno`, `socket-udp` and
  `socket-icmp`. No `std` and no `log`. DNS waits for C.2.
- **The fixes carried, each a panic or a hang a peer can cause in what B and C serve**:
  - #1266's three, in `socket/tcp.rs`:
    - a listener's RST in SYN-RECEIVED that keeps the old window's edge;
    - FIN-WAIT-2 with the zero-window probe still armed, where `poll` never returns;
    - a window that ends before it starts once a FIN fills it;
  - #1223, upstream's own, taken from `main`: the scaled window saturating;
  - #1261: a segment 2^31 from the window, where sequence numbers compare either way. It is carried
    only if a crafted input still reaches it once #1266's three are in, its test then failing
    with #1261's fix alone reverted. If none does, `PATCHES.md` says #1266's fixes close its paths; <!-- check-docs: allow-missing -->
  - #1225's two: a lease's router used only if unicast and in the leased subnet, and an answer
    whose server is `0.0.0.0` refused.
- **Each fix has a host test in the server's crate, at smoltcp's public API**: a crafted segment or
  DHCP packet through an `Interface` over a fake device, which panics or hangs without its fix.
- **#1227 is not patched**: Part C keeps every receive buffer under 64 KiB, at most 65,535 bytes,
  where our window shift is 0. A buffer of exactly 64 KiB makes it 1, which the panic needs.
- **Not carried**: the correctness issues opened since 0.14.0 (#1215, #1228, #1231 to #1234 among
  them) wait until a gate meets one. Each later fix is a commit with its test, and a re-vendored
  release drops what upstream fixed.

**Built 2026-12-10** ([the patches' list](../../third_party/smoltcp/PATCHES.md)). Where it departs:
- **Neither #1223 nor #1261 is carried.** Neither is reached through smoltcp's public API once
  #1266's first and third fixes are in, so no test could fail without either.
  - #1223's subtraction runs only in states a FIN at the window's edge leaves: upstream's own
    scenario polls without panicking here.
  - #1261's needs a window stale or inverted, which #1266's first and third were.
- **One change to smoltcp's manifest**: its `alloc` feature named `defmt?/alloc`, a weak dependency
  feature, which put `defmt` and eight crates under it in our lockfile, unbuilt. It names
  `managed/alloc` alone, held by the licence check.
- **#1225's two, as built**, each the defect's fix alone:
  - an answer from `0.0.0.0` is reached at its server identifier, and refused only if that is no
    unicast address either: a server answering from no address would otherwise never lease;
  - smoltcp drops a router only if it is not unicast. One off the subnet crashes nothing, and is
    the server's to judge (B.3).
- **smoltcp's own suite runs in `cargo xtask test`**, over our fixes, from its directory with the
  lock it published: 673 tests, which a fix our own tests miss can fail.
- **`netstack` begins as a library**, whose tests hold the fixes over an Ethernet link in memory. The
  link takes only so many frames, so a `poll` that never returns shows as a full link. B.2 adds the
  server.
- **The licence check counts a vendored crate by its directory**, once the lockfile names it. The
  checks of our code pass over `third_party/` by one pathspec.
- **#1266's third is held at both of the window's edges**: a segment half the space from its start
  panicked in release builds too, and one from its end wrote past the buffer.

### B.2 The server

- **`netstack`, a resource server at `/svc/net`**, declared after device-mgr. It holds no syscaps.
- **It is restarted when it exits**, `always` with backoff, and is not `essential`. A crash, from a
  segment no fix foresaw, ends its connections, and a new server takes the NICs over (A.1). Its
  clients see their connections fail, as a network program can, and are not stranded.
- **device-mgr gains the `net` class**: `Network` records become its devices, named `net-<id>` as
  now. The server subscribes to `/svc/devices/net` and is handed each NIC's node. It asks again for
  a second after a refusal `AlreadyExists`: a restarted owner can meet its predecessor's
  subscription.
- **Every NIC is an interface of its own**: its MAC from a `Query`, its own smoltcp `Interface` and
  socket set, and a DHCP client. A NIC that arrives later is added. One that departs is dropped, its
  operations abandoned.
- **A NIC's node is smoltcp's `Device`**:
  - **One read is held, 64 KiB, mapped.** A completed read's records are walked in place: a state
    record sets the link, and frames are handed to smoltcp one at a time. The read is armed again
    once every frame has been handed over; meanwhile the device's ring is the queue (A.1).
  - **Two 64 KiB write buffers**, one staged into while the other is written. A frame smoltcp
    transmits is staged as a record, and after each poll a staged buffer is written if no write is
    in flight.
  - **A full stage refuses `transmit`**, which smoltcp tries again at its next poll, **and
    `receive`**, which must hand over a token to reply with. That interface then waits on its write,
    not on its `poll_at`, which reads "now" while a TCP socket has data to send. The other
    interfaces keep theirs.
  - **A write refused at submission**, for memory or beside a parked write another holds, keeps
    its stage and is asked again in 10 ms, so the interface always has an operation or a deadline.
    One refused `InvalidArgument` is the server's own fault: its stage is dropped, and said.
  - **Medium Ethernet**, a maximum frame of 1,514 bytes with its header, and checksums computed in
    software.
- **Time is the monotonic clock**, in microseconds. **smoltcp's seed**, for its ISNs and DHCP's
  transaction ids, is 8 bytes of `/dev/entropy` for each interface, waited for until the pool is
  seeded: an `Interface` seeds its own generator, and two given one seed would draw alike. smoltcp
  chooses no TCP or UDP port, and refuses a local port of 0, so C.1 says how the server picks one.
- **One loop**:
  - **a `WaitSet`** of the control channel, the subscription, the endpoint, and each NIC's read and
    write, with a deadline at the earliest `poll_at`;
  - **each pass** harvests what completed, polls each interface, applies DHCP's events, arms the
    reads, and only then writes what was staged. So an answer comes to a read already parked,
    through the NIC's interrupt, as boot-probe's exchanges taught (A.2 to A.4);
  - **four NICs take 11 of the set's 32**. Part C caps its sockets at what is left, and
    `TODO(server-fanout)` is what would wait beyond it.
- **A refused first read** (`WouldBlock`, a dead server's read parked for a moment) is asked again
  every 10 ms for a second, then the refusal is said once, as `input-server` does.
- **What a person or a test reads**: `/svc/net/interfaces.tsm`, a TSM1 table with a row for each
  interface:
  - its name, MAC, link, speed and duplex, and the count of link changes;
  - its state: `down`, `discovering` or `leased`;
  - its address and prefix, its router, its DNS servers, and the lease's seconds left.

  The log has a line for each lease and each loss. Sessions read the table once C.3 binds it in
  theirs.
- **Pings are answered by smoltcp**, through `auto-icmp-echo-reply`. QEMU's user network sends none
  in, so a host test holds it.
- **`Shutdown`** on the control channel abandons each NIC's operations, and the server exits.
- **Docs**:
  - `docs/architecture/networking.md`, with a Status line; <!-- check-docs: allow-missing -->
  - its section of `services(8)`;
  - the `net` class in `device-manager.md` and `rsproto-devices-ops.md`.

### B.3 DHCP

- **smoltcp's DHCPv4 client on each interface**, with its defaults kept: a discover every 10 s,
  renewal at half the lease, and rebinding at seven eighths.
- **The server applies a lease**:
  - its address, one for each interface;
  - a default route through its router, checked unicast and in the leased subnet; B.1's fix checks
    unicast inside smoltcp;
  - its DNS servers, up to three, kept for C.2.

  A lease lost, at its end or by a NAK, removes them.
- **A link down drops the lease**, with its address and route, and resets the client; a link up
  discovers afresh. **So does a count of changes moved**, link up or not: a bounce read late is one
  state record (A.1), and the network beyond it may be another. smoltcp has no INIT-REBOOT, so an address is asked for again, not reclaimed.
- **Two NICs on one subnet, as `test-qemu`'s are, each hold the same lease** from their own
  network. An interface's address is its own, and C says which interface a connection leaves by.

### The gate, moved onto the server

Part A's raw checks read frames from both of `test-qemu`'s NICs, which the server now drives. In
boot-probe they become the server's:
- **Both NICs leased.** boot-probe reads `interfaces.tsm` until each gate NIC, known by its MAC,
  shows `leased`, `10.0.2.15/24`, router `10.0.2.2` and DNS `10.0.2.3`. Each lease's offer and
  acknowledgement came in through its NIC's interrupt: MSI on one, INTx on the other.
- **Each link down and back.** boot-probe asks on the serial line, as now. The table shows the link
  down and no address, then a lease again, with the count of changes moved by two.
- **A restart takes the NICs over.** boot-probe asks service-mgr to restart `netstack`, as it
  restarts `clipboard-server`. Its restarts in `/svc/services/all.tsm` move by one, and **both NICs
  are leased again within 5 s** of the answer: the dead server's reads were taken over at boot, as
  A.1 has them. The bound is under DHCP's 10 s discover: without the take-over, the first offer
  completes the dead read, and a lease waits for the next discover.
- **Each node still answers a `Query`** with its MAC and link, which takes no read.
- **What leaves boot-probe**: the raw ARP and DHCP exchanges, and the refusal of a read beside a
  live one. The refusal and the take-over stay held by `drivers::net`'s and `drivers::reader`'s
  host tests, `a_read_takes_the_place_of_an_abandoned_one` in each.
- **Every gate's machine has QEMU's default NIC on its user network**, so the release image's server
  takes a lease in each. Only `test-qemu` checks it.

Each check is controlled against its mutation: a lease not applied, the link's records ignored, the
kernel's take-over removed, and the ISR queueing no DPC.

**Host tests**:
- the records of a read walked into frames and state, and frames staged into a write;
- the `Device` over a fake node: an ARP request answered, and a ping;
- DHCP against a fake server: the lease applied, a router off the subnet refused, and a link down
  dropping the lease;
- each carried fix's crafted input;
- the table's encoding.

The server has no `unsafe` of its own, and smoltcp denies it, so Miri leaves it out, with that
reason.

**Built 2026-12-10**, B.2, B.3 and the gate together, as the gate's checks need a lease
([`networking.md`](../architecture/networking.md)). Where it departs:
- **A restart's lease does not hold the kernel's take-over.** Without the take-over the DPC still
  passes over the dead server's read, keeping the offer in the ring, and the new server's read,
  refused, is asked again every 10 ms for a second, each time draining what waits: both NICs were
  leased in 35 ms with the take-over removed. **What it holds is a read parked past that second**:
  the links are taken down after the restart and a pause, and the table is read once, after half a
  second in which nothing else wakes the server. Without the take-over the first NIC's link is not
  read; the second's may be, as a late drain of the first opens another second of asking again.
- **A lease's end is read off the acknowledgement** among the frames handed to smoltcp. smoltcp
  gives its own only with a received packet's buffer, which must be `'static`, and only
  `Box::leak`, forbidden here, would give one.
- **A read's bytes are copied out once**, into the port, which walks them: the walk is host-tested,
  and a read is at most 64 KiB. **One write buffer**, as a write is read at submission; the stage
  is the second.
- **A router at the leased address itself is refused too**, beside one off the subnet. While a
  link is down its interface is not polled, and its frames are dropped so the read that brings the
  link back is armed.
- **The refusal policy moved to `libos::refused`**, from `input-server`, its second consumer.
- **At most four NICs**; a fifth is said and not driven.
- **The review's changes**: the server sends its `Ready` before it subscribes, and is restarted at
  most five times, so one that dies before its `Ready` holds bring-up for 6 s, not for good; it
  exits if it cannot subscribe, and asks again each second for a NIC it could not take; a read
  refused for memory is asked again (`libos::refused`); and a lease's end moves only for an
  acknowledgement of the interface's own request.
- **Controls**: a lease not applied fails both NICs' leases; the link's records ignored fails both
  links; the ISR queueing no DPC fails both leases; the kernel's take-over removed fails the first
  NIC's link, read after the restart.

## Part C — Sockets as capabilities

**Detailed 2026-12-11**, on `main` at #496's merge (`7d9c4d4f`). No kernel or ABI change: a
protocol of its own on `librsproto`, the server's sockets and resolver, a session endpoint, a view
grant, a client library and four commands. **The maintainer's calls: a socket is its own channel,
capped at the server's wait set for now; sockets and names are paths; a session connects out, and
listening is a grant; the resolver is ours.**

### Where C starts

Measured on `main` at `7d9c4d4f`:
- **`/svc/net` answers one resolve**, `interfaces.tsm`, and only the root namespace reaches it: no
  session binds the server.
- **smoltcp is built with `socket-tcp`, `socket-udp` and `socket-icmp`**, and not `socket-dns`.
  - A listening TCP socket **becomes** the connection it accepts: there is no backlog, so taking
    several at once means several listening sockets.
  - It chooses no local port, and refuses 0.
  - A receive buffer must stay at most 65,535 bytes, as #1227 is not patched (B.1).
- **Each NIC is an interface of its own**, with its own socket set.
- **The server's wait set holds 32**: its endpoint, control channel and subscription, and a read
  and a write for each of up to four NICs, 11, so 21 are left. **A server that mints an endpoint
  keeps its end in the set too**, as the storage service and the device manager count theirs, and
  refuses minting on a minted one.
  - Escaping the limit is `TODO(server-fanout)`, a readiness mechanism in the kernel: one wait
    slot for any number of channels.
  - Its trigger is a server that needs more than about 31 clients at once.
- **A lookup is asynchronous**: a resolve a server is forwarded is answered whenever the server
  replies, with no deadline, so a server must answer every one.
  - **The kernel holds at most 8 forwarded lookups at once for each endpoint** (`US_PENDING_MAX`),
    and refuses a ninth `WouldBlock`. netstack's endpoint ring is 4 deep, served one message a pass.
  - **A lookup refused reaches its caller as a `KError` alone**: the kernel reads no `server_code`
    and no message of a resolve's error reply.
  - **A lookup's suffix is at most 256 bytes** (`LOOKUP_SUFFIX_MAX`).
- **An IPC message is 4 KiB with up to 8 handles**: an RS body is at most 3,980 bytes
  (`RS_MAX_BODY`).
- **An error reply carries a `KError`, a `server_code` and a message**, all of which a client reads
  when the reply comes on a channel of its own.
- **`service-mgr` derives an endpoint once, waiting 5 s** (`DERIVE_TIMEOUT_NS`), and does not ask
  again. netstack answers no resolve until it has subscribed and settled its NICs.
- **`service-mgr` routes 14 endpoints**: a release image uses 12, its 10 servers and 2 derived
  endpoints, and a test image 13.
- **A session binds a fixed set of endpoints** (`libsession::Members`), and a view adds by named
  grants: `disks`, `storage`, `views`, `accounts`, `services`, `power`, `clock`, `logs` and
  `kernel-log`.
- **QEMU's user network** maps `10.0.2.2` to the host's loopback, for TCP and UDP from the guest.
  - It forwards a host port into the guest only with `hostfwd`.
  - Its DNS server, `10.0.2.3`, forwards to the host's own resolver, so a name resolved there
    depends on the host's network.
- **`librsproto`'s ops use the ranges `0x00` to `0x11`**: `0x12` is free.

### C.1 The protocol, and the server's sockets

**`rsproto-net-ops.md`, ops `0x12xx`.** No smoltcp type is in it. <!-- check-docs: allow-missing -->

- **Every socket and every name is a path** under netstack's endpoint: `/svc/net` in the root, and
  `/dev/net` in a session (C.3). Addresses are IPv4 dotted quads; IPv6 waits. A lookup is the
  operation, answered with a channel or a table:

  | Path | Answers | Endpoint |
  |---|---|---|
  | `tcp/<address>:<port>` | a connection's channel, at once, its handshake's outcome on it | both |
  | `tcp-listen/<port>` | a listener's channel | full |
  | `udp` | a UDP socket on a port the server picks | both |
  | `udp/<address>:<port>` | one with a default peer | both |
  | `udp-bind/<port>` | one on a port the caller picks | full |
  | `ping/<address>` | an ICMP echo channel | both |
  | `dns/<name>.tsm` | a TSM1 table of addresses, by the lease's servers (C.2) | both |
  | `dns-via/<address>:<port>/<name>.tsm` | the same, by one server | both |
  | `interfaces.tsm` | the interfaces, as now | both |

- **A socket's lookup is answered at once with its channel, and none is held.** The kernel keeps 8
  lookups at a time for each endpoint, so a connect held for its handshake would let one program's
  stalled connects refuse every other lookup on the endpoint, every session's.
  - **Its first message is its outcome**, sent unasked: `Ready`, with its local and peer
    addresses, once a connection's handshake completes or a listener or a UDP socket is bound; or
    `Failed`, with a `KError` and a server code, the server's end then closed.
  - A connection fails `UNREACHABLE` at once when no interface reaches its address, `REFUSED` on a
    reset, and `TimedOut` after 30 s. A `tcp-listen` or `udp-bind` fails `ADDR_IN_USE`.
  - **So the server codes travel on the socket's own channel**, whose replies a client reads whole.
  - A socket past the cap is answered with a channel carrying `Failed`, `TOO_MANY`, its end closed
    at once, so it takes no wait slot.
- **The endpoint is served whole each pass**, its ring 32 deep.
- **A connection's channel**:
  - `Read`, with a count of at most 3,968 bytes, a reply's body less its own fields, held until
    bytes arrive or the peer ends; an empty answer is the end. **The server peeks, sends, and only
    then takes what it sent out of smoltcp**, so a reply that fails to send loses no bytes.
  - `Write`, of at most 3,968 bytes, answered with how many smoltcp took, and **held while none
    fit: the window the server keeps**, so a slow reader holds its sender back.
  - `Shutdown`, of the write half, sends a FIN.
  - `Info`: the local and peer addresses, and the state.
  - `SetOption`: no-delay and keep-alive.
  - `Clone`, answered with a second channel to the same socket, a second wait slot: how a second
    holder gets one, as a channel's rights carry no `DUPLICATE`.
  - **Closing the handle closes the connection**: a FIN after what is queued, then an abort if
    it is not acknowledged within 10 s.
  - One `Read` and one `Write` are outstanding on a channel at a time, each reply carrying its
    request's id.
- **A listener's channel**: `Accept`, held until a connection is established, answered with that
  connection's channel. It listens on every leased interface, with four listening smoltcp sockets
  on each as its backlog. At the cap an `Accept` waits, its connection kept in the backlog until a
  slot frees.
- **A UDP socket's channel**: `SendTo` and `RecvFrom` (held), each with a datagram and its peer,
  and `Send` and `Recv` for one with a default peer. A datagram is at most 1,472 bytes.
- **A ping channel**: `Echo`, with a sequence number and a payload, answered with the round trip,
  or `TimedOut` after 5 s.
- **Rights**: a socket's channel carries `SEND`, `RECV`, `WAIT` and `TRANSFER`, so a process can hand
  one to another, as it can any capability. Not `DUPLICATE`: two holders of one channel would take
  each other's replies, so a second holder asks for its own, `Clone`.
- **Errors**: on a socket's channel, a `KError` and a server code: `REFUSED`, `RESET`,
  `UNREACHABLE`, `ADDR_IN_USE` and `TOO_MANY`. A name's lookup is refused by its `KError` alone:
  `NotFound` for a name that does not exist, and `TimedOut` when no server answers.
- **Ports**: an ephemeral one is chosen at random from 49,152 to 65,535, from the server's own
  generator, skipping those in use.
- **Interfaces**: a connection or a datagram leaves by the first leased interface whose subnet
  holds its destination, else by the first with a default route.
- **The cap**: at most **20 socket channels**, the wait set's 32 less 3 for the endpoint, control
  channel and subscription, 8 for four NICs, and 1 for the session endpoint's end (C.3).
  - A slot is free once the server has read its channel's close, so an open straight after a close
    may meet `TOO_MANY`.
  - **Every addition to the wait set is held to that budget at compile time**: a channel the set
    has no room for would never be woken, and its client would wait for good.
  - `TODO(server-fanout)`'s trigger moves to Phase 9's browser: the protocol does not change when
    it lands, only how the server waits.
- **Buffers**: 32 KiB each way for a TCP connection, under #1227's bound, and 16 KiB for a UDP
  socket.

### C.2 Names

- **A resolver in netstack's library**, over a smoltcp UDP socket, host-tested:
  - A records; CNAME chains, at most eight;
  - the lease's DNS servers in turn, 2 s each, three rounds (built as three tries in all, a
    lookup held at most 6 s: decision log, 2026-12-11);
  - a retry over TCP when an answer is truncated;
  - a cache of 64 names, each kept for its TTL.
- **An answer is a TSM1 table**: `name`, `address` and `ttl`, a row for each address. A name that
  does not exist is refused `NotFound`, and one no server answered for, `TimedOut`.
- **A name's lookup is held while it is resolved**, at most about 6 s, so **at most six are held at
  once on an endpoint**, a seventh refused `WouldBlock`: of the kernel's 8 places, two stay for
  sockets' and tables' lookups, which are answered at once.
- **A name in a path is at most 248 characters**, `dns/` and `.tsm` within the kernel's 256, and
  fewer under `dns-via`. `libnet` refuses a longer one before the kernel does, saying why.
- **`dns-via`** asks one server, for a person checking one and for the gate.

### C.3 Native clients

- **`libnet`**, a client library over `libos`: `connect`, `listen`, `udp`, `lookup` and `ping`,
  the codecs in `librsproto::net`. Part D builds `std::net` on it, so it is written to join the six
  crates `std` depends on: `libos` and below, no external crate. **Built with C.1**, so the gate's
  sockets are a program's (decision log, 2026-12-11).
- **A session's `/dev/net`**: netstack derives a `session-endpoint` (`service-mgr`'s `DERIVED`),
  which answers everything but `tcp-listen`, `udp-bind` and `session-endpoint` itself, `NotFound`.
  `libsession` binds it in every session and application. That makes 13 routes in a release image
  and 14, all of them, in a test image.
  - **netstack serves its endpoint from its `Ready`**, and subscribes and settles its NICs within
    its loop, so `service-mgr`'s 5 s wait for the session endpoint never meets the NICs'.
  - One is minted at a time; a second is refused `WouldBlock`.
- **A view grant, `net-listen`**: the root's route to the full endpoint, bound at `/dev/net` in the
  view, so `with admin connect --listen 8080` serves. Nothing is minted for it. (Built as a route
  `service-mgr` hands the broker, a declaration's `routes`: decision log, 2026-12-11.)
- **Commands**, in coreutils, each with its manual page:
  - `net`: the interfaces, as a table;
  - `lookup NAME`: its addresses, as a table;
  - `ping ADDRESS`: echoes and their round trips;
  - `connect HOST:PORT`: the pipe's bytes to a connection and its bytes back; `--listen PORT`
    serves one.
- **Docs**: `rsproto-net-ops.md`; `networking.md`'s sockets and names; the session's `/dev/net` and <!-- check-docs: allow-missing -->
  the grant in their architecture docs.

### The gate

- **xtask serves the host's side** of `test-qemu`'s first NIC:
  - a TCP echo server on `127.0.0.1`;
  - a DNS server on `127.0.0.1`, answering one name;
  - `hostfwd` of a host port to a guest port.
  The ports are fixed, as no two gates run at once and CI runs each group on a machine of its own;
  a port already taken fails the gate saying so.
- **boot-probe**, on the root endpoint:
  - **connects** to the echo server at `10.0.2.2`, writes 256 KiB and reads it back: past one
    message and past a window;
  - **listens**, asks xtask on the serial line to connect, and exchanges bytes both ways;
  - **resolves** the gate's name through `dns-via`, and a name the server does not have,
    `NotFound`;
  - **connects** to a port nothing listens on, and is told `Failed`, `REFUSED`, on the channel;
  - meets the **cap**: a 21st socket told `Failed`, `TOO_MANY`;
  - through a **session's endpoint**, is refused `tcp-listen`;
  - and **after Part B's restart of netstack**, reaches a session's `/dev/net` again, its endpoint
    derived anew.
- **`test-interactive`**: `net` and `lookup` at the prompt, the lookup through the lease's server
  answered or refused as the host's network allows.
- **A ping is a host test**: whether QEMU's user network answers one is the host's to allow, so no
  gate depends on it.
- **Host tests**: the protocol's codecs; paths parsed; ports chosen; the interface chosen; a reply's
  bytes taken from smoltcp only once sent; the resolver against crafted answers, truncation, CNAME
  loops and the cache; the cap.

Each check is controlled against its mutation:
- the window not held, and the bytes taken before their reply is sent;
- the listener's backlog not re-armed;
- the session endpoint answering `tcp-listen`, and not minted again after a restart;
- the cap's refusal answered as another failure, and a reset answered `TimedOut`;
- the resolver's CNAME bound removed, its truncation retry removed, and its cache never expiring;
- an ephemeral port in use chosen again, and a connection always leaving by the first interface.

## Part D — `std::net`

**Detailed 2026-12-12**, on `main` at #498's merge (`b07ffe41`). `std::net` over Part C's
protocol, with a loopback interface and a name server the machine names. **The maintainer's calls:
a socket two threads share is handed over on a doorbell; loopback is built in Part D; a netstack
setting names DNS servers, which the test image points at the gate's.**

### Where D starts

Measured on `main` at `b07ffe41`:
- **`net` takes `std`'s catch-all**, `unsupported`, and `std-process` checks that it does
  (`ports/std-process/src/main.rs`, a connect to `127.0.0.1:1`).
- **`std`'s `sys::net` is about sixty functions**: `TcpStream`, `TcpListener`, `UdpSocket` and
  `lookup_host` (`connection/unsupported.rs` in the pinned toolchain's source). Motor OS's, a
  userspace stack under a Rust OS, is the nearest kin, though over descriptors.
- **`std` stands on six of our crates** (`CRATES` in `tools/xtask/src/toolchain.rs`, the manifest
  in `0002-std-stands-on-nitrox-crates.diff`). `libnet` needs nothing outside them, but has no
  `rustc-dep-of-std` feature. Our `std` holds the program's namespace in `pal/nitrox/start.rs`'s
  `ROOT`.
- **`libnet`'s `Socket` is one channel and `&mut self`**: one waiter at a time, a request a deadline
  cut short held a slot each with its reply (#498). `std`'s sockets are `Sync`, and `&TcpStream` is
  `Read` and `Write`.
- **No loopback, and `127/8` leaves by the default route**: `path::host` refuses unspecified,
  broadcast and multicast addresses but not loopback, and smoltcp counts `127.0.0.1` unicast. A
  connect to it today goes to the gateway, which RFC 1122 forbids.
- **smoltcp has a loopback device** (`phy::Loopback`, under `alloc`, which netstack builds), and
  its own example runs TCP over `127.0.0.1/8` on an Ethernet-medium loopback.
- **A listener listens on every interface**, and its port is 1 to 65,535: `tcp-listen/0` is
  refused. `udp` already takes a port the server picks.
- **netstack reads no file**; the lease's DNS servers are the only ones. `libinittoml::toml_lite`
  reads TOML. `test-qemu`'s lease names QEMU's DNS, `10.0.2.3`, which forwards to the host's own
  resolver, so no gate can look a name up through the lease hermetically: boot-probe asks the
  gate's server through `dns-via`.

### D.1 Loopback, a listener's address, and a name server named

- **A loopback interface**: a smoltcp interface at `127.0.0.1/8` over a device that hands each frame
  it sends back as received, as smoltcp's own example runs it, polled each pass beside the NICs:
  no node, no DHCP and no wait handle, its deadline in the loop's.
  - **The sockets' fifth interface**: `route::choose` gives it `127/8` and nothing else, and a NIC
    never sends to `127/8`, by its subnet or a default route.
  - A ping to `127.0.0.1` is answered by the interface.
  - Not a row of `interfaces.tsm`, a NIC's table.
  - **A NIC's own address is not looped back**: a connection to `10.0.2.15` from the machine itself
    leaves by its NIC, which no peer answers for it. Noted, not built.
- **A listener on one address**: `tcp-listen/<address>:<port>` and `udp-bind/<address>:<port>`
  listen on the interface holding the address alone, `127.0.0.1` on loopback alone, so a server
  bound there is not reached from the network; `tcp-listen/<port>` stays every interface. An
  address no interface holds is `NotFound`, `UNREACHABLE`.
- **Port 0**: `tcp-listen/0` and `tcp-listen/<address>:0`, and `udp-bind/<address>:0`, take a port
  the server picks, as `udp` does, said in the outcome.
- **Listening on loopback is listening**, the `net-listen` grant's: a loopback port is shared by
  every session, so a session's endpoint refuses `tcp-listen` and `udp-bind` at any address. A
  session connects to loopback as to anything.
- **Name servers named**: `/system/network.toml`'s `dns`, a list of `address` or `address:port`,
  asked before every lease's, in order, as one more server each. Read at the server's start; no
  file is none, and a malformed one is said and ignored. A release image stages none. Its format
  is a spec of its own, `network-toml-schema.md`. <!-- check-docs: allow-missing -->
- **Host tests**: a connection, a listener and a datagram over loopback; `127/8` never framed on a
  NIC; a listener on one address reached there and not on another interface; port 0; the setting
  parsed and its servers asked first.

### D.2 `libnet` for `std`

- **The seventh crate `std` stands on**: a `rustc-dep-of-std` feature, `CRATES`, and the patch's
  manifest.
- **A wait a doorbell ends**: a request waits on its channel and, given one, a second handle, and a
  ring ends the wait as a deadline does, the request still held and its reply kept for it.
- **A held `Write` asked again only by bytes beginning with its own**, its count of those. Other
  bytes are refused, as no count could say what was sent; `std` reaches this only after a write
  timed out.
- **`peek`**: bytes or a datagram kept, not taken, read again by the next read.
- **A socket's addresses kept** from its outcome or its `Accept`, so `local_addr` and `peer_addr`
  ask nothing.
- **Host tests**, on the mock channel: a ring ends a wait with the request held, and a reply that
  came meanwhile is kept; a write asked again by other bytes refused; a peek read again.

### D.3 `std::net`

`sys/net/connection/nitrox.rs`, a patch of its own putting `nitrox` in `connection`'s arms, and
the `net` row of `toolchain.md`'s table.
- **The stack**: `/dev/net` if the program's namespace binds it, else `/svc/net`, found once.
- **`TcpStream`**: `connect`, each address in turn; `connect_timeout`; read and write timeouts, a
  timed-out wait `TimedOut`; `set_nonblocking`, a wait that ends at once, `WouldBlock`; `peek`;
  `local_addr` and `peer_addr`; `shutdown`, `Write` the protocol's and `Read` the program's own,
  its reads then empty; `try_clone`, Part C's `Clone`; `set_nodelay` and `nodelay`. `linger`,
  `ttl` and `keepalive` are `Unsupported`, and `take_error` is `None`.
- **`TcpListener`**: `bind` on an address and a port, `0` included; `accept`; `try_clone`;
  `set_nonblocking`. `ttl` and `only_v6` are `Unsupported`.
- **`UdpSocket`**: `bind`, `0.0.0.0:0` the protocol's `udp` and any other `udp-bind/…`;
  `send_to`, `recv_from` and `peek_from`; `connect`, whose peer `std` keeps, `send` a `SendTo` to it
  and `recv` dropping datagrams from any other; timeouts and nonblocking. Broadcast, multicast and
  `ttl` are `Unsupported`, but for setting broadcast off.
- **`lookup_host`**: `libnet::lookup`'s addresses with the port.
- **IPv6 is `Unsupported`** throughout, and `hostname` stays `std`'s catch-all.
- **Errors by their server codes**: `REFUSED` `ConnectionRefused`, `RESET` `ConnectionReset`,
  `UNREACHABLE` `HostUnreachable` (`AddrNotAvailable` on a bind), `ADDR_IN_USE` `AddrInUse`,
  `TOO_MANY` `ResourceBusy`, `SHUT_DOWN` `BrokenPipe`; a listen a session's endpoint refuses,
  `PermissionDenied`; a name with no address, `NotFound`; the rest by their `KError`, as Phase 7's.
- **A socket two threads share is handed over on a doorbell**, a channel pair of the program's own:
  - two readers take turns, and two writers;
  - a reader and a writer share the socket: the thread holding it waits on its channel and the
    doorbell, and a thread that wants it rings, takes it, and gives it back. The holder's request
    stays held at netstack, and `libnet` keeps its reply if it comes meanwhile;
  - so a read waiting with no timeout never holds a write back. No netstack channel is spent, and
    nothing polls.
- **`std-process`** checks `net` no more: `std-net` does.

### The gate

- **`std-net`**, a test port boot-probe runs from `std_io.rs` in `test-qemu`, every line matched and
  its `0` required:
  - looks `gate.nitrox.test` up, `10.0.2.99`, through the test image's `network.toml` naming
    xtask's server, and a name it has not, `NotFound`;
  - connects to xtask's echo server at `10.0.2.2:47007`, writes, reads back, shuts its write down
    and reads the echo's end; a read with a timeout and none due, `TimedOut`; nonblocking,
    `WouldBlock`;
  - connects to `10.0.2.2:47009`, `ConnectionRefused`;
  - binds `127.0.0.1:0`, connects to its port from a thread, accepts, and a line crosses each way,
    each end's addresses checked;
  - **two threads on one stream**: one reading with no timeout, the other writing what its loopback
    peer waits for before it answers the read;
  - `try_clone`'s stream reads what the first's peer writes;
  - UDP over loopback: two sockets on port 0, `send_to` and `recv_from`, `peek_from`, and a
    connected pair's `send` and `recv`, a third socket's datagram dropped;
  - `set_nodelay`, read back; an IPv6 address, `Unsupported`.
- **boot-probe**, on netstack's endpoint: a connection over loopback; `127.0.0.1` pinged;
  `dns/gate.nitrox.test.tsm` through the configured server, not `dns-via`.
- **The test image stages `/system/network.toml`**, on `check-images`' allow-list.

Each check is controlled against its mutation:
- the handover gone, a lock alone: the two-thread check waits for good;
- `127/8` given to the default route; a listener on `127.0.0.1` listening everywhere;
- port 0 refused; the configured servers asked after the lease's;
- a held write asked again by other bytes; a peek taking what it read;
- a timed-out read answered `WouldBlock`, and a connected UDP socket's stray kept.

## Part E — HTTPS

**Detailed 2026-12-13**, on `main` at #500's merge (`8fcd68b1`). A program of our own, `fetch`,
fetching over HTTPS: `ureq` 3 over `std::net`, rustls 0.23 with graviola's provider, and Mozilla's
roots. **The maintainer's calls: `getrandom` vendored with an arm of ours, over a call our `std`
gains; a port of our own, not a published program; added authorities projected from the store's
packages; `ureq` vendored, so a body cut short is an error; `openssl s_server` the gate's server.**

### Where E starts

Measured on `main` at `8fcd68b1`, with a throwaway client built for our target: `ureq` 3.6.0 with
`rustls-no-provider`, rustls 0.23.49 with `std` and `tls12`, and `rustls-graviola` 0.4.6.
- **`getrandom` 0.4.4 does not build**, and graviola draws its bytes through it: a
  `compile_error!` for an OS it does not know, unless a `--cfg getrandom_backend` names one of its
  own. With its custom backend, everything else builds as published.
- **22 crates from crates.io**, all permissive and pure Rust:
  - **No native code.** graviola's assembly is `asm!` in `.rs` files, and three build scripts
    (`getrandom`'s, `httparse`'s and rustls's) only read the compiler's configuration.
  - **The lockfile names 41**: ring, `cc`, `libc` and the Windows crates are optional or for
    other systems, and none is built.
  - **The licences**: MIT or Apache-2.0, ISC (`rustls-webpki`, `untrusted`), BSD-3-Clause
    (`subtle`), Apache-2.0 or ISC or MIT-0 (graviola, `rustls-graviola`) and CDLA-Permissive-2.0
    (Mozilla's roots). `itoa`, `log` and `cfg-if` are staged already.
- **Its size, against the 4,190,208 bytes a spawn takes**:
  - 3,874,928 at the ports' `release`, opt-level 3 with symbols kept;
  - 3,364,296 with LTO, stripped;
  - 2,205,120 at opt-level `"s"` with LTO, stripped, and Mozilla's roots as certificates.
  graviola's work is in its assembly, which the level does not touch.
- **`ureq` builds rustls's configuration itself**, and trusts Mozilla's roots or a list of
  certificates, never both. `RootCerts::WebPki` panics unless `rustls-webpki-roots` is on. To
  trust Mozilla's and one more authority, the list must be `webpki-root-certs`, the same set as
  certificates, with that authority added.
- **On the host, that client fetches a page from `openssl s_server -WWW`**, which was forced to
  TLS 1.3 and then to TLS 1.2. It trusts a test authority the `openssl` command line made, and
  without it is refused `UnknownIssuer`. s_server answers HTTP/1.0, the body ended by the close,
  and it is read whole.
- **graviola asserts its CPU features at its first use**, by `is_x86_feature_detected!`, which
  reads CPUID and `XCR0` on any OS. They are AES, PCLMULQDQ, BMI1, ADX, AVX and AVX2, and its
  P-256 code runs BMI2's `mulx` without asking. The kernel enables AVX state by `XSAVE`, and its
  `cpu:` line names `xsave` and `avx` alone. Every CPU in sight has all seven: CI's AMD EPYC 9V74
  (Zen 4, under `-cpu host`), this machine's i7-10875H, TCG's `-cpu max`, and the laptop's
  i5-7200U.
- **What TLS and `ureq` stand on is there**:
  - `/dev/entropy` in every namespace;
  - `SystemTime` from the wall clock, which QEMU's clock gives as the host's UTC;
  - Part D's `std::net`: `connect_timeout`, read and write timeouts, `set_nodelay` and
    `shutdown`, and a thread for a timed lookup.
- **xtask serves no TLS**: an echo server, a DNS server, a closed port and a forwarded one
  (`net_peers.rs`). CI's ubuntu-24.04 has OpenSSL 3.0.13, as this machine does.
- **The ports' lockfile names no crate from crates.io**, and the image's licence check reads
  `userspace/Cargo.lock` and what `rg` links.
- **Found by the detail's review**, each run:
  - **`std::fs` cannot open `/dev/entropy`**: `File::open` takes a device node to `Unsupported`.
    `std`'s own random bytes read it through `libos::entropy::Source`, which waits while the
    generator is unseeded and reads again where the kernel has no place for a waiter.
  - **`ureq` takes a body with no length, cut short, as whole**: a reset, an abort, or a TLS close
    with no `close_notify` ends it (`run.rs`), and the client ends `0`; with a `Content-Length`
    the same cut is refused. Run over TLS against a server closing mid-page.
  - **An authorities file's other blocks pass without a word**: the PEM parse skips a key block,
    and `ureq` drops a certificate it cannot parse, the rest trusted.
  - **No session sees `/system`'s files** but `/system/fonts` and `/system/manual` (`libsession`),
    and a subtree of the root's filesystem bound there would be written by every session.
  - **`s_server` that cannot bind its port ends `0`**, so its status says nothing; run with a
    server from an earlier run still holding the port.
  - **`s_server -WWW` ends its answer with `close_notify`**, over TLS 1.3 and 1.2, so a client
    refusing a close without one still reads its pages; a server closing with none, the control,
    is told apart.
  - **rustls says a name refused** as `certificate not valid for name "127.0.0.1"`, so the reason
    can be matched.

### E.1 TLS, and `getrandom`

- **`getrandom` 0.4.4, vendored**: at `third_party/getrandom/` as crates.io published it, its
  SHA-256 checked, our change a commit of its own, listed as smoltcp's are in
  `third_party/smoltcp/PATCHES.md`.
  - **The change**: an arm for `target_os = "nitrox"` that fills from
    `std::os::nitrox::random::fill` (below). The crate is otherwise `no_std`; the arm alone names
    `std`. A refusal is an error `getrandom` carries, never zeros.
  - **The changed file says it was changed**, as Apache-2.0 §4(b) asks.
  - **`[patch.crates-io]` in `ports/Cargo.toml` points at it**, so every port gets it with no
    build flag.
- **`std::os::nitrox::random::fill(&mut [u8]) -> io::Result<()>`**, new in our `std`, a patch of its
  own and a row of `toolchain.md`'s table, marked stable as every `std::os::<os>` module is.
  - **It reads the generator as `std`'s own random bytes do**, through `libos::entropy::Source`:
    waiting while the generator is unseeded, 256 bytes a read, and reading again when the kernel
    has no place for a waiter.
  - **`std::fs` cannot read `/dev/entropy`**, and reading it there would not be enough: `File::open`
    takes a device node to `Unsupported`, and a read the generator answers with nothing while
    unseeded would be an end of file to `read_exact`.
  - A namespace with no generator is `NotFound`, said, where `std`'s `HashMap` keys fall back to
    addresses.
- **`std-random` holds the arm**: it gains `getrandom`, through the ports' `[patch]`, and fills
  two 32-byte buffers with `getrandom::fill`, printing both. boot-probe requires them to differ from
  each other and from the other run's, and neither to be all zeros. A handshake cannot hold it: a
  zero X25519 secret clamps to a valid scalar, and the peer agrees.
- **rustls 0.23.49** with `std` and `tls12` and no default features, **`rustls-graviola` 0.4.6**
  and **`webpki-root-certs` 1.0.12**, pinned. Their licences go in `assets/licenses/`, 19 crates new
  there.
- **A CPU without graviola's features is told so**: `fetch` checks seven before any TLS and names
  those missing, rather than meet graviola's panic or an invalid opcode. They are the six graviola
  asserts (AES, PCLMULQDQ, BMI1, ADX, AVX and AVX2) and BMI2, whose `mulx` its P-256 code runs
  without asking. `rustls-rustcrypto`, the fallback the call names, is a pre-release (0.1.0-pre.0)
  and stays unbuilt.

### E.2 `fetch`

`ports/fetch`, a member of the ports workspace, on `ureq` with `rustls-no-provider`, blocking,
over `std::net`. reqwest and hyper need mio, which knows no Nitrox.
- **`fetch [-o <file>] <url>`**: a `GET`, the body written to stdout as bytes, or to the file.
  - **Redirects are followed**, at most ten, as `ureq` does.
  - **A status of 400 or more is an error**, said with its code.
  - **The whole fetch is held to 30 seconds.**
  - **A failure is said on stderr by its kind**, and ends `1`: a name with no address, a refused
    connection, a timeout, a body cut short, and a certificate refused, with rustls's reason
    (`UnknownIssuer`, `NotValidForName`, `Expired`).
  - **`-o` writes beside the file and renames over it** once the whole body is in, `std`'s rename
    replacing it. A failed fetch removes what it wrote, and leaves the file as it was.
  - `http://` is fetched too, with no TLS.
- **`ureq` 3.6.0, vendored**, at `third_party/ureq/`, as `getrandom` is: **a body cut short is an
  error.** A body with no length, neither `Content-Length` nor chunked, ends at its connection's
  close; `ureq` took a reset, an abort, and a TLS connection closed with no `close_notify` for that
  close too, so a page cut short ended `0`. With the change, those end such a body as an error, and
  only a clean close, `close_notify` over TLS, ends it. One with a length was already refused short.
- **Its trust**: Mozilla's roots, as `webpki-root-certs`' certificates, and every `.pem` file in
  `/system/tls`.
  - **`/system/tls` is the profile's**: `profile-server` projects it from the packages' `tls/`
    files, read-only, as it does `/system/manual`. Every namespace that binds `/system/manual` binds
    `/system/tls` too, every session's and application's among them. A subtree of the root's
    filesystem would be written by every session (`TODO(mount-write-authority)`), and so would add
    an authority every user trusts.
    [`profiles-and-namespace-projection.md`](../architecture/profiles-and-namespace-projection.md)
    and [`session-and-auth.md`](../architecture/session-and-auth.md) gain it.
  - **A machine's own authority comes in a package.** The test package carries the gate's; a
    release image's packages carry none, so its `/system/tls` is empty.
  - **Each file is read whole before `ureq` sees it**: every PEM block must be a `CERTIFICATE`, and
    every certificate must parse as a trust anchor. A file that does not is said on stderr, named,
    and none of it trusted. The PEM parse alone skips other blocks, and `ureq` drops a certificate
    it cannot parse, each without a word.
  - **Refused `UnknownIssuer` with nothing added**, `fetch` says what it trusted: Mozilla's roots,
    and the authorities `/system/tls` gave, or that this namespace has no `/system/tls`.
  - The format is a spec of its own: PEM `CERTIFICATE` blocks, each an authority.
- **Its profile, `release-small`, in the workspace's manifest**: opt-level `"s"`, LTO, one codegen
  unit, stripped. `cargo xtask ports` builds `fetch` at it, and the other members at `release`.
  Its link is checked as every port's is.
- **The ports workspace carries build configuration of ours now**: the `[patch]`es naming
  `third_party/`'s `getrandom` and `ureq`, and `fetch`'s profile. `ports/Cargo.toml`'s header and
  `toolchain.md`'s *Ports* say so.
- **What it links is held**: `cargo tree -e normal` for our target to a list of crates, as `rg`'s
  is. The image's licence check takes that list, not the ports' lockfile, which names 41.
- **Staged in every image as the store package `fetch-<version>`**, which the system profile names
  beside `ripgrep`, so `/bin/fetch` is in every session, the release image's included.
- **`fetch(1)`**, the manual's page.
- **Host-tested**: `cargo test -p fetch` for the host, in `cargo xtask test`, each test against a
  server it runs itself:
  - the trust list: Mozilla's set and the files', a file holding a key block, one holding a
    certificate block that is no certificate, and one cut off, each refused whole and named;
  - a body with no length cut by a reset, and over TLS by a close with no `close_notify`, each an
    error; the same body ended by a clean close and by `close_notify`, whole; a body with a length,
    and a chunked one, cut short, each an error;
  - a redirect followed, ten followed and the eleventh refused; a 404 an error with its code;
  - the whole fetch's deadline, a parameter, one second in the test;
  - the CPU check as a function of what a detector says, each of the seven missing named;
  - `-o`: a refused fetch leaves an existing file as it was, and a whole one replaces it;
  - the arguments.

### E.3 The gate

**As built (2026-12-13)**, three differences from what follows:
- **The root binds no `/system/tls`**, so boot-probe, which runs a program in a copy of the root,
  is handed the profile server's endpoint by a new declaration key, `profile`, and `netstack`'s
  route by `routes` (the maintainer's call). It runs `fetch` in a copy of the root with
  `/system/tls` bound as a session binds it, so `-o` has `/system` to write in, and once in a
  namespace `libsession` builds. `init` binds only what booting needs.
- **The certificates are valid from when they are made**: OpenSSL 3.0's `x509` takes no start date.
- **The page's length and hash are held to the served file's** by `test-qemu`, from a line
  boot-probe prints, so its expected answer is the file and not a second rule.
- **`tls12` off is controlled by the versions `ureq` offers cut to TLS 1.3**: `rustls-graviola` and
  `ureq` turn rustls's `tls12` on themselves, so taking it off `fetch`'s manifest changed nothing.

- **The certificates are made by the test image's build**, which stages the authority, so the
  image has it before `test-qemu` starts the peers:
  - a P-256 test authority, leaves for `https.nitrox.test` it signs, and a second authority no
    image trusts, with a leaf of its own, by the `openssl` command line;
  - **made whole**: in a directory beside the last set, renamed in, a stamp written last, as
    `cargo xtask toolchain` makes its assembly; a set with no stamp is made again;
  - **checked as a set at each use**: each leaf verified against its authority, and none within a
    month of its end, or the set is made again;
  - valid from a day before they are made, for ten years;
  - in `tools/build-cache/tls/`. A test image's build without `openssl` is said so; a release
    image's needs none.
- **The test package carries the authority** as `tls/nitrox-test.pem`, so a test image's
  `/system/tls` holds it, and `check-images` allows it as every file of the test package.
- **xtask's TLS peers**, beside `net_peers.rs`'s and alive while `test-qemu` runs: three
  `openssl s_server -WWW` on the host's loopback, each serving one page from a directory of the
  build cache:
  - port 47443 at TLS 1.3 alone;
  - port 47444 at TLS 1.2 alone;
  - port 47445 with the leaf the second authority signed.
  - **Each port refused if taken before its server starts**, as the echo server's is: `s_server`
    that cannot bind ends `0`, so neither its start nor its status says so, and a server left by a
    killed run would answer in its place.
  - **Each server answering before the boot**: a connection taken, its process still running. One
    that ended is said with its stderr. They are killed and waited for when the run ends.
  - A host without `openssl` is said so, as one without QEMU is.
  - **xtask's DNS server answers `https.nitrox.test`** with `10.0.2.2`.
- **The page is 64 KiB of numbered lines**, so it crosses several TLS records. xtask writes it and
  boot-probe holds it to the same rule, every line in order.
- **boot-probe runs `fetch`** from `std_io.rs`, in `test-qemu`, as it runs `std-net`:
  - from 47443, over TLS 1.3, the page matched whole and its `0` required;
  - from 47444, over TLS 1.2, the same, written with `-o` to a file it reads back;
  - from 47444 again with `-o` over that file, against `https://10.0.2.2:47444/`: refused `not valid
    for name`, its reason matched, and the file as it was;
  - from 47445, refused `UnknownIssuer`, its reason matched;
  - **once more in a namespace `libsession::build_namespace` makes**, as a session's is, from
    47443: the page, so a session's `/system/tls` holds the test package's authority.
- **The release image carries `fetch`** and no authority of ours: no gate fetches from it, and F.4
  fetches a public page from it on the laptop.

Each check is controlled against its mutation:
- `/system/tls` not read: 47443 refused;
- `/system/tls` not bound in a session's namespace: the session's fetch refused;
- `tls12` off: 47444 refused;
- the files' authorities in place of Mozilla's, not beside them: the host test of the trust list;
- names not checked: the fetch by address taken;
- a refusal for another reason, the port closed: the reason not matched;
- `getrandom`'s arm filling zeros, or the same bytes each run: `std-random`'s buffers;
- `ureq`'s change reverted: the host tests of a cut body;
- a failed `-o` writing in place: the file changed;
- the body not read to its close: the page short.

## Part F — The laptop's Realtek

**Detailed 2026-12-13**, on `main` at #503's merge (`13879b5a`). The maintainer's calls:
- **A clean room.** An agent read the two drivers and wrote the chip's description; the driver is
  written from it alone. Nitrox is MIT, Linux's `r8169` GPL-2.0-only, FreeBSD's `re(4)` Bill Paul's
  BSD-4-Clause, whose advertising clause a derived driver would carry.
- **FreeBSD's bring-up only**, the shortest the description gives. If the laptop shows a fault,
  the next build adds Linux's next step, and the maintainer writes a stick for each attempt. No
  alternative waits behind a switch, untested.

No kernel ABI changes: a Tier 1 driver behind the `Net` node Part A built.

### F.1 The chip, read

**Done 2026-12-13**, by the maintainer, under FreeBSD on the laptop: `pciconf -lv` and the boot
log, then `pciconf -lc`.
- **`10ec:8168` rev `0x12`** at `pci0:2:0:1`, subsystem `1025:1191`, Acer's: the RTL8411B, as
  planned. FreeBSD's `Chip rev. 0x5c800000` is Linux's XID `5c8`.
- **An MSI capability at `0x50`**, one message, 64-bit, beside MSI-X. The kernel's MSI serves it.
  FreeBSD took MSI-X there, so no driver has yet run this chip on plain MSI.
- FreeBSD turns ASPM off on it, as F.3 does.

### F.2 The chip, described

**[`docs/reference/rtl8411b.md`](../reference/rtl8411b.md)**, the clean room's output, about 1,500
lines:
- registers, the indirect windows, descriptors, both drivers' bring-ups and stops, interrupts,
  ASPM and errata;
- every fact cited to the file and function it came from, each step one driver lacks marked, and
  their disagreements tabled;
- written from Linux v6.12 and FreeBSD `main`.

**It leaves out Linux's 111-word program for the MAC's microcontroller**: code, from a GPL file.
Linux loads it against a receive unit confused after the PHY powers down; FreeBSD runs this revision
without it. So the driver goes without it, and never powers the PHY down. A fact the driver needs
and the description lacks is asked of the same process, never read from the drivers. Its open
questions (§ 13 and § 14) are F.3's to choose between or F.4's to answer, and an answer the
laptop gives is written back into it.

### F.3 The driver

**`kernel/src/drivers/rtl8168/`**, Tier 1, shaped as the e1000's: a `Net` node through
`drivers::net`, its rings behind `Rx` and `Tx`.
- **Matched by `10ec:8168` and the revision in `0x40`**: XID `0x5c8` alone, read under Linux's
  table mask, `0x7cf00000`, as `0x5c800000`. FreeBSD's `0x7cc00000` would also claim `5c9` to
  `5cb`, which nothing describes. Every other chip of the family is declined, saying its XID: the
  device ID names the whole family, and only this one is described. One NIC.
- **No access reaches function 0**, the card reader, `10ec:5287`: it is never matched, and its
  config space and registers are never touched. Only function 1's own registers are written, its
  PCIe Link Control and Device Control among them. PCIe may tie a multi-function device's ASPM
  across its functions (§ 13, item 13); FreeBSD clears only its own function's, as this does.
- **Attach: every step that can fail, first**, in FreeBSD's attach order (§ 5.2, A1 to A12). Nothing
  here gives the chip a ring, turns its receiver on or unmasks it, so a decline leaves it reset and
  quiet:
  1. BAR 2, a memory window of at least `0x100` bytes, mapped, and the config space reached.
  2. The XID read and claimed, or declined.
  3. In function 1's PCIe capability: ASPM L0s and L1 and clock power management cleared in Link
     Control (§ 10); the maximum read request 4096 bytes in Device Control, as FreeBSD sets it with
     jumbo frames off (§ 5.2, I3).
  4. Interrupts masked (`0x3C` = 0), the status cleared (`0x3E` = `0xFFFF`).
  5. **Reset**: `0x37` = `0x10`, waited out for at most 10 ms. One that does not end **declines**,
     saying so.
  6. Unlocked (`0x50` = `0xC0`): Config1 bit 0 set and Config5 bits 7 to 1 cleared (A6); jumbo
     frames off, Config3 bit 2 and Config4 bit 1 cleared (I3). Locked.
  7. The MAC read from `0x00`–`0x05`, declined if all zeros or a group address.
  8. **The PHY woken through the legacy MDIO window** (`0x60`, § 3.6.4), as FreeBSD does (A10):
     - page 0, then register `0x0E` = 0, then clause 22's power-down bit cleared;
     - each access waited out for at most FreeBSD's 2,000 polls of 25 µs;
     - one whose busy flag never clears **declines**, saying the PHY did not answer through the
       window;
     - it is never powered down.
  9. Memory for the rings, the node and the state.
  10. **The interrupt, through `drivers::signal`**, with the mask still 0 and the handler ignoring a
      card not yet published:
      - MSI, where offered: unlocked, Config2 bit 5 set, which FreeBSD calls MSI enable, locked;
      - INTx: the bit cleared, as FreeBSD clears it (A2, § 6.2);
      - a refusal declines.
- **Then published, its node registered, and started** in FreeBSD's init order (§ 5.2, I2 to I19):
  - bus mastering on;
  - the rings armed: 256 descriptors each, 16 bytes, 256-byte aligned, each with a 2 KiB buffer; a
    receive descriptor owned by the chip with size 2,048, end-of-ring on each ring's last;
  - **C+ command `0x0089`, written first**, as FreeBSD says it must be: FreeBSD's `0x00E9` with
    bits 5 and 6 cleared, so no receive checksum and no VLAN stripping;
  - unlocked, the station address written, locked;
  - the ring bases, each high half before its low, receive then transmit;
  - **the receive-data gate cleared** (`0xF0` bit 19), without which nothing is received;
  - transmit config `0x03000700`, `0xEC` = 16, an empty multicast filter, receive config
    `0xFF0A` (our address and broadcasts), interrupt mitigation `0x5100`;
  - **the receiver and transmitter on** (`0x37` = `0x0C`), after their configuration, as FreeBSD
    orders it for this family;
  - **the mask, `0x807F`, with the status cleared** (I14): bits 0 to 6 and 15, FreeBSD's
    `0xC07F` without the timer's bit 14. A bit left set while the mask was 0 would raise no MSI
    when unmasked, so none is left. Then the vector committed;
  - the missed-packet counter (`0x4C`) and the timer interrupt (`0x58`) 0, and the maximum receive
    size (`0xDA`) 2,048 (I15 to I17);
  - **autonegotiation, after the unmask** (I19): 10, 100 and 1000 Mbit/s and pause advertised in
    clause 22, then restarted, so its link change is announced.
- **Where it departs from FreeBSD's path**:
  - receive checksum and VLAN stripping off;
  - no timer moderation of receive, so `0x58` is 0, FreeBSD's value without MSI, and bit 14 is out
    of the mask;
  - Config1's driver-loaded bit left alone, as FreeBSD writes it without the unlock it needs;
  - **rings wherever the allocator puts them**, where FreeBSD keeps them below 4 GiB. The kernel
    has no allocation below 4 GiB, and Linux gives this chip a 64-bit DMA mask (§ 2). The claim
    line says where they are.
- **Left out**, by FreeBSD as well or as offloads and services nothing asks for:
  - the firmware file, which FreeBSD never loads;
  - Linux's probe-time 8168G init, its extended-register, PCIe PHY and microcontroller steps;
  - EEE settings;
  - checksum and segmentation offload, jumbo frames, statistics, wake-on-LAN;
  - FreeBSD's once-a-second re-initialisation on a watchdog, as there is no reset path.
- **Receive**:
  - a frame's length is the descriptor's less its 4-byte CRC;
  - a raw length that leaves less than 14 bytes, or more than 1,518, is dropped and its descriptor
    given back, before any subtraction can underflow;
  - so is a frame marked in error (bit 21), or without both first- and last-segment bits: the chip
    takes no frame across descriptors.
- **Transmit**:
  - a frame a descriptor, with FS, LS and OWN set last;
  - the chip pads short frames itself;
  - **the doorbell is rung again on reclaim while frames are outstanding**, as both drivers ring it
    for a request the chip can lose.
- **Interrupts**, as both drivers take them, masked while handled (§ 6.1):
  - **The ISR** reads status (`0x3E`): all ones, or none of the mask, is no event of ours. It masks
    the chip (`0x3C` = 0), writes the status back to acknowledge it, keeps the causes and queues the
    DPC.
  - **The DPC** reads the PHY status (`0x6C`) on a link change, drains receive and reclaims
    transmit. It reads status again and handles anything set, then unmasks, then reads status once
    more. A bit already set when the mask comes back raises no MSI on this chip (§ 6.1), so if one
    is set it masks again and queues itself.
  - **A system error** (bit 15) is logged once and dropped from the mask: one that recurs would
    otherwise interrupt without end.
- **A watch thread, once a second**:
  - it reads the link again, reclaims transmit and rings the doorbell;
  - **it reads the status, and queues the DPC for any bit the mask holds that no interrupt
    announced**;
  - both drivers say a completion or a doorbell can be lost on PCIe parts, and FreeBSD polls as
    often;
  - two counts are kept and each said once: **no interrupt taken at all**, which is MSI not firing,
    and **work found between interrupts**, which is an interrupt lost.
- **Its lines**:
  - the claim, with the rings' addresses
    (`rtl8168: 02:00.1 RTL8411B, XID 5c8, <MAC>, rings at <rx> and <tx>, link down`);
  - the interrupt's (`rtl8168: irq via MSI …`);
  - each decline's reason, and each link change.

  So the laptop's screen and `log --kernel` show how far it got.
- **Never stopped**, as the e1000 is not: its rings stay the device's.
- **Its deferrals**, the microcontroller program, the offloads and a reset path, enter
  `deferred-decisions.md` with the driver, beside the `TODO` markers `check-deferrals` pairs them
  with.
- **Tests, on the host**, as no gate can boot the chip:
  - the XID's decode: the claimed one; its neighbours (the 8168G, the 8411, the 8168H); each of
    bits 20 to 23 and 26 to 30 flipped alone, declined; the gap bits 24 and 25 and bit 31, ignored;
  - the PHY status's decode, and the MDIO window's command words;
  - the rings over the descriptor format:
    - a wrap at the end-of-ring bit;
    - raw lengths 3, 17, 18, 1,522 and 1,523, the first two and the last dropped;
    - an error frame and a fragment dropped and given back;
    - a full transmit ring, and the doorbell rung again while frames are outstanding;
  - **the bring-up as a script**, over a register trait the driver writes through and a fake
    records:
    - **each step that can fail, failing in turn**: the reset, the MDIO window, the memory and the
      interrupt. On each, no ring base, no `0x37` = `0x0C` and no mask is written;
    - guarded writes only between unlock and lock;
    - Config2 bit 5 set on MSI and cleared on INTx;
    - the gate cleared before the receiver and transmitter go on, and they after their
      configuration;
    - the status cleared with the unmask, and autonegotiation after it;
  - **the interrupt path over the same fake**:
    - the ISR masking and acknowledging;
    - a bit raised between the acknowledgement and the unmask, which has the DPC queue itself
      again;
    - a system error dropped from the mask;
    - the watch queueing the DPC for a bit no interrupt announced.

**F.3 built 2026-12-13** ([`drivers-and-irps.md`](../architecture/drivers-and-irps.md) § *A NIC*),
host-tested; the laptop ran it on 2026-12-14 (F.4). Where it departs, or what it needed:
- **`Mmio` reaches a byte and a halfword**, each at its own width, naturally aligned: the chip's
  registers are 8, 16 and 32 bits, and a dword written over the 16-bit mask would write the status
  beside it.
- **`pci` gains two helpers**: link power saving off in Link Control, and the largest read request
  in Device Control. Each writes its control with the write-1-to-clear status half zeroed, as
  `command` is written.
- **`drivers::signal::install` takes `Option<&Config>`**, so a driver keeps its config space while
  the interrupt is installed.
- **Bring-up runs over two traits**:
  - a `Chip`, the registers and a wait, whose fake records every write;
  - a `Host`, the rings' memory, the interrupt and the card, whose fake refuses each in turn.
- **The watch queues the DPC** for everything once a second, rather than draining itself, so the
  DPC stays the one that touches the rings and the mask. **It also takes back a busy DPC** (the
  review): one the status keeps busy through its four rounds leaves the chip masked and wakes the
  watch, as a DPC that queued itself would run again in the same drain and hold the CPU.
- **The claim line also says whether autonegotiation started.**

### F.4 On the laptop

The maintainer boots the live stick with a cable in. No gate can hold this.
- The boot log shows the claim, MSI, and the link up.
- The session's `net` shows a lease on it.
- `fetch example.com` writes the page.

**Done 2026-12-14, on the first stick**, built from F.3's commit, as the maintainer reported it:
- the hardware report's `02:00.1` claimed by `rtl8168` over MSI;
- the driver's lines, the claim, `irq via MSI` and the link up;
- a lease in `net`, and `lookup www.google.com` answered;
- `fetch -o google.html www.google.com` fetched the page.

None of the next steps below was needed. What the run answered is written back into
[`rtl8411b.md`](../reference/rtl8411b.md).

**If a step fails, the log says which, and that picks the next build's step**, each from the
description:

| The log says | The next build tries |
|---|---|
| it did not come out of reset | Linux's probe-time 8168G init before it: out-of-band mode left, the link-list waits (§ 5.1, step P9) |
| the PHY did not answer through the MDIO window | the PHY OCP window Linux uses for this family (§ 3.6.3) |
| no interrupt taken | MSI without Config2 bit 5, as Linux reads the bit (§ 6.2); then INTx |
| the link never comes up | the PHY's standard soft reset, as Linux makes one at each start (§ 7.2) |
| the link is up, and nothing is received or sent | in order, one build each: the rings below 4 GiB, if the claim line put one above; Linux's probe-time init (P9); Linux's order, the receiver and transmitter on before their configuration; the PCIe PHY table (§ 9.2); the 8168G common start's extended-register values (§ 9.1) |

## Part G — Miri at the phase's end

As Phase 7's Part H: the kernel and the job's targets the phase changed, under both models,
triaged.

**Run 2026-12-14, at `84ff063e`**, #505's merge: the kernel and all thirty-four of the job's
userspace targets under Stacked Borrows through `cargo xtask miri`, side by side, the kernel in 104
minutes and the thirty-four in 113; and beside them the whole kernel under Tree Borrows, in 181.
The phase added no `unsafe` a userspace test reaches, so no userspace target ran under Tree Borrows.
- **The targets the phase changed**, measured from #488's merge, `953b9760`: the kernel and
  fourteen of the job's userspace targets, `libkern`, `libos`, `librsproto`, `libsession`,
  `service-mgr`, `device-mgr`, `view-broker`, `profile-server`, `tty-server`, `input-server`,
  `desktop-shell`, `desktop-session-mgr`, `coreutils` and `nxsh`, each in code.
- **No undefined behaviour in either model.** 3,736 tests pass, the kernel's 1,469 and userspace's
  2,267. 24 are ignored with their reasons, as at Phase 7's end: none was added in the phase.
- **One test's own fault, fixed.** `memory_object`'s "an object on a frame freed dirty reads zero"
  frees a dirty frame, then makes objects, 64 at most, until one takes that frame. Under Miri a
  frame is a host allocation, zeroed, and a freed address comes back only when Miri chooses to
  reuse it. The test failed CI's nightly kernel job on 2026-12-10, at `781b2088`, "no object took
  the frame just freed": the job's one failure in the phase, of eleven runs, two of them cancelled
  by a later push. With Miri's address reuse off it fails so every time; with reuse always on it
  passes, reading zeros the host wrote. It is now ignored under Miri, with that reason, and
  `cargo xtask test` still runs it on the buddy.
- **The kernel's integer-to-pointer casts are at 41 sites, as at Phase 7's end**, the same 41 in
  both models. One line of them is the phase's: `Mmio`'s, the same cast made generic over a
  register's width. The phase's other casts carry a NIC's slot as its backend's and its DPC's
  context, never followed, and no host test reaches them, as a test's card is given none. `libos`'s
  seven are all older than the phase.
- **The phase's `unsafe` that a host test reaches ran under both models**: `Mmio`'s reads and
  writes at a byte's and a halfword's width, under the Realtek driver's 30 tests over a window of
  plain memory; their rings' release; and `KBox::try_new_with`'s write. The rest is the target's:
  each NIC driver's map of its register window, and five programs' entry points, which the job's
  `--lib` does not build.
- **Not run**, as the job leaves them out: `netstack` and `libnet`, which have no `unsafe`, smoltcp,
  vendored, denying its own; `fetch`, whose TLS runs graviola's assembly; the other ports and our
  `std` patch, which build for the target alone; and `test-harness`, a boot's.

Part G's condition is met: what Miri reports at the phase's end is triaged.

### Deferred, with triggers

- **virtio-net**: a measured need for throughput under QEMU, or a second virtio device.
- **Our own TCP engine**: Phase 9 measuring a limit smoltcp sets, a defect we cannot patch, or the
  patch set outgrowing the crate. smoltcp, as of 0.14.0, does not retransmit by received SACK
  blocks, has no silly-window avoidance, no listen backlog and fixed buffers, and holds TIME-WAIT
  10 s.
- **MSI-X**: still no consumer, as the e1000e takes MSI, and the laptop's Realtek offers MSI too.
- **The RTL8411B's microcontroller program**, which the clean room leaves out: receive failing on the
  laptop after a link change or a power state the PHY went through. It comes back to the maintainer,
  as no clean source of its words is known.
- **The Realtek's offloads and a reset path**: a measured need for throughput, or a stall or system
  error on the laptop.
- **A NIC's own address looped back** (Part D): a program that must reach its machine by the
  address its NIC was leased, as `127/8` is reached.

### Definition of Done

- **An HTTPS fetch from a userspace program on real hardware, over the laptop's own Ethernet**
  (F.4). Done 2026-12-14.
- **The same fetch in a gate**, against a server on the host, so CI holds everything but the
  laptop's driver (E.3).
- **`std::net`** holds its test program's checks in a gate (D).
- **Miri at the phase's end** triaged.

### Checked 2026-12-14

On `phase-8/g-miri`, whose code is `main`'s at #505's merge (`84ff063e`) but for one test ignored
under Miri, each item by what holds it, the gates under KVM: all met.
- **The laptop's HTTPS fetch**: met 2026-12-14, by the maintainer's hand (F.4). No gate can hold it.
- **The same fetch in a gate**: met. In `test-qemu`, boot-probe's `fetch` takes the 64 KiB page
  over TLS 1.3 and 1.2, with `-o`, with `-O` and no scheme, and from a namespace built as a
  session's is; is refused a certificate naming no address and an authority no image trusts; and
  gives up at `--timeout` on a server that never answers and a connection never made. xtask holds
  the page's length and hash to the served file's.
- **`std::net`**: met. In `test-qemu`, boot-probe runs `std-net` to its `0`, every line matched:
  names, the host's echo server, a refusal, loopback listeners and a stream shared by threads, and
  datagrams; and with no stack in its namespace, each socket saying so.
- **Miri**: triaged, Part G above.

### What Phase 8 does not do

Wireless (the target machine's Wi-Fi is a separate driver and a separate supplicant project),
IPv6 beyond what the stack gives for free, a firewall, NAT, HTTP/2, virtio-net, or a TCP engine of
our own.
