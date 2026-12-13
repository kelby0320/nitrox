//! **A UDP socket**: one smoltcp socket on each interface, bound to its port, so a datagram is
//! received by whichever it arrives on and sent by the one [`route::choose`] picks.

use alloc::vec;
use alloc::vec::Vec;
use librsproto::net::{NET_DATAGRAM_MAX, build_datagram};
use smoltcp::iface::SocketHandle;
use smoltcp::socket::udp;
use smoltcp::wire::{IpAddress, IpEndpoint};

use super::{Answer, Nics, Refusal, Slot, Then, endpoint, set};
use crate::MAX_INTERFACES;
use crate::route;

const BUFFER: usize = 16 * 1024;
const PACKETS: usize = 16;

fn socket() -> udp::Socket<'static> {
    let buffer = || udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; PACKETS], vec![0; BUFFER]);
    udp::Socket::new(buffer(), buffer())
}

pub(super) struct Udp {
    pub(super) port: u16,
    pub(super) peer: Option<IpEndpoint>,
    pub(super) on: super::On,
    handles: [Option<SocketHandle>; MAX_INTERFACES],
}

impl Udp {
    pub(super) fn new(port: u16, peer: Option<IpEndpoint>, on: super::On) -> Udp {
        Udp { port, peer, on, handles: [None; MAX_INTERFACES] }
    }

    /// Bind on each interface it is on that has none yet.
    pub(super) fn upkeep(&mut self, nics: Nics<'_, '_>) {
        for (i, handle) in self.handles.iter_mut().enumerate() {
            let Some(sockets) = set(nics, i).filter(|_| handle.is_none() && self.on.has(i)) else { continue };
            let mut s = socket();
            if s.bind(self.on.endpoint(self.port)).is_ok() {
                *handle = Some(sockets.add(s));
            }
        }
    }

    /// **The next datagram**, peeked, taken only once sent: with its sender for `RecvFrom`;
    /// for `Recv`, only from the default peer, any other dropped. One past [`NET_DATAGRAM_MAX`],
    /// from a network of larger frames, is cut to it, as a smaller buffer cuts it.
    pub(super) fn recv(&mut self, with_sender: bool, nics: Nics<'_, '_>) -> Option<(Answer, Then)> {
        for (i, handle) in self.handles.iter().enumerate() {
            let (Some(h), Some(sockets)) = (handle, set(nics, i)) else { continue };
            let s = sockets.get_mut::<udp::Socket>(*h);
            loop {
                let cut = |data: &[u8]| data.len().min(NET_DATAGRAM_MAX);
                let (body, theirs) = match s.peek() {
                    Ok((data, meta)) if with_sender => {
                        let data = &data[..cut(data)];
                        let mut body = vec![0; data.len() + 8];
                        let n = build_datagram(&mut body, endpoint(Some(meta.endpoint)), data).unwrap_or(0);
                        body.truncate(n);
                        (body, true)
                    }
                    Ok((data, meta)) => (data[..cut(data)].to_vec(), Some(meta.endpoint) == self.peer),
                    Err(_) => break,
                };
                if theirs {
                    return Some((Answer::Body(body), Then::Datagram(i)));
                }
                let _ = s.recv();
            }
        }
        None
    }

    /// Take the datagram a sent reply carried.
    pub(super) fn take(&mut self, nic: usize, nics: Nics<'_, '_>) {
        if let (Some(h), Some(sockets)) = (self.handles[nic], set(nics, nic)) {
            let _ = sockets.get_mut::<udp::Socket>(h).recv();
        }
    }

    /// **A datagram of `len` bytes to `to`**: answered once it fits the chosen interface's
    /// buffer, sent once the answer is; `UNREACHABLE` when no interface reaches `to`.
    pub(super) fn send(&mut self, to: IpEndpoint, len: usize, nics: Nics<'_, '_>) -> Option<(Answer, Then)> {
        let IpAddress::Ipv4(addr) = to.addr;
        let Some(i) = route::choose(nics, addr).filter(|&i| self.on.has(i)) else {
            return Some((Answer::Refused(Refusal::UNREACHABLE), Then::Answered(Slot::Write)));
        };
        let s = set(nics, i)?.get_mut::<udp::Socket>(self.handles[i]?);
        let fits = s.can_send() && s.payload_send_capacity() - s.send_queue() >= len;
        fits.then(|| (Answer::Body(Vec::new()), Then::SendTo(i)))
    }

    /// Send what a sent reply answered: a ring split at its end may refuse it, and a datagram may
    /// be lost.
    pub(super) fn send_now(&mut self, nic: usize, to: IpEndpoint, bytes: &[u8], nics: Nics<'_, '_>) {
        if let (Some(h), Some(sockets)) = (self.handles[nic], set(nics, nic)) {
            let _ = sockets.get_mut::<udp::Socket>(h).send_slice(bytes, to);
        }
    }

    pub(super) fn gone(&mut self, nic: usize) {
        self.handles[nic] = None;
    }

    pub(super) fn remove(&self, nics: Nics<'_, '_>) {
        for (i, h) in self.handles.iter().enumerate() {
            if let (Some(h), Some(sockets)) = (h, set(nics, i)) {
                sockets.remove(*h);
            }
        }
    }
}
