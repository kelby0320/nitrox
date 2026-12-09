# Nitrox Implementation Plan — Phase 8 — Networking

Part of the [Nitrox Implementation Plan index](implementation-plan.md), which holds the
current status, the full phase list, and the cross-cutting workstreams. This phase is
**planned, not built** — nothing below describes current behaviour.

**Status: agreed 2026-08-25; detailed 2026-12-08, on `main` at #487's merge (`0d6b6fe0`): seven
parts, A–G, a PR each; Part A detailed 2026-12-08, A.1 built 2026-12-08, A.2 to A.4 built
2026-12-09 — Part A built.**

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
   - **Patched here, as ripgrep's `ignore` is.** Its upstream closes a PR with LLM-written content
     (its PR template, 2026-11-13), so our fixes stay ours. The first are the three defects of its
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
   - **It needs CPU features**: AES, SSSE3, AVX, AVX2, ADX, BMI2 and PCLMULQDQ on x86_64, which
     the laptop's i5-7200U has; AES, SHA2, PMULL and NEON on aarch64.
   - **`rustls-rustcrypto`** is plain Rust, "not for production" by its README: the fallback a
     program may choose where a CPU lacks them, as rustls takes its provider at run time.
   - **TLS 1.2 stays on**: about one site in eighteen of the busiest million offers nothing newer.
5. **The roots are `webpki-roots`**, compiled in, under CDLA-Permissive-2.0: an update is a
   rebuild, as every other part of an image's is. curl's `cacert.pem` is MPL-2.0.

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

- **B.1 smoltcp 0.14.0**, fetched from crates.io and patched as ripgrep's `ignore` is, by a diff
  kept here. #1266's three defects come first, each with a host test that fails without its fix.
- **B.2 The server**: a userspace resource server, supervised by `service-mgr`, holding the `Net`
  node. Its loop waits on its held read, its clients' channels, and a timer at smoltcp's
  `poll_at`. IPv4, ARP and ICMP echo.
- **B.3 DHCP in the server**, by smoltcp's DHCPv4 client: an address, a gateway and DNS servers,
  readable in the namespace. The old plan's separate client would have needed raw sockets and a
  broadcast from no address.
- **Gate**: the server takes a lease from QEMU's DHCP, and its address and gateway are read back.

## Part C — Sockets as capabilities

**The architectural question of this phase.** A socket is a capability obtained from a server,
not a number in a per-process table.
- **C.1 The protocol**, a spec of its own on `librsproto`. It says:
  - what a TCP connection, a listening socket, a connection it accepted, and a UDP endpoint each
    are as namespace objects, where each is reached, and which rights each carries;
  - how bytes flow: a window the server keeps, so a slow reader holds its sender back;
  - shutdown, close, and errors. No smoltcp type is in it.
- **C.2 Names**: DNS by a resolver the server holds. **This sub-part decides** between smoltcp's
  client, which holds one server and one answer by default and has no TCP fallback, and our own
  over a UDP socket.
- **C.3 Native clients**: a client library over `libos`, and the commands a person needs to see
  the network: its address, a ping, a lookup, each with its manual page.
- **Gate**: boot-probe connects to a server xtask runs on the host and exchanges bytes both ways,
  accepts a connection the host makes, and resolves a name.

## Part D — `std::net`

- **`net` joins our `std`**: `TcpStream`, `TcpListener`, `UdpSocket` and `lookup_host` over Part
  C's protocol, with timeouts and `shutdown`. What Part C has no answer for is `Unsupported`.
- **Gate**: a `std` test port, as Phase 7's areas have: it connects, echoes, listens, accepts and
  looks up, each line matched, and it fails under its mutation.

## Part E — HTTPS

- **E.1 TLS**: rustls 0.23 (`tls12`, no default features), `rustls-graviola`, `rustls-webpki` and
  `webpki-roots`, with `getrandom`'s custom backend fed by our `std`'s entropy. Their licences are
  staged. The gates' CPUs are checked for graviola's features.
- **E.2 A client**: `ureq` 3 with `rustls-no-provider`, blocking, over `std::net`; reqwest and
  hyper need mio, which knows no Nitrox. **This sub-part decides** whether the program is a
  published one built from its source, as ripgrep was, or a small port of our own.
- **E.3 The gate**: the client fetches a page over HTTPS from a server xtask runs on the host, its
  certificate from a test authority only a test image trusts, and the body is matched. So CI holds
  the whole path but the laptop's driver.

## Part F — The laptop's Realtek

- **F.1 The chip, read**: `lspci -nn` on the laptop, or the boot log's `pci` line given the
  revision, confirms `10ec:8168` rev 12. A different chip re-plans this part.
- **F.2 The driver**: Tier 1, declining where no RTL8168-family function is. No datasheet is
  public, so Linux's `r8169` (its version-44 path, `rtl_hw_start_8411_2`) and FreeBSD's `re(4)` are
  the references.
  - Brought up without the firmware file first, as `re(4)` runs the chip; ASPM off; MSI.
  - Its 16-byte descriptors, an OWN bit and EOR on the last, host-tested as A.2's are.
  - The RTL8411B's MAC OCP writes, which Realtek gave Linux against an RX unit confused after the
    PHY powers down.
- **F.3 On the laptop**: a lease over its Ethernet, then E.2's client fetching a public page over
  HTTPS. No gate can hold it.

## Part G — Miri at the phase's end

As Phase 7's Part H: the kernel and the job's targets the phase changed, under both models,
triaged.

### Deferred, with triggers

- **virtio-net**: a measured need for throughput under QEMU, or a second virtio device.
- **Our own TCP engine**: Phase 9 measuring a limit smoltcp sets, a defect we cannot patch, or the
  patch set outgrowing the crate. smoltcp, as of 0.14.0, does not retransmit by received SACK
  blocks, has no silly-window avoidance, no listen backlog and fixed buffers, and holds TIME-WAIT
  10 s.
- **MSI-X**: still no consumer, as the e1000e takes MSI.

### Definition of Done

- **An HTTPS fetch from a userspace program on real hardware, over the laptop's own Ethernet**
  (F.3).
- **The same fetch in a gate**, against a server on the host, so CI holds everything but the
  laptop's driver (E.3).
- **`std::net`** holds its test program's checks in a gate (D).
- **Miri at the phase's end** triaged.

### What Phase 8 does not do

Wireless (the target machine's Wi-Fi is a separate driver and a separate supplicant project),
IPv6 beyond what the stack gives for free, a firewall, NAT, HTTP/2, virtio-net, or a TCP engine of
our own.
