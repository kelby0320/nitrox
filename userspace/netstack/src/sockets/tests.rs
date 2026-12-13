//! TCP's sockets against a peer's smoltcp interface on the wire.

use super::wire::{OURS, PEER, Wire};
use super::*;
use librsproto::net::{NET_STATE_SHUT_DOWN, OP_NET_CANCEL, build_count, parse_addresses, parse_count, parse_info};
use std::vec::Vec;

fn peer_socket() -> tcp::Socket<'static> {
    tcp::Socket::new(tcp::SocketBuffer::new(std::vec![0; 4096]), tcp::SocketBuffer::new(std::vec![0; 65_535]))
}

fn listen(w: &mut Wire, port: u16) -> SocketHandle {
    let mut s = peer_socket();
    s.listen(port).unwrap();
    w.peer_sockets.add(s)
}

fn dial(w: &mut Wire, port: u16, from: u16) -> SocketHandle {
    let mut s = peer_socket();
    s.connect(w.peer.context(), (IpAddress::Ipv4(OURS), port), from).unwrap();
    w.peer_sockets.add(s)
}

fn peer(w: &mut Wire, h: SocketHandle) -> &mut tcp::Socket<'static> {
    w.peer_sockets.get_mut(h)
}

fn count(n: u32) -> Vec<u8> {
    let mut b = std::vec![0; 4];
    build_count(&mut b, n).unwrap();
    b
}

fn body(o: &Out) -> &[u8] {
    match &o.answer {
        Answer::Body(b) | Answer::Channel { body: b, .. } => b,
        Answer::Refused(r) => panic!("refused {r:?}"),
    }
}

/// A connection to the peer's port 7, its outcome sent.
fn connected(w: &mut Wire) -> (usize, SocketHandle) {
    let theirs = listen(w, 7);
    let chan = w.open(Asked::Tcp(PEER, 7)).unwrap();
    let ready = w.until(chan, OP_NET_OUTCOME, 50, 10).expect("an outcome");
    let (local, peer) = parse_addresses(body(&ready)).unwrap();
    assert_eq!((local.addr, peer), (OURS.octets(), NetEndpoint { addr: PEER.octets(), port: 7 }));
    assert!(local.port >= crate::route::EPHEMERAL);
    (chan, theirs)
}

#[test]
fn a_connection_is_ready_then_carries_bytes_both_ways() {
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    assert!(w.ask(chan, OP_NET_WRITE, 1, b"hello").is_empty(), "held for the pass");
    let wrote = w.until(chan, OP_NET_WRITE, 5, 10).unwrap();
    assert_eq!(parse_count(body(&wrote)), Some(5));
    for _ in 0..5 {
        w.step(10);
    }
    let mut got = [0u8; 16];
    assert_eq!(peer(&mut w, theirs).recv_slice(&mut got), Ok(5));
    assert_eq!(&got[..5], b"hello");
    peer(&mut w, theirs).send_slice(b"world").unwrap();
    w.ask(chan, OP_NET_READ, 2, &count(100));
    let read = w.until(chan, OP_NET_READ, 10, 10).unwrap();
    assert_eq!((read.request_id, body(&read)), (2, &b"world"[..]));
    let info = w.ask(chan, OP_NET_INFO, 3, b"");
    assert_eq!(parse_info(body(&info[0])).map(|i| i.2), Some(NET_STATE_OPEN));
}

#[test]
fn a_connect_nothing_listens_at_is_refused_and_its_channel_released() {
    let mut w = Wire::new(4);
    let chan = w.open(Asked::Tcp(PEER, 9)).unwrap();
    let o = w.until(chan, OP_NET_OUTCOME, 50, 10).expect("an outcome");
    assert_eq!(o.answer, Answer::Refused(Refusal::REFUSED));
    assert_eq!(Refusal::REFUSED, Refusal { kerror: KError::PeerClosed, code: NET_ERR_REFUSED });
    assert!(!w.sockets.has(chan), "the server's end closed once the outcome went");
}

#[test]
fn a_connect_unanswered_times_out_at_30_s_and_not_before() {
    let mut w = Wire::new(4);
    w.cut = true;
    let start = w.now;
    let chan = w.open(Asked::Tcp(PEER, 7)).unwrap();
    assert_eq!(w.sockets.due(), Some(start + Duration::from_secs(30)));
    while w.now < start + Duration::from_millis(29_900) {
        w.step(100);
        assert!(w.pass().is_empty(), "nothing before 30 s, at {}", w.now - start);
    }
    let o = w.until(chan, OP_NET_OUTCOME, 3, 100).expect("an outcome at 30 s");
    assert_eq!(o.answer, Answer::Refused(Refusal::TIMED_OUT));
}

