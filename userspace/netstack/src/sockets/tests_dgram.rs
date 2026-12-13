//! UDP's sockets and pings against a peer's smoltcp interface on the wire.

use super::wire::{OURS, PEER, Wire};
use super::*;
use librsproto::net::{build_datagram, build_echo, parse_datagram, parse_round_trip};
use smoltcp::socket::udp;

fn bind(w: &mut Wire, port: u16) -> SocketHandle {
    let buffer = || udp::PacketBuffer::new(std::vec![udp::PacketMetadata::EMPTY; 8], std::vec![0; 8192]);
    let mut s = udp::Socket::new(buffer(), buffer());
    s.bind(port).unwrap();
    w.peer_sockets.add(s)
}

fn peer(w: &mut Wire, h: SocketHandle) -> &mut udp::Socket<'static> {
    w.peer_sockets.get_mut(h)
}

fn body(o: &Out) -> &[u8] {
    match &o.answer {
        Answer::Body(b) => b,
        a => panic!("{a:?}"),
    }
}

fn ready(w: &mut Wire, asked: Asked) -> usize {
    let chan = w.open(asked).unwrap();
    assert!(matches!(w.until(chan, OP_NET_OUTCOME, 1, 10).map(|o| o.answer), Some(Answer::Body(_))));
    chan
}

#[test]
fn a_socket_with_a_default_peer_sends_to_it_and_hears_only_it() {
    let mut w = Wire::new(4);
    let (dns, other) = (bind(&mut w, 53), bind(&mut w, 54));
    let chan = ready(&mut w, Asked::Udp(Some((PEER, 53))));
    w.ask(chan, OP_NET_SEND, 1, b"query");
    assert!(w.until(chan, OP_NET_SEND, 5, 10).is_some());
    for _ in 0..5 {
        w.step(10);
    }
    let (got, from) = peer(&mut w, dns).recv().map(|(d, m)| (d.to_vec(), m.endpoint)).unwrap();
    assert_eq!((&got[..], from.addr), (&b"query"[..], IpAddress::Ipv4(OURS)));
    peer(&mut w, other).send_slice(b"stray", from).unwrap();
    for _ in 0..3 {
        w.step(10);
    }
    peer(&mut w, dns).send_slice(b"answer", from).unwrap();
    w.ask(chan, OP_NET_RECV, 2, b"");
    assert_eq!(body(&w.until(chan, OP_NET_RECV, 10, 10).unwrap()), b"answer", "the stray dropped");
}

#[test]
fn a_datagram_received_is_taken_only_once_its_reply_is_sent_with_its_sender() {
    let mut w = Wire::new(4);
    let theirs = bind(&mut w, 99);
    let chan = ready(&mut w, Asked::UdpBind(None, 5000));
    assert_eq!(w.open(Asked::UdpBind(None, 5000)).map(|_| ()), Err(Refusal::ADDR_IN_USE));
    let to = IpEndpoint::new(IpAddress::Ipv4(OURS), 5000);
    peer(&mut w, theirs).send_slice(b"one", to).unwrap();
    peer(&mut w, theirs).send_slice(b"two", to).unwrap();
    for _ in 0..5 {
        w.step(10);
    }
    w.ask(chan, OP_NET_RECV_FROM, 1, b"");
    let (first, again) = (w.offered(), w.offered());
    assert_eq!(parse_datagram(body(&first[0])).map(|d| d.1), Some(&b"one"[..]));
    assert_eq!(body(&first[0]), body(&again[0]), "not sent: offered again");
    w.sent(&again[0]);
    w.ask(chan, OP_NET_RECV_FROM, 2, b"");
    let next = w.pass();
    let (sender, bytes) = parse_datagram(body(&next[0])).unwrap();
    assert_eq!((sender, bytes), (NetEndpoint { addr: PEER.octets(), port: 99 }, &b"two"[..]));
}

#[test]
fn a_datagram_to_an_address_no_interface_reaches_is_unreachable() {
    let mut w = Wire::new(4);
    w.nic.lease_for_test(smoltcp::wire::Ipv4Cidr::new(OURS, 24), None, &[]);
    let chan = ready(&mut w, Asked::Udp(None));
    let mut body = [0u8; 64];
    let far = NetEndpoint { addr: [8, 8, 8, 8], port: 53 };
    let n = build_datagram(&mut body, far, b"q").unwrap();
    w.ask(chan, OP_NET_SEND_TO, 1, &body[..n]);
    assert_eq!(w.pass()[0].answer, Answer::Refused(Refusal::UNREACHABLE));
    assert_eq!(w.ask(chan, OP_NET_SEND, 2, b"q")[0].answer, Answer::Refused(Refusal::NOT_YET), "no default peer");
}

#[test]
fn an_echo_is_answered_with_its_round_trip() {
    let mut w = Wire::new(4);
    let chan = ready(&mut w, Asked::Ping(PEER));
    let mut req = [0u8; 64];
    let n = build_echo(&mut req, 1, b"ping").unwrap();
    w.ask(chan, OP_NET_ECHO, 1, &req[..n]);
    let o = w.until(chan, OP_NET_ECHO, 10, 10).expect("an echo answered");
    assert!(parse_round_trip(body(&o)).is_some_and(|ns| ns > 0 && ns < 1_000_000_000));
}

