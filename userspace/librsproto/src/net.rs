//! `Net` (`op = 0x12xx`): sockets, served by `netstack` under `/svc/net`. A socket is a channel, its
//! first message an [`OP_NET_OUTCOME`] sent unasked (`docs/spec/rsproto-net-ops.md`).

use crate::{Reader, put_u16, put_u32, put_u64};

/// The socket's first message, unasked: [`build_addresses`]'s body, or an error reply.
pub const OP_NET_OUTCOME: u16 = 0x1200;
/// Take up to a count of bytes ([`build_count`]); the reply is the bytes, and empty at the end.
pub const OP_NET_READ: u16 = 0x1201;
/// Queue the body's bytes, at most [`NET_BYTES_MAX`]; the reply is how many were taken.
pub const OP_NET_WRITE: u16 = 0x1202;
/// End the write half; empty both ways.
pub const OP_NET_SHUTDOWN: u16 = 0x1203;
/// The addresses and state ([`build_info`]); the request is empty.
pub const OP_NET_INFO: u16 = 0x1204;
/// Set an option ([`build_option`]); the reply is empty.
pub const OP_NET_SET_OPTION: u16 = 0x1205;
/// A second channel to the same socket, the reply's one handle; empty both ways.
pub const OP_NET_CLONE: u16 = 0x1206;
/// A listener's next connection: the reply's one handle, and its addresses ([`build_addresses`]).
pub const OP_NET_ACCEPT: u16 = 0x1207;
/// Send a datagram to a peer ([`build_datagram`]); the reply is empty.
pub const OP_NET_SEND_TO: u16 = 0x1208;
/// The next datagram and its sender ([`build_datagram`]); the request is empty.
pub const OP_NET_RECV_FROM: u16 = 0x1209;
/// Send the body, a datagram, to the default peer; the reply is empty.
pub const OP_NET_SEND: u16 = 0x120A;
/// The next datagram from the default peer, the reply's body; the request is empty.
pub const OP_NET_RECV: u16 = 0x120B;
/// An echo request ([`build_echo`]); the reply is the round trip ([`build_round_trip`]).
pub const OP_NET_ECHO: u16 = 0x120C;
/// Withdraw the held request numbered by the body ([`build_cancel`]): answered empty when it was
/// held, and then never answered itself; `NotFound` when none is held by that number.
pub const OP_NET_CANCEL: u16 = 0x120D;

/// The most bytes a `Read` answers or a `Write` carries: a body's 3,980, less room for fields.
pub const NET_BYTES_MAX: usize = 3968;
/// The most bytes of a datagram: 1,500 less the IPv4 and UDP headers.
pub const NET_DATAGRAM_MAX: usize = 1472;
/// The most bytes of an echo's payload.
pub const NET_ECHO_MAX: usize = 1024;
/// Bytes of an `Echo` request before its payload: the sequence number and two of zero.
pub const ECHO_HEADER_LEN: usize = 4;
const _: () = assert!(NET_BYTES_MAX <= crate::RS_MAX_BODY && ENDPOINT_LEN + NET_DATAGRAM_MAX <= crate::RS_MAX_BODY);

/// `server_code`: nothing listens at the address (with `PeerClosed`).
pub const NET_ERR_REFUSED: u32 = 1;
/// `server_code`: the peer reset the connection (with `PeerClosed`).
pub const NET_ERR_RESET: u32 = 2;
/// `server_code`: no interface reaches the address (with `NotFound`).
pub const NET_ERR_UNREACHABLE: u32 = 3;
/// `server_code`: the port is taken (with `AlreadyExists`).
pub const NET_ERR_ADDR_IN_USE: u32 = 4;
/// `server_code`: the server holds as many sockets as it can wait on (with `WouldBlock`).
pub const NET_ERR_TOO_MANY: u32 = 5;
/// `server_code`: an op of this kind is already outstanding on the channel (with `WouldBlock`).
pub const NET_ERR_OUTSTANDING: u32 = 6;
/// `server_code`: the write half was shut down (with `InvalidArgument`).
pub const NET_ERR_SHUT_DOWN: u32 = 7;
/// `server_code`: the request's body did not decode (with `InvalidArgument`).
pub const NET_ERR_MALFORMED: u32 = 8;

