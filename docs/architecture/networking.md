# Nitrox: Networking

**Status: built — the e1000 and its `Net` nodes (Phase 8 Part A, 2026-12-09), smoltcp vendored with
our fixes (Part B.1, 2026-12-10), `netstack`, a server for every NIC with a DHCP lease on each
(Parts B.2 and B.3, 2026-12-10), sockets, a channel each, with `libnet` (Part C.1, 2026-12-11),
names, our own resolver's (C.2, 2026-12-11), and a session's `/dev/net`, the `net-listen` grant and
four commands (C.3, 2026-12-11), and the loopback, a listener's address and named DNS servers (D.1,
2026-12-12), and `std::net` over it all (D.2 and D.3, 2026-12-12), and `fetch`, HTTPS over `std::net`
(Part E, 2026-12-13), which `test-qemu` holds against servers on the host; and the laptop's
RTL8411B driver (Part F.3, 2026-12-13), which fetched a page over HTTPS on the laptop's own
Ethernet (F.4, 2026-12-14).** What exists is a
machine that takes an address on every network it is plugged into, and whose sessions resolve
names, connect, send datagrams and ping over one, and listen through a grant. The plan is
[`phase-8-networking.md`](../planning/phase-8-networking.md).

## 1. The path

```mermaid
flowchart LR
    NIC[e1000 NIC] -->|interrupt, DPC| Node["Net node<br/>records"]
    Node -->|Arrived| DM[device-mgr<br/>class net]
    DM --> NS[netstack]
    NS -->|one Interface each| SM[smoltcp]
    NS -->|/svc/net/interfaces.tsm| Reader[a person, a test]
    Prog[a program, libnet] -->|lookup /svc/net/tcp/...| NS
    NS -->|a channel per socket| Prog
```

- **The drivers**:
  - `kernel/src/drivers/e1000/` takes the 82574L and the 82540EM over MSI or INTx;
  - `kernel/src/drivers/rtl8168/` takes the laptop's RTL8411B over MSI, or INTx where MSI cannot be
    had, written from a clean room's
    description of the chip ([`rtl8411b.md`](../reference/rtl8411b.md)).

  Each publishes a `Net` node for each NIC, a record stream of frames and the NIC's state
  ([`io-operation.md`](../spec/io-operation.md) § *Net nodes*;
  [`drivers-and-irps.md`](drivers-and-irps.md) § *A NIC*).
- **The device manager's `net` class** hands each node to its one owner, as it hands disks and
  keyboards ([`device-manager.md`](device-manager.md) §4).
- **`netstack`** (`userspace/netstack/`) owns the class: each NIC an interface of its own, over
  smoltcp 0.14.0, vendored at `third_party/smoltcp/` with the fixes [its list of
  patches](../../third_party/smoltcp/PATCHES.md) names. **No smoltcp type crosses IPC**, so the
  engine can be replaced.

## 2. The server

**One server drives every NIC**, at `/svc/net`, declared after `device-mgr`. It holds no syscaps,
and is reached at `/svc/net` in the root namespace; a session reaches it at `/dev/net`, through its
session endpoint (§7).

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

A `WaitSet` of the control channel, the subscription, the endpoint, each NIC's read and write, and
each socket's channel, with a deadline at the earliest an interface must be polled, a refusal asked
again, or a socket's handshake, echo or linger ends. Each pass:
1. harvests what completed;
2. takes the manager's news, after the harvest, as a departure abandons operations;
3. takes every request waiting on a socket's channel, and every lookup on the endpoint, its ring 32
   deep and served whole;
4. polls each interface at the monotonic clock, in microseconds, and says what changed;
5. sends what the sockets answer (§7);
6. arms the reads, and **only then writes what was staged**, so an answer comes to a read already
   parked, delivered by the NIC's interrupt.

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

## 7. Sockets

