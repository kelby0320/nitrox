//! **A TCP connection, and a listener with its backlog.**

use alloc::vec;
use alloc::vec::Vec;
use core::net::Ipv4Addr;
use librsproto::net::{
    NET_OPT_KEEP_ALIVE, NET_OPT_NO_DELAY, NET_STATE_CLOSED, NET_STATE_CONNECTING, NET_STATE_OPEN, NET_STATE_PEER_ENDED,
    NET_STATE_SHUT_DOWN, NetEndpoint, build_count,
};
use smoltcp::iface::SocketHandle;
use smoltcp::socket::tcp::{self, RecvError, State};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::IpAddress;

use super::{Answer, Nics, Refusal, Slot, Then, addresses, endpoint, set};
use crate::MAX_INTERFACES;
use crate::route;

/// Each way, under the 65,535 bytes a receive buffer must stay at for smoltcp #1227.
const BUFFER: usize = 32 * 1024;
const CONNECT: Duration = Duration::from_secs(30);
/// Listening sockets on each interface: smoltcp has no backlog, a listening socket becoming the
/// connection it takes.
const BACKLOG: usize = 4;

fn socket() -> tcp::Socket<'static> {
    tcp::Socket::new(tcp::SocketBuffer::new(vec![0; BUFFER]), tcp::SocketBuffer::new(vec![0; BUFFER]))
}

/// One connection, on one interface.
pub(super) struct Conn {
    nic: usize,
    handle: SocketHandle,
    pub(super) port: u16,
    /// When a handshake not done by then fails.
    until: Option<Instant>,
    open: bool,
    /// The peer's FIN was seen: smoltcp forgets it once `TIME-WAIT` ends.
    ended: bool,
    shut: bool,
    gone: bool,
    failed: Option<Refusal>,
}

impl Conn {
    /// A connection to `to` from `port`, by the interface [`route::choose`] picks.
    pub(super) fn connect(port: u16, to: (Ipv4Addr, u16), nics: Nics<'_, '_>, now: Instant) -> Result<Conn, Refusal> {
        let nic = route::choose(nics, to.0).ok_or(Refusal::UNREACHABLE)?;
        let n = nics[nic].as_deref_mut().ok_or(Refusal::UNREACHABLE)?;
        let (iface, sockets) = n.parts();
        let mut s = socket();
        s.connect(iface.context(), (IpAddress::Ipv4(to.0), to.1), port).map_err(|_| Refusal::UNREACHABLE)?;
        let handle = sockets.add(s);
        let until = Some(now + CONNECT);
        Ok(Conn { nic, handle, port, until, open: false, ended: false, shut: false, gone: false, failed: None })
    }

    /// A connection a listener took.
    pub(super) fn accepted(nic: usize, handle: SocketHandle, port: u16) -> Conn {
        Conn { nic, handle, port, until: None, open: true, ended: false, shut: false, gone: false, failed: None }
    }

