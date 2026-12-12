//! An interface over a fake node: a lease from a fake DHCP server, ARP and a ping answered at its
//! address, and the link taken down and bounced.

use super::*;
use crate::carried::{HOST_MAC, PEER_MAC, frame};
use crate::records::{self, Record, Stage};
use libkern::net::{NET_KIND_STATE, NET_STATE_LEN};
use smoltcp::phy::ChecksumCapabilities;
use smoltcp::wire::{ArpOperation, ArpPacket, ArpRepr, Icmpv4Packet, Icmpv4Repr, Ipv4Repr, UdpRepr};
use std::vec::Vec;

const LEASED: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const ROUTER: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const DNS: Ipv4Address = Ipv4Address::new(10, 0, 2, 3);

fn link(up: bool, changes: u16) -> State {
    State { mac: HOST_MAC.0, link: up, full_duplex: true, mbits: 1000, changes }
}

/// **A read handed to `nic`**: `state`'s record if any, then `frames`; then `nic` polled at `ms`.
fn read(nic: &mut Nic, state: Option<State>, frames: &[Vec<u8>], ms: i64) -> Vec<News> {
    let mut bytes = Vec::new();
    if let Some(s) = state {
        bytes.extend_from_slice(&[NET_STATE_LEN as u8, 0, NET_KIND_STATE as u8, 0]);
        bytes.extend_from_slice(&s.mac);
        bytes.extend_from_slice(&[s.link as u8, s.full_duplex as u8]);
        bytes.extend_from_slice(&s.mbits.to_le_bytes());
        bytes.extend_from_slice(&s.changes.to_le_bytes());
    }
    let mut stage = Stage::new();
    for f in frames {
        stage.push(f.len(), |b| b.copy_from_slice(f));
    }
    bytes.extend_from_slice(stage.bytes());
    assert!(nic.port.load(bytes.len(), |b| {
        b.copy_from_slice(&bytes);
        true
    }));
    let mut news = Vec::new();
    nic.poll(Instant::from_millis(ms), &mut news);
    news
}

/// The frames `nic` has staged since the last call.
fn sent(nic: &mut Nic) -> Vec<Vec<u8>> {
    let mut at = 0;
    let mut frames = Vec::new();
    while let Some(r) = records::next(nic.port.stage().bytes(), &mut at) {
        if let Record::Frame(f) = r {
            frames.push(f.to_vec());
        }
    }
    nic.port.clear_stage();
    frames
}

/// The transaction of the last DHCP message among `frames`.
fn xid(frames: &[Vec<u8>]) -> u32 {
    let of = |f: &Vec<u8>| {
        let eth = EthernetFrame::new_checked(&f[..]).ok()?;
        let ip = Ipv4Packet::new_checked(eth.payload()).ok()?;
        let udp = UdpPacket::new_checked(ip.payload()).ok().filter(|u| u.dst_port() == 67)?;
        Some(DhcpPacket::new_checked(udp.payload()).ok()?.transaction_id())
    };
    frames.iter().rev().find_map(of).expect("a DHCP message sent")
}

/// **A DHCP answer of `kind`** from a server at [`ROUTER`], as QEMU's is, leasing [`LEASED`]/24 for
/// 120 s through `router`, with [`DNS`].
fn answer(kind: DhcpMessageType, xid: u32, router: Option<Ipv4Address>) -> Vec<u8> {
    dhcp_frame(kind, xid, router, Some(120), HOST_MAC, 68)
}

/// [`answer`], for `lease` seconds, to the client `mac`, sent to UDP port `port`.
fn dhcp_frame(
    kind: DhcpMessageType,
    xid: u32,
    router: Option<Ipv4Address>,
    lease: Option<u32>,
    mac: EthernetAddress,
    port: u16,
) -> Vec<u8> {
    offering((kind, xid, router, lease, mac, port), LEASED, Ipv4Address::new(255, 255, 255, 0))
}

