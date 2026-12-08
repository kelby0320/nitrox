# Nitrox Implementation Plan — Phase 8 — Networking

Part of the [Nitrox Implementation Plan index](implementation-plan.md), which holds the
current status, the full phase list, and the cross-cutting workstreams. This phase is
**planned, not built** — nothing below describes current behaviour.

**Status: agreed 2026-08-25; detailed 2026-12-08, on `main` at #487's merge (`0d6b6fe0`): seven
parts, A–G, a PR each.**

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

- **A.1 `DeviceClass::Net`**: a node a NIC driver publishes, its MAC address and link state in its
  registry record. A **read** is a record stream of received frames, each a length and the frame,
  held until one arrives; a **write** sends whole frames. The device manager hands it to one
  holder, the netstack server. **This sub-part decides** what a held read becomes when its holder
  exits, the `io-cancel` deferral's trigger, and records the answer there.
- **A.2 The driver**: Tier 1, compiled in, declining where no 82574L or 82540EM is.
  - Reset, the MAC from `RAL`/`RAH`, legacy RX and TX rings, and link changes in the record.
  - MSI, with INTx the fallback, as QEMU's MSI path is its less-tested one. `ICR` is read on every
    interrupt.
  - **`ITR` is never written**: QEMU's e1000e takes a small value, 0 among them, as throttling.
  - The rings' bookkeeping is host-tested.
- **A.3 The gate's network**: `-netdev user` where QEMU has it, as CI's does. **This sub-part
  decides** the local way: `passt`, or a QEMU built with slirp.
- **Gate**: boot-probe, holding the node in a test image, sends an ARP request for `10.0.2.2` and
  a DHCP discover as raw frames, and requires each answer.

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
