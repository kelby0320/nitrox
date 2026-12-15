//! A socket against a server played on the other end of a mock channel.

use super::*;
use libos::mock;
use librsproto::error::error_body;
use librsproto::net::parse_echo;
use librsproto::{RS_FLAG_ERROR, RS_FLAG_REPLY};
use std::vec;

/// The requests waiting at the server's end: `(op, request_id, body)`.
fn requests(ours: &Handle<Channel, Only>) -> Vec<(u16, u64, Vec<u8>)> {
    let mut got = Vec::new();
    let mut msg = Msg::new();
    while ours.recv(&mut msg).is_ok() {
        let m = decode(msg.payload()).unwrap();
        got.push((m.op, m.request_id, m.body.to_vec()));
    }
    got
}

fn reply(ours: &Handle<Channel, Only>, op: u16, id: u64, flags: u32, body: &[u8]) {
    reply_carrying(ours, op, id, flags, body, None);
}

fn reply_carrying(
    ours: &Handle<Channel, Only>,
    op: u16,
    id: u64,
    flags: u32,
    body: &[u8],
    ch: Option<Handle<Channel, Only>>,
) {
    let mut msg = Msg::new();
    let n = encode(msg.payload_mut(), op, id, RS_FLAG_REPLY | flags, body, 0).unwrap();
    msg.set_len(n).unwrap();
    let mut carried = Carried::new();
    if let Some(ch) = ch {
        assert!(carried.push(ch).is_ok());
    }
    ours.send(&msg, &mut carried).unwrap();
}

fn socket() -> (Socket, Handle<Channel, Only>) {
    mock::reset();
    let (client, ours) = Handle::pair(8).unwrap();
    (Socket::from_channel(client), ours)
}

fn soon() -> Deadline {
    Deadline::after(1_000_000).unwrap()
}

#[test]
fn a_read_cut_short_is_waited_for_again_and_not_asked_anew() {
    let (mut s, ours) = socket();
    let mut buf = [0u8; 8];
    assert_eq!(s.read(&mut buf, soon()), Err(Error::LATE));
    let asked = requests(&ours);
    assert_eq!(asked.len(), 1);
    let (op, id, _) = asked[0];
    assert_eq!(op, OP_NET_READ);
    assert_eq!(s.read(&mut buf, soon()), Err(Error::LATE));
    assert!(requests(&ours).is_empty(), "the held read waited for, not a second asked");
    reply(&ours, OP_NET_READ, id, 0, b"late but whole");
    assert_eq!(s.read(&mut buf, soon()), Ok(8));
    assert_eq!(&buf, b"late but");
    assert_eq!(s.read(&mut buf, soon()), Ok(6), "the rest of that reply, kept");
    assert_eq!(&buf[..6], b" whole");
    assert!(requests(&ours).is_empty());
}

#[test]
fn a_held_reads_reply_that_comes_during_a_write_is_kept_for_the_next_read() {
    let (mut s, ours) = socket();
    let mut buf = [0u8; 8];
    assert!(s.read(&mut buf, soon()).is_err());
    let read_id = requests(&ours)[0].1;
    reply(&ours, OP_NET_READ, read_id, 0, b"abc");
    let mut count = [0u8; 4];
    build_count(&mut count, 2).unwrap();
    reply(&ours, OP_NET_WRITE, read_id + 1, 0, &count);
    assert_eq!(s.write(b"hi", soon()), Ok(2));
    assert_eq!(s.read(&mut buf, soon()), Ok(3));
    assert_eq!(&buf[..3], b"abc");
    let asked: Vec<u16> = requests(&ours).iter().map(|r| r.0).collect();
    assert_eq!(asked, vec![OP_NET_WRITE], "no second read asked");
}

