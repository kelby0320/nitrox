# Nitrox: Networking

**Status: built — the e1000 and its `Net` nodes (Phase 8 Part A, 2026-12-09), smoltcp vendored with
our fixes (Part B.1, 2026-12-10), and `netstack`, a server for every NIC with a DHCP lease on each
(Parts B.2 and B.3, 2026-12-10); sockets (Part C), `std::net` (D) and HTTPS (E) are not built.**
What exists is a machine that takes an address on every network it is plugged into; nothing yet
sends a byte of its own over one. The plan is [`phase-8-networking.md`](../planning/phase-8-networking.md).

## 1. The path

```mermaid
flowchart LR
    NIC[e1000 NIC] -->|interrupt, DPC| Node["Net node<br/>records"]
    Node -->|Arrived| DM[device-mgr<br/>class net]
    DM --> NS[netstack]
    NS -->|one Interface each| SM[smoltcp]
    NS -->|/svc/net/interfaces.tsm| Reader[a person, a test]
```

- **The driver**, `kernel/src/drivers/e1000/`, takes the 82574L and the 82540EM over MSI or INTx
  and publishes a `Net` node for each, a record stream of frames and the NIC's state
  ([`io-operation.md`](../spec/io-operation.md) § *Net nodes*;
  [`drivers-and-irps.md`](drivers-and-irps.md)).
- **The device manager's `net` class** hands each node to its one owner, as it hands disks and
  keyboards ([`device-manager.md`](device-manager.md) §4).
- **`netstack`** (`userspace/netstack/`) owns the class: each NIC an interface of its own, over
  smoltcp 0.14.0, vendored at `third_party/smoltcp/` with the fixes [its list of
  patches](../../third_party/smoltcp/PATCHES.md) names. **No smoltcp type crosses IPC**, so the
  engine can be replaced.

## 2. The server

**One server drives every NIC**, at `/svc/net`, declared after `device-mgr`. It holds no syscaps,
and is reached only from the root namespace: a session sees nothing of it until Part C binds it.

**It is restarted when it exits**, `always` with backoff from 200 ms to 5 s, at most five times,
and is not `essential`: a crash, from a frame no fix foresaw, ends what it held, and a new server
takes the NICs over. **It sends its `Ready` first**, before it subscribes, so bring-up waits on
nothing a NIC decides; one it cannot subscribe exits, for its policy to start it again. The bound
on restarts is what keeps one that dies before its `Ready` from holding bring-up for good.

**A new server meets its predecessor's operations.** Its subscription may meet the old one,
refused `AlreadyExists` until the manager sees the old channel close, so it asks again for a
second. Its reads may meet the dead server's parked read: the DPC passes over a read no one can
collect, keeping its frames in the ring, and the kernel lets a new read take its place
([`io-operation.md`](../spec/io-operation.md)). A read refused `WouldBlock` meanwhile is asked
again every 10 ms for a second, and one refused for memory for as long as that lasts,
`libos::refused`, as `input-server`'s are.

**A NIC is taken as it arrives**: queried for its state, which carries its MAC; given 8 bytes of
`/dev/entropy` as its interface's seed, waited for until the pool is seeded, since two interfaces
given one seed would draw alike; and given a read buffer and a write buffer of 64 KiB, mapped. At
most four are driven, each two operations in a wait set of 32. A NIC that departs is dropped, its
operations abandoned rather than waited out: a read may never complete, and a write may wait on a
ring a link down never drains. A NIC that cannot be taken yet, for want of its state, a seed or
buffers, is asked again each second.

## 3. A NIC as smoltcp's `Device`

`netstack::port::Port` is the device, host-tested; the binary moves its bytes.
- **One read is held.** A completed read's records are walked once: its state record kept, its
  frames queued, and handed to smoltcp one at a time. The next read is armed once every frame has
  been handed over; meanwhile the NIC's ring is the queue.
- **Frames smoltcp sends are staged** as records, up to 64 KiB, and written after the pass, if no
  write is out. A write is read at submission, so the stage is free again at once.
- **A full stage refuses both a frame to send and one to receive**, which must come with a token to
  answer it; that interface then waits on its write, not on smoltcp's `poll_at`, which would read
  "now".
- **A write refused at submission**, for memory or beside a dead server's write, is asked again in
  10 ms; one refused as malformed is the server's own fault, and its frames are dropped, and said.
