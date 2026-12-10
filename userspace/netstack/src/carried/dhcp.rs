//! DHCP answers a server on the link can send that 0.14.0 panicked on.

use std::vec::Vec;

use smoltcp::iface::SocketSet;
use smoltcp::socket::dhcpv4;
use smoltcp::time::Instant;
use smoltcp::wire::{DhcpMessageType, DhcpPacket, DhcpRepr, UdpPacket, UdpRepr};

use super::*;

/// **A DHCP server on the link**: the address its answers come from, the server identifier they
/// carry, and the lease's mask and router.
#[derive(Clone, Copy)]
struct Server {
    src: Ipv4Address,
    identifier: Ipv4Address,
    mask: Ipv4Address,
    router: Option<Ipv4Address>,
}

/// A server at [`PEER_IP`], leasing [`HOST_IP`]/24 through `router`.
fn server(router: Option<Ipv4Address>) -> Server {
    Server { src: PEER_IP, identifier: PEER_IP, mask: Ipv4Address::new(255, 255, 255, 0), router }
}

/// A DHCP answer of `kind` from `server`, for transaction `xid`, offering [`HOST_IP`].
fn answer(server: Server, kind: DhcpMessageType, xid: u32) -> Vec<u8> {
    let repr = DhcpRepr {
        message_type: kind,
        transaction_id: xid,
        secs: 0,
        client_hardware_address: HOST_MAC,
        client_ip: Ipv4Address::UNSPECIFIED,
        your_ip: HOST_IP,
        server_ip: Ipv4Address::UNSPECIFIED,
        router: server.router,
        subnet_mask: Some(server.mask),
        relay_agent_ip: Ipv4Address::UNSPECIFIED,
        broadcast: false,
        requested_ip: None,
        client_identifier: None,
        server_identifier: Some(server.identifier),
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
        src_addr: server.src,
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
    let src = server.src.into();
    udp.emit(&mut UdpPacket::new_unchecked(ipv4.payload_mut()), &src, &dst.into(), repr.buffer_len(), emit, &caps);
    frame(EthernetAddress::BROADCAST, EthernetProtocol::Ipv4, &packet)
}

/// The DHCP message `frame` carries: its transaction and where it is sent.
fn dhcp_sent(frame: &[u8]) -> Option<(u32, Ipv4Address)> {
    let eth = EthernetFrame::new_checked(frame).ok()?;
    let ip = Ipv4Packet::new_checked(eth.payload()).ok()?;
    let udp = UdpPacket::new_checked(ip.payload()).ok().filter(|u| u.dst_port() == 67)?;
    Some((DhcpPacket::new_checked(udp.payload()).ok()?.transaction_id(), ip.dst_addr()))
}

/// The transaction of the DHCP message the host sent last.
fn xid(link: &Link) -> u32 {
    link.tx.iter().rev().find_map(|f| dhcp_sent(f)).expect("a DHCP message").0
}

/// What a lease came to: its router, and where its renewal was sent.
#[derive(Debug, PartialEq)]
struct Leased {
    router: Option<Ipv4Address>,
    renewed_at: Option<Ipv4Address>,
}

/// **A lease from `server`**, applied as smoltcp's own example applies it, then the interface
/// polled at its renewal; `None` if no lease is taken.
fn lease(server: Server) -> Option<Leased> {
    let mut link = Link::new();
    let mut iface = Interface::new(Config::new(HOST_MAC.into()), &mut link, Instant::ZERO);
    let mut sockets = SocketSet::new(Vec::new());
    let handle = sockets.add(dhcpv4::Socket::new());
    iface.poll(Instant::from_millis(1), &mut link, &mut sockets);
    link.rx.push_back(answer(server, DhcpMessageType::Offer, xid(&link)));
    iface.poll(Instant::from_millis(10), &mut link, &mut sockets);
    link.rx.push_back(answer(server, DhcpMessageType::Ack, xid(&link)));
    iface.poll(Instant::from_millis(20), &mut link, &mut sockets);
    let mut router = None;
    while let Some(event) = sockets.get_mut::<dhcpv4::Socket>(handle).poll() {
        if let dhcpv4::Event::Configured(config) = event {
            iface.update_ip_addrs(|addrs| addrs.push(IpCidr::Ipv4(config.address)).unwrap());
            if let Some(r) = config.router {
                iface.routes_mut().add_default_ipv4_route(r).unwrap();
            }
            router = Some(config.router);
        }
    }
    link.tx.clear();
    link.arp();
    iface.poll(Instant::from_secs(61), &mut link, &mut sockets);
    let renewed_at = link.tx.iter().find_map(|f| dhcp_sent(f)).map(|(_, to)| to);
    router.map(|router| Leased { router, renewed_at })
}

/// **An answer from no address is reached at its server identifier**: 0.14.0 took `0.0.0.0` as
/// the server's address, and its renewal, sent there, panicked at the interface's assertion of a
/// destination. One whose identifier is no address either is refused.
#[test]
fn a_dhcp_answer_from_no_address_is_reached_at_its_identifier() {
    let renewed = |src, identifier| lease(Server { src, identifier, ..server(Some(PEER_IP)) }).map(|l| l.renewed_at);
    assert_eq!(renewed(PEER_IP, PEER_IP), Some(Some(PEER_IP)), "a server at an address");
    assert_eq!(renewed(Ipv4Address::UNSPECIFIED, PEER_IP), Some(Some(PEER_IP)), "one answering from none");
    assert_eq!(renewed(Ipv4Address::UNSPECIFIED, Ipv4Address::UNSPECIFIED), None, "one naming none");
    assert_eq!(renewed(Ipv4Address::UNSPECIFIED, Ipv4Address::BROADCAST), None, "one naming everyone");
}

/// **A lease keeps only a unicast router**: 0.14.0 kept any, and a route through one that is not
/// panicked at the neighbour cache's assertion. A lease wide enough to hold a multicast or the
/// broadcast address loses it too; one off the subnet stays, for the caller to judge.
#[test]
fn a_lease_keeps_only_a_unicast_router() {
    let router = |router, mask| lease(Server { mask, ..server(Some(router)) }).map(|l| l.router);
    let (narrow, wide) = (Ipv4Address::new(255, 255, 255, 0), Ipv4Address::new(128, 0, 0, 0));
    for bad in [Ipv4Address::UNSPECIFIED, Ipv4Address::BROADCAST, Ipv4Address::new(224, 0, 0, 1)] {
        assert_eq!(router(bad, narrow), Some(None), "{bad} dropped");
        assert_eq!(router(bad, wide), Some(None), "{bad} dropped from a /1 that holds it");
    }
    let off = Ipv4Address::new(10, 9, 8, 7);
    assert_eq!(router(off, narrow), Some(Some(off)), "a unicast router off the subnet kept");
    assert_eq!(router(PEER_IP, narrow), Some(Some(PEER_IP)));
}
