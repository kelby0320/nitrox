# rsproto — Net operations (`0x12xx`)

**Status: normative for what is built (2026-12-11).** Served by `userspace/netstack/` and encoded
by `userspace/librsproto/src/net.rs`. Built with Phase 8 Part C.1; see
[`phase-8-networking.md`](../planning/phase-8-networking.md) § *Part C* for the design and why each
piece is shaped as it is. IPv4 alone; names are Part C.2's.

## The shape

`netstack` is served at `/svc/net` in the root namespace. **Every socket is a path** under it, and
**a lookup is the operation**: resolving `tcp/10.0.2.2:7` connects.

| Path | Answer |
|---|---|
| `interfaces.tsm` | a read-only memory object: a TSM1 table of the interfaces ([`networking.md`](../architecture/networking.md)) |
| `tcp/<address>:<port>` | a connection's channel |
| `tcp-listen/<port>` | a listener's channel, on every interface |
| `udp` | a UDP socket's channel, on a port the server picks |
| `udp/<address>:<port>` | the same, with a default peer |
| `udp-bind/<port>` | a UDP socket's channel on the port asked for |
| `ping/<address>` | an ICMP echo channel |

An address is a dotted quad, a host's: not `0.0.0.0`, `255.255.255.255` or multicast. A port is 1
to 65,535 in decimal digits. **A lookup is refused by its `KError` alone**, as the kernel passes
on no more of a resolve's error:

| Refused | When |
|---|---|
| `NotFound` | no such path |
| `InvalidArgument` | a path above whose address or port does not parse |
| `OutOfMemory` | the server could not make the channel |

**A socket's lookup is answered at once**, with a channel and never held, so a handshake takes none
of the kernel's eight places for the endpoint's lookups. A channel carries `SEND`, `RECV`, `WAIT`,
`TRANSFER` and `INSPECT`: it can be handed to another process, and **not duplicated**, as two holders
would take each other's replies; `Clone` gives a second holder its own. **Closing it closes the
socket** once no channel holds it.

## The outcome

**A socket's channel's first message is `Outcome` (`0x1200`)**, sent unasked with `request_id` 0
and `RS_FLAG_REPLY`:

- **Ready**: its body two endpoints, local then peer, each the address's four bytes, the port as a
  `u16`, and two bytes of zero. A listener or a UDP socket says `0.0.0.0` and its port; a ping
  channel says its address as the peer.
- **Failed**: an error reply, `RS_FLAG_ERROR` and an `ErrorBody` with a `KError` and a server code;
  the server's end then closed.

| Failed | `KError` | Server code |
|---|---|---|
| no interface reaches the address | `NotFound` | `UNREACHABLE` (3) |
| a connection reset during its handshake: nothing listens | `PeerClosed` | `REFUSED` (1) |
| no handshake within 30 s | `TimedOut` | 0 |
| the port of a `tcp-listen` or `udp-bind` taken | `AlreadyExists` | `ADDR_IN_USE` (4) |
| the server holds as many channels as it waits on | `WouldBlock` | `TOO_MANY` (5) |

A listener, a UDP socket and a ping channel are ready at once; a connection once its handshake
completes. **The server holds at most 20 socket channels**: its wait set's 32, less its endpoint,
control channel and subscription, a read and a write for each of four NICs, and one kept for a
session endpoint's end (Part C.3). A slot is free once the server has read a channel's close.

## Requests

Every other op is a request on the channel, answered by a reply with its `request_id`. **One of
`Read`, `Recv`, `RecvFrom` or `Accept`, and one of `Write`, `Send`, `SendTo` or `Echo`, may be
outstanding at a time**; another of the same is refused `WouldBlock`, `OUTSTANDING`. The rest are
answered at once.

