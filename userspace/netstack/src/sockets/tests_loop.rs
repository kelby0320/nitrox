//! The loopback interface: sockets on `127.0.0.1`, never framed on a NIC, and listeners on one
//! address or a port the server picks.

use super::wire::{OURS, PEER, Wire};
use super::*;
use core::net::Ipv4Addr;
use librsproto::net::{build_count, build_datagram, build_echo, parse_addresses, parse_datagram, parse_round_trip};
use smoltcp::wire::{EthernetFrame, EthernetProtocol, Ipv4Packet};

const LO: Ipv4Addr = Ipv4Addr::LOCALHOST;

fn body(o: &Out) -> &[u8] {
    match &o.answer {
        Answer::Body(b) | Answer::Channel { body: b, .. } => b,
        Answer::Refused(r) => panic!("refused {r:?}"),
    }
}

/// `asked`'s channel and its outcome's local end.
fn ready(w: &mut Wire, asked: Asked) -> (usize, NetEndpoint) {
    let chan = w.open(asked).unwrap();
    let o = w.until(chan, OP_NET_OUTCOME, 50, 10).expect("an outcome");
    (chan, parse_addresses(body(&o)).unwrap().0)
}

fn count(n: u32) -> [u8; 4] {
    let mut b = [0u8; 4];
    build_count(&mut b, n).unwrap();
    b
}

/// Whether our NIC ever framed a packet to or from `127/8`.
fn loopback_framed(w: &Wire) -> bool {
    w.framed.iter().any(|f| {
        let Ok(eth) = EthernetFrame::new_checked(&f[..]) else { return false };
        let ip = (eth.ethertype() == EthernetProtocol::Ipv4).then(|| Ipv4Packet::new_checked(eth.payload()).ok());
        ip.flatten().is_some_and(|ip| ip.dst_addr().is_loopback() || ip.src_addr().is_loopback())
    })
}

#[test]
fn a_connection_over_loopback_carries_bytes_both_ways_and_no_nic_frames_it() {
    let mut w = Wire::new(4);
    let (listener, local) = ready(&mut w, Asked::TcpListen(Some(LO), 0));
    assert_eq!(local.addr, LO.octets(), "the listener says its address");
    assert!(local.port >= crate::route::EPHEMERAL, "port 0, a port the server picked");
    let (conn, from) = ready(&mut w, Asked::Tcp(LO, local.port));
    assert_eq!(from.addr, LO.octets());
    w.ask(listener, OP_NET_ACCEPT, 1, b"");
    let Answer::Channel { at, .. } = w.until(listener, OP_NET_ACCEPT, 20, 10).unwrap().answer else { panic!() };
    w.ask(conn, OP_NET_WRITE, 2, b"over loopback");
    assert!(w.until(conn, OP_NET_WRITE, 10, 10).is_some());
    w.ask(at, OP_NET_READ, 3, &count(100));
    assert_eq!(body(&w.until(at, OP_NET_READ, 10, 10).unwrap()), b"over loopback");
    w.ask(at, OP_NET_WRITE, 4, b"and back");
    assert!(w.until(at, OP_NET_WRITE, 10, 10).is_some());
    w.ask(conn, OP_NET_READ, 5, &count(100));
    assert_eq!(body(&w.until(conn, OP_NET_READ, 10, 10).unwrap()), b"and back");
    assert!(!loopback_framed(&w), "127/8 never on a NIC's wire");
}

#[test]
fn a_connect_to_a_loopback_port_nothing_listens_on_is_refused_there() {
    let mut w = Wire::new(4);
    let chan = w.open(Asked::Tcp(LO, 9)).unwrap();
    assert_eq!(w.until(chan, OP_NET_OUTCOME, 20, 10).unwrap().answer, Answer::Refused(Refusal::REFUSED));
    assert!(!loopback_framed(&w));
}

#[test]
fn datagrams_and_a_ping_over_loopback() {
    let mut w = Wire::new(4);
    let (bound, at) = ready(&mut w, Asked::UdpBind(Some(LO), 0));
    assert_eq!(at.addr, LO.octets());
    let (sender, from) = ready(&mut w, Asked::Udp(None));
    let mut d = [0u8; 64];
    let n = build_datagram(&mut d, NetEndpoint { addr: LO.octets(), port: at.port }, b"looped").unwrap();
    w.ask(sender, OP_NET_SEND_TO, 1, &d[..n]);
    assert!(w.until(sender, OP_NET_SEND_TO, 10, 10).is_some());
    w.ask(bound, OP_NET_RECV_FROM, 2, b"");
    let got = w.until(bound, OP_NET_RECV_FROM, 10, 10).unwrap();
    let (who, bytes) = parse_datagram(body(&got)).unwrap();
    assert_eq!((who, bytes), (NetEndpoint { addr: LO.octets(), port: from.port }, &b"looped"[..]));
    let (ping, _) = ready(&mut w, Asked::Ping(LO));
    let n = build_echo(&mut d, 1, b"lo").unwrap();
    w.ask(ping, OP_NET_ECHO, 3, &d[..n]);
    let echo = w.until(ping, OP_NET_ECHO, 10, 10).expect("answered by the loopback itself");
    assert!(parse_round_trip(body(&echo)).is_some());
    assert!(!loopback_framed(&w));
}