**A socket is a channel**, the answer to a lookup of its path under the endpoint: `tcp/<address>:<port>`,
`tcp-listen/<port>`, `udp`, `udp/<address>:<port>`, `udp-bind/<port>` and `ping/<address>`
([`rsproto-net-ops.md`](../spec/rsproto-net-ops.md)). **The lookup is answered at once**, never
held, and the channel's first message is its outcome: its addresses once it is ready, or a `KError`
and a server code, which a lookup's own refusal could not carry. `netstack::sockets` decides every
answer, host-tested against a peer's smoltcp interface; the binary moves the bytes.
- **Each channel is watched, not waited on** (`sys_handle_watch`, `notifications.md` § Readiness):
  the server waits on its endpoint, control channel, subscription, four NICs' two operations, a
  session endpoint's end and its notification queue, 13 at most, and each channel posts a `Ready`
  to the queue, keyed by its slot and the slot's generation, so one queued for a channel since let
  go is passed over. A channel is watched as it is placed and again once its requests are taken. A
  drop marks every channel asked, the first said once (`netstack: a notification dropped; every
  socket looked at`).
- **At most 128 channels**, set by memory: an open TCP socket costs about 200 KiB, its channel's two
  receive rings in the kernel (eight 4,224-byte slots, 64 KiB each) and its two 32 KiB buffers,
  each a 36 KiB memory object here. One past it is told `TOO_MANY`.
- **A request that cannot be answered yet is held**: a `Read` until bytes come, a `Write` while
  none fit, so the server keeps the window, an `Accept` until a connection is established. **Its
  answer is offered each pass, the same until the binary has sent it**: only then are bytes taken
  from smoltcp or queued to it, a datagram taken or sent, or a channel made, so a reply that fails
  to send loses nothing; it is offered again 10 ms later, not on every pass, so a client that
  leaves its channel full cannot spin the server on a deadline already past. A channel's close
  drops the answers queued for it, as a socket opened later in the pass may take its slot.
- **A connection lives on the interface** that reaches its address, the first leased whose subnet
  holds it, else the first with a default route, from an ephemeral port drawn at random. A listener
  keeps four listening sockets on every interface as its backlog, since smoltcp has none, and a UDP
  socket one bound on each.
- **A closed connection** sends its FIN after what it queued, and is aborted after 10 s; a NIC that
  departs resets what was on it.
- **The loopback is an interface too**, at `127.0.0.1/8`, the sockets' fifth after the four NICs':
  a `Nic` with no node and no DHCP client, whose port hands back each frame smoltcp sends
  (`Port::loop_back`), polled each pass. `127/8` is its alone, never a NIC's, by a subnet or a
  default route, and only `127.0.0.1` answers, another loopback address `UNREACHABLE` at once; a
  lease offering a NIC a loopback address is refused. A listener or a bound UDP socket may name an
  address, `tcp-listen/127.0.0.1:0`, and is then on the interface holding it, listening on that
  address alone, which a lease moving away leaves behind; port 0 is a port the server picks. A
  session listens on loopback no more than anywhere, as its ports are every session's.

**A name is a path too**: `dns/<name>.tsm` is a TSM1 table of its addresses, held while
`netstack::dns` resolves it, by the servers `/system/network.toml` names
([`network-toml-schema.md`](../spec/network-toml-schema.md)) and then the leases', in turn, one
no interface reaches passed over, `localhost` the loopback's at once, three tries a try every 2 s and at
most 6 s, a server that fails at once asked no sooner than one that is silent, over TCP when an
answer is cut short, its aliases followed, and kept in a cache of 64 by TTL; `dns-via/…` asks one
server, past the cache. Its queries are built here and parsed by smoltcp's DNS wire types
(`proto-dns`, no socket of smoltcp's). At most six are held at once
([`rsproto-net-ops.md`](../spec/rsproto-net-ops.md) § *Names*).

**A session reaches it through its session endpoint**, which `service-mgr` asks for each time
`netstack` comes up and the login supervisors bind at `/dev/net` in every session and application.
It answers every path but `tcp-listen`, `udp-bind` and `session-endpoint`, `NotFound`, so a
session connects out and never listens; its end takes the wait set's slot kept for it, and one is
minted at a time. `netstack` mints it before it takes a NIC, within `service-mgr`'s 5 s wait for
it. **Listening is the view broker's `net-listen` grant**: `service-mgr` hands the broker its route
to `netstack` at the broker's start (a declaration's `routes`), and the grant binds that route at
`/dev/net` in a view, so `with admin connect --listen 8080` serves, through a restart too
([`rsproto-net-ops.md`](../spec/rsproto-net-ops.md) § *The session endpoint*).