#[test]
fn an_address_no_interface_reaches_is_unreachable_at_once() {
    let mut w = Wire::new(4);
    let far = core::net::Ipv4Addr::new(8, 8, 8, 8);
    w.nic.lease_for_test(smoltcp::wire::Ipv4Cidr::new(OURS, 24), None, &[]);
    assert_eq!(w.open(Asked::Tcp(far, 53)).map(|_| ()), Err(Refusal::UNREACHABLE));
    assert!(w.open(Asked::Tcp(PEER, 53)).is_ok(), "its own subnet needs no route");
}

#[test]
fn the_cap_refuses_one_past_it_too_many_and_a_close_frees_a_slot() {
    let mut w = Wire::new(2);
    let first = w.open(Asked::TcpListen(None, 80)).unwrap();
    w.open(Asked::TcpListen(None, 81)).unwrap();
    let past = w.open(Asked::TcpListen(None, 82)).map(|_| ());
    assert_eq!(past, Err(Refusal { kerror: KError::WouldBlock, code: NET_ERR_TOO_MANY }));
    w.close(first);
    assert!(w.open(Asked::TcpListen(None, 82)).is_ok());
    assert_eq!(w.open(Asked::TcpListen(None, 81)).map(|_| ()), Err(Refusal::TOO_MANY), "the cap before the port");
}

#[test]
fn a_reads_bytes_are_taken_only_once_its_reply_is_sent() {
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    peer(&mut w, theirs).send_slice(b"abc").unwrap();
    for _ in 0..5 {
        w.step(10);
    }
    w.ask(chan, OP_NET_READ, 4, &count(2));
    let first = w.offered();
    let again = w.offered();
    assert_eq!((body(&first[0]), body(&again[0])), (&b"ab"[..], &b"ab"[..]), "not sent: offered again");
    w.sent(&again[0]);
    assert!(w.offered().is_empty(), "the read answered");
    w.ask(chan, OP_NET_READ, 5, &count(10));
    assert_eq!(body(&w.pass()[0]), b"c", "what follows what was sent");
}

#[test]
fn a_write_is_held_while_none_fit_and_answered_once_the_peer_reads() {
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    let block = [7u8; librsproto::net::NET_BYTES_MAX];
    let mut id = 10;
    let mut queued = 0;
    loop {
        id += 1;
        w.ask(chan, OP_NET_WRITE, id, &block);
        let answered = (0..20).find_map(|_| {
            w.step(10);
            w.pass().into_iter().find(|o| o.op == OP_NET_WRITE)
        });
        let Some(o) = answered else { break };
        let n = parse_count(body(&o)).unwrap() as usize;
        assert!(n > 0, "a write answered with nothing taken, not held");
        queued += n;
        assert!(queued < 1 << 20, "a write never held");
    }
    assert!(queued >= 32 * 1024, "our buffer filled first: {queued}");
    let mut sink = std::vec![0u8; 65_536];
    let mut answer = None;
    for _ in 0..50 {
        let _ = peer(&mut w, theirs).recv_slice(&mut sink);
        w.step(10);
        answer = answer.or_else(|| w.pass().into_iter().find(|o| o.op == OP_NET_WRITE));
    }
    let answer = answer.expect("the held write answered once there was room");
    assert_eq!(answer.request_id, id);
    assert!(parse_count(body(&answer)).unwrap() > 0);
}

#[test]
fn the_peers_end_reads_empty_and_a_reset_reads_reset() {
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    peer(&mut w, theirs).send_slice(b"x").unwrap();
    peer(&mut w, theirs).close();
    w.ask(chan, OP_NET_READ, 1, &count(10));
    assert_eq!(body(&w.until(chan, OP_NET_READ, 10, 10).unwrap()), b"x");
    w.ask(chan, OP_NET_READ, 2, &count(10));
    assert_eq!(body(&w.until(chan, OP_NET_READ, 10, 10).unwrap()), b"", "the end");
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    peer(&mut w, theirs).abort();
    w.ask(chan, OP_NET_READ, 1, &count(10));
    assert_eq!(w.until(chan, OP_NET_READ, 10, 10).unwrap().answer, Answer::Refused(Refusal::RESET));
}