#[test]
fn a_refusal_carries_its_server_code() {
    let (mut s, ours) = socket();
    let mut body = [0u8; 16];
    let n = error_body(&mut body, KError::PeerClosed.as_i32(), NET_ERR_RESET, b"").unwrap();
    reply(&ours, OP_NET_WRITE, 1, RS_FLAG_ERROR, &body[..n]);
    let e = s.write(b"x", soon()).unwrap_err();
    assert_eq!(e, Error { kerror: KError::PeerClosed, code: NET_ERR_RESET });
    assert_eq!(e.words(), "connection reset");
}

#[test]
fn a_closed_server_end_is_peer_closed() {
    let (mut s, ours) = socket();
    assert_eq!(s.read(&mut [0u8; 4], soon()), Err(Error::LATE));
    drop(ours);
    assert_eq!(s.read(&mut [0u8; 4], soon()), Err(Error::kernel(KError::PeerClosed)), "the held read's wait");
    assert_eq!(s.info().map(|_| ()), Err(Error::kernel(KError::PeerClosed)), "a request's send");
}

#[test]
fn a_name_past_what_the_kernel_passes_is_refused_too_large_here() {
    let a = |n: usize| "a".repeat(n);
    assert!(name_suffix(&a(248), None).is_ok(), "dns/ and .tsm about 248: 256");
    assert_eq!(name_suffix(&a(249), None), Err(Error::kernel(KError::TooLarge)));
    let far = NetEndpoint { addr: [255; 4], port: 65_535 };
    assert!(name_suffix(&a(222), Some(far)).is_ok());
    assert_eq!(name_suffix(&a(223), Some(far)).map(|_| ()), Err(Error::kernel(KError::TooLarge)));
    assert_eq!(Error::kernel(KError::TooLarge).words(), "too long");
}

fn count_of(n: u32) -> [u8; 4] {
    let mut b = [0u8; 4];
    build_count(&mut b, n).unwrap();
    b
}

#[test]
fn write_all_asks_again_for_what_each_write_left() {
    let (mut s, ours) = socket();
    reply(&ours, OP_NET_WRITE, 1, 0, &count_of(3));
    reply(&ours, OP_NET_WRITE, 2, 0, &count_of(2));
    assert_eq!(s.write_all(b"hello"), Ok(()));
    let asked: Vec<(u64, Vec<u8>)> = requests(&ours).into_iter().map(|r| (r.1, r.2)).collect();
    assert_eq!(asked, [(1, b"hello".to_vec()), (2, b"lo".to_vec())]);
}

#[test]
fn a_write_is_cut_to_what_a_request_carries_and_one_cut_short_is_waited_for_again() {
    let (mut s, ours) = socket();
    let bytes = vec![b'w'; NET_BYTES_MAX + 1];
    assert_eq!(s.write(&bytes, soon()), Err(Error::LATE));
    let asked = requests(&ours);
    assert_eq!(asked.iter().map(|r| r.2.len()).collect::<Vec<_>>(), [NET_BYTES_MAX]);
    assert_eq!(s.write(&bytes[..5], soon()), Err(Error::OUTSTANDING), "bytes not beginning with its own");
    assert!(requests(&ours).is_empty(), "and nothing sent for them");
    reply(&ours, OP_NET_WRITE, asked[0].1, 0, &count_of(10));
    let more = [&bytes[..], b"more"].concat();
    assert_eq!(s.write(&more, soon()), Ok(10), "the held write's count, of bytes beginning with its own");
    assert!(requests(&ours).is_empty(), "not asked anew");
}

#[test]
fn a_read_asks_for_its_buffer_and_no_more_than_a_reply_carries() {
    let asked = |len: usize| {
        let (mut s, ours) = socket();
        let _ = s.read(&mut vec![0u8; len], soon());
        requests(&ours).iter().map(|r| parse_count(&r.2)).collect::<Vec<_>>()
    };
    assert_eq!(asked(10), [Some(10)]);
    assert_eq!(asked(NET_BYTES_MAX + 100), [Some(NET_BYTES_MAX as u32)]);
}