#[test]
fn an_echo_unanswered_times_out_at_5_s_and_not_before() {
    let mut w = Wire::new(4);
    let chan = ready(&mut w, Asked::Ping(PEER));
    w.cut = true;
    let mut req = [0u8; 64];
    let n = build_echo(&mut req, 1, b"ping").unwrap();
    w.ask(chan, OP_NET_ECHO, 1, &req[..n]);
    let asked = w.now;
    w.pass();
    assert_eq!(w.sockets.due(), Some(asked + Duration::from_secs(5)));
    while w.now < asked + Duration::from_millis(4_900) {
        w.step(100);
        assert!(w.pass().is_empty());
    }
    let o = w.until(chan, OP_NET_ECHO, 3, 100).unwrap();
    assert_eq!(o.answer, Answer::Refused(Refusal::TIMED_OUT));
}

#[test]
fn datagrams_and_echoes_past_their_bounds_are_too_large_and_at_them_held() {
    let mut w = Wire::new(4);
    let chan = ready(&mut w, Asked::Udp(Some((PEER, 53))));
    let bytes = |n: usize| std::vec![b'x'; n];
    let too_large = Answer::Refused(Refusal::TOO_LARGE);
    assert_eq!(w.ask(chan, OP_NET_SEND, 1, &bytes(NET_DATAGRAM_MAX + 1))[0].answer, too_large);
    assert!(w.ask(chan, OP_NET_SEND, 2, &bytes(NET_DATAGRAM_MAX)).is_empty(), "held");
    w.pass();
    let mut to = std::vec![0u8; ENDPOINT_LEN + NET_DATAGRAM_MAX];
    build_datagram(&mut to, NetEndpoint { addr: PEER.octets(), port: 53 }, &bytes(NET_DATAGRAM_MAX)).unwrap();
    assert!(w.ask(chan, OP_NET_SEND_TO, 3, &to).is_empty(), "held");
    w.pass();
    to.push(b'x');
    assert_eq!(w.ask(chan, OP_NET_SEND_TO, 4, &to)[0].answer, too_large);
    let ping = ready(&mut w, Asked::Ping(PEER));
    let mut echo = std::vec![0u8; ECHO_HEADER_LEN + NET_ECHO_MAX];
    build_echo(&mut echo, 1, &bytes(NET_ECHO_MAX)).unwrap();
    let mut past = echo.clone();
    past.push(b'x');
    assert_eq!(w.ask(ping, OP_NET_ECHO, 5, &past)[0].answer, too_large);
    assert!(w.ask(ping, OP_NET_ECHO, 6, &echo).is_empty(), "held");
}

#[test]
fn a_recv_with_no_default_peer_is_refused_at_once() {
    let mut w = Wire::new(4);
    let chan = ready(&mut w, Asked::Udp(None));
    assert_eq!(w.ask(chan, OP_NET_RECV, 1, b"")[0].answer, Answer::Refused(Refusal::NOT_YET));
}

#[test]
fn an_echo_whose_timeout_cannot_be_sent_is_offered_again_in_10_ms() {
    let mut w = Wire::new(4);
    let chan = ready(&mut w, Asked::Ping(PEER));
    w.cut = true;
    let mut req = [0u8; 64];
    let n = build_echo(&mut req, 1, b"ping").unwrap();
    w.ask(chan, OP_NET_ECHO, 1, &req[..n]);
    for _ in 0..52 {
        w.step(100);
        w.offered();
    }
    assert!(w.sockets.due().is_some_and(|d| d < w.now), "past its 5 s, its answer offered and not sent");
    w.sockets.unsent(w.now);
    assert_eq!(w.sockets.due(), Some(w.now + Duration::from_millis(10)), "not at once");
    let o = w.offered().into_iter().find(|o| o.chan == chan).unwrap();
    assert_eq!(o.answer, Answer::Refused(Refusal::TIMED_OUT), "offered again");
    w.sent(&o);
    assert_eq!(w.sockets.due(), None);
}

#[test]
fn a_datagram_past_its_bound_is_cut_to_it_not_answered_empty() {
    let mut w = super::wire::Wire::sending(4, 1518);
    let theirs = bind(&mut w, 99);
    let chan = ready(&mut w, Asked::UdpBind(None, 5000));
    let to = IpEndpoint::new(IpAddress::Ipv4(OURS), 5000);
    peer(&mut w, theirs).send_slice(&[3u8; NET_DATAGRAM_MAX + 4], to).unwrap();
    for _ in 0..5 {
        w.step(10);
    }
    w.ask(chan, OP_NET_RECV_FROM, 1, b"");
    let got = w.until(chan, OP_NET_RECV_FROM, 5, 10).expect("received");
    let (_, bytes) = parse_datagram(body(&got)).expect("a datagram, not an empty body");
    assert_eq!(bytes.len(), NET_DATAGRAM_MAX, "cut to the bound, as a smaller buffer cuts it");
}