| Op | Name | On | Request body | Reply body |
|---|---|---|---|---|
| `0x1201` | `Read` | connection | a `u32` count, 1 or more | up to that many bytes, at most 3,968; empty at the peer's end |
| `0x1202` | `Write` | connection | 0 to 3,968 bytes | a `u32`: how many were taken |
| `0x1203` | `Shutdown` | connection | empty | empty |
| `0x1204` | `Info` | any | empty | local and peer endpoints, then a `u32` state |
| `0x1205` | `SetOption` | connection | a `u32` option, a `u32` value | empty |
| `0x1206` | `Clone` | any | empty | empty, and a second channel to the socket |
| `0x1207` | `Accept` | listener | empty | local and peer endpoints, and the connection's channel |
| `0x1208` | `SendTo` | UDP | an endpoint, then a datagram of at most 1,472 bytes | empty |
| `0x1209` | `RecvFrom` | UDP | empty | the sender's endpoint, then the datagram |
| `0x120A` | `Send` | UDP with a default peer | a datagram | empty |
| `0x120B` | `Recv` | UDP with a default peer | empty | the datagram |
| `0x120C` | `Echo` | ping | a `u16` sequence number, two bytes of zero, at most 1,024 bytes | a `u64`: the round trip in nanoseconds |

- **`Read`** is held until bytes arrive, the peer ends, or the connection is reset (`PeerClosed`,
  `RESET`). A count past 3,968 is served as 3,968. **The server takes bytes from the connection
  only once the reply carrying them is sent**, so a reply that fails loses none.
- **`Write`** is answered with how many bytes fit; **held while none fit**, so a reader that does
  not read holds its writer back. After `Shutdown` it is refused `InvalidArgument`, `SHUT_DOWN`;
  after a reset, `PeerClosed`, `RESET`.
- **`Shutdown`** sends a FIN after what is queued; reading goes on. Before the outcome it is refused
  `InvalidArgument`.
- **`Info`**'s state: 0 connecting, 1 open (and any socket not a connection), 2 the peer has
  ended, 3 shut down, 4 closed.
- **`SetOption`**: 1, no-delay, its value 1 on and 0 off; 2, keep-alive, a probe every value
  seconds, and a peer answering none for three intervals reset; 0 stops. Another option is
  `InvalidArgument`, `MALFORMED`.
- **`Clone`** is a second channel to the same socket, with no outcome of its own; past the cap it is
  refused `WouldBlock`, `TOO_MANY`.
- **`Accept`** is held until a connection is established. **At the cap it waits**, the connection
  kept in the listener's backlog of four on each interface until a slot frees. An accepted
  connection's channel has no outcome: the reply carries its addresses.
- **`SendTo`** and **`Send`** are held until the datagram fits the interface's buffer;
  **`RecvFrom`** and **`Recv`** until one arrives, taken once the reply is sent. `Recv` drops a
  datagram from any other peer. To an address no interface reaches, `NotFound`, `UNREACHABLE`;
  `Send` or `Recv` on a socket with no default peer, `InvalidArgument`.
- **`Echo`** is answered when its reply arrives, and `TimedOut` 5 s after it was asked.

A body that does not decode is `InvalidArgument`, `MALFORMED`; one too long, `TooLarge`; an op the
socket does not take, `Unsupported`.

## How the server chooses

- **An interface**: a connection, a datagram or an echo leaves by the first leased interface whose
  subnet holds its destination, else by the first with a default route.
- **A port**: `tcp`, `udp` and `udp/…` take an ephemeral port, 49,152 to 65,535, from a random
  start, passing over those any socket holds. The generator is seeded from `/dev/entropy` and
  stirred by each NIC's seed.
- **Buffers**: 32 KiB each way for a connection, 16 KiB for a UDP socket.
- **A closed connection** sends its FIN after what is queued, and is aborted if not done in 10 s.

## Server codes

| Code | Name | With |
|---|---|---|
| 1 | `REFUSED` | `PeerClosed` |
| 2 | `RESET` | `PeerClosed` |
| 3 | `UNREACHABLE` | `NotFound` |
| 4 | `ADDR_IN_USE` | `AlreadyExists` |
| 5 | `TOO_MANY` | `WouldBlock` |
| 6 | `OUTSTANDING` | `WouldBlock` |
| 7 | `SHUT_DOWN` | `InvalidArgument` |
| 8 | `MALFORMED` | `InvalidArgument` |
