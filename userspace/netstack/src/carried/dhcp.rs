//! DHCP answers a server on the link can send that 0.14.0 panicked on.

use std::vec::Vec;

use smoltcp::iface::SocketSet;
use smoltcp::socket::dhcpv4;
use smoltcp::time::Instant;
use smoltcp::wire::{DhcpMessageType, DhcpPacket, DhcpRepr, UdpPacket, UdpRepr};

use super::*;

const MASK: Ipv4Address = Ipv4Address::new(255, 255, 255, 0);

/// A DHCP answer of `kind` from `src`, for transaction `xid`, offering [`HOST_IP`] through `router`.
fn answer(src: Ipv4Address, kind: DhcpMessageType, xid: u32, router: Option<Ipv4Address>) -> Vec<u8> {
    let repr = DhcpRepr {
        message_type: kind,
        transaction_id: xid,
        secs: 0,
        client_hardware_address: HOST_MAC,
        client_ip: Ipv4Address::UNSPECIFIED,
        your_ip: HOST_IP,
        server_ip: Ipv4Address::UNSPECIFIED,
        router,
        subnet_mask: Some(MASK),
        relay_agent_ip: Ipv4Address::UNSPECIFIED,
        broadcast: false,
        requested_ip: None,
        client_identifier: None,
        server_identifier: Some(PEER_IP),
        parameter_request_list: None,
        max_size: None,
        lease_duration: Some(120),
        renew_duration: None,
        rebind_duration: None,
        dns_servers: None,
        additional_options: &[],
    };
    let udp = UdpRepr { src_port: 67, dst_port: 68 };
    let dst = Ipv4Address::BROADCAST;
    let ip = Ipv4Repr {
        src_addr: src,
        dst_addr: dst,
        next_header: IpProtocol::Udp,
        payload_len: 8 + repr.buffer_len(),
        hop_limit: 64,
    };
    let caps = ChecksumCapabilities::default();
    let mut packet = std::vec![0u8; ip.buffer_len() + 8 + repr.buffer_len()];
    let mut ipv4 = Ipv4Packet::new_unchecked(&mut packet[..]);
    ip.emit(&mut ipv4, &caps);
    let emit = |buf: &mut [u8]| repr.emit(&mut DhcpPacket::new_unchecked(buf)).unwrap();
    udp.emit(
        &mut UdpPacket::new_unchecked(ipv4.payload_mut()),
        &src.into(),
        &dst.into(),
        repr.buffer_len(),
        emit,
        &caps,
    );
    frame(EthernetAddress::BROADCAST, EthernetProtocol::Ipv4, &packet)
}

/// The transaction of the DHCP message the host sent last.
fn xid(link: &Link) -> u32 {
    let eth = EthernetFrame::new_checked(&link.tx.last().expect("a DHCP message")[..]).unwrap();
    let ip = Ipv4Packet::new_checked(eth.payload()).unwrap();
    DhcpPacket::new_checked(UdpPacket::new_checked(ip.payload()).unwrap().payload()).unwrap().transaction_id()
}

/// **A lease from a server at `src` offering `router`**, applied as smoltcp's own example applies
/// it, then the interface polled at the lease's renewal: its router, or `None` with no lease.
fn lease(src: Ipv4Address, router: Option<Ipv4Address>) -> Option<Option<Ipv4Address>> {
    let mut link = Link::new();
    let mut iface = Interface::new(Config::new(HOST_MAC.into()), &mut link, Instant::ZERO);
    let mut sockets = SocketSet::new(Vec::new());
    let handle = sockets.add(dhcpv4::Socket::new());
    iface.poll(Instant::from_millis(1), &mut link, &mut sockets);
    link.rx.push_back(answer(src, DhcpMessageType::Offer, xid(&link), router));
    iface.poll(Instant::from_millis(10), &mut link, &mut sockets);
    link.rx.push_back(answer(src, DhcpMessageType::Ack, xid(&link), router));
    iface.poll(Instant::from_millis(20), &mut link, &mut sockets);
    let mut leased = None;
    while let Some(event) = sockets.get_mut::<dhcpv4::Socket>(handle).poll() {
        if let dhcpv4::Event::Configured(config) = event {
            iface.update_ip_addrs(|addrs| addrs.push(IpCidr::Ipv4(config.address)).unwrap());
            if let Some(router) = config.router {
                iface.routes_mut().add_default_ipv4_route(router).unwrap();
            }
            leased = Some(config.router);
        }
    }
    link.send(&segment(TcpControl::Syn, PEER_ISN, None));
    iface.poll(Instant::from_secs(61), &mut link, &mut sockets);
    leased
}

/// **An answer from no address is refused**: 0.14.0 took `0.0.0.0` as the server's address,
/// and its renewal, sent there, panicked at the interface's assertion of a destination.
#[test]
fn a_dhcp_answer_from_no_address_is_refused() {
    assert_eq!(lease(PEER_IP, Some(PEER_IP)), Some(Some(PEER_IP)), "a server at an address");
    assert_eq!(lease(Ipv4Address::UNSPECIFIED, Some(PEER_IP)), None, "one at none");
}

/// **A lease's router is kept only if it is unicast and on the leased subnet**: 0.14.0 kept
/// any, and a route through one that is not panicked at the neighbour cache's assertion.
#[test]
fn a_lease_keeps_only_a_router_on_its_subnet() {
    for router in [
        Ipv4Address::UNSPECIFIED,
        Ipv4Address::BROADCAST,
        Ipv4Address::new(224, 0, 0, 1),
        Ipv4Address::new(10, 9, 8, 7),
    ] {
        assert_eq!(lease(PEER_IP, Some(router)), Some(None), "{router} dropped");
    }
}
