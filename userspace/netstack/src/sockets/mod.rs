//! **The sockets**: a channel each, one smoltcp socket or several behind it, and the requests held
//! until they can be answered.
//!
//! **An answer to a held request is offered by [`Sockets::progress`] each pass, the same until the
//! binary has sent it** and says so with [`Sockets::sent`]: only then are bytes taken from smoltcp
//! or queued to it, or a channel made, so a reply that fails to send loses nothing.

use alloc::vec::Vec;
use libkern::error::KError;
use librsproto::net::{
    ECHO_HEADER_LEN, ENDPOINT_LEN, NET_BYTES_MAX, NET_DATAGRAM_MAX, NET_ECHO_MAX, NET_ERR_ADDR_IN_USE,
    NET_ERR_MALFORMED, NET_ERR_OUTSTANDING, NET_ERR_REFUSED, NET_ERR_RESET, NET_ERR_SHUT_DOWN, NET_ERR_TOO_MANY,
    NET_ERR_UNREACHABLE, NET_STATE_OPEN, NetEndpoint, OP_NET_ACCEPT, OP_NET_CANCEL, OP_NET_CLONE, OP_NET_ECHO,
    OP_NET_INFO, OP_NET_OUTCOME, OP_NET_READ, OP_NET_RECV, OP_NET_RECV_FROM, OP_NET_SEND, OP_NET_SEND_TO,
    OP_NET_SET_OPTION, OP_NET_SHUTDOWN, OP_NET_WRITE, build_addresses, build_info, parse_cancel, parse_count,
    parse_datagram, parse_echo, parse_option,
};
use smoltcp::iface::{SocketHandle, SocketSet};
use smoltcp::socket::tcp;
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{IpAddress, IpEndpoint};

use crate::dns::{Answered, Resolver};
use crate::nic::Nic;
use crate::path::Asked;
use crate::route::{self, Ports};

mod ping;
mod tcp_conn;
mod udp;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_dgram;
#[cfg(test)]
mod tests_loop;
#[cfg(test)]
mod tests_names;
#[cfg(test)]
mod wire;

/// The NICs, by slot: what every socket's smoltcp sockets live in.
pub type Nics<'a, 'n> = &'a mut [Option<&'n mut Nic>];

/// **The interfaces a listener or a bound UDP socket is on**: all, or the one holding its address
/// when it was asked for, and there on that address alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct On {
    /// The address asked for, `None` for every interface's.
    pub(crate) addr: Option<core::net::Ipv4Addr>,
    /// The interface holding it.
    pub(crate) nic: Option<usize>,
}

impl On {
    const EVERY: On = On { addr: None, nic: None };

    /// Whether it is on interface `i`.
    pub(crate) fn has(&self, i: usize) -> bool {
        self.nic.is_none_or(|n| n == i)
    }

    /// Whether it and `other` share an address: every interface's meets every address.
    fn meets(&self, other: &On) -> bool {
        self.addr.is_none() || other.addr.is_none() || self.addr == other.addr
    }

    /// Where a smoltcp socket listens or binds: its address alone, so a lease that moves away
    /// leaves it, and every address on every interface.
    pub(crate) fn endpoint(&self, port: u16) -> smoltcp::wire::IpListenEndpoint {
        smoltcp::wire::IpListenEndpoint { addr: self.addr.map(IpAddress::Ipv4), port }
    }

    /// Its end, with `port`: `0.0.0.0` on every interface.
    fn local(&self, port: u16) -> NetEndpoint {
        NetEndpoint { addr: self.addr.map_or([0; 4], |a| a.octets()), port }
    }
}

/// A closed connection is given this long to send what it queued and its FIN, then aborted.
const LINGER: Duration = Duration::from_secs(10);
/// An answer that failed to send is offered again this much later, and not before: a deadline
/// already past would otherwise wake every pass while a client leaves its channel full.
const RETRY: Duration = Duration::from_millis(10);

/// A `KError` and the server code beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The error.
    pub kerror: KError,
    /// A `NET_ERR_*`, or 0.
    pub code: u32,
}