/// [`dhcp_frame`]'s answer, offering `your` with `mask`.
fn offering(
    (kind, xid, router, lease, mac, port): (
        DhcpMessageType,
        u32,
        Option<Ipv4Address>,
        Option<u32>,
        EthernetAddress,
        u16,
    ),
    your: Ipv4Address,
    mask: Ipv4Address,
) -> Vec<u8> {
    let dns = [DNS];
    let repr = DhcpRepr {
        message_type: kind,
        transaction_id: xid,
        secs: 0,
        client_hardware_address: mac,
        client_ip: Ipv4Address::UNSPECIFIED,
        your_ip: your,
        server_ip: Ipv4Address::UNSPECIFIED,
        router,
        subnet_mask: Some(mask),
        relay_agent_ip: Ipv4Address::UNSPECIFIED,
        broadcast: false,
        requested_ip: None,
        client_identifier: None,
        server_identifier: Some(ROUTER),
        parameter_request_list: None,
        max_size: None,
        lease_duration: lease,
        renew_duration: None,
        rebind_duration: None,
        dns_servers: Some(dns.iter().copied().collect()),
        additional_options: &[],
    };
    let udp = UdpRepr { src_port: 67, dst_port: port };
    let ip = Ipv4Repr {
        src_addr: ROUTER,
        dst_addr: Ipv4Address::BROADCAST,
        next_header: IpProtocol::Udp,
        payload_len: 8 + repr.buffer_len(),
        hop_limit: 64,
    };
    let caps = ChecksumCapabilities::default();
    let mut packet = std::vec![0u8; ip.buffer_len() + 8 + repr.buffer_len()];
    let mut ipv4 = Ipv4Packet::new_unchecked(&mut packet[..]);
    ip.emit(&mut ipv4, &caps);
    let emit = |buf: &mut [u8]| repr.emit(&mut DhcpPacket::new_unchecked(buf)).unwrap();
    let (src, dst) = (ROUTER.into(), Ipv4Address::BROADCAST.into());
    udp.emit(&mut UdpPacket::new_unchecked(ipv4.payload_mut()), &src, &dst, repr.buffer_len(), emit, &caps);
    frame(EthernetAddress::BROADCAST, EthernetProtocol::Ipv4, &packet)
}

/// An ARP request from the router, [`ROUTER`], for [`LEASED`]: how the interface learns the router's
/// MAC, which smoltcp takes only from a peer on its subnet.
fn router_asks() -> Vec<u8> {
    let arp = ArpRepr::EthernetIpv4 {
        operation: ArpOperation::Request,
        source_hardware_addr: PEER_MAC,
        source_protocol_addr: ROUTER,
        target_hardware_addr: EthernetAddress([0; 6]),
        target_protocol_addr: LEASED,
    };
    let mut bytes = std::vec![0u8; arp.buffer_len()];
    arp.emit(&mut ArpPacket::new_unchecked(&mut bytes[..]));
    frame(EthernetAddress::BROADCAST, EthernetProtocol::Arp, &bytes)
}

/// **An interface leased through `router`**, by a discover, an offer, a request and an
/// acknowledgement, the last at 20 ms; and what that pass said.
fn leased(router: Option<Ipv4Address>) -> (Nic, Vec<News>) {
    let mut nic = Nic::new(link(true, 0), 1, Instant::ZERO);
    assert_eq!(nic.phase(), Phase::Discovering);
    read(&mut nic, None, &[], 1);
    let offer = answer(DhcpMessageType::Offer, xid(&sent(&mut nic)), router);
    read(&mut nic, None, &[offer], 10);
    let ack = answer(DhcpMessageType::Ack, xid(&sent(&mut nic)), router);
    let news = read(&mut nic, None, &[ack], 20);
    sent(&mut nic);
    (nic, news)
}

#[test]
fn a_lease_brings_its_address_route_and_dns_and_ends_when_its_acknowledgement_says() {
    let (nic, news) = leased(Some(ROUTER));
    assert_eq!(news, [News::Leased]);
    assert_eq!(nic.phase(), Phase::Leased);
    let lease = nic.lease().expect("leased");
    assert_eq!(lease.address, Ipv4Cidr::new(LEASED, 24));
    assert_eq!((lease.router, lease.dns.as_slice()), (Some(ROUTER), [DNS].as_slice()));
    assert_eq!(lease.ends, Some(Instant::from_millis(20) + Duration::from_secs(120)));
    assert_eq!(nic.iface.ip_addrs(), [IpCidr::Ipv4(Ipv4Cidr::new(LEASED, 24))]);
}

#[test]
fn a_router_off_the_subnet_or_at_the_address_itself_is_not_routed_through() {
    for bad in [Ipv4Address::new(10, 9, 8, 7), LEASED] {
        let (nic, news) = leased(Some(bad));
        assert_eq!(news, [News::RouterRefused(bad), News::Leased], "{bad}");
        assert_eq!(nic.lease().and_then(|l| l.router), None, "{bad}");
        assert_eq!(nic.lease().map(|l| l.address), Some(Ipv4Cidr::new(LEASED, 24)), "the address is still leased");
    }
}