    fn socket<'a>(&self, nics: &'a mut [Option<&mut crate::nic::Nic>]) -> Option<&'a mut tcp::Socket<'static>> {
        (!self.gone).then(|| set(nics, self.nic)).flatten().map(|s| s.get_mut(self.handle))
    }

    /// Note what smoltcp's state says: open, ended, refused, or past the handshake's time.
    pub(super) fn upkeep(&mut self, nics: Nics<'_, '_>, now: Instant) {
        if self.failed.is_some() {
            return;
        }
        let Some(s) = self.socket(nics) else { return };
        match s.state() {
            State::SynSent | State::SynReceived => {
                if self.until.is_some_and(|t| now >= t) {
                    s.abort();
                    self.failed = Some(Refusal::TIMED_OUT);
                }
            }
            State::Closed if !self.open => self.failed = Some(Refusal::REFUSED),
            State::CloseWait | State::LastAck | State::Closing | State::TimeWait => {
                self.open = true;
                self.ended = true;
            }
            _ => self.open = true,
        }
        if self.open {
            self.until = None;
        }
    }

    /// When the handshake must be done by.
    pub(super) fn until(&self) -> Option<Instant> {
        self.until.filter(|_| self.failed.is_none())
    }

    pub(super) fn outcome(&self, nics: Nics<'_, '_>) -> Option<Result<Vec<u8>, Refusal>> {
        if let Some(f) = self.failed {
            return Some(Err(f));
        }
        let Some(s) = self.socket(nics) else { return Some(Err(Refusal::RESET)) };
        self.open.then(|| Ok(addresses(endpoint(s.local_endpoint()), endpoint(s.remote_endpoint()))))
    }

    /// **A `Read` of up to `count`**: bytes peeked, taken only once sent; empty at the peer's end;
    /// `RESET` when it was reset; else held.
    pub(super) fn read(&mut self, count: usize, nics: Nics<'_, '_>) -> Option<(Answer, Then)> {
        if !self.open {
            return None;
        }
        let refused = |r| Some((Answer::Refused(r), Then::Answered(Slot::Read)));
        let Some(s) = self.socket(nics) else { return refused(Refusal::RESET) };
        let mut bytes = vec![0; count];
        let n = s.peek_slice(&mut bytes).unwrap_or(0);
        if n > 0 {
            bytes.truncate(n);
            return Some((Answer::Body(bytes), Then::Take(n)));
        }
        if self.ended || matches!(s.recv(|_| (0, ())), Err(RecvError::Finished)) {
            self.ended = true;
            return Some((Answer::Body(Vec::new()), Then::Answered(Slot::Read)));
        }
        if s.may_recv() { None } else { refused(Refusal::RESET) }
    }

    /// Take `n` bytes a sent reply carried.
    pub(super) fn take(&mut self, mut n: usize, nics: Nics<'_, '_>) {
        let Some(s) = self.socket(nics) else { return };
        while n > 0 {
            match s.recv(|b| {
                let k = b.len().min(n);
                (k, k)
            }) {
                Ok(k) if k > 0 => n -= k,
                _ => break,
            }
        }
    }

    /// **A `Write` of `len` bytes**: answered with how many fit, queued once sent; **held while
    /// none fit**, so a slow reader holds its sender back.
    pub(super) fn write(&mut self, len: usize, nics: Nics<'_, '_>) -> Option<(Answer, Then)> {
        if !self.open {
            return None;
        }
        let refused = |r| Some((Answer::Refused(r), Then::Answered(Slot::Write)));
        if self.shut {
            return refused(Refusal::SHUT_DOWN);
        }
        let Some(s) = self.socket(nics).filter(|s| s.may_send()) else { return refused(Refusal::RESET) };
        let n = (s.send_capacity() - s.send_queue()).min(len);
        if n == 0 && len > 0 {
            return None;
        }
        let mut body = vec![0; 4];
        let _ = build_count(&mut body, n as u32);
        Some((Answer::Body(body), Then::Queue(n)))
    }

    /// Queue what a sent reply said was taken.
    pub(super) fn queue(&mut self, bytes: &[u8], nics: Nics<'_, '_>) {
        if let Some(s) = self.socket(nics) {
            let _ = s.send_slice(bytes);
        }
    }

    pub(super) fn shutdown(&mut self, nics: Nics<'_, '_>) -> Result<(), Refusal> {
        if !self.open {
            return Err(Refusal::NOT_YET);
        }
        self.socket(nics).ok_or(Refusal::RESET)?.close();
        self.shut = true;
        Ok(())
    }

    /// **An option**: keep-alive also resets a peer that answers no probe for three intervals.
    pub(super) fn set_option(&mut self, option: u32, value: u32, nics: Nics<'_, '_>) -> Result<(), Refusal> {
        let s = self.socket(nics).ok_or(Refusal::RESET)?;
        let every = (value != 0).then(|| Duration::from_secs(u64::from(value)));
        match option {
            NET_OPT_NO_DELAY => s.set_nagle_enabled(value == 0),
            NET_OPT_KEEP_ALIVE => {
                s.set_keep_alive(every);
                s.set_timeout(every.map(|e| e * 3));
            }
            _ => return Err(Refusal::MALFORMED),
        }
        Ok(())
    }

    pub(super) fn info(&self, nics: Nics<'_, '_>) -> (NetEndpoint, NetEndpoint, u32) {
        let Some(s) = self.socket(nics) else {
            return (NetEndpoint::default(), NetEndpoint::default(), NET_STATE_CLOSED);
        };
        let state = match s.state() {
            _ if self.failed.is_some() => NET_STATE_CLOSED,
            State::SynSent | State::SynReceived => NET_STATE_CONNECTING,
            State::Established => NET_STATE_OPEN,
            State::FinWait1 | State::FinWait2 => NET_STATE_SHUT_DOWN,
            State::CloseWait => NET_STATE_PEER_ENDED,
            _ => NET_STATE_CLOSED,
        };
        (endpoint(s.local_endpoint()), endpoint(s.remote_endpoint()), state)
    }

    /// The NIC `nic` has gone: a handshake under way fails, and an open connection is reset.
    pub(super) fn gone(&mut self, nic: usize) {
        if self.nic == nic {
            self.gone = true;
            if !self.open && self.failed.is_none() {
                self.failed = Some(Refusal::UNREACHABLE);
            }
        }
    }

    /// Where its smoltcp socket is, if it still is, and whether it is owed a FIN rather than an
    /// abort.
    pub(super) fn closing(&self) -> Option<(usize, SocketHandle, bool)> {
        (!self.gone).then_some((self.nic, self.handle, self.open && self.failed.is_none()))
    }
}

