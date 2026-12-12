//! **A ping channel**: an ICMP socket bound to an identifier of its own, on the interface that
//! reaches its address; each `Echo` sent once there is room, and answered by its reply's arrival.

use alloc::vec;
use alloc::vec::Vec;
use core::net::Ipv4Addr;
use librsproto::net::{NetEndpoint, build_round_trip};
use smoltcp::iface::SocketHandle;
use smoltcp::phy::ChecksumCapabilities;
use smoltcp::socket::icmp;
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{Icmpv4Packet, Icmpv4Repr, IpAddress};

use super::{Answer, Nics, Refusal, Slot, Then, addresses, set};
use crate::route;

const WAIT: Duration = Duration::from_secs(5);
const PACKETS: usize = 4;
/// Replies kept for echoes not yet answered.
const KEPT: usize = 16;

/// An `Echo` held.
pub(super) struct Echo {
    seq: u16,
    payload: Vec<u8>,
    asked: Option<Instant>,
    sent: Option<Instant>,
}

impl Echo {
    pub(super) fn new(seq: u16, payload: &[u8]) -> Echo {
        Echo { seq, payload: payload.to_vec(), asked: None, sent: None }
    }

    /// When it is answered `TimedOut`.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.asked.map(|a| a + WAIT)
    }
}

pub(super) struct Ping {
    nic: usize,
    handle: SocketHandle,
    ident: u16,
    addr: Ipv4Addr,
    gone: bool,
    /// Each reply's sequence number and when it was read.
    got: Vec<(u16, Instant)>,
}

impl Ping {
    pub(super) fn new(ident: u16, addr: Ipv4Addr, nics: Nics<'_, '_>) -> Result<Ping, Refusal> {
        let nic = route::choose(nics, addr).ok_or(Refusal::UNREACHABLE)?;
        let buffer = || icmp::PacketBuffer::new(vec![icmp::PacketMetadata::EMPTY; PACKETS], vec![0; PACKETS * 1100]);
        let mut s = icmp::Socket::new(buffer(), buffer());
        s.bind(icmp::Endpoint::Ident(ident)).map_err(|_| Refusal::UNSUPPORTED)?;
        let handle = set(nics, nic).ok_or(Refusal::UNREACHABLE)?.add(s);
        Ok(Ping { nic, handle, ident, addr, gone: false, got: Vec::new() })
    }

    fn socket<'a>(&self, nics: &'a mut [Option<&mut crate::nic::Nic>]) -> Option<&'a mut icmp::Socket<'static>> {
        (!self.gone).then(|| set(nics, self.nic)).flatten().map(|s| s.get_mut(self.handle))
    }

    /// Read every reply to this identifier.
    pub(super) fn upkeep(&mut self, nics: Nics<'_, '_>, now: Instant) {
        let ident = self.ident;
        let Some(s) = self.socket(nics) else { return };
        while let Ok((data, _)) = s.recv() {
            let reply = Icmpv4Packet::new_checked(data).ok().and_then(|p| {
                match Icmpv4Repr::parse(&p, &ChecksumCapabilities::default()).ok()? {
                    Icmpv4Repr::EchoReply { ident: i, seq_no, .. } if i == ident => Some(seq_no),
                    _ => None,
                }
            });
            if let Some(seq) = reply {
                if self.got.len() == KEPT {
                    self.got.remove(0);
                }
                self.got.push((seq, now));
            }
        }
    }

    pub(super) fn outcome(&self) -> Result<Vec<u8>, Refusal> {
        if self.gone { Err(Refusal::UNREACHABLE) } else { Ok(addresses(NetEndpoint::default(), self.peer())) }
    }

    pub(super) fn peer(&self) -> NetEndpoint {
        NetEndpoint { addr: self.addr.octets(), port: 0 }
    }

    /// **An `Echo`**: sent once there is room, answered with the round trip once its reply is read,
    /// or `TimedOut` [`WAIT`] after it was asked.
    pub(super) fn answer(&mut self, e: &mut Echo, nics: Nics<'_, '_>, now: Instant) -> Option<(Answer, Then)> {
        let done = |a| Some((a, Then::Answered(Slot::Write)));
        let asked = *e.asked.get_or_insert(now);
        let (ident, addr) = (self.ident, self.addr);
        let Some(s) = self.socket(nics) else { return done(Answer::Refused(Refusal::UNREACHABLE)) };
        if e.sent.is_none() {
            let repr = Icmpv4Repr::EchoRequest { ident, seq_no: e.seq, data: &e.payload };
            if let Ok(buf) = s.send(repr.buffer_len(), IpAddress::Ipv4(addr)) {
                repr.emit(&mut Icmpv4Packet::new_unchecked(buf), &ChecksumCapabilities::default());
                e.sent = Some(now);
            }
        }
        let replied = e.sent.and_then(|sent| {
            let &(_, at) = self.got.iter().find(|&&(seq, at)| seq == e.seq && at >= sent)?;
            Some((at - sent).total_micros() * 1000)
        });
        if let Some(ns) = replied {
            let mut body = vec![0; 8];
            let _ = build_round_trip(&mut body, ns);
            return done(Answer::Body(body));
        }
        (now >= asked + WAIT).then_some((Answer::Refused(Refusal::TIMED_OUT), Then::Answered(Slot::Write)))
    }

    pub(super) fn gone(&mut self, nic: usize) {
        self.gone |= self.nic == nic;
    }

    pub(super) fn remove(&self, nics: Nics<'_, '_>) {
        if let Some(sockets) = set(nics, self.nic).filter(|_| !self.gone) {
            sockets.remove(self.handle);
        }
    }
}