#[test]
fn an_arp_request_and_a_ping_are_answered_at_the_leased_address() {
    let (mut nic, _) = leased(Some(ROUTER));
    read(&mut nic, None, &[router_asks()], 30);
    let replies: Vec<_> = sent(&mut nic)
        .iter()
        .filter_map(|f| {
            ArpRepr::parse(&ArpPacket::new_checked(EthernetFrame::new_checked(&f[..]).ok()?.payload()).ok()?).ok()
        })
        .collect();
    let ArpRepr::EthernetIpv4 { operation, source_protocol_addr, target_hardware_addr, .. } = replies[0] else {
        panic!("{replies:?}")
    };
    assert_eq!((operation, source_protocol_addr, target_hardware_addr), (ArpOperation::Reply, LEASED, PEER_MAC));

    let echo = Icmpv4Repr::EchoRequest { ident: 7, seq_no: 1, data: b"nitrox" };
    let ip = Ipv4Repr {
        src_addr: ROUTER,
        dst_addr: LEASED,
        next_header: IpProtocol::Icmp,
        payload_len: echo.buffer_len(),
        hop_limit: 64,
    };
    let caps = ChecksumCapabilities::default();
    let mut packet = std::vec![0u8; ip.buffer_len() + echo.buffer_len()];
    let mut ipv4 = Ipv4Packet::new_unchecked(&mut packet[..]);
    ip.emit(&mut ipv4, &caps);
    echo.emit(&mut Icmpv4Packet::new_unchecked(ipv4.payload_mut()), &caps);
    read(&mut nic, None, &[frame(HOST_MAC, EthernetProtocol::Ipv4, &packet)], 40);
    let pong = sent(&mut nic).iter().find_map(|f| {
        let ip = Ipv4Packet::new_checked(EthernetFrame::new_checked(&f[..]).ok()?.payload()).ok()?;
        let icmp = Icmpv4Packet::new_checked(ip.payload()).ok()?;
        match Icmpv4Repr::parse(&icmp, &caps).ok()? {
            Icmpv4Repr::EchoReply { ident, seq_no, data } => Some((ip.dst_addr(), ident, seq_no, data.to_vec())),
            _ => None,
        }
    });
    assert_eq!(pong, Some((ROUTER, 7, 1, b"nitrox".to_vec())));
}

#[test]
fn a_link_down_drops_the_lease_and_so_does_a_bounce_read_late() {
    let (mut nic, _) = leased(Some(ROUTER));
    let down = link(false, 1);
    assert_eq!(read(&mut nic, Some(down), &[], 30), [News::Link(down), News::Lost]);
    assert_eq!((nic.phase(), nic.lease()), (Phase::Down, None));
    assert!(nic.iface.ip_addrs().is_empty());
    assert_eq!(nic.poll_at(Instant::from_millis(31)), None, "nothing to do while it is down");

    let up = link(true, 2);
    assert_eq!(read(&mut nic, Some(up), &[], 40), [News::Link(up)]);
    assert_eq!(nic.phase(), Phase::Discovering);
    let discover = xid(&sent(&mut nic));
    let offer = answer(DhcpMessageType::Offer, discover, Some(ROUTER));
    read(&mut nic, None, &[offer], 50);
    let ack = answer(DhcpMessageType::Ack, xid(&sent(&mut nic)), Some(ROUTER));
    assert_eq!(read(&mut nic, None, &[ack], 60), [News::Leased], "a link up discovers afresh");

    let bounced = link(true, 4);
    assert_eq!(read(&mut nic, Some(bounced), &[], 70), [News::Link(bounced), News::Lost]);
    assert_eq!(nic.phase(), Phase::Discovering, "the network beyond a bounce may be another");
    assert!(!sent(&mut nic).is_empty(), "and it is asked of again");
}

#[test]
fn a_renewal_that_changes_nothing_moves_the_leases_end_and_says_nothing() {
    let (mut nic, _) = leased(Some(ROUTER));
    // At the renewal, as the router's MAC learned at the lease is forgotten after 60 s.
    let renewal = 61_000;
    read(&mut nic, None, &[router_asks()], renewal);
    let ack = answer(DhcpMessageType::Ack, xid(&sent(&mut nic)), Some(ROUTER));
    assert_eq!(read(&mut nic, None, &[ack], renewal + 5), []);
    assert_eq!(nic.lease().and_then(|l| l.ends), Some(Instant::from_millis(renewal + 5) + Duration::from_secs(120)));
}