/// `SetOption`: send small writes at once, its value 1, or gather them, 0.
pub const NET_OPT_NO_DELAY: u32 = 1;
/// `SetOption`: probe an idle connection every value seconds; 0 stops.
pub const NET_OPT_KEEP_ALIVE: u32 = 2;

/// `Info`'s state: the handshake has not completed.
pub const NET_STATE_CONNECTING: u32 = 0;
/// `Info`'s state: open both ways; a listener, a UDP socket or a ping channel, ready.
pub const NET_STATE_OPEN: u32 = 1;
/// `Info`'s state: the peer has ended its half; what it sent may still be read.
pub const NET_STATE_PEER_ENDED: u32 = 2;
/// `Info`'s state: this side has shut down its half.
pub const NET_STATE_SHUT_DOWN: u32 = 3;
/// `Info`'s state: the connection is over, ended or reset.
pub const NET_STATE_CLOSED: u32 = 4;

/// Bytes of a [`NetEndpoint`] on the wire.
pub const ENDPOINT_LEN: usize = 8;
/// Bytes of an `Info` reply.
pub const INFO_LEN: usize = 2 * ENDPOINT_LEN + 4;

/// An IPv4 address and a port: the address's four bytes in order, the port, two bytes of zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetEndpoint {
    /// `a.b.c.d` as `[a, b, c, d]`.
    pub addr: [u8; 4],
    /// The port, 0 where there is none.
    pub port: u16,
}

impl NetEndpoint {
    fn put(self, out: &mut [u8], at: usize) {
        out[at..at + 4].copy_from_slice(&self.addr);
        put_u16(out, at + 4, self.port);
        put_u16(out, at + 6, 0);
    }

    fn read(r: &mut Reader<'_>) -> Option<NetEndpoint> {
        let addr = r.bytes(4)?.try_into().ok()?;
        let port = r.u16()?;
        (r.u16()? == 0).then_some(NetEndpoint { addr, port })
    }
}

/// Build an outcome's or an accept's body: the local and peer endpoints.
pub fn build_addresses(out: &mut [u8], local: NetEndpoint, peer: NetEndpoint) -> Option<usize> {
    let out = out.get_mut(..2 * ENDPOINT_LEN)?;
    local.put(out, 0);
    peer.put(out, ENDPOINT_LEN);
    Some(out.len())
}

/// The local and peer endpoints of [`build_addresses`]'s body.
pub fn parse_addresses(body: &[u8]) -> Option<(NetEndpoint, NetEndpoint)> {
    let mut r = Reader::new(body);
    let pair = (NetEndpoint::read(&mut r)?, NetEndpoint::read(&mut r)?);
    r.finish()?;
    Some(pair)
}

/// Build an `Info` reply: the endpoints and a `NET_STATE_*`.
pub fn build_info(out: &mut [u8], local: NetEndpoint, peer: NetEndpoint, state: u32) -> Option<usize> {
    let out = out.get_mut(..INFO_LEN)?;
    local.put(out, 0);
    peer.put(out, ENDPOINT_LEN);
    put_u32(out, 2 * ENDPOINT_LEN, state);
    Some(INFO_LEN)
}

/// The endpoints and state of an `Info` reply.
pub fn parse_info(body: &[u8]) -> Option<(NetEndpoint, NetEndpoint, u32)> {
    let mut r = Reader::new(body);
    let info = (NetEndpoint::read(&mut r)?, NetEndpoint::read(&mut r)?, r.u32()?);
    r.finish()?;
    Some(info)
}

/// Build a count: a `Read`'s request, a `Write`'s reply.
pub fn build_count(out: &mut [u8], n: u32) -> Option<usize> {
    put_u32(out.get_mut(..4)?, 0, n);
    Some(4)
}

