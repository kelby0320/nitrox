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