#[test]
fn a_shut_down_half_refuses_writes_and_says_so() {
    let mut w = Wire::new(4);
    let (chan, _) = connected(&mut w);
    assert_eq!(w.ask(chan, OP_NET_SHUTDOWN, 1, b"")[0].answer, Answer::Body(Vec::new()));
    w.step(10);
    let info = w.ask(chan, OP_NET_INFO, 2, b"");
    assert_eq!(parse_info(body(&info[0])).map(|i| i.2), Some(NET_STATE_SHUT_DOWN));
    w.ask(chan, OP_NET_WRITE, 3, b"late");
    assert_eq!(w.until(chan, OP_NET_WRITE, 2, 10).unwrap().answer, Answer::Refused(Refusal::SHUT_DOWN));
}

#[test]
fn a_second_read_outstanding_is_refused_and_the_first_kept() {
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    w.ask(chan, OP_NET_READ, 1, &count(10));
    assert_eq!(w.ask(chan, OP_NET_READ, 2, &count(10))[0].answer, Answer::Refused(Refusal::OUTSTANDING));
    assert_eq!(w.ask(chan, OP_NET_READ, 3, &count(0))[0].answer, Answer::Refused(Refusal::MALFORMED));
    peer(&mut w, theirs).send_slice(b"y").unwrap();
    assert_eq!(w.until(chan, OP_NET_READ, 10, 10).unwrap().request_id, 1);
}

#[test]
fn a_clone_is_a_second_channel_to_the_same_connection() {
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    w.ask(chan, OP_NET_CLONE, 1, b"");
    let o = w.pass().into_iter().find(|o| o.op == OP_NET_CLONE).unwrap();
    let Answer::Channel { at, .. } = o.answer else { panic!("{o:?}") };
    w.close(chan);
    peer(&mut w, theirs).send_slice(b"z").unwrap();
    w.ask(at, OP_NET_READ, 1, &count(10));
    assert_eq!(body(&w.until(at, OP_NET_READ, 10, 10).unwrap()), b"z", "open while a channel holds it");
}

#[test]
fn a_listener_takes_more_connections_than_its_backlog_holds() {
    let mut w = Wire::new(8);
    let listener = w.open(Asked::TcpListen(None, 8080)).unwrap();
    assert!(w.until(listener, OP_NET_OUTCOME, 1, 10).is_some());
    for k in 0..6u16 {
        let theirs = dial(&mut w, 8080, 40_000 + k);
        w.ask(listener, OP_NET_ACCEPT, u64::from(k), b"");
        let o = w.until(listener, OP_NET_ACCEPT, 20, 10).unwrap_or_else(|| panic!("connection {k} accepted"));
        let Answer::Channel { at, body } = o.answer else { panic!("{o:?}") };
        assert_eq!(parse_addresses(&body).map(|a| a.1.port), Some(40_000 + k));
        w.ask(at, OP_NET_WRITE, 1, b"hi");
        assert!(w.until(at, OP_NET_WRITE, 5, 10).is_some());
        w.close(at);
        let _ = peer(&mut w, theirs);
    }
}

#[test]
fn at_the_cap_an_accept_waits_for_a_slot() {
    let mut w = Wire::new(2);
    let listener = w.open(Asked::TcpListen(None, 8080)).unwrap();
    dial(&mut w, 8080, 40_000);
    w.ask(listener, OP_NET_ACCEPT, 1, b"");
    let Answer::Channel { at, .. } = w.until(listener, OP_NET_ACCEPT, 20, 10).unwrap().answer else { panic!() };
    dial(&mut w, 8080, 40_001);
    w.ask(listener, OP_NET_ACCEPT, 2, b"");
    assert!(w.until(listener, OP_NET_ACCEPT, 20, 10).is_none(), "no slot: held");
    w.close(at);
    assert_eq!(w.until(listener, OP_NET_ACCEPT, 2, 10).map(|o| o.request_id), Some(2));
}

#[test]
fn a_closed_connection_sends_its_fin_and_is_aborted_past_its_linger() {
    let mut w = Wire::new(2);
    let (chan, theirs) = connected(&mut w);
    w.close(chan);
    assert!(!w.sockets.has(chan), "its slot free at once");
    for _ in 0..5 {
        w.step(10);
        w.pass();
    }
    assert_eq!(peer(&mut w, theirs).state(), tcp::State::CloseWait, "our FIN arrived");
    w.cut = true;
    let closed = w.now;
    while w.now < closed + Duration::from_millis(9_900) {
        w.step(100);
        w.pass();
        assert_eq!(w.sockets.closing.len(), 1, "lingering");
    }
    for _ in 0..3 {
        w.step(100);
        w.pass();
    }
    assert!(w.sockets.closing.is_empty(), "aborted, then removed");
}