impl Refusal {
    const fn of(kerror: KError, code: u32) -> Refusal {
        Refusal { kerror, code }
    }
    pub(crate) const REFUSED: Refusal = Refusal::of(KError::PeerClosed, NET_ERR_REFUSED);
    pub(crate) const RESET: Refusal = Refusal::of(KError::PeerClosed, NET_ERR_RESET);
    pub(crate) const UNREACHABLE: Refusal = Refusal::of(KError::NotFound, NET_ERR_UNREACHABLE);
    pub(crate) const ADDR_IN_USE: Refusal = Refusal::of(KError::AlreadyExists, NET_ERR_ADDR_IN_USE);
    pub(crate) const TOO_MANY: Refusal = Refusal::of(KError::WouldBlock, NET_ERR_TOO_MANY);
    pub(crate) const OUTSTANDING: Refusal = Refusal::of(KError::WouldBlock, NET_ERR_OUTSTANDING);
    pub(crate) const SHUT_DOWN: Refusal = Refusal::of(KError::InvalidArgument, NET_ERR_SHUT_DOWN);
    pub(crate) const MALFORMED: Refusal = Refusal::of(KError::InvalidArgument, NET_ERR_MALFORMED);
    pub(crate) const TIMED_OUT: Refusal = Refusal::of(KError::TimedOut, 0);
    pub(crate) const UNSUPPORTED: Refusal = Refusal::of(KError::Unsupported, 0);
    pub(crate) const TOO_LARGE: Refusal = Refusal::of(KError::TooLarge, 0);
    pub(crate) const NOT_YET: Refusal = Refusal::of(KError::InvalidArgument, 0);
    pub(crate) const NOT_HELD: Refusal = Refusal::of(KError::NotFound, 0);
}

/// A message for a socket's channel.
#[derive(Debug)]
pub struct Out {
    /// The channel it goes on.
    pub chan: usize,
    /// The op it answers, or `OP_NET_OUTCOME`.
    pub op: u16,
    /// The request it answers, 0 for an outcome.
    pub request_id: u64,
    /// What it says.
    pub answer: Answer,
    then: Then,
}

/// What an [`Out`] says.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// A reply, or an outcome that is ready, with this body.
    Body(Vec<u8>),
    /// An error reply, or an outcome that failed.
    Refused(Refusal),
    /// A reply with this body and a new channel's end; the server's end is the channel `at`.
    Channel {
        /// Where the server's end goes.
        at: usize,
        /// The body.
        body: Vec<u8>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Read,
    Write,
}

/// What sending an [`Out`] does.
#[derive(Clone, Copy, Debug)]
enum Then {
    Nothing,
    Told,
    Release,
    Answered(Slot),
    Take(usize),
    Queue(usize),
    Datagram(usize),
    SendTo(usize),
    Accept(usize, SocketHandle),
    Clone,
}

struct Held {
    op: u16,
    id: u64,
    arg: Arg,
}

enum Arg {
    None,
    Count(usize),
    Bytes(Vec<u8>),
    To(IpEndpoint, Vec<u8>),
    Echo(ping::Echo),
}

struct Chan {
    sock: usize,
    told: bool,
    read: Option<Held>,
    write: Option<Held>,
    clone: Option<u64>,
}

impl Chan {
    fn new(sock: usize, told: bool) -> Chan {
        Chan { sock, told, read: None, write: None, clone: None }
    }

    fn slot(&mut self, slot: Slot) -> &mut Option<Held> {
        match slot {
            Slot::Read => &mut self.read,
            Slot::Write => &mut self.write,
        }
    }
}

enum Kind {
    Tcp(tcp_conn::Conn),
    Listen(tcp_conn::Listen),
    Udp(udp::Udp),
    Ping(ping::Ping),
}

struct Sock {
    refs: usize,
    kind: Kind,
}

/// A connection whose channels have all closed: its FIN given [`LINGER`], or aborted and kept a
/// pass so its reset is sent.
struct Closing {
    nic: usize,
    handle: SocketHandle,
    port: u16,
    until: Instant,
    aborted: bool,
}

/// Every socket's channel and state, and every name's lookup.
pub struct Sockets {
    chans: Vec<Option<Chan>>,
    socks: Vec<Option<Sock>>,
    closing: Vec<Closing>,
    ports: Ports,
    names: Resolver,
    retry: Option<Instant>,
}

fn set<'a>(nics: &'a mut [Option<&mut Nic>], i: usize) -> Option<&'a mut SocketSet<'static>> {
    Some(nics.get_mut(i)?.as_deref_mut()?.parts().1)
}