#[test]
fn a_listener_on_one_address_is_reached_there_alone() {
    let mut w = Wire::new(8);
    let (on_lo, _) = ready(&mut w, Asked::TcpListen(Some(LO), 8080));
    let mut peer =
        tcp::Socket::new(tcp::SocketBuffer::new(std::vec![0; 1024]), tcp::SocketBuffer::new(std::vec![0; 1024]));
    peer.connect(w.peer.context(), (IpAddress::Ipv4(OURS), 8080), 40_000).unwrap();
    let dialed = w.peer_sockets.add(peer);
    for _ in 0..20 {
        w.step(10);
        w.pass();
    }
    assert_eq!(w.peer_sockets.get_mut::<tcp::Socket>(dialed).state(), tcp::State::Closed, "refused from the NIC");
    w.ask(on_lo, OP_NET_ACCEPT, 1, b"");
    assert!(w.until(on_lo, OP_NET_ACCEPT, 5, 10).is_none(), "nothing for the loopback's listener");
    let (_, local) = ready(&mut w, Asked::TcpListen(Some(OURS), 8081));
    assert_eq!(local.addr, OURS.octets());
    let lo_dial = w.open(Asked::Tcp(LO, 8081)).unwrap();
    assert_eq!(w.until(lo_dial, OP_NET_OUTCOME, 20, 10).unwrap().answer, Answer::Refused(Refusal::REFUSED));
    assert_eq!(w.open(Asked::TcpListen(Some(Ipv4Addr::new(10, 0, 2, 99)), 80)).map(|_| ()), Err(Refusal::UNREACHABLE));
}

#[test]
fn a_port_is_in_use_where_two_listeners_share_an_interface() {
    let mut w = Wire::new(8);
    w.open(Asked::TcpListen(None, 9000)).unwrap();
    assert_eq!(w.open(Asked::TcpListen(Some(LO), 9000)).map(|_| ()), Err(Refusal::ADDR_IN_USE), "every one holds it");
    w.open(Asked::TcpListen(Some(LO), 9001)).unwrap();
    assert!(w.open(Asked::TcpListen(Some(OURS), 9001)).is_ok(), "another interface");
    assert_eq!(w.open(Asked::TcpListen(None, 9001)).map(|_| ()), Err(Refusal::ADDR_IN_USE));
    w.open(Asked::UdpBind(Some(LO), 53)).unwrap();
    assert_eq!(w.open(Asked::UdpBind(None, 53)).map(|_| ()), Err(Refusal::ADDR_IN_USE));
    let (a, b) = (w.open(Asked::TcpListen(None, 0)).unwrap(), w.open(Asked::TcpListen(None, 0)).unwrap());
    let outs = w.pass();
    let port = |c| outs.iter().find(|o| o.chan == c).map(|o| parse_addresses(body(o)).unwrap().0.port);
    assert_ne!(port(a), port(b), "two picks, two ports");
}

#[test]
fn a_bound_socket_sends_only_where_it_is() {
    let mut w = Wire::new(4);
    let (bound, _) = ready(&mut w, Asked::UdpBind(Some(LO), 0));
    let mut d = [0u8; 64];
    let n = build_datagram(&mut d, NetEndpoint { addr: PEER.octets(), port: 53 }, b"out").unwrap();
    w.ask(bound, OP_NET_SEND_TO, 1, &d[..n]);
    assert_eq!(w.pass()[0].answer, Answer::Refused(Refusal::UNREACHABLE), "a loopback socket reaches no NIC's peer");
    let mut peer = smoltcp::socket::udp::Socket::new(
        smoltcp::socket::udp::PacketBuffer::new(
            std::vec![smoltcp::socket::udp::PacketMetadata::EMPTY; 4],
            std::vec![0; 1024],
        ),
        smoltcp::socket::udp::PacketBuffer::new(
            std::vec![smoltcp::socket::udp::PacketMetadata::EMPTY; 4],
            std::vec![0; 1024],
        ),
    );
    peer.bind(4444).unwrap();
    let port = {
        let o = w.ask(bound, OP_NET_INFO, 2, b"");
        librsproto::net::parse_info(body(&o[0])).unwrap().0.port
    };
    peer.send_slice(b"from the wire", IpEndpoint::new(IpAddress::Ipv4(OURS), port)).unwrap();
    w.peer_sockets.add(peer);
    w.ask(bound, OP_NET_RECV_FROM, 3, b"");
    assert!(w.until(bound, OP_NET_RECV_FROM, 10, 10).is_none(), "nor is it reached from one");
}

