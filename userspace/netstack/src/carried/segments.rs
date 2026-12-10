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

/// A listener sent a SYN with `mss`, then an RST, which returns it to LISTEN.
fn reset_in_syn_received(link: &mut Link, mss: Option<u16>) -> (Interface, SocketSet<'static>, SocketHandle) {
    let mut iface = interface(link);
    let mut sockets = SocketSet::new(std::vec::Vec::new());
    let handle = listener(&mut sockets, 1024);
    link.arp();
    link.send(&TcpRepr { max_seg_size: mss, ..segment(TcpControl::Syn, PEER_ISN, None) });
    iface.poll(Instant::from_millis(1), link, &mut sockets);
    link.send(&segment(TcpControl::Rst, PEER_ISN + 1, None));
    iface.poll(Instant::from_millis(2), link, &mut sockets);
    assert_eq!(sockets.get::<tcp::Socket>(handle).state(), tcp::State::Listen);
    link.sent();
    (iface, sockets, handle)
}

/// **A listener an RST returns to LISTEN keeps none of that handshake's window**: 0.14.0 kept
/// what it had acknowledged and advertised, so an RST far from a new SYN, but inside the old window,
/// reset the new handshake too.
#[test]
fn a_listener_reset_in_syn_received_keeps_none_of_its_window() {
    let mut link = Link::new();
    let (mut iface, mut sockets, _) = reset_in_syn_received(&mut link, None);
    let isn = PEER_ISN - (1 << 30);
    link.send(&segment(TcpControl::Syn, isn, None));
    link.send(&segment(TcpControl::Rst, PEER_ISN + 500, None));
    iface.poll(Instant::from_millis(3), &mut link, &mut sockets);
    let syn_ack = link.sent().into_iter().find(|s| s.control == TcpControl::Syn);
    assert_eq!(syn_ack.map(|s| s.ack), Some(Some(isn + 1)), "the new SYN answered");
}

/// **Nor that handshake's MSS**: a peer that offers none must be taken at 536 bytes a segment, not
/// at the 1,460 the last one offered.
#[test]
fn a_listener_reset_in_syn_received_keeps_none_of_its_mss() {
    let mut link = Link::new();
    let (mut iface, mut sockets, handle) = reset_in_syn_received(&mut link, Some(1460));
    let isn = PEER_ISN + 5000;
    link.send(&segment(TcpControl::Syn, isn, None));
    iface.poll(Instant::from_millis(3), &mut link, &mut sockets);
    let ours = link.sent().into_iter().find(|s| s.control == TcpControl::Syn).expect("a SYN-ACK").seq;
    link.send(&TcpRepr { window_len: 60000, ..segment(TcpControl::None, isn + 1, Some(ours + 1)) });
    iface.poll(Instant::from_millis(4), &mut link, &mut sockets);
    assert_eq!(sockets.get_mut::<tcp::Socket>(handle).send_slice(&[1; 1000]), Ok(1000));
    iface.poll(Instant::from_millis(5), &mut link, &mut sockets);
    let lens: std::vec::Vec<usize> = link.sent().iter().map(|s| s.len).filter(|&n| n > 0).collect();
    assert!(!lens.is_empty() && lens.iter().all(|&n| n <= 536), "segments of at most 536 bytes: {lens:?}");
}

/// **A connection that closes into a zero window stops probing once all is acknowledged**
///: 0.14.0 left the probe timer running in FIN-WAIT-2, where each dispatch sends a bare
/// ACK and rewinds nothing, so `poll` never returned. The link's room shows that loop.
#[test]
fn a_close_acknowledged_into_a_zero_window_stops_probing() {
    let mut link = Link::new();
    let mut c = accept(&mut link, 1024, 0);
    let socket = c.sockets.get_mut::<tcp::Socket>(c.handle);
    assert_eq!(socket.send_slice(b"x"), Ok(1));
    socket.close();
    c.iface.poll(Instant::from_millis(3), &mut link, &mut c.sockets);
    c.iface.poll(Instant::from_secs(2), &mut link, &mut c.sockets);
    let probe = link.sent();
    assert!(probe.iter().any(|s| s.len == 1 && s.control == TcpControl::Fin), "the byte and FIN probe: {probe:?}");
    link.send(&TcpRepr { window_len: 0, ..segment(TcpControl::None, PEER_ISN + 1, Some(c.isn + 3)) });
    c.iface.poll(Instant::from_millis(2100), &mut link, &mut c.sockets);
    assert_eq!(c.sockets.get::<tcp::Socket>(c.handle).state(), tcp::State::FinWait2);
    link.sent();
    link.room = 50;
    c.iface.poll(Instant::from_secs(20), &mut link, &mut c.sockets);
    assert!(link.tx.len() < link.room, "poll returned of itself, not for want of room: {} sent", link.tx.len());
}

/// **A FIN that fills the window leaves it empty, not inverted**: until 0.14.0
/// acknowledged it, the window ended before it started, so a segment half the space from its
/// edge passed the acceptability test and panicked.
#[test]
fn a_fin_filling_the_window_leaves_it_empty_not_inverted() {
    let mut link = Link::new();
    let mut c = accept(&mut link, 64, 1024);
    let data = [7u8; 64];
    link.send(&TcpRepr { payload: &data, ..segment(TcpControl::Fin, PEER_ISN + 1, Some(c.isn + 1)) });
    let edge = PEER_ISN + 1 + 64;
    for stray in [half_away(edge), half_away(edge + 1)] {
        link.send(&TcpRepr { payload: b"y", ..segment(TcpControl::None, stray, Some(c.isn + 1)) });
    }
    c.iface.poll(Instant::from_millis(3), &mut link, &mut c.sockets);
    assert_eq!(c.sockets.get::<tcp::Socket>(c.handle).state(), tcp::State::CloseWait);
    assert_eq!(
        c.sockets.get_mut::<tcp::Socket>(c.handle).recv_slice(&mut [0; 80]),
        Ok(64),
        "the data, and not the stray"
    );
}