fn endpoint(e: Option<IpEndpoint>) -> NetEndpoint {
    e.map_or(NetEndpoint::default(), |e| {
        let IpAddress::Ipv4(a) = e.addr;
        NetEndpoint { addr: a.octets(), port: e.port }
    })
}

fn addresses(local: NetEndpoint, peer: NetEndpoint) -> Vec<u8> {
    let mut body = alloc::vec![0; 16];
    let _ = build_addresses(&mut body, local, peer);
    body
}

impl Sockets {
    /// Room for `cap` channels, ports drawn from `seed`.
    pub fn new(cap: usize, seed: u64) -> Sockets {
        let chans = (0..cap).map(|_| None).collect();
        let (socks, closing, names) = (Vec::new(), Vec::new(), Resolver::default());
        Sockets { chans, socks, closing, ports: Ports::new(seed), names, retry: None }
    }

    /// **The name servers the machine names**, asked before every lease's.
    pub fn name_servers(&mut self, servers: Vec<IpEndpoint>) {
        self.names.name(servers);
    }

    /// Stir `seed` into the ports' generator.
    pub fn mix(&mut self, seed: u64) {
        self.ports.mix(seed);
    }

    /// Whether `chan` is a socket's channel.
    pub fn has(&self, chan: usize) -> bool {
        self.chans.get(chan).is_some_and(Option::is_some)
    }

    /// **A socket for `asked`**, on the channel returned: its outcome follows from
    /// [`progress`](Self::progress). A refusal is the outcome the client's channel says at once.
    pub fn open(&mut self, asked: Asked<'_>, nics: Nics<'_, '_>, now: Instant) -> Result<usize, Refusal> {
        let chan = self.chans.iter().position(Option::is_none).ok_or(Refusal::TOO_MANY)?;
        let in_use = |s: &Sockets, port: u16, listen: bool, on: On| {
            let lookups = !listen && s.names.ports().any(|p| p == port);
            lookups
                || s.socks.iter().flatten().any(|s| match &s.kind {
                    Kind::Listen(l) => listen && l.port == port && l.on.meets(&on),
                    Kind::Udp(u) => !listen && u.port == port && u.on.meets(&on),
                    _ => false,
                })
        };
        let on = |addr: Option<core::net::Ipv4Addr>, nics: Nics<'_, '_>| match addr {
            None => Ok(On::EVERY),
            Some(a) => route::holding(nics, a).map(|i| On { addr, nic: Some(i) }).ok_or(Refusal::UNREACHABLE),
        };
        let kind = match asked {
            Asked::Interfaces | Asked::Dns(_) | Asked::DnsVia(..) | Asked::SessionEndpoint => {
                return Err(Refusal::UNSUPPORTED);
            }
            Asked::Tcp(addr, port) => Kind::Tcp(tcp_conn::Conn::connect(self.ephemeral()?, (addr, port), nics, now)?),
            Asked::TcpListen(addr, port) => {
                let on = on(addr, nics)?;
                let port = if port == 0 { self.ephemeral()? } else { port };
                if in_use(self, port, true, on) {
                    return Err(Refusal::ADDR_IN_USE);
                }
                Kind::Listen(tcp_conn::Listen::new(port, on))
            }
            Asked::Udp(peer) => {
                let peer = peer.map(|(a, p)| IpEndpoint::new(IpAddress::Ipv4(a), p));
                Kind::Udp(udp::Udp::new(self.ephemeral()?, peer, On::EVERY))
            }
            Asked::UdpBind(addr, port) => {
                let on = on(addr, nics)?;
                let port = if port == 0 { self.ephemeral()? } else { port };
                if in_use(self, port, false, on) {
                    return Err(Refusal::ADDR_IN_USE);
                }
                Kind::Udp(udp::Udp::new(port, None, on))
            }
            Asked::Ping(addr) => Kind::Ping(ping::Ping::new(self.ports.draw() as u16, addr, nics)?),
        };
        self.chans[chan] = Some(Chan::new(self.insert(kind), false));
        Ok(chan)
    }

    fn insert(&mut self, kind: Kind) -> usize {
        let sock = Some(Sock { refs: 1, kind });
        match self.socks.iter().position(Option::is_none) {
            Some(i) => {
                self.socks[i] = sock;
                i
            }
            None => {
                self.socks.push(sock);
                self.socks.len() - 1
            }
        }
    }