**Four commands** use it: `net`, the interfaces' table; `lookup NAME`, a name's addresses;
`ping HOST`, echoes and their round trips; and `connect HOST:PORT`, what is piped in sent and what
comes back written as lines, or `connect --listen PORT` with the grant.

**`libnet`** (`userspace/libnet/`) is the client: `Socket::open` looks a path up and waits for the
outcome, and each request waits for its reply by id. **A lookup the kernel refuses is asked again**:
the kernel holds 8 forwarded lookups on netstack's endpoint (`US_PENDING_MAX`) and completes a ninth
`WouldBlock`, so an open asks again, 1 ms and doubling to 16 ms apart, until its deadline, and a
hundred opens at once wait their turn; netstack's own refusal at its cap is the outcome's, and
returned. A name's lookup, which takes no deadline, asks again for 12 s: netstack refuses a seventh
held name with the same bare status, and a held name ends within 6 s. **A request a deadline cut short stays held at
the server**, so the next of its kind waits for that reply rather than asking again, and a reply
that comes while another is awaited is kept for it; one of another kind in its slot, an echo of
another number, waits it out and drops it, but **a `Write` is asked again only by bytes beginning
with its own**, others refused `OUTSTANDING`, as no count could say what was sent, **or withdrawn**
(`Socket::withdraw`, the protocol's `Cancel`): nothing of it sent, or its count if the server
answered first. A `Write`, a `SendTo` and a `Send` take a deadline, so `connect` notices Ctrl-C
while a peer does not read. **A doorbell**
(`Socket::set_bell`), the receiving end of a channel another thread rings, ends a wait for a
request the server may hold, `Error::RUNG`, the request still held; so does a reply kept for
another held request, `Error::KEPT`, so the thread that asked it can be told: how `std` hands one
socket between threads. A deadline that ends a wait is `Error::LATE`, told apart from a `TimedOut`
the server sends, which ends its request. A request answered at once is never cut short, so none is sent twice. `peek` and
`peek_from` keep what they read for the next read, and a socket keeps the addresses its outcome or
its `Accept` said. **It is the seventh crate `std` stands on**, with a `rustc-dep-of-std` feature. `lookup` reads a name's table, refusing a name
past what the kernel passes a server, `TooLarge`, rather than leave the kernel to refuse it without
saying why. It stands on `libkern`, `libos`, `librsproto` and `libstream` alone, for `std::net`.

**`std::net` is built on it** (`tools/std/library/std/src/sys/net/connection/nitrox.rs`,
[`toolchain.md`](toolchain.md)'s `net` row): a `std` socket holds a `libnet::Socket`, and **one two
threads share is handed between them on a doorbell**. One thread waits on the channel, the leader,
and the others on a condition variable; a thread with a request to ask rings, asks without waiting,
and follows, and the leader, keeping the lead, wakes the others when it keeps a reply for one of
theirs, and when it is done; **only then**, as a woken follower rings the leader, and a leader that
woke them at each ring would hand the socket to and fro. **A write or a datagram whose wait is cut
short is withdrawn**, by its deadline or by nonblocking, so the error `std` returns means nothing
was sent; a nonblocking request waits 5 ms for the stack's answer, which comes a pass after it is
asked, so one that fits is taken rather than withdrawn every time. A thread waiting its turn
honours nonblocking and its timeout too. A count of what they were told keeps a
follower from missing one between looking and waiting. So a read waiting with no timeout never holds
back a write the peer is waiting for, nor a second write that needs the first's count.

**HTTPS is `fetch`'s**, a port over `std::net` ([`fetch(1)`](../manual/1/fetch.md),
[`toolchain.md`](toolchain.md) § *fetch*): `ureq`, rustls with `rustls-graviola`'s crypto, and
Mozilla's roots beside the authorities `/system/tls` adds ([`tls-authorities.md`](../spec/tls-authorities.md)).

## 8. What holds it

- **The RTL8411B's host tests**, as no gate can boot the chip:
  - the revision claimed beside its neighbours and each bit flipped;
  - the bring-up's order recorded by a fake chip, and each step that can fail refused in turn with
    no ring, no receiver and no unmask left;
  - the interrupt's masking, the status read again at the unmask, the system error, and the watch;
  - the rings over the descriptor format.

  The laptop holds the rest, by hand: on 2026-12-14 it took a link and a lease and fetched a page
  over HTTPS (the plan's F.4).
- **`netstack`'s host tests**: a read walked into state and frames, a stage filled to its write;
  the `Device` refusing both ways when full; a lease from a fake DHCP server, its router refused
  off the subnet, ARP and a ping answered at its address, a link down and a bounce dropping it and
  its route, a link down's frames dropped, a renewal moving its end and only its own
  acknowledgement doing so; the table; the manager's messages; and each fix carried in smoltcp.
  `libos::refused`'s hold a read refused for memory asked again.
- **The sockets' host tests**, each controlled against its mutation: a connection ready, carrying
  bytes, refused `REFUSED` on a reset and `TimedOut` at 30 s and not before; the cap's `TOO_MANY`;
  a read's bytes and a datagram taken only once sent; a write held while none fit; a listener
  re-armed past its backlog, and an `Accept` waiting at the cap; a FIN, then an abort past the
  linger; the peer's end read empty and a reset `RESET`; a default peer heard alone; an echo's
  round trip, and `TimedOut` at 5 s; the interface and the port chosen; the bounds of a write, a
  datagram and an echo, each at its bound and one past; a second listener, a port a lookup or a
  closing connection holds, and closes past the channels aborted; two channels to one connection
  answered once a pass; a closed channel's answers dropped; an answer that failed to send offered
  again in 10 ms. `libnet`'s hold a read or a write cut short waited for again, a reply kept for
  it, an echo of another number its own, and each request's body and reply.
- **The resolver's**, each controlled too: answers crafted byte by byte, pointers forward and to
  themselves among them; a name asked of the lease's server, each server in turn and once, and
  `TimedOut` at 6 s and not before; a server that fails at once asked again only at the next try,
  and `IoError`; a TCP retry after an answer cut short, and over UDP again after TCP is refused; an
  alias asked for, eight at most, and one to a name that cannot be asked refused at once; no such
  name at once, and no server `NotFound`; the cache to its TTL, a TTL of 0 not kept, the soonest
  given up past 64, and passed by for `dns-via`; a name kept in lower case; a NIC gone asked again
  of the same server; an answer from another address passed over, and a seventh held refused.
- **`test-qemu`**, on its two NICs, an 82574L over MSI and an 82540EM over INTx, through `boot-probe`:
  each NIC answers a `Query`; each is leased `10.0.2.15/24` through `10.0.2.2` with DNS `10.0.2.3`;
  its link taken down and brought back by QEMU when the probe asks on the serial line, the table
  shows it down without an address, then leased again, its changes moved by two; and a restart of
  `netstack`, asked of `service-mgr`, is counted once and has both leased again within 5 s. Then,
  against what `test-qemu` serves on the host: 256 KiB to an echo server and back; a listener the
  host connects to, through a port QEMU forwards, when the probe asks; a connection to a port
  nothing listens on, `REFUSED`; the 129th socket, `TOO_MANY`; and names through `dns-via` from the
  host's DNS server: an address, an alias, three over TCP after an answer cut short, and none;
  and a second session endpoint refused, as `service-mgr` asked for the first again after the
  restart.
- **`test-interactive`**, in a session on the release image, against the same host servers: `net`
  shows its NIC leased; `lookup --server` resolves the host's name; a line crosses `connect` to the
  echo server and back; `connect --listen` is refused for the grant, and served under
  `with admin`; and after `service --restart netstack`, `net` answers again; and `/system/tls` lists.
- **`fetch`'s host tests**, and **`test-qemu`'s HTTPS**: `fetch` from three `openssl s_server`s on
  the host, over TLS 1.3 and 1.2, refused by name and by an issuer no image trusts, `-o` read back
  with its length said, `-qO` with no scheme, `--help`, `--timeout` against a server that never
  answers and an address no host holds, and once from a namespace `libsession` builds; the page's length and hash held to the
  served file's ([`toolchain.md`](toolchain.md) § *fetch*).
- **Every other gate's machine has QEMU's default NIC**, which the release image's server leases;
  none checks it.

## 9. Not built

- **IPv6**, and `std`'s `ttl`, `linger`, `keepalive` and multicast, are `Unsupported`.
- **A NIC's own address is not looped back**: a connection to it from the machine leaves by the
  NIC, which no peer answers for it.
- **More than four NICs**: a fifth is said and not driven.