#[test]
fn the_table_says_what_an_interface_holds_and_nothing_it_does_not() {
    use crate::table::{row, table};
    use libstream::wire::{Table, Value};
    let (mut nic, _) = leased(Some(ROUTER));
    let at = Instant::from_millis(20) + Duration::from_secs(20);
    let s = |t: &str| Value::Str(t.into());
    let leased_row = [
        s("net-5"),
        s("02:00:00:00:00:01"),
        Value::Bool(true),
        Value::Int(1000),
        s("full"),
        Value::Int(0),
        s("leased"),
        s("10.0.2.15/24"),
        s("10.0.2.2"),
        s("10.0.2.3"),
        Value::Int(100),
    ];
    assert_eq!(row("net-5", &nic, at), leased_row);
    read(&mut nic, Some(link(false, 1)), &[], 30);
    let down = row("net-5", &nic, at);
    let nulls: Vec<usize> = down.iter().enumerate().filter(|(_, v)| **v == Value::Null).map(|(i, _)| i).collect();
    assert_eq!(nulls, [3, 4, 7, 8, 9, 10], "no speed, duplex, address, router, DNS or lease");
    assert_eq!((&down[2], &down[6]), (&Value::Bool(false), &s("down")));
    let decoded = Table::decode(&table(std::vec![leased_row.to_vec(), down])).expect("decodes");
    assert_eq!(decoded.rows.len(), 2);
    assert_eq!(decoded.rows[0], leased_row);
}

/// The router the interface's default route goes through, if it has one.
fn default_route(nic: &Nic) -> Option<smoltcp::wire::IpAddress> {
    nic.iface.routes().get_default_ipv4_route().map(|r| r.via_router)
}

#[test]
fn a_link_down_read_drops_its_frames_so_the_read_that_brings_the_link_back_is_armed() {
    let (mut nic, _) = leased(Some(ROUTER));
    read(&mut nic, Some(link(false, 1)), &[router_asks()], 30);
    assert!(nic.port.drained(), "its frames dropped: nothing would take them while the link is down");
}

#[test]
fn a_lease_lost_or_one_without_a_router_takes_the_default_route_away() {
    let (mut nic, _) = leased(Some(ROUTER));
    assert_eq!(default_route(&nic), Some(ROUTER.into()));
    read(&mut nic, Some(link(false, 1)), &[], 30);
    assert_eq!(default_route(&nic), None, "a link down");
    read(&mut nic, Some(link(true, 2)), &[], 40);
    let offer = answer(DhcpMessageType::Offer, xid(&sent(&mut nic)), Some(ROUTER));
    read(&mut nic, None, &[offer], 50);
    let ack = answer(DhcpMessageType::Ack, xid(&sent(&mut nic)), Some(ROUTER));
    read(&mut nic, None, &[ack], 60);
    assert_eq!(default_route(&nic), Some(ROUTER.into()));
    read(&mut nic, None, &[router_asks()], 61_000);
    let off = Ipv4Address::new(10, 9, 8, 7);
    let renewed = answer(DhcpMessageType::Ack, xid(&sent(&mut nic)), Some(off));
    assert_eq!(read(&mut nic, None, &[renewed], 61_005), [News::RouterRefused(off), News::Leased]);
    assert_eq!(default_route(&nic), None, "a lease whose router is off the subnet keeps none");
}

#[test]
fn a_lease_after_a_bounce_keeps_nothing_of_the_last_ones_end() {
    let (mut nic, _) = leased(Some(ROUTER));
    assert!(nic.lease().and_then(|l| l.ends).is_some());
    read(&mut nic, Some(link(true, 2)), &[], 30);
    let offer = answer(DhcpMessageType::Offer, xid(&sent(&mut nic)), Some(ROUTER));
    read(&mut nic, None, &[offer], 40);
    let ack = dhcp_frame(DhcpMessageType::Ack, xid(&sent(&mut nic)), Some(ROUTER), None, HOST_MAC, 68);
    assert_eq!(read(&mut nic, None, &[ack], 50), [News::Leased]);
    assert_eq!(nic.lease().map(|l| l.ends), Some(None), "an acknowledgement that gave no time");
}

#[test]
fn a_link_change_is_news_with_no_count_moved() {
    let mut nic = Nic::new(link(true, 0), 1, Instant::ZERO);
    assert_eq!(read(&mut nic, Some(link(false, 0)), &[], 1), [News::Link(link(false, 0))]);
}