#[test]
fn recv_from_gives_the_datagram_and_its_sender_and_send_to_carries_both() {
    let (mut s, ours) = socket();
    let from = NetEndpoint { addr: [10, 0, 2, 2], port: 53 };
    let mut body = [0u8; 64];
    let n = build_datagram(&mut body, from, b"dgram").unwrap();
    reply(&ours, OP_NET_RECV_FROM, 1, 0, &body[..n]);
    let mut buf = [0u8; 3];
    assert_eq!(s.recv_from(&mut buf, soon()), Ok((3, from)), "cut to the buffer");
    assert_eq!(&buf, b"dgr");
    reply(&ours, OP_NET_SEND_TO, 2, 0, b"");
    assert_eq!(s.send_to(from, b"q", soon()), Ok(()));
    let asked = requests(&ours);
    assert_eq!(parse_datagram(&asked[1].2), Some((from, &b"q"[..])));
}

#[test]
fn an_accept_gives_the_connection_and_a_reply_without_one_is_invalid() {
    let (mut s, ours) = socket();
    let mut addrs = [0u8; 16];
    librsproto::net::build_addresses(&mut addrs, NetEndpoint::default(), NetEndpoint::default()).unwrap();
    let (conn, _theirs) = Handle::<Channel, Only>::pair(4).unwrap();
    reply_carrying(&ours, OP_NET_ACCEPT, 1, 0, &addrs, Some(conn));
    assert!(s.accept(soon()).is_ok());
    reply(&ours, OP_NET_ACCEPT, 2, 0, &addrs);
    assert_eq!(s.accept(soon()).err(), Some(Error::kernel(KError::InvalidArgument)));
    reply(&ours, OP_NET_CLONE, 3, 0, b"");
    assert_eq!(s.try_clone().err(), Some(Error::kernel(KError::InvalidArgument)));
}

#[test]
fn an_echo_carries_its_number_and_one_after_an_echo_cut_short_is_its_own() {
    let (mut s, ours) = socket();
    assert_eq!(s.echo(0, b"pay", soon()), Err(Error::LATE));
    let mut rt = [0u8; 8];
    librsproto::net::build_round_trip(&mut rt, 123).unwrap();
    reply(&ours, OP_NET_ECHO, 1, 0, &rt);
    librsproto::net::build_round_trip(&mut rt, 456).unwrap();
    reply(&ours, OP_NET_ECHO, 2, 0, &rt);
    assert_eq!(s.echo(1, b"pay", soon()), Ok(456), "not the first echo's round trip");
    let seqs: Vec<Option<u16>> = requests(&ours).iter().map(|r| parse_echo(&r.2).map(|e| e.0)).collect();
    assert_eq!(seqs, [Some(0), Some(1)]);
}

#[test]
fn a_reply_held_for_one_request_is_never_another_ops() {
    let (mut s, ours) = socket();
    let mut buf = [0u8; 16];
    assert!(s.recv_from(&mut buf, soon()).is_err());
    let mut body = [0u8; 64];
    let n = build_datagram(&mut body, NetEndpoint::default(), b"old").unwrap();
    reply(&ours, OP_NET_RECV_FROM, 1, 0, &body[..n]);
    reply(&ours, OP_NET_RECV, 2, 0, b"new");
    assert_eq!(s.recv_datagram(&mut buf, soon()), Ok(3));
    assert_eq!(&buf[..3], b"new");
    assert!(s.recv_datagram(&mut buf, soon()).is_err(), "and nothing kept to answer the next");
}

#[test]
fn an_address_parses_only_as_a_dotted_quad() {
    assert_eq!(parse_address("10.0.2.15"), Some([10, 0, 2, 15]));
    assert_eq!(parse_address("10.0.2"), None);
    assert_eq!(parse_address("gate.nitrox.test"), None);
}

