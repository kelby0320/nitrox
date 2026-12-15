# rsproto — Net operations (`0x12xx`)

**Status: normative for what is built (2026-12-12).** Served by `userspace/netstack/` and encoded
by `userspace/librsproto/src/net.rs`. Sockets built with Phase 8 Part C.1, names with C.2, and a
session's `/dev/net` with C.3; the loopback, a listener's address and port 0 with D.1; see
[`phase-8-networking.md`](../planning/phase-8-networking.md) § *Part C* for the design and why each
piece is shaped as it is. IPv4 alone.

## The shape

`netstack` is served at `/svc/net` in the root namespace, and at `/dev/net` in every session and
application through its **session endpoint** (§ *The session endpoint*). **Every socket is a path**
under it, and **a lookup is the operation**: resolving `tcp/10.0.2.2:7` connects.

| Path | Answer |
|---|---|
| `interfaces.tsm` | a read-only memory object: a TSM1 table of the interfaces ([`networking.md`](../architecture/networking.md)) |
| `tcp/<address>:<port>` | a connection's channel |
| `tcp-listen/<port>` | a listener's channel, on every interface |
| `tcp-listen/<address>:<port>` | the same, on the interface holding the address alone |
| `udp` | a UDP socket's channel, on a port the server picks |
| `udp/<address>:<port>` | the same, with a default peer |
| `udp-bind/<port>` | a UDP socket's channel on the port asked for |
| `udp-bind/<address>:<port>` | the same, on the interface holding the address alone |
| `ping/<address>` | an ICMP echo channel |
| `dns/<name>.tsm` | a read-only memory object: a TSM1 table of the name's addresses (§ *Names*) |
| `dns-via/<address>:<port>/<name>.tsm` | the same, asked of that server alone |
| `session-endpoint` | a forwarding endpoint of the server's own for sessions, one at a time; refused a session (§ *The session endpoint*) |

An address is a dotted quad, a host's: not `0.0.0.0`, `255.255.255.255` or multicast. A port is 1
to 65,535 in decimal digits, and a listener's or a bound socket's 0 to 65,535, **0 a port the
server picks**, said in the outcome. **A lookup is refused by its `KError` alone**, as the kernel passes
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

## The session endpoint

**`service-mgr` asks for it** each time `netstack` comes up, as a derived endpoint, binds it in its
registry, and hands the login supervisors the route to it, which they bind at `/dev/net` in every
session and application ([`service-manager.md`](../architecture/service-manager.md)). **It answers
every path but three, `NotFound`**: `tcp-listen/…` and `udp-bind/…`, at any address, so a session
connects out, sends datagrams from a port the server picks, pings and resolves, and never listens or
takes a port of its choosing, **on loopback too**, as a loopback port is shared by every session;
and `session-endpoint`, so it mints nothing. Listening is the view broker's
`net-listen` grant, which binds `service-mgr`'s route to the whole endpoint at `/dev/net` in a view
([`views-toml-schema.md`](views-toml-schema.md)).

- **One is minted at a time**, as its end takes a slot of the server's wait set: a second is
  refused `WouldBlock` while the first is open. A view with `net-listen` reaches the path too, as
  it holds the whole endpoint; what it could mint reaches nothing that endpoint does not.
- **Minted before any NIC is taken**: `netstack` serves its endpoint from its `Ready` until it is
  asked for the session endpoint, for at most the 5 s `service-mgr` waits for it, and only then
  subscribes to its NICs.

## Names

**A name's lookup is held while it is resolved**, and answered with a TSM1 table, a row for each
address: `name`, as asked in lower case; `address`, a dotted quad; and `ttl`, the seconds it is good
for. A name is labels of letters, digits, `-` and `_`, each 1 to 63 bytes, at most 253 in all;
**its path past the endpoint is at most 256 bytes**, the kernel's bound, so a name under `dns/` is
at most 248.

- **Asked of the servers [`network.toml`](network-toml-schema.md) names, then the lease's DNS
  servers**, in turn, each NIC's in order, each once, an A query with
  recursion desired: **three tries, one every 2 s**, a server that fails or does not answer giving
  way to the next at the next try's time, not sooner, and **the lookup's whole time 6 s**. Each try is asked from a socket and a port of its own, and only
  the server's answer to its query's number and name is read.
- **A server no interface reaches is passed over**, at once and without a try.
- **`localhost`, and any name under it, is `127.0.0.1`** at once, asked of no server (RFC 6761).
- **An answer cut short is asked again over TCP** of the same server.
- **Aliases are followed**, within an answer and by asking for the name an answer ends at, at most
  eight in all; a loop of them names nothing.
