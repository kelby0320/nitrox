//! **Names**: an A lookup held while it is resolved, asked of the lease's DNS servers in turn, or of
//! one server for `dns-via`, and answered with a TSM1 table of addresses.
//!
//! **A lookup is held at most [`WHOLE`]**, and at most [`HELD_MAX`] at once: the kernel holds 8 of
//! an endpoint's lookups at a time, and the rest are a socket's or a table's, answered at once.

pub mod codec;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::net::Ipv4Addr;
use libkern::error::KError;
use smoltcp::iface::{SocketHandle, SocketSet};
use smoltcp::socket::{tcp, udp};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{IpAddress, IpEndpoint};

use crate::nic::Nic;
use crate::route::{self, Ports};
use crate::table;
use codec::Said;

/// Lookups held at once.
pub const HELD_MAX: usize = 6;
/// Names cached.
pub const CACHE_MAX: usize = 64;
/// One try: a server asked, and its answer waited for. **A try that fails sooner is followed only
/// at its end**, so a server that fails at once is not asked at the pace of its round trip.
const TRY: Duration = Duration::from_secs(2);
/// Tries for a lookup, each server in turn.
const TRIES: usize = 3;
/// A lookup's whole time: three tries.
pub const WHOLE: Duration = Duration::from_secs(6);
/// The seconds `localhost` is said to be good for: it is the loopback's for good (RFC 6761 §6.3).
const LOCALHOST_TTL: u32 = 86_400;
/// A TCP answer's most bytes.
const TCP_MAX: usize = 65_537;

/// A lookup's answer: a TSM1 table, or why there is none.
pub type Answered = Result<Vec<u8>, KError>;

struct Cached {
    name: String,
    addresses: Vec<Ipv4Addr>,
    until: Instant,
}

/// The socket a try is asked on.
enum Via {
    Udp(usize, SocketHandle, u16),
    Tcp(usize, SocketHandle, u16, Vec<u8>),
}

impl Via {
    fn port(&self) -> u16 {
        match self {
            Via::Udp(_, _, p) | Via::Tcp(_, _, p, _) => *p,
        }
    }

    fn remove(self, nics: &mut [Option<&mut Nic>]) {
        let (Via::Udp(nic, h, _) | Via::Tcp(nic, h, _, _)) = self;
        if let Some(sockets) = set(nics, nic) {
            sockets.remove(h);
        }
    }
}

struct Ask {
    key: u64,
    asked: String,
    name: String,
    aliases: usize,
    ttl: u32,
    servers: Vec<IpEndpoint>,
    /// `dns-via`: neither read from nor written to the cache.
    direct: bool,
    failures: usize,
    /// Whose turn it is among `servers`: each try's end moves it on, and so does a server no
    /// interface reaches, passed over without a try.
    turn: usize,
    /// The last try ended in a server's failure rather than its silence.
    failed: bool,
    over_tcp: bool,
    id: u16,
    via: Option<Via>,
    sent: bool,
    try_until: Instant,
    until: Instant,
}

/// Every name's lookup held, and the cache.
#[derive(Default)]
pub struct Resolver {
    asks: Vec<Ask>,
    cache: Vec<Cached>,
    /// The servers the machine names, asked before any lease's.
    named: Vec<IpEndpoint>,
}

fn set<'a>(nics: &'a mut [Option<&mut Nic>], i: usize) -> Option<&'a mut SocketSet<'static>> {
    Some(nics.get_mut(i)?.as_deref_mut()?.parts().1)
}

/// The servers `named`, then the DNS servers of every lease, in the NICs' order, each once.
fn servers(named: &[IpEndpoint], nics: &[Option<&mut Nic>]) -> Vec<IpEndpoint> {
    let leased = nics.iter().flatten().filter_map(|n| n.lease()).flat_map(|l| l.dns.iter());
    let mut out: Vec<IpEndpoint> = Vec::new();
    for e in named.iter().copied().chain(leased.map(|dns| IpEndpoint::new(IpAddress::Ipv4(*dns), 53))) {
        if !out.contains(&e) {
            out.push(e);
        }
    }
    out
}

fn rows(name: &str, addresses: &[Ipv4Addr], ttl: u32) -> Vec<u8> {
    table::names(name, addresses, ttl)
}

impl Resolver {
    /// **The servers the machine names**, asked before every lease's.
    pub fn name(&mut self, servers: Vec<IpEndpoint>) {
        self.named = servers;
    }