/// The count of [`build_count`]'s body.
pub fn parse_count(body: &[u8]) -> Option<u32> {
    let mut r = Reader::new(body);
    let n = r.u32()?;
    r.finish()?;
    Some(n)
}

/// Build a `SetOption` request: a `NET_OPT_*` and its value.
pub fn build_option(out: &mut [u8], option: u32, value: u32) -> Option<usize> {
    let out = out.get_mut(..8)?;
    put_u32(out, 0, option);
    put_u32(out, 4, value);
    Some(8)
}

/// The option and value of a `SetOption` request.
pub fn parse_option(body: &[u8]) -> Option<(u32, u32)> {
    let mut r = Reader::new(body);
    let pair = (r.u32()?, r.u32()?);
    r.finish()?;
    Some(pair)
}

/// Build a datagram with its peer, `SendTo`'s and `RecvFrom`'s; `None` past [`NET_DATAGRAM_MAX`].
pub fn build_datagram(out: &mut [u8], peer: NetEndpoint, bytes: &[u8]) -> Option<usize> {
    if bytes.len() > NET_DATAGRAM_MAX {
        return None;
    }
    let out = out.get_mut(..ENDPOINT_LEN + bytes.len())?;
    peer.put(out, 0);
    out[ENDPOINT_LEN..].copy_from_slice(bytes);
    Some(out.len())
}

/// The peer and bytes of [`build_datagram`]'s body. `None` past [`NET_DATAGRAM_MAX`].
pub fn parse_datagram(body: &[u8]) -> Option<(NetEndpoint, &[u8])> {
    let mut r = Reader::new(body);
    let peer = NetEndpoint::read(&mut r)?;
    let bytes = r.rest();
    (bytes.len() <= NET_DATAGRAM_MAX).then_some((peer, bytes))
}

/// Build an `Echo` request: its sequence number and payload. `None` past [`NET_ECHO_MAX`].
pub fn build_echo(out: &mut [u8], seq: u16, payload: &[u8]) -> Option<usize> {
    if payload.len() > NET_ECHO_MAX {
        return None;
    }
    let out = out.get_mut(..ECHO_HEADER_LEN + payload.len())?;
    put_u16(out, 0, seq);
    put_u16(out, 2, 0);
    out[ECHO_HEADER_LEN..].copy_from_slice(payload);
    Some(out.len())
}

/// The sequence number and payload of an `Echo` request.
pub fn parse_echo(body: &[u8]) -> Option<(u16, &[u8])> {
    let mut r = Reader::new(body);
    let seq = r.u16()?;
    (r.u16()? == 0).then_some(())?;
    let payload = r.rest();
    (payload.len() <= NET_ECHO_MAX).then_some((seq, payload))
}

/// Build an `Echo` reply: the round trip, in nanoseconds.
pub fn build_round_trip(out: &mut [u8], ns: u64) -> Option<usize> {
    put_u64(out.get_mut(..8)?, 0, ns);
    Some(8)
}

/// Build a `Cancel` request: the number of the request it withdraws.
pub fn build_cancel(out: &mut [u8], request_id: u64) -> Option<usize> {
    put_u64(out.get_mut(..8)?, 0, request_id);
    Some(8)
}

/// The request a `Cancel` withdraws.
pub fn parse_cancel(body: &[u8]) -> Option<u64> {
    let mut r = Reader::new(body);
    let id = r.u64()?;
    r.finish()?;
    Some(id)
}