    /// **A name's lookup, under `key`**: its table at once from the cache, refused, or held, `None`,
    /// for [`resolved`](Self::resolved) to answer.
    pub fn resolve(
        &mut self,
        key: u64,
        asked: Asked<'_>,
        nics: Nics<'_, '_>,
        now: Instant,
    ) -> Result<Option<Vec<u8>>, KError> {
        let (name, server) = match asked {
            Asked::Dns(name) => (name, None),
            Asked::DnsVia(a, p, name) => (name, Some(IpEndpoint::new(IpAddress::Ipv4(a), p))),
            _ => return Err(KError::Unsupported),
        };
        self.names.ask(key, name, server, nics, now)
    }

    /// The names' lookups that have ended this pass, each with its key.
    pub fn resolved(&mut self, nics: Nics<'_, '_>, now: Instant, out: &mut Vec<(u64, Answered)>) {
        let taken = self.taken();
        self.names.progress(nics, now, &mut self.ports, &taken, out);
    }

    /// Every port a socket or a closing connection holds; a lookup's are its own to add.
    fn taken(&self) -> Vec<u16> {
        let mut taken: Vec<u16> = self.closing.iter().map(|c| c.port).collect();
        taken.extend(self.socks.iter().flatten().map(|s| match &s.kind {
            Kind::Tcp(c) => c.port,
            Kind::Listen(l) => l.port,
            Kind::Udp(u) => u.port,
            Kind::Ping(_) => 0,
        }));
        taken
    }

    fn ephemeral(&mut self) -> Result<u16, Refusal> {
        let mut taken = self.taken();
        taken.extend(self.names.ports());
        self.ports.pick(|p| taken.contains(&p)).ok_or(Refusal::ADDR_IN_USE)
    }

    /// **A request on `chan`**: answered into `out` at once, or held for
    /// [`progress`](Self::progress) to answer.
    pub fn request(&mut self, chan: usize, op: u16, id: u64, body: &[u8], nics: Nics<'_, '_>, out: &mut Vec<Out>) {
        let Some(c) = self.chans.get_mut(chan).and_then(Option::as_mut) else { return };
        let Some(sock) = self.socks.get_mut(c.sock).and_then(Option::as_mut) else { return };
        let now = |body: Vec<u8>| Ok(Some(body));
        let hold = |slot: &mut Option<Held>, arg: Arg| match slot {
            Some(_) => Err(Refusal::OUTSTANDING),
            None => {
                *slot = Some(Held { op, id, arg });
                Ok(None)
            }
        };
        let answered = match (op, &mut sock.kind) {
            (OP_NET_INFO, k) => now(info(k, nics)),
            (OP_NET_CANCEL, _) => match parse_cancel(body) {
                Some(held) => {
                    match [&mut c.read, &mut c.write].into_iter().find(|s| s.as_ref().is_some_and(|h| h.id == held)) {
                        Some(slot) => {
                            *slot = None;
                            now(Vec::new())
                        }
                        None => Err(Refusal::NOT_HELD),
                    }
                }
                None => Err(Refusal::MALFORMED),
            },
            (OP_NET_CLONE, _) if c.clone.is_some() => Err(Refusal::OUTSTANDING),
            (OP_NET_CLONE, _) => {
                c.clone = Some(id);
                Ok(None)
            }
            (OP_NET_READ, Kind::Tcp(_)) => match parse_count(body) {
                Some(n) if n > 0 => hold(&mut c.read, Arg::Count((n as usize).min(NET_BYTES_MAX))),
                _ => Err(Refusal::MALFORMED),
            },
            (OP_NET_WRITE, Kind::Tcp(_)) if body.len() > NET_BYTES_MAX => Err(Refusal::TOO_LARGE),
            (OP_NET_WRITE, Kind::Tcp(_)) => hold(&mut c.write, Arg::Bytes(body.to_vec())),
            (OP_NET_SHUTDOWN, Kind::Tcp(t)) => t.shutdown(nics).and_then(|_| now(Vec::new())),
            (OP_NET_SET_OPTION, Kind::Tcp(t)) => match parse_option(body) {
                Some((o, v)) => t.set_option(o, v, nics).and_then(|_| now(Vec::new())),
                None => Err(Refusal::MALFORMED),
            },
            (OP_NET_ACCEPT, Kind::Listen(_)) => hold(&mut c.read, Arg::None),
            (OP_NET_SEND_TO, Kind::Udp(_)) if body.len() > ENDPOINT_LEN + NET_DATAGRAM_MAX => Err(Refusal::TOO_LARGE),
            (OP_NET_SEND_TO, Kind::Udp(_)) => match parse_datagram(body) {
                Some((to, bytes)) => {
                    let to = IpEndpoint::new(IpAddress::Ipv4(to.addr.into()), to.port);
                    hold(&mut c.write, Arg::To(to, bytes.to_vec()))
                }
                None => Err(Refusal::MALFORMED),
            },
            (OP_NET_RECV_FROM, Kind::Udp(_)) => hold(&mut c.read, Arg::None),
            (OP_NET_SEND, Kind::Udp(_)) if body.len() > NET_DATAGRAM_MAX => Err(Refusal::TOO_LARGE),
            (OP_NET_SEND, Kind::Udp(u)) => match u.peer {
                Some(to) => hold(&mut c.write, Arg::To(to, body.to_vec())),
                None => Err(Refusal::NOT_YET),
            },
            (OP_NET_RECV, Kind::Udp(u)) if u.peer.is_none() => Err(Refusal::NOT_YET),
            (OP_NET_RECV, Kind::Udp(_)) => hold(&mut c.read, Arg::None),
            (OP_NET_ECHO, Kind::Ping(_)) if body.len() > ECHO_HEADER_LEN + NET_ECHO_MAX => Err(Refusal::TOO_LARGE),
            (OP_NET_ECHO, Kind::Ping(_)) => match parse_echo(body) {
                Some((seq, payload)) => hold(&mut c.write, Arg::Echo(ping::Echo::new(seq, payload))),
                None => Err(Refusal::MALFORMED),
            },
            _ => Err(Refusal::UNSUPPORTED),
        };
        let answer = match answered {
            Ok(None) => return,
            Ok(Some(body)) => Answer::Body(body),
            Err(r) => Answer::Refused(r),
        };
        out.push(Out { chan, op, request_id: id, answer, then: Then::Nothing });
    }