#[test]
fn a_nic_gone_resets_its_connections() {
    let mut w = Wire::new(2);
    let (chan, _) = connected(&mut w);
    w.sockets.nic_gone(0);
    w.ask(chan, OP_NET_READ, 1, &count(10));
    assert_eq!(w.pass()[0].answer, Answer::Refused(Refusal::RESET));
}

#[test]
fn a_write_past_its_bound_is_too_large_and_one_at_it_held() {
    let mut w = Wire::new(4);
    let (chan, _) = connected(&mut w);
    let at = std::vec![b'x'; NET_BYTES_MAX];
    assert!(w.ask(chan, OP_NET_WRITE, 1, &at).is_empty(), "held");
    let past = std::vec![b'x'; NET_BYTES_MAX + 1];
    assert_eq!(w.ask(chan, OP_NET_WRITE, 2, &past)[0].answer, Answer::Refused(Refusal::TOO_LARGE));
}

#[test]
fn a_second_listener_on_a_port_is_refused_in_use() {
    let mut w = Wire::new(4);
    w.open(Asked::TcpListen(None, 8080)).unwrap();
    assert_eq!(w.open(Asked::TcpListen(None, 8080)).map(|_| ()), Err(Refusal::ADDR_IN_USE));
    assert!(w.open(Asked::TcpListen(None, 8081)).is_ok());
}

#[test]
fn requests_a_socket_does_not_take_are_refused_at_once() {
    let mut w = Wire::new(4);
    let (chan, _) = connected(&mut w);
    assert_eq!(w.ask(chan, OP_NET_SET_OPTION, 1, &[0, 0, 0, 1])[0].answer, Answer::Refused(Refusal::MALFORMED));
    assert_eq!(w.ask(chan, OP_NET_ACCEPT, 2, b"")[0].answer, Answer::Refused(Refusal::UNSUPPORTED));
}

/// The port the next ephemeral port is, its generator set back to the wire's seed.
fn first_port(w: &mut Wire) -> u16 {
    w.sockets.ports = crate::route::Ports::new(7);
    crate::route::Ports::new(7).pick(|_| false).unwrap()
}

#[test]
fn a_lingering_connections_port_is_passed_over() {
    let mut w = Wire::new(4);
    let port = first_port(&mut w);
    let (chan, _) = connected(&mut w);
    w.close(chan);
    assert_eq!(w.sockets.closing.iter().map(|c| c.port).collect::<Vec<_>>(), [port]);
    w.sockets.ports = crate::route::Ports::new(7);
    let udp = w.open(Asked::Udp(None)).unwrap();
    let ready = w.until(udp, OP_NET_OUTCOME, 1, 10).unwrap();
    assert_ne!(parse_addresses(body(&ready)).unwrap().0.port, port);
}

#[test]
fn a_nic_gone_takes_its_closing_connections() {
    let mut w = Wire::new(4);
    let (chan, _) = connected(&mut w);
    w.close(chan);
    assert_eq!(w.sockets.closing.len(), 1);
    w.sockets.nic_gone(0);
    assert!(w.sockets.closing.is_empty());
}

#[test]
fn closes_past_the_channels_are_aborted_not_lingered() {
    let mut w = Wire::new(2);
    for _ in 0..3 {
        let (chan, _) = connected(&mut w);
        w.close(chan);
    }
    let lingering: Vec<bool> = w.sockets.closing.iter().map(|c| c.aborted).collect();
    assert_eq!(lingering, [false, false, true], "two linger, as many as there are channels");
}

#[test]
fn two_channels_to_one_connection_are_never_both_answered_the_same_bytes() {
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    w.ask(chan, OP_NET_CLONE, 1, b"");
    let Answer::Channel { at, .. } = w.pass().into_iter().find(|o| o.op == OP_NET_CLONE).unwrap().answer else {
        panic!()
    };
    w.ask(chan, OP_NET_READ, 2, &count(10));
    w.ask(at, OP_NET_READ, 3, &count(10));
    peer(&mut w, theirs).send_slice(b"abc").unwrap();
    for _ in 0..5 {
        w.step(10);
    }
    let reads = w.offered().into_iter().filter(|o| o.op == OP_NET_READ).count();
    assert_eq!(reads, 1, "one slot, one answer a pass");
}