/// The round trip of an `Echo` reply.
pub fn parse_round_trip(body: &[u8]) -> Option<u64> {
    let mut r = Reader::new(body);
    let ns = r.u64()?;
    r.finish()?;
    Some(ns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RS_MAX_BODY;

    const LOCAL: NetEndpoint = NetEndpoint { addr: [10, 0, 2, 15], port: 49_152 };
    const PEER: NetEndpoint = NetEndpoint { addr: [10, 0, 2, 2], port: 7 };

    #[test]
    fn addresses_and_info_round_trip_and_refuse_padding_set() {
        let mut out = [0u8; 32];
        let n = build_addresses(&mut out, LOCAL, PEER).unwrap();
        assert_eq!(&out[..8], &[10, 0, 2, 15, 0x00, 0xC0, 0, 0]);
        assert_eq!(parse_addresses(&out[..n]), Some((LOCAL, PEER)));
        let n = build_info(&mut out, LOCAL, PEER, NET_STATE_PEER_ENDED).unwrap();
        assert_eq!(parse_info(&out[..n]), Some((LOCAL, PEER, NET_STATE_PEER_ENDED)));
        out[6] = 1;
        assert_eq!(parse_info(&out[..n]), None, "an endpoint's padding is zero");
        assert_eq!(build_addresses(&mut out[..15], LOCAL, PEER), None);
    }

    #[test]
    fn a_datagram_is_held_to_its_bound() {
        let mut out = [0u8; RS_MAX_BODY];
        let most = [9u8; NET_DATAGRAM_MAX];
        let n = build_datagram(&mut out, PEER, &most).unwrap();
        assert_eq!(parse_datagram(&out[..n]), Some((PEER, &most[..])));
        assert_eq!(build_datagram(&mut out, PEER, &[9u8; NET_DATAGRAM_MAX + 1]), None);
        PEER.put(&mut out, 0);
        assert_eq!(parse_datagram(&out[..ENDPOINT_LEN + NET_DATAGRAM_MAX + 1]), None);
        assert_eq!(parse_datagram(&out[..ENDPOINT_LEN]), Some((PEER, &[][..])), "an empty datagram");
    }

    #[test]
    fn an_echo_is_held_to_its_bound() {
        let mut out = [0u8; RS_MAX_BODY];
        let n = build_echo(&mut out, 3, &[1u8; NET_ECHO_MAX]).unwrap();
        assert_eq!(parse_echo(&out[..n]), Some((3, &[1u8; NET_ECHO_MAX][..])));
        assert_eq!(build_echo(&mut out, 3, &[1u8; NET_ECHO_MAX + 1]), None);
        assert_eq!(parse_echo(&out[..4 + NET_ECHO_MAX + 1]), None);
        let n = build_round_trip(&mut out, 1_500_000).unwrap();
        assert_eq!(parse_round_trip(&out[..n]), Some(1_500_000));
    }

    #[test]
    fn parsers_survive_truncation_and_corruption() {
        use crate::fuzz::*;
        let mut out = [0u8; 64];
        let n = build_info(&mut out, LOCAL, PEER, NET_STATE_OPEN).unwrap();
        refuses_every_prefix(&out[..n], |b| parse_info(b).is_some());
        let n = build_addresses(&mut out, LOCAL, PEER).unwrap();
        refuses_every_prefix(&out[..n], |b| parse_addresses(b).is_some());
        let n = build_option(&mut out, NET_OPT_KEEP_ALIVE, 60).unwrap();
        assert_eq!(parse_option(&out[..n]), Some((NET_OPT_KEEP_ALIVE, 60)));
        refuses_every_prefix(&out[..n], |b| parse_option(b).is_some());
        let n = build_count(&mut out, 4000).unwrap();
        refuses_every_prefix(&out[..n], |b| parse_count(b).is_some());
        let n = build_round_trip(&mut out, 1).unwrap();
        refuses_every_prefix(&out[..n], |b| parse_round_trip(b).is_some());
        let n = build_datagram(&mut out, PEER, b"").unwrap();
        refuses_every_prefix(&out[..n], |b| parse_datagram(b).is_some());
        let n = build_echo(&mut out, 1, b"").unwrap();
        refuses_every_prefix(&out[..n], |b| parse_echo(b).is_some());
        let n = build_cancel(&mut out, 0x0102_0304_0506_0708).unwrap();
        assert_eq!(parse_cancel(&out[..n]), Some(0x0102_0304_0506_0708));
        assert_eq!(parse_cancel(&out[..n + 1]), None, "a byte past its number");
        refuses_every_prefix(&out[..n], |b| parse_cancel(b).is_some());
    }
}