    /// The ports its sockets hold.
    pub fn ports(&self) -> impl Iterator<Item = u16> + '_ {
        self.asks.iter().filter_map(|a| a.via.as_ref().map(Via::port))
    }

    /// **A lookup of `name`**, under `key`: answered at once from the cache, or refused, or held,
    /// `None`, for [`progress`](Self::progress) to answer. `server` asks it alone, and passes the cache by.
    pub fn ask(
        &mut self,
        key: u64,
        name: &str,
        server: Option<IpEndpoint>,
        nics: &[Option<&mut Nic>],
        now: Instant,
    ) -> Result<Option<Vec<u8>>, KError> {
        if !codec::valid(name) {
            return Err(KError::InvalidArgument);
        }
        let asked = name.to_ascii_lowercase();
        if asked == "localhost" || asked.ends_with(".localhost") {
            return Ok(Some(rows(&asked, &[Ipv4Addr::LOCALHOST], LOCALHOST_TTL)));
        }
        self.cache.retain(|c| c.until > now);
        if server.is_none()
            && let Some(c) = self.cache.iter().find(|c| c.name == asked)
        {
            let left = ((c.until - now).total_millis() / 1000) as u32;
            return Ok(Some(rows(&asked, &c.addresses, left)));
        }
        if self.asks.len() >= HELD_MAX {
            return Err(KError::WouldBlock);
        }
        let servers = server.map_or_else(|| servers(&self.named, nics), |s| vec![s]);
        if servers.is_empty() {
            return Err(KError::NotFound);
        }
        self.asks.push(Ask {
            key,
            name: asked.clone(),
            asked,
            aliases: 0,
            ttl: u32::MAX,
            servers,
            direct: server.is_some(),
            failures: 0,
            turn: 0,
            failed: false,
            over_tcp: false,
            id: 0,
            via: None,
            sent: false,
            try_until: now,
            until: now + WHOLE,
        });
        Ok(None)
    }

    /// **One pass**: each lookup asked, its answer read, or its time up; into `out`, each one ended.
    pub fn progress(
        &mut self,
        nics: &mut [Option<&mut Nic>],
        now: Instant,
        rand: &mut Ports,
        taken: &[u16],
        out: &mut Vec<(u64, Answered)>,
    ) {
        let mut held: Vec<u16> = self.ports().collect();
        let mut i = 0;
        while i < self.asks.len() {
            let ended = self.step(i, nics, now, rand, taken, &mut held);
            match ended {
                Some(answer) => {
                    let mut ask = self.asks.remove(i);
                    if let Some(via) = ask.via.take() {
                        via.remove(nics);
                    }
                    if let (Ok(addresses), false) = (&answer, ask.direct) {
                        self.keep(&ask, addresses, now);
                    }
                    let answer = answer.map(|a| rows(&ask.asked, &a, ask.ttl));
                    out.push((ask.key, answer));
                }
                None => i += 1,
            }
        }
    }

    /// One lookup's pass; its end, if it has ended.
    fn step(
        &mut self,
        i: usize,
        nics: &mut [Option<&mut Nic>],
        now: Instant,
        rand: &mut Ports,
        taken: &[u16],
        held: &mut Vec<u16>,
    ) -> Option<Result<Vec<Ipv4Addr>, KError>> {
        let ask = &mut self.asks[i];
        for _ in 0..=codec::ALIASES_MAX + 2 {
            if now >= ask.until {
                return Some(Err(ask.ended()));
            }
            if now >= ask.try_until {
                if ask.via.is_some() {
                    ask.give_up(false);
                }
                if ask.failures >= TRIES {
                    return Some(Err(ask.ended()));
                }
                if !ask.begin(nics, now, rand, taken, held) {
                    return Some(Err(KError::NotFound));
                }
            }
            ask.send(nics);
            match ask.read(nics)? {
                Said::Addresses(addresses, ttl) => {
                    ask.ttl = ask.ttl.min(ttl);
                    return Some(Ok(addresses));
                }
                Said::NoSuchName => return Some(Err(KError::NotFound)),
                Said::Alias(to, ttl) => {
                    ask.aliases += 1;
                    if ask.aliases > codec::ALIASES_MAX || !codec::valid(&to) {
                        return Some(Err(KError::NotFound));
                    }
                    ask.ttl = ask.ttl.min(ttl);
                    ask.name = to;
                    ask.try_until = now;
                }
                Said::Truncated => {
                    ask.over_tcp = true;
                    ask.try_until = now;
                }
                Said::Failed if ask.failures + 1 >= TRIES => return Some(Err(KError::IoError)),
                Said::Failed => ask.give_up(true),
            }
            if let Some(via) = ask.via.take() {
                via.remove(nics);
            }
        }
        None
    }

    fn keep(&mut self, ask: &Ask, addresses: &[Ipv4Addr], now: Instant) {
        if ask.ttl == 0 {
            return;
        }
        self.cache.retain(|c| c.name != ask.asked && c.until > now);
        if self.cache.len() >= CACHE_MAX
            && let Some(soonest) = self.cache.iter().enumerate().min_by_key(|(_, c)| c.until).map(|(i, _)| i)
        {
            self.cache.remove(soonest);
        }
        let until = now + Duration::from_secs(u64::from(ask.ttl));
        self.cache.push(Cached { name: ask.asked.clone(), addresses: addresses.to_vec(), until });
    }

    /// When a lookup must be looked at: a try's end, or its whole time's.
    pub fn due(&self) -> Option<Instant> {
        self.asks.iter().map(|a| a.try_until.min(a.until)).min()
    }

    /// The NIC `nic` has gone: a try on it is asked again at once.
    pub fn nic_gone(&mut self, nic: usize) {
        for ask in &mut self.asks {
            if matches!(ask.via, Some(Via::Udp(n, ..) | Via::Tcp(n, ..)) if n == nic) {
                ask.via = None;
                ask.try_until = Instant::ZERO;
            }
        }
    }
}