#[test]
fn each_server_code_says_its_own_words() {
    let said = |code, kerror| Error { kerror, code }.words();
    assert_eq!(said(NET_ERR_REFUSED, KError::PeerClosed), "connection refused");
    assert_eq!(said(NET_ERR_UNREACHABLE, KError::NotFound), "no interface reaches the address");
    assert_eq!(said(NET_ERR_ADDR_IN_USE, KError::AlreadyExists), "the port is in use");
    assert_eq!(said(NET_ERR_TOO_MANY, KError::WouldBlock), "the network stack holds as many sockets as it can");
    assert_eq!(said(NET_ERR_OUTSTANDING, KError::WouldBlock), "another request is outstanding");
    assert_eq!(said(NET_ERR_SHUT_DOWN, KError::InvalidArgument), "the socket's writing half is shut down");
    assert_eq!(said(NET_ERR_MALFORMED, KError::InvalidArgument), "a malformed request");
    assert_eq!(said(0, KError::TimedOut), "timed out");
    assert_eq!(said(0, KError::PeerClosed), "the socket has closed");
}

/// A doorbell: the end to ring, and the socket's.
fn bell(s: &mut Socket) -> Handle<Channel, Only> {
    let (ring, wait) = Handle::pair(4).unwrap();
    s.set_bell(wait);
    ring
}

fn ring(ring: &Handle<Channel, Only>) {
    ring.send(&Msg::new(), &mut Carried::new()).unwrap();
}

#[test]
fn a_ring_ends_a_held_requests_wait_and_the_request_stays_held() {
    let (mut s, ours) = socket();
    let ringer = bell(&mut s);
    ring(&ringer);
    let mut buf = [0u8; 8];
    assert_eq!(s.read(&mut buf, Deadline::NEVER), Err(Error::RUNG), "ended though it has no deadline");
    let asked = requests(&ours);
    assert_eq!(asked.len(), 1);
    reply(&ours, OP_NET_READ, asked[0].1, 0, b"after");
    assert_eq!(s.read(&mut buf, soon()), Ok(5), "the held read's reply");
    assert!(requests(&ours).is_empty(), "not asked anew");
}

#[test]
fn a_request_answered_at_once_leaves_the_ring_for_one_held() {
    let (mut s, ours) = socket();
    let ringer = bell(&mut s);
    ring(&ringer);
    let mut info = [0u8; librsproto::net::INFO_LEN];
    librsproto::net::build_info(&mut info, NetEndpoint::default(), NetEndpoint::default(), 1).unwrap();
    reply(&ours, OP_NET_INFO, 1, 0, &info);
    assert!(s.info().is_ok(), "an Info answered");
    assert_eq!(s.read(&mut [0u8; 4], soon()), Err(Error::RUNG), "the ring kept for a held request");
}

#[test]
fn a_bell_whose_ringer_has_gone_is_let_go() {
    let (mut s, _ours) = socket();
    drop(bell(&mut s));
    assert_eq!(s.read(&mut [0u8; 4], soon()), Err(Error::LATE));
}

#[test]
fn a_peek_is_read_again_and_asks_nothing_more() {
    let (mut s, ours) = socket();
    reply(&ours, OP_NET_READ, 1, 0, b"peeked");
    reply(&ours, OP_NET_READ, 2, 0, b"next");
    let mut buf = [0u8; 16];
    assert_eq!(s.peek(&mut buf, soon()), Ok(6));
    assert_eq!(s.read(&mut buf, soon()), Ok(6));
    assert_eq!(&buf[..6], b"peeked");
    assert_eq!(s.read(&mut buf, soon()), Ok(4), "the read took them");
    let from = NetEndpoint { addr: [10, 0, 2, 2], port: 53 };
    let mut d = [0u8; 64];
    let n = build_datagram(&mut d, from, b"dgram").unwrap();
    reply(&ours, OP_NET_RECV_FROM, 3, 0, &d[..n]);
    let n = build_datagram(&mut d, from, b"second").unwrap();
    reply(&ours, OP_NET_RECV_FROM, 4, 0, &d[..n]);
    assert_eq!(s.peek_from(&mut buf, soon()), Ok((5, from)));
    assert_eq!(s.recv_from(&mut buf, soon()), Ok((5, from)), "the same datagram");
    assert_eq!(s.recv_from(&mut buf, soon()), Ok((6, from)), "and then the next");
    assert_eq!(requests(&ours).len(), 4, "a request for each taken");
}

