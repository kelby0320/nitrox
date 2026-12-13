//! **One NIC, an interface of its own**: its port, its smoltcp `Interface` and sockets, its DHCP
//! client, and the lease that client holds. **The loopback is one too**, at `127.0.0.1/8`, its port
//! handing back what it sends, with no DHCP client.

use alloc::vec::Vec;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::socket::dhcpv4;
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{
    DhcpMessageType, DhcpPacket, DhcpRepr, EthernetAddress, EthernetFrame, EthernetProtocol, HardwareAddress, IpCidr,
    IpProtocol, Ipv4Address, Ipv4Cidr, Ipv4Packet, UdpPacket,
};

use crate::port::Port;
use crate::records::{self, Record, State};

/// An address leased, and what came with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    /// The address and its subnet.
    pub address: Ipv4Cidr,
    /// The default route's router, if the lease named one this server would route through.
    pub router: Option<Ipv4Address>,
    /// Its DNS servers, kept for name lookups: smoltcp keeps up to three.
    pub dns: Vec<Ipv4Address>,
    /// When it ends, by the last acknowledgement read; `None` if that said nothing.
    pub ends: Option<Instant>,
}

/// Where an interface is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Its link is down.
    Down,
    /// Its link is up, and it holds no lease.
    Discovering,
    /// It holds a lease.
    Leased,
}

impl Phase {
    /// Its word in the table.
    pub fn word(self) -> &'static str {
        match self {
            Phase::Down => "down",
            Phase::Discovering => "discovering",
            Phase::Leased => "leased",
        }
    }
}

/// What a pass did that is worth saying.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The link changed, or bounced, to this state.
    Link(State),
    /// A lease was taken, or changed.
    Leased,
    /// The lease was lost.
    Lost,
    /// A lease named a router not unicast or off its subnet, so no default route.
    RouterRefused(Ipv4Address),
    /// A lease offered an address no NIC may hold, in `127/8` or not a host's: not taken.
    AddressRefused(Ipv4Address),
}

/// One NIC's interface.
pub struct Nic {
    /// Its frames in and out.
    pub port: Port,
    iface: Interface,
    sockets: SocketSet<'static>,
    /// `None` for the loopback.
    dhcp: Option<SocketHandle>,
    state: State,
    lease: Option<Lease>,
    /// The lease time the last acknowledgement to this NIC gave, and when it was read: smoltcp
    /// keeps its own to itself.
    acked: Option<(Instant, u32)>,
    /// The transaction of the last DHCP request it sent: an acknowledgement of another is one
    /// smoltcp drops, whose lease time is not this lease's.
    requested: Option<u32>,
}

impl Nic {
    /// An interface for the NIC `state` describes, `seed` its own: two given one would draw the
    /// same sequence numbers and transaction ids.
    pub fn new(state: State, seed: u64, now: Instant) -> Nic {
        let mut port = Port::new();
        let mut config = Config::new(HardwareAddress::Ethernet(EthernetAddress(state.mac)));
        config.random_seed = seed;
        let iface = Interface::new(config, &mut port, now);
        let mut sockets = SocketSet::new(Vec::new());
        let dhcp = Some(sockets.add(dhcpv4::Socket::new()));
        Nic { port, iface, sockets, dhcp, state, lease: None, acked: None, requested: None }
    }

    /// **The loopback**, at `127.0.0.1/8` with no router and no DHCP client: what it sends, it
    /// reads.
    pub fn loopback(seed: u64, now: Instant) -> Nic {
        let state = State { mac: LOOPBACK_MAC, link: true, full_duplex: true, mbits: 0, changes: 0 };
        let mut port = Port::new();
        let mut config = Config::new(HardwareAddress::Ethernet(EthernetAddress(state.mac)));
        config.random_seed = seed;
        let iface = Interface::new(config, &mut port, now);
        let sockets = SocketSet::new(Vec::new());
        let mut nic = Nic { port, iface, sockets, dhcp: None, state, lease: None, acked: None, requested: None };
        nic.apply(Ipv4Cidr::new(Ipv4Address::new(127, 0, 0, 1), 8), None, &[], &mut Vec::new());
        nic
    }