- **A cache of 64 names**, each kept for the least TTL of the records that led to its addresses,
  the soonest to end given up first; a TTL of 0 is not kept. **`dns-via` neither reads nor writes
  it**, so it is the server's own answer.
- **At most six held at once** on the endpoint: of the kernel's eight places, two stay for the
  lookups answered at once.

| Refused | When |
|---|---|
| `InvalidArgument` | the name is not one to ask |
| `NotFound` | no such name, or none with an address; or no lease names a server, or no interface reaches it; or an alias to a name that cannot be asked |
| `TimedOut` | the tries ran out, the last unanswered |
| `IoError` | the tries ran out, the last answered with a failure: a server's failure or refusal, an answer that does not parse, or a TCP connection refused |
| `WouldBlock` | six lookups are held; `libnet` asks again for 12 s, as the kernel's refusal of a ninth forwarded lookup is the same bare status |

## The outcome

**A socket's channel's first message is `Outcome` (`0x1200`)**, sent unasked with `request_id` 0
and `RS_FLAG_REPLY`, but for the replies to requests asked before it:

- **Ready**: its body two endpoints, local then peer, each the address's four bytes, the port as a
  `u16`, and two bytes of zero. A listener or a UDP socket says its address, or `0.0.0.0` on every
  interface, and its port; a ping
  channel says its address as the peer.
- **Failed**: an error reply, `RS_FLAG_ERROR` and an `ErrorBody` with a `KError` and a server code;
  the server's end then closed.

| Failed | `KError` | Server code |
|---|---|---|
| no interface reaches the address | `NotFound` | `UNREACHABLE` (3) |
| a connection reset during its handshake: nothing listens | `PeerClosed` | `REFUSED` (1) |
| no handshake within 30 s | `TimedOut` | 0 |
| the port of a `tcp-listen` or `udp-bind` taken, a `udp-bind`'s by a name's lookup too | `AlreadyExists` | `ADDR_IN_USE` (4) |
| a `tcp-listen` or `udp-bind` address no interface holds | `NotFound` | `UNREACHABLE` (3) |
| the server holds as many channels as it waits on | `WouldBlock` | `TOO_MANY` (5) |

A listener, a UDP socket and a ping channel are ready at once; a connection once its handshake
completes. **The server holds at most 128 socket channels**, set by memory, each watched rather than
waited on (`sys_handle_watch`). A slot is free once the server has read a channel's close.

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
| `0x120D` | `Cancel` | any | the `u64` `request_id` of a held request | empty |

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
- **`Cancel`** withdraws a held request: answered empty when the request was still held, which is
  then never answered and none of it done, no byte queued and no datagram sent; refused `NotFound`
  when nothing by that number is held, as its reply was sent before the `Cancel` was read. A client
  whose wait for a write ended withdraws it, so a write it reports failed sent nothing.
- **A datagram past 1,472 bytes**, from a network of larger frames, is cut to 1,472, as a smaller
  buffer cuts it.

A body that does not decode is `InvalidArgument`, `MALFORMED`; bytes, a datagram or a payload past
its bound, `TooLarge`; an op the socket does not take, `Unsupported`. **A reply that fails to send**,
as a client that does not read leaves its channel full, **is offered again 10 ms later**, and
nothing it carries is taken until it is sent.

## How the server chooses

- **An interface**: a connection, a datagram or an echo leaves by the first leased interface whose
  subnet holds its destination, else by the first with a default route. **`127/8` is the loopback
  interface's alone**, never a NIC's by its subnet or a default route, **and only `127.0.0.1`
  answers**: another loopback address is `NotFound`, `UNREACHABLE`, at once. A lease offering a NIC
  an address in `127/8`, or one no host may hold, is refused.
- **The loopback**: an interface at `127.0.0.1/8` whose frames come back to it, answering pings
  itself. A listener on every interface listens there too. A NIC's own address is not looped: a
  connection to it from the machine leaves by the NIC.
- **A listener's or a bound socket's address** puts it on the one interface holding it when asked,
  listening on that address alone: one on `127.0.0.1` is not reached from a NIC, and one whose
  interface's lease moves away listens where no interface is. Two on one port are refused
  `ADDR_IN_USE` when their addresses meet, one on every interface meeting each.
- **A port**: `tcp`, `udp` and `udp/…` take an ephemeral port, 49,152 to 65,535, from a random
  start, passing over those any socket, closing connection or name's lookup holds. The generator is seeded from `/dev/entropy` and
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