impl Ask {
    /// The try has failed, by the server's word or its silence: the next is over UDP, to the next
    /// server, at the try's end.
    fn give_up(&mut self, failed: bool) {
        self.failures += 1;
        self.turn += 1;
        self.failed = failed;
        self.over_tcp = false;
    }

    /// Why a lookup out of tries or time has no answer: a try still asked has had none.
    fn ended(&self) -> KError {
        if self.failed && self.via.is_none() { KError::IoError } else { KError::TimedOut }
    }

    /// The server this try asks: each in turn, a failure moving to the next.
    fn server(&self) -> IpEndpoint {
        self.servers[self.turn % self.servers.len()]
    }

    /// **A try**: the next server, on a socket of its own from a port of its own.
    fn begin(
        &mut self,
        nics: &mut [Option<&mut Nic>],
        now: Instant,
        rand: &mut Ports,
        taken: &[u16],
        held: &mut Vec<u16>,
    ) -> bool {
        if let Some(via) = self.via.take() {
            via.remove(nics);
        }
        let mut reached = None;
        for _ in 0..self.servers.len() {
            let IpAddress::Ipv4(addr) = self.server().addr;
            reached = route::choose(nics, addr);
            if reached.is_some() {
                break;
            }
            self.turn += 1;
        }
        let (Some(nic), server) = (reached, self.server()) else { return false };
        let Some(port) = rand.pick(|p| taken.contains(&p) || held.contains(&p)) else { return false };
        let Some(n) = nics[nic].as_deref_mut() else { return false };
        let (iface, sockets) = n.parts();
        self.via = if self.over_tcp {
            let mut s = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; 4096]), tcp::SocketBuffer::new(vec![0; 1024]));
            if s.connect(iface.context(), server, port).is_err() {
                return false;
            }
            Some(Via::Tcp(nic, sockets.add(s), port, Vec::new()))
        } else {
            let buffer = || udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0; 4096]);
            let mut s = udp::Socket::new(buffer(), buffer());
            if s.bind(port).is_err() {
                return false;
            }
            Some(Via::Udp(nic, sockets.add(s), port))
        };
        held.push(port);
        self.id = rand.draw() as u16;
        self.sent = false;
        self.try_until = now + TRY;
        true
    }

    /// Send the query once the socket can.
    fn send(&mut self, nics: &mut [Option<&mut Nic>]) {
        let server = self.server();
        let (Some(via), false) = (&self.via, self.sent) else { return };
        let Some(query) = codec::query(self.id, &self.name) else { return };
        self.sent = match *via {
            Via::Udp(nic, h, _) => {
                set(nics, nic).is_some_and(|s| s.get_mut::<udp::Socket>(h).send_slice(&query, server).is_ok())
            }
            Via::Tcp(nic, h, _, _) => set(nics, nic).is_some_and(|s| {
                let s = s.get_mut::<tcp::Socket>(h);
                let framed = [&(query.len() as u16).to_be_bytes()[..], &query].concat();
                s.may_send() && s.send_capacity() - s.send_queue() >= framed.len() && s.send_slice(&framed).is_ok()
            }),
        };
    }

    /// What the server has said, if it has said anything of this try's.
    fn read(&mut self, nics: &mut [Option<&mut Nic>]) -> Option<Said> {
        let server = self.server();
        let (id, name) = (self.id, self.name.clone());
        match self.via.as_mut()? {
            Via::Udp(nic, h, _) => {
                let s = set(nics, *nic)?.get_mut::<udp::Socket>(*h);
                while let Ok((data, meta)) = s.recv() {
                    if meta.endpoint == server
                        && let Some(said) = codec::answer(data, id, &name)
                    {
                        return Some(said);
                    }
                }
                None
            }
            Via::Tcp(nic, h, _, got) => {
                let s = set(nics, *nic)?.get_mut::<tcp::Socket>(*h);
                while got.len() < TCP_MAX && s.can_recv() {
                    let _ = s.recv(|b| {
                        let n = b.len().min(TCP_MAX - got.len());
                        got.extend_from_slice(&b[..n]);
                        (n, ())
                    });
                }
                let whole = got.len() >= 2 && got.len() >= 2 + usize::from(u16::from_be_bytes([got[0], got[1]]));
                if whole {
                    return Some(codec::answer(&got[2..], id, &name).unwrap_or(Said::Failed));
                }
                (!s.is_open() || got.len() >= TCP_MAX).then_some(Said::Failed)
            }
        }
    }
}