    /// **One pass, after the interfaces are polled**: each socket kept, and into `out` every
    /// outcome due and every held request that can now be answered.
    pub fn progress(&mut self, nics: Nics<'_, '_>, now: Instant, out: &mut Vec<Out>) {
        self.retry = None;
        self.reap(nics, now);
        for sock in self.socks.iter_mut().flatten() {
            match &mut sock.kind {
                Kind::Tcp(c) => c.upkeep(nics, now),
                Kind::Listen(l) => l.upkeep(nics),
                Kind::Udp(u) => u.upkeep(nics),
                Kind::Ping(p) => p.upkeep(nics, now),
            }
        }
        let mut free: Vec<usize> = (0..self.chans.len()).rev().filter(|&i| self.chans[i].is_none()).collect();
        let mut busy: Vec<(usize, Slot)> = Vec::new();
        let mut offered: Vec<(usize, SocketHandle)> = Vec::new();
        for (c, chan) in self.chans.iter_mut().enumerate() {
            let Some(chan) = chan.as_mut() else { continue };
            let sock_at = chan.sock;
            let Some(sock) = self.socks.get_mut(sock_at).and_then(Option::as_mut) else { continue };
            if !chan.told {
                let (answer, then) = match outcome(&sock.kind, nics) {
                    Some(Ok(body)) => (Answer::Body(body), Then::Told),
                    Some(Err(r)) => (Answer::Refused(r), Then::Release),
                    None => continue,
                };
                let release = matches!(then, Then::Release);
                out.push(Out { chan: c, op: OP_NET_OUTCOME, request_id: 0, answer, then });
                if release {
                    continue;
                }
            }
            if let Some(id) = chan.clone {
                let (answer, then) = match free.pop() {
                    Some(at) => (Answer::Channel { at, body: Vec::new() }, Then::Clone),
                    None => (Answer::Refused(Refusal::TOO_MANY), Then::Clone),
                };
                out.push(Out { chan: c, op: OP_NET_CLONE, request_id: id, answer, then });
            }
            for slot in [Slot::Read, Slot::Write] {
                if busy.contains(&(sock_at, slot)) {
                    continue;
                }
                let Some(held) = chan.slot(slot).as_mut() else { continue };
                let answer = match (&mut sock.kind, &mut held.arg) {
                    (Kind::Tcp(t), Arg::Count(n)) => t.read(*n, nics),
                    (Kind::Tcp(t), Arg::Bytes(b)) => t.write(b.len(), nics),
                    (Kind::Listen(l), Arg::None) if !free.is_empty() => {
                        l.ready(nics, &offered).map(|(nic, h, body)| {
                            offered.push((nic, h));
                            (Answer::Channel { at: free.pop().unwrap_or_default(), body }, Then::Accept(nic, h))
                        })
                    }
                    (Kind::Udp(u), Arg::None) => u.recv(held.op == OP_NET_RECV_FROM, nics),
                    (Kind::Udp(u), Arg::To(to, b)) => u.send(*to, b.len(), nics),
                    (Kind::Ping(p), Arg::Echo(e)) => p.answer(e, nics, now),
                    _ => None,
                };
                if let Some((answer, then)) = answer {
                    busy.push((sock_at, slot));
                    out.push(Out { chan: c, op: held.op, request_id: held.id, answer, then });
                }
            }
        }
    }