/// A listener: [`BACKLOG`] listening sockets on every interface, or on the one holding its address.
pub(super) struct Listen {
    pub(super) port: u16,
    pub(super) on: super::On,
    backlog: [Vec<SocketHandle>; MAX_INTERFACES],
}

impl Listen {
    pub(super) fn new(port: u16, on: super::On) -> Listen {
        Listen { port, on, backlog: Default::default() }
    }

    /// Drop what a reset closed, and listen again until each interface has its [`BACKLOG`].
    pub(super) fn upkeep(&mut self, nics: Nics<'_, '_>) {
        for (i, backlog) in self.backlog.iter_mut().enumerate() {
            let Some(sockets) = set(nics, i).filter(|_| self.on.has(i)) else { continue };
            backlog.retain(|&h| {
                let closed = sockets.get_mut::<tcp::Socket>(h).state() == State::Closed;
                if closed {
                    sockets.remove(h);
                }
                !closed
            });
            while backlog.len() < BACKLOG {
                let mut s = socket();
                if s.listen(self.on.endpoint(self.port)).is_err() {
                    break;
                }
                backlog.push(sockets.add(s));
            }
        }
    }

    /// A connection established and not yet `offered`, and its addresses.
    pub(super) fn ready(
        &self,
        nics: Nics<'_, '_>,
        offered: &[(usize, SocketHandle)],
    ) -> Option<(usize, SocketHandle, Vec<u8>)> {
        for (i, backlog) in self.backlog.iter().enumerate() {
            let Some(sockets) = set(nics, i) else { continue };
            for &h in backlog.iter().filter(|&&h| !offered.contains(&(i, h))) {
                let s = sockets.get_mut::<tcp::Socket>(h);
                if matches!(s.state(), State::Established | State::CloseWait) {
                    return Some((i, h, addresses(endpoint(s.local_endpoint()), endpoint(s.remote_endpoint()))));
                }
            }
        }
        None
    }

    /// Take `h` from the backlog, to be a connection on its own. Its port.
    pub(super) fn take(&mut self, nic: usize, h: SocketHandle) -> u16 {
        self.backlog[nic].retain(|&x| x != h);
        self.port
    }

    pub(super) fn gone(&mut self, nic: usize) {
        self.backlog[nic].clear();
    }

    /// Every listening or unaccepted socket, by NIC.
    pub(super) fn handles(&self) -> impl Iterator<Item = (usize, SocketHandle)> + '_ {
        self.backlog.iter().enumerate().flat_map(|(i, b)| b.iter().map(move |&h| (i, h)))
    }
}
