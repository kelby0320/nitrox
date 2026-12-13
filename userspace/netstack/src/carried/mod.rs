//! **The fixes carried in `third_party/smoltcp/`, each held at smoltcp's public API**: an
//! `Interface` over an Ethernet link in memory, fed the frames a peer would send.

mod dhcp;
mod segments;

use std::collections::VecDeque;
use std::vec::Vec;

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{ChecksumCapabilities, Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::time::Instant;
use smoltcp::wire::{
    ArpOperation, ArpPacket, ArpRepr, EthernetAddress, EthernetFrame, EthernetProtocol, IpCidr, IpProtocol,
    Ipv4Address, Ipv4Packet, Ipv4Repr, TcpControl, TcpPacket, TcpRepr, TcpSeqNumber,
};

pub(crate) const HOST_MAC: EthernetAddress = EthernetAddress([0x02, 0, 0, 0, 0, 0x01]);
pub(crate) const PEER_MAC: EthernetAddress = EthernetAddress([0x02, 0, 0, 0, 0, 0x02]);
pub(crate) const HOST_IP: Ipv4Address = Ipv4Address::new(192, 168, 69, 1);
pub(crate) const PEER_IP: Ipv4Address = Ipv4Address::new(192, 168, 69, 2);
pub(crate) const HOST_PORT: u16 = 80;
pub(crate) const PEER_PORT: u16 = 40000;
pub(crate) const PEER_ISN: TcpSeqNumber = TcpSeqNumber(1000);

/// **An Ethernet link in memory**: frames queued for the host, and those it sent. It takes at most
/// `room` frames, so an egress loop that never ends shows as a full link, not a hung test.
pub(crate) struct Link {
    pub(crate) rx: VecDeque<Vec<u8>>,
    pub(crate) tx: Vec<Vec<u8>>,
    pub(crate) room: usize,
    /// The frame the peer may send: a NIC on a network of jumbo frames sends more than ours.
    pub(crate) mtu: usize,
}

pub(crate) struct Rx(Vec<u8>);
pub(crate) struct Tx<'a>(&'a mut Link);

impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut frame = std::vec![0u8; len];
        let r = f(&mut frame);
        self.0.tx.push(frame);
        r
    }
}

impl Device for Link {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Rx, Tx<'_>)> {
        let frame = self.rx.pop_front()?;
        Some((Rx(frame), Tx(self)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Tx<'_>> {
        (self.tx.len() < self.room).then_some(Tx(self))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = self.mtu;
        caps
    }
}

impl Link {
    pub(crate) fn new() -> Link {
        Link { rx: VecDeque::new(), tx: Vec::new(), room: 1000, mtu: 1514 }
    }

    /// An ARP request from the peer, which is how the host learns the peer's address.
    pub(crate) fn arp(&mut self) {
        let repr = ArpRepr::EthernetIpv4 {
            operation: ArpOperation::Request,
            source_hardware_addr: PEER_MAC,
            source_protocol_addr: PEER_IP,
            target_hardware_addr: EthernetAddress([0; 6]),
            target_protocol_addr: HOST_IP,
        };
        let mut arp = std::vec![0u8; repr.buffer_len()];
        repr.emit(&mut ArpPacket::new_unchecked(&mut arp[..]));
        self.rx.push_back(frame(EthernetAddress::BROADCAST, EthernetProtocol::Arp, &arp));
    }

    /// A TCP segment from the peer to the host.
    pub(crate) fn send(&mut self, repr: &TcpRepr) {
        let ip = Ipv4Repr {
            src_addr: PEER_IP,
            dst_addr: HOST_IP,
            next_header: IpProtocol::Tcp,
            payload_len: repr.buffer_len(),
            hop_limit: 64,
        };
        let caps = ChecksumCapabilities::default();
        let mut packet = std::vec![0u8; ip.buffer_len() + repr.buffer_len()];
        let mut ipv4 = Ipv4Packet::new_unchecked(&mut packet[..]);
        ip.emit(&mut ipv4, &caps);
        repr.emit(&mut TcpPacket::new_unchecked(ipv4.payload_mut()), &PEER_IP.into(), &HOST_IP.into(), &caps);
        self.rx.push_back(frame(HOST_MAC, EthernetProtocol::Ipv4, &packet));
    }