    /// **`out` was sent**: what answering it does, done.
    pub fn sent(&mut self, out: &Out, nics: Nics<'_, '_>, now: Instant) {
        let Some(chan) = self.chans.get_mut(out.chan).and_then(Option::as_mut) else { return };
        let mine = |h: &mut Held| h.id == out.request_id && h.op == out.op;
        let sock = chan.sock;
        let taken = match out.then {
            Then::Nothing => return,
            Then::Told => {
                chan.told = true;
                return;
            }
            Then::Release => return self.release(out.chan, nics, now),
            Then::Clone => {
                let cloned = chan.clone.take_if(|id| *id == out.request_id).is_some();
                if let (true, Answer::Channel { at, .. }, Some(s)) = (cloned, &out.answer, self.socks[sock].as_mut()) {
                    s.refs += 1;
                    self.chans[*at] = Some(Chan::new(sock, true));
                }
                return;
            }
            Then::Answered(slot) => chan.slot(slot).take_if(mine),
            Then::Take(_) | Then::Datagram(_) | Then::Accept(..) => chan.read.take_if(mine),
            Then::Queue(_) | Then::SendTo(_) => chan.write.take_if(mine),
        };
        let (Some(held), Some(s)) = (taken, self.socks.get_mut(sock).and_then(Option::as_mut)) else { return };
        let kind = &mut s.kind;
        if let (Then::Accept(nic, h), Kind::Listen(l)) = (out.then, &mut *kind) {
            let port = l.take(nic, h);
            if let Answer::Channel { at, .. } = out.answer {
                let sock = self.insert(Kind::Tcp(tcp_conn::Conn::accepted(nic, h, port)));
                self.chans[at] = Some(Chan::new(sock, true));
            }
            return;
        }
        match (out.then, kind, held.arg) {
            (Then::Take(n), Kind::Tcp(t), _) => t.take(n, nics),
            (Then::Queue(n), Kind::Tcp(t), Arg::Bytes(b)) => t.queue(&b[..n], nics),
            (Then::Datagram(nic), Kind::Udp(u), _) => u.take(nic, nics),
            (Then::SendTo(nic), Kind::Udp(u), Arg::To(to, b)) => u.send_now(nic, to, &b, nics),
            _ => {}
        }
    }

    /// **An answer the binary could not send**: offered again by the pass [`RETRY`] from `now`.
    pub fn unsent(&mut self, now: Instant) {
        self.retry = Some(now + RETRY);
    }

    /// **`chan`'s client has closed it**: its slot is free at once, and its socket closed once no
    /// channel holds it. **Its answers in `out` are dropped**, as a socket opened later in the pass
    /// may take the slot.
    pub fn closed(&mut self, chan: usize, out: &mut Vec<Out>, nics: Nics<'_, '_>, now: Instant) {
        out.retain(|o| o.chan != chan);
        self.release(chan, nics, now);
    }