    /// Its state, as the NIC last said.
    pub fn state(&self) -> State {
        self.state
    }

    /// Its interface and the sockets on it.
    pub fn parts(&mut self) -> (&mut Interface, &mut SocketSet<'static>) {
        (&mut self.iface, &mut self.sockets)
    }

    /// Its lease.
    pub fn lease(&self) -> Option<&Lease> {
        self.lease.as_ref()
    }

    /// Where it is.
    pub fn phase(&self) -> Phase {
        match (self.state.link, &self.lease) {
            (false, _) => Phase::Down,
            (true, None) => Phase::Discovering,
            (true, Some(_)) => Phase::Leased,
        }
    }

    /// **One pass**: the state the last read brought applied, its frames handed to smoltcp, and the
    /// DHCP client's news applied. A link down polls nothing, and its frames are dropped so the
    /// next read, which brings the link back, is armed.
    pub fn poll(&mut self, now: Instant, news: &mut Vec<News>) {
        let Some(dhcp) = self.dhcp else { return self.poll_looped(now) };
        if let Some(s) = self.port.take_state() {
            self.set_state(s, news);
        }
        if !self.state.link {
            self.port.discard();
            return;
        }
        self.read_acks(now);
        self.iface.poll(now, &mut self.port, &mut self.sockets);
        self.note_requests();
        let event = match self.sockets.get_mut::<dhcpv4::Socket>(dhcp).poll() {
            Some(dhcpv4::Event::Configured(c)) => Some((c.address, c.router, c.dns_servers.clone())),
            Some(dhcpv4::Event::Deconfigured) => None,
            None => return self.renewed(),
        };
        match event {
            Some((address, _, _)) if !unicast(address.address()) || address.address().is_loopback() => {
                self.drop_lease(news);
                news.push(News::AddressRefused(address.address()));
            }
            Some((address, router, dns)) => self.apply(address, router, &dns, news),
            None => self.drop_lease(news),
        }
    }

    /// **The loopback's pass**: what smoltcp sends read back, until it sends nothing more or
    /// [`LOOP_ROUNDS`] end it, the rest left for the next.
    fn poll_looped(&mut self, now: Instant) {
        for _ in 0..LOOP_ROUNDS {
            self.iface.poll(now, &mut self.port, &mut self.sockets);
            if self.port.stage().bytes().is_empty() && self.port.drained() {
                return;
            }
            self.port.loop_back();
        }
    }

    /// When it must be polled next, `None` while its link is down; at once for the loopback with
    /// frames still to read.
    pub fn poll_at(&mut self, now: Instant) -> Option<Instant> {
        if self.dhcp.is_none() && !self.port.drained() {
            return Some(now);
        }
        self.state.link.then(|| self.iface.poll_at(now, &self.sockets)).flatten()
    }

    /// **A state read**: a link down or a count of changes moved drops the lease and starts the DHCP
    /// client again, as the network beyond a bounce may be another.
    fn set_state(&mut self, s: State, news: &mut Vec<News>) {
        let was = core::mem::replace(&mut self.state, s);
        let bounced = s.changes != was.changes;
        if s.link != was.link || bounced {
            news.push(News::Link(s));
        }
        if (bounced || !s.link)
            && let Some(dhcp) = self.dhcp
        {
            self.drop_lease(news);
            self.sockets.get_mut::<dhcpv4::Socket>(dhcp).reset();
        }
    }

    fn apply(&mut self, address: Ipv4Cidr, router: Option<Ipv4Address>, dns: &[Ipv4Address], news: &mut Vec<News>) {
        self.iface.update_ip_addrs(|addrs| {
            addrs.clear();
            let _ = addrs.push(IpCidr::Ipv4(address));
        });
        let routes = self.iface.routes_mut();
        let router = match router {
            Some(r) if unicast(r) && address.contains_addr(&r) && r != address.address() => {
                let _ = routes.add_default_ipv4_route(r);
                Some(r)
            }
            other => {
                routes.remove_default_ipv4_route();
                if let Some(r) = other {
                    news.push(News::RouterRefused(r));
                }
                None
            }
        };
        let dns = dns.to_vec();
        let ends = self.ends();
        let lease = Lease { address, router, dns, ends };
        if self.lease.as_ref() != Some(&lease) {
            news.push(News::Leased);
        }
        self.lease = Some(lease);
    }