#[test]
fn an_accepted_socket_keeps_its_addresses() {
    let (mut s, ours) = socket();
    let (local, peer) =
        (NetEndpoint { addr: [127, 0, 0, 1], port: 80 }, NetEndpoint { addr: [127, 0, 0, 1], port: 50_000 });
    let mut addrs = [0u8; 16];
    librsproto::net::build_addresses(&mut addrs, local, peer).unwrap();
    let (conn, _theirs) = Handle::<Channel, Only>::pair(4).unwrap();
    reply_carrying(&ours, OP_NET_ACCEPT, 1, 0, &addrs, Some(conn));
    let (accepted, said) = s.accept(soon()).unwrap();
    assert_eq!(accepted.addresses(), Some(said));
    assert_eq!(said, Addresses { local, peer });
    assert_eq!(s.addresses(), None, "a socket from a channel alone knows none");
}

#[test]
fn a_write_asked_again_keeps_the_bytes_it_was_first_asked_with() {
    let (mut s, ours) = socket();
    assert_eq!(s.write(b"short", soon()), Err(Error::LATE));
    assert_eq!(s.write(b"short and more", soon()), Err(Error::LATE), "waited for again");
    let id = requests(&ours)[0].1;
    reply(&ours, OP_NET_WRITE, id, 0, &count_of(5));
    assert_eq!(s.write(b"short", soon()), Ok(5), "still the request for \"short\"");
}

#[test]
fn with_a_bell_a_reply_kept_for_another_held_request_ends_the_wait() {
    let (mut s, ours) = socket();
    assert_eq!(s.write(b"held", soon()), Err(Error::LATE));
    let write = requests(&ours)[0].1;
    let _ringer = bell(&mut s);
    reply(&ours, OP_NET_WRITE, write, 0, &count_of(4));
    assert_eq!(s.read(&mut [0u8; 4], Deadline::NEVER), Err(Error::KEPT), "the write's reply came: its thread is told");
    assert_eq!(s.write(b"held", soon()), Ok(4), "kept for it");
    assert_eq!(requests(&ours).len(), 1, "a read asked, and nothing asked anew");
}

#[test]
fn a_timeout_the_server_says_is_not_a_deadline_that_ended_the_wait() {
    let (mut s, ours) = socket();
    let mut body = [0u8; 16];
    let n = error_body(&mut body, KError::TimedOut.as_i32(), 0, b"").unwrap();
    reply(&ours, OP_NET_ECHO, 1, RS_FLAG_ERROR, &body[..n]);
    let said = s.echo(0, b"p", soon());
    assert_eq!(said, Err(Error::kernel(KError::TimedOut)), "the server's");
    assert_ne!(said, Err(Error::LATE));
    assert_eq!(s.echo(1, b"p", soon()), Err(Error::LATE), "a deadline's");
    assert_eq!(requests(&ours).len(), 2, "the answered echo not waited for again");
    assert_eq!(Error::LATE.words(), "timed out");
}

/// A refusal of `op`'s request `id`, `kerror` and no server code.
fn refuse(ours: &Handle<Channel, Only>, op: u16, id: u64, kerror: KError) {
    let mut body = [0u8; 16];
    let n = error_body(&mut body, kerror.as_i32(), 0, b"").unwrap();
    reply(ours, op, id, RS_FLAG_ERROR, &body[..n]);
}