#[test]
fn only_an_acknowledgement_of_its_own_request_moves_a_leases_end() {
    let (mut nic, _) = leased(Some(ROUTER));
    let ends = |nic: &Nic| nic.lease().and_then(|l| l.ends);
    let was = ends(&nic);
    let request = nic.requested.expect("the request that leased it");
    let stray = [
        dhcp_frame(DhcpMessageType::Ack, request ^ 1, Some(ROUTER), Some(600), HOST_MAC, 68),
        dhcp_frame(DhcpMessageType::Offer, request, Some(ROUTER), Some(600), HOST_MAC, 68),
        dhcp_frame(DhcpMessageType::Ack, request, Some(ROUTER), Some(600), PEER_MAC, 68),
        dhcp_frame(DhcpMessageType::Ack, request, Some(ROUTER), Some(600), HOST_MAC, 69),
    ];
    for (i, frame) in stray.iter().enumerate() {
        read(&mut nic, None, core::slice::from_ref(frame), 30 + i as i64);
        assert_eq!(ends(&nic), was, "stray {i} moved it");
    }
    read(&mut nic, None, &[router_asks()], 61_000);
    let renewal = xid(&sent(&mut nic));
    let two = [
        dhcp_frame(DhcpMessageType::Ack, renewal, Some(ROUTER), Some(60), HOST_MAC, 68),
        dhcp_frame(DhcpMessageType::Ack, renewal, Some(ROUTER), Some(300), HOST_MAC, 68),
    ];
    read(&mut nic, None, &two, 61_005);
    assert_eq!(ends(&nic), Some(Instant::from_millis(61_005) + Duration::from_secs(300)), "the last read");
}

#[test]
fn the_loopback_is_leased_127_0_0_1_slash_8_and_asks_to_be_polled_while_frames_wait() {
    let now = Instant::from_secs(1);
    let mut lo = Nic::loopback(5, now);
    let lease = lo.lease().cloned().unwrap();
    assert_eq!(
        (lease.address, lease.router, lease.dns.len()),
        (Ipv4Cidr::new(Ipv4Address::new(127, 0, 0, 1), 8), None, 0)
    );
    assert_eq!(lo.poll_at(now), None, "nothing to send");
    let mut stage = Stage::new();
    stage.push(60, |f| f.fill(0));
    let bytes = stage.bytes().to_vec();
    lo.port.load(bytes.len(), |b| {
        b.copy_from_slice(&bytes);
        true
    });
    assert_eq!(lo.poll_at(now), Some(now), "a frame not yet read");
    lo.poll(now, &mut Vec::new());
    assert!(lo.port.drained());
}

#[test]
fn a_lease_in_127_slash_8_is_refused_and_loopback_stays_the_loopbacks() {
    let mut nic = Nic::new(link(true, 0), 1, Instant::ZERO);
    read(&mut nic, None, &[], 1);
    let (loopback, mask) = (Ipv4Address::new(127, 0, 0, 9), Ipv4Address::new(255, 0, 0, 0));
    let at = |kind, xid| offering((kind, xid, None, Some(120), HOST_MAC, 68), loopback, mask);
    let offer = at(DhcpMessageType::Offer, xid(&sent(&mut nic)));
    read(&mut nic, None, &[offer], 10);
    let ack = at(DhcpMessageType::Ack, xid(&sent(&mut nic)));
    let news = read(&mut nic, None, &[ack], 20);
    assert_eq!(news, [News::AddressRefused(loopback)]);
    assert_eq!((nic.lease(), nic.phase()), (None, Phase::Discovering), "no lease taken");
    let mut lo = Nic::loopback(2, Instant::ZERO);
    let nics = [Some(&mut nic), Some(&mut lo)];
    assert_eq!(crate::route::choose(&nics, Ipv4Address::new(127, 0, 0, 1)), Some(1));
    assert_eq!(crate::route::holding(&nics, Ipv4Address::new(127, 0, 0, 9)), None);
}

#[test]
fn one_pass_of_the_loopback_carries_a_whole_handshake() {
    use smoltcp::socket::tcp;
    let now = Instant::from_secs(1);
    let mut lo = Nic::loopback(4, now);
    let socket =
        || tcp::Socket::new(tcp::SocketBuffer::new(std::vec![0; 1024]), tcp::SocketBuffer::new(std::vec![0; 1024]));
    let (iface, sockets) = lo.parts();
    let mut server = socket();
    server.listen(7000).unwrap();
    let mut client = socket();
    client.connect(iface.context(), (Ipv4Address::new(127, 0, 0, 1), 7000), 50_000).unwrap();
    let (server, client) = (sockets.add(server), sockets.add(client));
    lo.poll(now, &mut Vec::new());
    let (_, sockets) = lo.parts();
    let state = |h| sockets.get::<tcp::Socket>(h).state();
    assert_eq!((state(client), state(server)), (tcp::State::Established, tcp::State::Established));
}