    /// The TCP segments the host has sent since the last call, as [`Sent`]s.
    pub(crate) fn sent(&mut self) -> Vec<Sent> {
        self.tx.drain(..).filter_map(|f| Sent::parse(&f)).collect()
    }
}

pub(crate) fn frame(dst: EthernetAddress, kind: EthernetProtocol, payload: &[u8]) -> Vec<u8> {
    let mut bytes = std::vec![0u8; 14 + payload.len()];
    let mut eth = EthernetFrame::new_unchecked(&mut bytes[..]);
    eth.set_src_addr(PEER_MAC);
    eth.set_dst_addr(dst);
    eth.set_ethertype(kind);
    eth.payload_mut().copy_from_slice(payload);
    bytes
}

/// What the host sent in a TCP segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sent {
    pub(crate) control: TcpControl,
    pub(crate) seq: TcpSeqNumber,
    pub(crate) ack: Option<TcpSeqNumber>,
    pub(crate) window: u16,
    pub(crate) len: usize,
}

impl Sent {
    fn parse(frame: &[u8]) -> Option<Sent> {
        let eth = EthernetFrame::new_checked(frame).ok()?;
        let ip = Ipv4Packet::new_checked(eth.payload()).ok().filter(|_| eth.ethertype() == EthernetProtocol::Ipv4)?;
        let tcp = TcpPacket::new_checked(ip.payload()).ok()?;
        let caps = ChecksumCapabilities::default();
        let repr = TcpRepr::parse(&tcp, &ip.src_addr().into(), &ip.dst_addr().into(), &caps).ok()?;
        Some(Sent {
            control: repr.control,
            seq: repr.seq_number,
            ack: repr.ack_number,
            window: repr.window_len,
            len: repr.payload.len(),
        })
    }
}

/// A segment from the peer's port to the host's, carrying nothing but what a test sets.
pub(crate) fn segment(control: TcpControl, seq: TcpSeqNumber, ack: Option<TcpSeqNumber>) -> TcpRepr<'static> {
    TcpRepr {
        src_port: PEER_PORT,
        dst_port: HOST_PORT,
        control,
        seq_number: seq,
        ack_number: ack,
        window_len: 1024,
        window_scale: None,
        max_seg_size: None,
        sack_permitted: false,
        sack_ranges: [None; 3],
        timestamp: None,
        payload: &[],
    }
}

/// The host's interface on the link, at [`HOST_IP`].
pub(crate) fn interface(link: &mut Link) -> Interface {
    let mut config = Config::new(HOST_MAC.into());
    config.random_seed = 0x6e69_7472_6f78;
    let mut iface = Interface::new(config, link, Instant::ZERO);
    iface.update_ip_addrs(|addrs| addrs.push(IpCidr::new(HOST_IP.into(), 24)).unwrap());
    iface
}

/// A TCP socket listening on [`HOST_PORT`], with `rx` bytes to receive into.
pub(crate) fn listener(sockets: &mut SocketSet<'static>, rx: usize) -> SocketHandle {
    let rx = tcp::SocketBuffer::new(std::vec![0; rx]);
    let tx = tcp::SocketBuffer::new(std::vec![0; 1024]);
    let handle = sockets.add(tcp::Socket::new(rx, tx));
    sockets.get_mut::<tcp::Socket>(handle).listen(HOST_PORT).unwrap();
    handle
}

/// **A connection the host accepted**, the peer's ISN [`PEER_ISN`] and its window `window`: the
/// host's sockets, the connection's handle and the host's ISN.
pub(crate) struct Accepted {
    pub(crate) iface: Interface,
    pub(crate) sockets: SocketSet<'static>,
    pub(crate) handle: SocketHandle,
    pub(crate) isn: TcpSeqNumber,
}

pub(crate) fn accept(link: &mut Link, rx: usize, window: u16) -> Accepted {
    let mut iface = interface(link);
    let mut sockets = SocketSet::new(Vec::new());
    let handle = listener(&mut sockets, rx);
    link.arp();
    link.send(&TcpRepr { max_seg_size: Some(1460), ..segment(TcpControl::Syn, PEER_ISN, None) });
    iface.poll(Instant::from_millis(1), link, &mut sockets);
    let syn_ack = link.sent().into_iter().find(|s| s.control == TcpControl::Syn).expect("a SYN-ACK");
    let isn = syn_ack.seq;
    link.send(&TcpRepr { window_len: window, ..segment(TcpControl::None, PEER_ISN + 1, Some(isn + 1)) });
    iface.poll(Instant::from_millis(2), link, &mut sockets);
    assert_eq!(sockets.get::<tcp::Socket>(handle).state(), tcp::State::Established);
    link.sent();
    Accepted { iface, sockets, handle, isn }
}