    fn release(&mut self, chan: usize, nics: Nics<'_, '_>, now: Instant) {
        let Some(c) = self.chans.get_mut(chan).and_then(Option::take) else { return };
        let Some(s) = self.socks.get_mut(c.sock).and_then(Option::as_mut) else { return };
        s.refs -= 1;
        if s.refs > 0 {
            return;
        }
        let Some(s) = self.socks[c.sock].take() else { return };
        let room = self.closing.len() < self.chans.len();
        let mut close = |nic: usize, handle: SocketHandle, port: u16, fin: bool| {
            let Some(set) = set(nics, nic) else { return };
            let socket = set.get_mut::<tcp::Socket>(handle);
            let fin = fin && room;
            if fin {
                socket.close()
            } else {
                socket.abort()
            }
            self.closing.push(Closing { nic, handle, port, until: now + LINGER, aborted: !fin });
        };
        match s.kind {
            Kind::Tcp(t) => {
                if let Some((nic, handle, fin)) = t.closing() {
                    close(nic, handle, t.port, fin);
                }
            }
            Kind::Listen(l) => l.handles().for_each(|(nic, h)| close(nic, h, l.port, false)),
            Kind::Udp(u) => u.remove(nics),
            Kind::Ping(p) => p.remove(nics),
        }
    }

    /// Remove what has closed, and abort what has lingered past [`LINGER`].
    fn reap(&mut self, nics: Nics<'_, '_>, now: Instant) {
        self.closing.retain_mut(|c| {
            let Some(set) = set(nics, c.nic) else { return false };
            let socket = set.get_mut::<tcp::Socket>(c.handle);
            if c.aborted || matches!(socket.state(), tcp::State::Closed | tcp::State::TimeWait) {
                set.remove(c.handle);
                return false;
            }
            if now >= c.until {
                socket.abort();
                c.aborted = true;
            }
            true
        });
    }

    /// **The NIC in slot `nic` has gone**, and its sockets with it.
    pub fn nic_gone(&mut self, nic: usize) {
        self.names.nic_gone(nic);
        self.closing.retain(|c| c.nic != nic);
        for s in self.socks.iter_mut().flatten() {
            match &mut s.kind {
                Kind::Tcp(t) => t.gone(nic),
                Kind::Listen(l) => l.gone(nic),
                Kind::Udp(u) => u.gone(nic),
                Kind::Ping(p) => p.gone(nic),
            }
        }
    }

    /// The earliest a connection, an echo, a closing connection or a name must be looked at again;
    /// after an answer failed to send, when it is offered again.
    pub fn due(&self) -> Option<Instant> {
        if self.retry.is_some() {
            return self.retry;
        }
        let connects = self.socks.iter().flatten().filter_map(|s| match &s.kind {
            Kind::Tcp(t) => t.until(),
            _ => None,
        });
        let echoes = self.chans.iter().flatten().filter_map(|c| match &c.write {
            Some(Held { arg: Arg::Echo(e), .. }) => e.deadline(),
            _ => None,
        });
        connects.chain(echoes).chain(self.closing.iter().map(|c| c.until)).chain(self.names.due()).min()
    }
}

/// A socket's outcome, once it has one: the body of `Ready`, or its failure.
fn outcome(kind: &Kind, nics: Nics<'_, '_>) -> Option<Result<Vec<u8>, Refusal>> {
    match kind {
        Kind::Tcp(t) => t.outcome(nics),
        Kind::Listen(l) => Some(Ok(addresses(l.on.local(l.port), NetEndpoint::default()))),
        Kind::Udp(u) => Some(Ok(addresses(u.on.local(u.port), endpoint(u.peer)))),
        Kind::Ping(p) => Some(p.outcome()),
    }
}

fn info(kind: &Kind, nics: Nics<'_, '_>) -> Vec<u8> {
    let (local, peer, state) = match kind {
        Kind::Tcp(t) => t.info(nics),
        Kind::Listen(l) => (l.on.local(l.port), NetEndpoint::default(), NET_STATE_OPEN),
        Kind::Udp(u) => (u.on.local(u.port), endpoint(u.peer), NET_STATE_OPEN),
        Kind::Ping(p) => (NetEndpoint::default(), p.peer(), NET_STATE_OPEN),
    };
    let mut body = alloc::vec![0; librsproto::net::INFO_LEN];
    let _ = build_info(&mut body, local, peer, state);
    body
}