#[test]
fn a_write_withdrawn_before_its_answer_sent_nothing_and_the_next_is_asked_anew() {
    let (mut s, ours) = socket();
    assert_eq!(s.write(b"first", soon()), Err(Error::LATE));
    reply(&ours, OP_NET_CANCEL, 2, 0, b"");
    assert_eq!(s.withdraw(), Ok(None), "dropped by the server");
    let asked = requests(&ours);
    assert_eq!(asked.iter().map(|r| r.0).collect::<Vec<_>>(), [OP_NET_WRITE, OP_NET_CANCEL]);
    assert_eq!(librsproto::net::parse_cancel(&asked[1].2), Some(asked[0].1), "the held write named");
    reply(&ours, OP_NET_WRITE, 3, 0, &count_of(6));
    assert_eq!(s.write(b"second", soon()), Ok(6), "other bytes, asked anew");
    assert_eq!(s.withdraw(), Ok(None), "nothing held");
}

#[test]
fn a_write_answered_before_its_withdrawal_gives_its_count() {
    let (mut s, ours) = socket();
    assert_eq!(s.write(b"first", soon()), Err(Error::LATE));
    reply(&ours, OP_NET_WRITE, 1, 0, &count_of(5));
    refuse(&ours, OP_NET_CANCEL, 2, KError::NotFound);
    assert_eq!(s.withdraw(), Ok(Some(count_of(5).to_vec())), "its reply came ahead of the refusal");
    let (mut kept, ours) = socket();
    assert_eq!(kept.write(b"first", soon()), Err(Error::LATE));
    reply(&ours, OP_NET_WRITE, 1, 0, &count_of(5));
    let _ = kept.read(&mut [0u8; 4], soon());
    assert_eq!(kept.withdraw(), Ok(Some(count_of(5).to_vec())), "kept while a read waited");
    assert_eq!(requests(&ours).iter().map(|r| r.0).collect::<Vec<_>>(), [OP_NET_WRITE, OP_NET_READ], "no cancel");
}

#[test]
fn a_datagram_cut_short_is_withdrawn_as_a_write_is() {
    let (mut s, ours) = socket();
    let to = NetEndpoint { addr: [10, 0, 2, 2], port: 53 };
    assert_eq!(s.send_to(to, b"q", soon()), Err(Error::LATE));
    reply(&ours, OP_NET_CANCEL, 2, 0, b"");
    assert_eq!(s.withdraw(), Ok(None));
    assert_eq!(requests(&ours).iter().map(|r| r.0).collect::<Vec<_>>(), [OP_NET_SEND_TO, OP_NET_CANCEL]);
}

#[test]
fn an_empty_write_asks_nothing_and_takes_nothing() {
    let (mut s, ours) = socket();
    assert_eq!(s.write(b"", soon()), Ok(0));
    assert!(requests(&ours).is_empty());
    reply(&ours, OP_NET_WRITE, 1, 0, &count_of(4));
    assert_eq!(s.write(b"data", soon()), Ok(4), "the next write its own");
}

#[test]
fn a_datagram_reply_that_does_not_read_is_not_kept() {
    let (mut s, ours) = socket();
    reply(&ours, OP_NET_RECV_FROM, 1, 0, b"x");
    let mut buf = [0u8; 16];
    assert_eq!(s.recv_from(&mut buf, soon()).map(|r| r.0), Err(Error::kernel(KError::InvalidArgument)));
    let from = NetEndpoint { addr: [10, 0, 2, 2], port: 53 };
    let mut d = [0u8; 64];
    let n = build_datagram(&mut d, from, b"good").unwrap();
    reply(&ours, OP_NET_RECV_FROM, 2, 0, &d[..n]);
    assert_eq!(s.recv_from(&mut buf, soon()), Ok((4, from)), "asked anew");
    assert_eq!(requests(&ours).len(), 2);
}

#[test]
fn a_request_answered_at_once_is_never_cut_short_by_a_ring() {
    let (mut s, _ours) = socket();
    let ringer = bell(&mut s);
    ring(&ringer);
    // No reply comes: a call waits for one with no deadline, and the mock refuses a wait that can
    // never end. One cut short by the ring would instead come back `RUNG`.
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.info().err()));
    assert_ne!(asked.ok().flatten(), Some(Error::RUNG));
}

