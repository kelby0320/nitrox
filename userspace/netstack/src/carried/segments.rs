//! TCP segments a peer can send that 0.14.0 panicked or hung on.

use smoltcp::socket::tcp;
use smoltcp::time::Instant;
use smoltcp::wire::TcpControl;

use super::*;

/// **The link and the harness work**: a handshake reaches `Established`, and the host
/// acknowledges data.
#[test]
fn a_connection_is_accepted_and_its_data_acknowledged() {
    let mut link = Link::new();
    let mut c = accept(&mut link, 1024, 1024);
    link.send(&TcpRepr { payload: b"hello", ..segment(TcpControl::Psh, PEER_ISN + 1, Some(c.isn + 1)) });
    c.iface.poll(Instant::from_millis(3), &mut link, &mut c.sockets);
    c.iface.poll(Instant::from_millis(100), &mut link, &mut c.sockets);
    assert!(link.sent().iter().any(|s| s.ack == Some(PEER_ISN + 6)), "the five bytes acknowledged");
    assert_eq!(c.sockets.get_mut::<tcp::Socket>(c.handle).recv_slice(&mut [0; 8]), Ok(5));
}

/// The sequence number half the space from `seq`, which smoltcp's ordering cannot place.
fn half_away(seq: TcpSeqNumber) -> TcpSeqNumber {
    TcpSeqNumber(seq.0.wrapping_add(i32::MIN))
}

/// **A listener an RST returns to LISTEN keeps nothing of that handshake** (#1266): 0.14.0 kept
/// what it had acknowledged and advertised, so a new SYN's window was measured against the old
/// one, and a segment half the space from it panicked.
#[test]
fn a_listener_reset_in_syn_received_keeps_nothing_of_that_handshake() {
    let mut link = Link::new();
    let mut iface = interface(&mut link);
    let mut sockets = SocketSet::new(std::vec::Vec::new());
    let handle = listener(&mut sockets, 1024);
    link.arp();
    link.send(&segment(TcpControl::Syn, PEER_ISN, None));
    iface.poll(Instant::from_millis(1), &mut link, &mut sockets);
    link.send(&segment(TcpControl::Rst, PEER_ISN + 1, None));
    iface.poll(Instant::from_millis(2), &mut link, &mut sockets);
    assert_eq!(sockets.get::<tcp::Socket>(handle).state(), tcp::State::Listen);
    link.sent();
    let isn = PEER_ISN + (1 << 30);
    link.send(&segment(TcpControl::Syn, isn, None));
    link.send(&segment(TcpControl::Rst, half_away(isn + 1), None));
    iface.poll(Instant::from_millis(3), &mut link, &mut sockets);
    let syn_ack = link.sent().into_iter().find(|s| s.control == TcpControl::Syn);
    assert_eq!(syn_ack.map(|s| s.ack), Some(Some(isn + 1)), "the new SYN answered");
}