#[test]
fn a_clone_answer_sent_again_answers_no_later_clone() {
    let mut w = Wire::new(4);
    let (chan, _) = connected(&mut w);
    w.ask(chan, OP_NET_CLONE, 1, b"");
    let first = w.pass().into_iter().find(|o| o.op == OP_NET_CLONE).unwrap();
    w.ask(chan, OP_NET_CLONE, 2, b"");
    w.sent(&first);
    let second = w.offered().into_iter().find(|o| o.op == OP_NET_CLONE);
    assert_eq!(second.map(|o| o.request_id), Some(2), "the second clone still asked");
}

#[test]
fn a_closed_channels_answers_go_with_it_and_not_to_the_socket_in_its_slot() {
    let mut w = Wire::new(4);
    let first = w.open(Asked::Udp(None)).unwrap();
    w.pass();
    let mut out = Vec::new();
    w.ask_into(first, OP_NET_OUTCOME, 0, b"", &mut out);
    assert_eq!(out.len(), 1, "answered at once, not yet sent");
    w.close_beside(first, &mut out);
    let next = w.open(Asked::Udp(None)).unwrap();
    assert_eq!(next, first, "the slot taken again");
    assert!(out.is_empty(), "{out:?}");
}

#[test]
fn an_answer_that_could_not_be_sent_is_offered_again_in_10_ms_not_at_once() {
    let mut w = Wire::new(4);
    let (chan, theirs) = connected(&mut w);
    w.ask(chan, OP_NET_READ, 1, &count(10));
    peer(&mut w, theirs).send_slice(b"held").unwrap();
    for _ in 0..3 {
        w.step(10);
    }
    assert!(w.offered().iter().any(|o| o.op == OP_NET_READ));
    assert_eq!(w.sockets.due(), None);
    w.sockets.unsent(w.now);
    assert_eq!(w.sockets.due(), Some(w.now + Duration::from_millis(10)), "a read is offered again");
    w.offered();
    assert_eq!(w.sockets.due(), None, "until it fails again");
}

/// A connection whose writes no longer fit, the last write held: its channel, the peer's socket, the
/// held write's number, and the bytes queued before it.
fn held_write(w: &mut Wire) -> (usize, SocketHandle, u64, usize) {
    let (chan, theirs) = connected(w);
    let block = [7u8; NET_BYTES_MAX];
    let (mut id, mut queued) = (10, 0);
    loop {
        id += 1;
        w.ask(chan, OP_NET_WRITE, id, &block);
        let answered = (0..20).find_map(|_| {
            w.step(10);
            w.pass().into_iter().find(|o| o.op == OP_NET_WRITE)
        });
        let Some(o) = answered else { return (chan, theirs, id, queued) };
        queued += parse_count(body(&o)).unwrap() as usize;
    }
}

fn cancel(id: u64) -> [u8; 8] {
    let mut b = [0u8; 8];
    librsproto::net::build_cancel(&mut b, id).unwrap();
    b
}

#[test]
fn a_held_write_withdrawn_is_never_answered_and_none_of_it_is_sent() {
    let mut w = Wire::new(4);
    let (chan, theirs, id, queued) = held_write(&mut w);
    let withdrawn = w.ask(chan, OP_NET_CANCEL, 99, &cancel(id));
    assert_eq!(withdrawn[0].answer, Answer::Body(Vec::new()), "withdrawn");
    let mut got = 0;
    let mut sink = std::vec![0u8; 65_536];
    for _ in 0..50 {
        got += peer(&mut w, theirs).recv_slice(&mut sink).unwrap_or(0);
        w.step(10);
        assert!(!w.pass().iter().any(|o| o.op == OP_NET_WRITE), "never answered");
    }
    assert_eq!(got, queued, "the peer read what was queued before it, and nothing of it");
    assert_eq!(w.ask(chan, OP_NET_CANCEL, 100, &cancel(id))[0].answer, Answer::Refused(Refusal::NOT_HELD));
    assert_eq!(w.ask(chan, OP_NET_CANCEL, 101, &[1])[0].answer, Answer::Refused(Refusal::MALFORMED));
}

#[test]
fn a_write_answered_before_its_withdrawal_is_not_held() {
    let mut w = Wire::new(4);
    let (chan, _) = connected(&mut w);
    w.ask(chan, OP_NET_WRITE, 1, b"sent");
    assert!(w.until(chan, OP_NET_WRITE, 5, 10).is_some(), "answered");
    assert_eq!(w.ask(chan, OP_NET_CANCEL, 2, &cancel(1))[0].answer, Answer::Refused(Refusal::NOT_HELD));
}