#[test]
fn a_listener_on_an_address_listens_on_it_and_follows_no_lease_away() {
    let mut w = Wire::new(8);
    let (listener, local) = ready(&mut w, Asked::TcpListen(Some(OURS), 8081));
    assert_eq!(local.addr, OURS.octets());
    let moved = Ipv4Addr::new(10, 0, 2, 16);
    w.nic.lease_for_test(smoltcp::wire::Ipv4Cidr::new(moved, 24), Some(PEER), &[PEER]);
    let mut peer =
        tcp::Socket::new(tcp::SocketBuffer::new(std::vec![0; 1024]), tcp::SocketBuffer::new(std::vec![0; 1024]));
    peer.connect(w.peer.context(), (IpAddress::Ipv4(moved), 8081), 40_001).unwrap();
    let dialed = w.peer_sockets.add(peer);
    for _ in 0..20 {
        w.step(10);
        w.pass();
    }
    assert_eq!(w.peer_sockets.get_mut::<tcp::Socket>(dialed).state(), tcp::State::Closed, "the new address refuses");
    let info = w.ask(listener, OP_NET_INFO, 1, b"");
    assert_eq!(librsproto::net::parse_info(body(&info[0])).unwrap().0, local, "still where it was bound");
    assert!(w.open(Asked::TcpListen(Some(moved), 8081)).is_ok(), "the port free at the new address");
}

#[test]
fn two_sockets_on_one_address_and_port_meet_and_on_two_addresses_do_not() {
    let mut w = Wire::new(8);
    w.open(Asked::TcpListen(Some(LO), 9001)).unwrap();
    assert_eq!(w.open(Asked::TcpListen(Some(LO), 9001)).map(|_| ()), Err(Refusal::ADDR_IN_USE));
    w.open(Asked::UdpBind(Some(LO), 53)).unwrap();
    assert_eq!(w.open(Asked::UdpBind(Some(LO), 53)).map(|_| ()), Err(Refusal::ADDR_IN_USE));
    assert!(w.open(Asked::UdpBind(Some(OURS), 53)).is_ok(), "another address");
    let (a, b) = (w.open(Asked::UdpBind(Some(LO), 0)).unwrap(), w.open(Asked::UdpBind(Some(LO), 0)).unwrap());
    let outs = w.pass();
    let port = |c| outs.iter().find(|o| o.chan == c).map(|o| parse_addresses(body(o)).unwrap().0.port);
    assert!(port(a).is_some_and(|p| p >= crate::route::EPHEMERAL));
    assert_ne!(port(a), port(b), "port 0, two picks");
}

#[test]
fn a_loopback_address_but_127_0_0_1_is_unreachable_at_once() {
    let mut w = Wire::new(4);
    w.open(Asked::TcpListen(None, 9000)).unwrap();
    let other = Ipv4Addr::new(127, 0, 0, 2);
    assert_eq!(w.open(Asked::Tcp(other, 9000)).map(|_| ()), Err(Refusal::UNREACHABLE));
    assert_eq!(w.open(Asked::Ping(other)).map(|_| ()), Err(Refusal::UNREACHABLE));
    let (udp, _) = ready(&mut w, Asked::Udp(None));
    let mut d = [0u8; 64];
    let n = build_datagram(&mut d, NetEndpoint { addr: other.octets(), port: 9 }, b"x").unwrap();
    w.ask(udp, OP_NET_SEND_TO, 1, &d[..n]);
    assert_eq!(w.pass()[0].answer, Answer::Refused(Refusal::UNREACHABLE));
}

#[test]
fn a_udp_socket_on_an_address_hears_it_and_follows_no_lease_away() {
    let mut w = Wire::new(8);
    let (bound, _) = ready(&mut w, Asked::UdpBind(Some(OURS), 5000));
    let moved = Ipv4Addr::new(10, 0, 2, 16);
    w.nic.lease_for_test(smoltcp::wire::Ipv4Cidr::new(moved, 24), Some(PEER), &[PEER]);
    let buffer = || {
        smoltcp::socket::udp::PacketBuffer::new(
            std::vec![smoltcp::socket::udp::PacketMetadata::EMPTY; 4],
            std::vec![0; 1024],
        )
    };
    let mut peer = smoltcp::socket::udp::Socket::new(buffer(), buffer());
    peer.bind(4444).unwrap();
    peer.send_slice(b"to the new address", IpEndpoint::new(IpAddress::Ipv4(moved), 5000)).unwrap();
    w.peer_sockets.add(peer);
    w.ask(bound, OP_NET_RECV_FROM, 1, b"");
    assert!(w.until(bound, OP_NET_RECV_FROM, 20, 10).is_none(), "bound to the address it was asked for");
}