- Medium Ethernet, frames of at most 1,514 bytes, checksums computed in software.

## 4. One loop

A `WaitSet` of the control channel, the subscription, the endpoint, and each NIC's read and write,
with a deadline at the earliest an interface must be polled or a refusal asked again. Each pass:
1. harvests what completed;
2. takes the manager's news, after the harvest, as a departure abandons operations;
3. polls each interface at the monotonic clock, in microseconds, and says what changed;
4. arms the reads, and **only then writes what was staged**, so an answer comes to a read already
   parked, delivered by the NIC's interrupt;
5. answers a resolve of `interfaces.tsm`.

`Shutdown` on the control channel ends it, and its exit abandons every operation.

## 5. Links and leases

**Each interface runs smoltcp's DHCPv4 client** with its defaults: a discover every 10 s, renewal at
half the lease, rebinding at seven eighths. `netstack::nic::Nic` applies what it says:
- **a lease**: its address, a default route through its router if that is unicast, in the leased
  subnet and not the address itself, and its DNS servers, kept for Part C, up to the three smoltcp
  keeps;
- **a lease lost**, at its end or by a NAK: the address and the route go.

**A link down drops the lease, and so does a count of changes moved**, link up or not: a bounce read
late is one state record, and the network beyond it may be another. The client starts again; smoltcp
has no INIT-REBOOT, so an address is asked for again, not reclaimed. While a link is down its
interface is not polled, and the frames of its read are dropped, so the read that brings the link
back is armed.

**A lease's end is read off the acknowledgement** that brought it, among the frames handed to
smoltcp: smoltcp keeps its own to itself, and a renewal that changes nothing says nothing. Only an
acknowledgement of the interface's own last request counts, its transaction the one smoltcp sent,
as smoltcp drops the rest.

Each NIC is an interface of its own, with a lease of its own. `test-qemu`'s two are on networks of
their own, QEMU's user network each, so both lease `10.0.2.15`; two NICs on one network are
neither run nor tested. Pings are answered by smoltcp (`auto-icmp-echo-reply`).

The log has a line for each NIC driven, each link change, each lease and each loss.

## 6. What a person reads: `/svc/net/interfaces.tsm`

A TSM1 table, a row for each interface:

| Column | What |
|---|---|
| `name` | `net-<id>`, as `/dev/devices` names it |
| `mac` | `52:54:00:4e:58:01` |
| `link` | whether it is up |
| `speed`, `duplex` | Mbit/s, `full` or `half`; `Null` while the link is down |
| `changes` | the link's changes since bring-up, as the NIC counts them |
| `state` | `down`, `discovering` or `leased` |
| `address`, `router`, `dns` | `10.0.2.15/24`, `10.0.2.2`, `10.0.2.3`; `Null` without a lease |
| `lease` | the lease's seconds left |

## 7. What holds it

- **`netstack`'s host tests**: a read walked into state and frames, a stage filled to its write;
  the `Device` refusing both ways when full; a lease from a fake DHCP server, its router refused
  off the subnet, ARP and a ping answered at its address, a link down and a bounce dropping it and
  its route, a link down's frames dropped, a renewal moving its end and only its own
  acknowledgement doing so; the table; the manager's messages; and each fix carried in smoltcp.
  `libos::refused`'s hold a read refused for memory asked again.
- **`test-qemu`**, on its two NICs, an 82574L over MSI and an 82540EM over INTx, through `boot-probe`:
  each NIC answers a `Query`; each is leased `10.0.2.15/24` through `10.0.2.2` with DNS `10.0.2.3`;
  its link taken down and brought back by QEMU when the probe asks on the serial line, the table
  shows it down without an address, then leased again, its changes moved by two; and a restart of
  `netstack`, asked of `service-mgr`, is counted once and has both leased again within 5 s.
- **Every other gate's machine has QEMU's default NIC**, which the release image's server leases;
  none checks it.

## 8. Not built

- **Sockets** (Part C): nothing but the server holds a connection, and no protocol reaches it.
- **DNS** (C.2): the servers are kept, and nothing asks them.
- **`std::net`** (D) answers `Unsupported`, and **TLS** (E) is not there.
- **More than four NICs**: a fifth is said and not driven.