    #[cfg(test)]
    pub(crate) fn lease_for_test(&mut self, address: Ipv4Cidr, router: Option<Ipv4Address>, dns: &[Ipv4Address]) {
        self.apply(address, router, dns, &mut Vec::new());
    }

    fn drop_lease(&mut self, news: &mut Vec<News>) {
        if self.lease.take().is_some() {
            news.push(News::Lost);
        }
        self.acked = None;
        self.iface.update_ip_addrs(|addrs| addrs.clear());
        self.iface.routes_mut().remove_default_ipv4_route();
    }

    /// A renewal that changed nothing says nothing, so the lease's end is moved here.
    fn renewed(&mut self) {
        let ends = self.ends();
        if let Some(lease) = self.lease.as_mut() {
            lease.ends = ends.or(lease.ends);
        }
    }

    fn ends(&self) -> Option<Instant> {
        self.acked.map(|(at, secs)| at + Duration::from_secs(u64::from(secs)))
    }

    /// Note the lease time of a DHCP acknowledgement to this NIC's last request, among the frames
    /// about to be handed to smoltcp.
    fn read_acks(&mut self, now: Instant) {
        let (mac, Some(xid)) = (EthernetAddress(self.state.mac), self.requested) else { return };
        if let Some(secs) = self.port.pending().filter_map(|f| ack_lease(f, mac, xid)).last() {
            self.acked = Some((now, secs));
        }
    }

    /// Note the transaction of a DHCP request smoltcp staged this pass.
    fn note_requests(&mut self) {
        let mac = EthernetAddress(self.state.mac);
        let mut at = 0;
        while let Some(r) = records::next(self.port.stage().bytes(), &mut at) {
            if let Record::Frame(f) = r
                && let Some(d) = dhcp(f).filter(|d| d.port == 67 && d.kind == DhcpMessageType::Request && d.mac == mac)
            {
                self.requested = Some(d.xid);
            }
        }
    }
}

/// The loopback's MAC: locally administered, and no NIC's.
const LOOPBACK_MAC: [u8; 6] = [0x02, 0, 0, 0, 0, 0];
/// The loopback's rounds of sending and reading in one pass: a handshake and its first bytes.
const LOOP_ROUNDS: usize = 8;

/// Unicast as smoltcp has it: not broadcast, multicast or unspecified.
fn unicast(a: Ipv4Address) -> bool {
    !(a.is_broadcast() || a.is_multicast() || a.is_unspecified())
}

/// What a DHCP message says that this server reads.
struct Dhcp {
    /// The UDP port it is sent to.
    port: u16,
    kind: DhcpMessageType,
    xid: u32,
    /// The client it is from or for.
    mac: EthernetAddress,
    lease: Option<u32>,
}

/// The DHCP message `frame` carries, if it carries one.
fn dhcp(frame: &[u8]) -> Option<Dhcp> {
    let eth = EthernetFrame::new_checked(frame).ok()?;
    let ip = (eth.ethertype() == EthernetProtocol::Ipv4).then(|| Ipv4Packet::new_checked(eth.payload()).ok())??;
    let udp = (ip.next_header() == IpProtocol::Udp).then(|| UdpPacket::new_checked(ip.payload()).ok())??;
    let packet = DhcpPacket::new_checked(udp.payload()).ok()?;
    let repr = DhcpRepr::parse(&packet).ok()?;
    let (kind, xid, mac, lease) =
        (repr.message_type, repr.transaction_id, repr.client_hardware_address, repr.lease_duration);
    Some(Dhcp { port: udp.dst_port(), kind, xid, mac, lease })
}

/// The lease time of `frame`, if it is a DHCP acknowledgement to `mac` of transaction `xid` that
/// gives one.
fn ack_lease(frame: &[u8], mac: EthernetAddress, xid: u32) -> Option<u32> {
    dhcp(frame).filter(|d| d.port == 68 && d.kind == DhcpMessageType::Ack && d.mac == mac && d.xid == xid)?.lease
}

#[cfg(test)]
#[path = "nic_tests.rs"]
mod tests;