/// A namespace whose server at `/svc/net` answers with a channel, its outcome already sent: the
/// namespace and the server's end.
fn net_answering() -> (Ref<'static, Namespace, libos::NsReadOnly>, Handle<Channel, Only>) {
    mock::reset();
    let (ns, peer) = mock::answering("/svc/net");
    // SAFETY: the mock's handles, open for the test's life, the peer's alone ours to close.
    let (ns, peer) = unsafe {
        (Ref::from_raw(libkern::RawHandle(ns), Rights::LOOKUP), Handle::from_raw(libkern::RawHandle(peer), rights()))
    };
    let mut addrs = [0u8; 16];
    let at = NetEndpoint { addr: [10, 0, 2, 2], port: 7 };
    librsproto::net::build_addresses(&mut addrs, at, at).unwrap();
    reply(&peer, OP_NET_OUTCOME, 0, 0, &addrs);
    (ns, peer)
}

/// **An open waits out the kernel's refusals of its lookup** until its deadline.
#[test]
fn an_open_retries_the_kernels_refusal_until_its_deadline() {
    let (ns, _peer) = net_answering();
    mock::refuse_next_lookups(2);
    assert!(Socket::open(ns, "/svc/net/tcp/10.0.2.2:7", Deadline::after(1_000_000_000).unwrap()).is_ok());
    assert!(mock::sleeps() >= 2, "a wait between each");
    let (ns, _peer) = net_answering();
    mock::refuse_next_lookups(u32::MAX);
    let late = Socket::open(ns, "/svc/net/tcp/10.0.2.2:7", Deadline::after(50_000_000).unwrap()).err();
    assert_eq!(late.map(|e| e.kerror), Some(KError::WouldBlock), "the refusal, past the deadline");
}

/// **netstack's own refusal, its outcome, is returned**, not retried.
#[test]
fn an_open_netstack_refuses_is_not_retried() {
    mock::reset();
    let (ns, peer) = mock::answering("/svc/net");
    // SAFETY: as in `net_answering`.
    let (ns, peer) = unsafe {
        (
            Ref::<Namespace, libos::NsReadOnly>::from_raw(libkern::RawHandle(ns), Rights::LOOKUP),
            Handle::<Channel, Only>::from_raw(libkern::RawHandle(peer), rights()),
        )
    };
    let mut body = [0u8; 16];
    let n = error_body(&mut body, KError::WouldBlock.as_i32(), NET_ERR_TOO_MANY, b"").unwrap();
    reply(&peer, OP_NET_OUTCOME, 0, RS_FLAG_ERROR, &body[..n]);
    let refused = Socket::open(ns, "/svc/net/tcp/10.0.2.2:7", soon()).err();
    assert_eq!(refused, Some(Error { kerror: KError::WouldBlock, code: NET_ERR_TOO_MANY }));
    assert_eq!(mock::sleeps(), 0, "asked once");
}

/// **A name lookup waits out a refusal for 12 s**, past which it is refused as it was.
#[test]
fn a_name_lookup_retries_its_refusals_for_twelve_seconds() {
    mock::reset();
    let ns = mock::served("/svc/net");
    // SAFETY: the mock's namespace, open for the test's life.
    let ns = unsafe { Ref::<Namespace, libos::NsReadOnly>::from_raw(libkern::RawHandle(ns), Rights::LOOKUP) };
    mock::refuse_next_lookups(u32::MAX);
    let start = libos::time::now().unwrap();
    let refused = lookup(ns, "/svc/net", "example.test", None).err();
    assert_eq!(refused.map(|e| e.kerror), Some(KError::WouldBlock));
    let took = libos::time::now().unwrap() - start;
    assert!((12_000_000_000..12_100_000_000).contains(&took), "12 s, and one wait past it: {took} ns");
}
