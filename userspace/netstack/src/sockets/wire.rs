//! Our interface, leased `10.0.2.15/24` through `10.0.2.2`, wired to a peer's: a smoltcp interface
//! at `10.0.2.2` with sockets of its own, frames passed both ways each step.

use super::*;
use crate::carried::{HOST_MAC, Link, PEER_MAC};
use crate::records::{self, Record, Stage, State};
use smoltcp::iface::{Config, Interface};
use smoltcp::wire::{HardwareAddress, IpCidr, Ipv4Address, Ipv4Cidr};
use std::vec::Vec;

pub(super) const OURS: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
pub(super) const PEER: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
/// The peer's second address, a second DNS server.
pub(super) const PEER_TOO: Ipv4Address = Ipv4Address::new(10, 0, 2, 3);

/// Our NIC first, and the loopback in its place.
fn all<'a>(nic: &'a mut Nic, lo: &'a mut Nic) -> [Option<&'a mut Nic>; crate::MAX_INTERFACES] {
    let mut all = [None, None, None, None, None];
    all[0] = Some(nic);
    all[crate::LOOPBACK] = Some(lo);
    all
}

pub(super) struct Wire {
    pub(super) nic: Nic,
    pub(super) lo: Nic,
    pub(super) sockets: Sockets,
    pub(super) peer: Interface,
    pub(super) peer_sockets: SocketSet<'static>,
    link: Link,
    pub(super) now: Instant,
    /// Every frame either way is dropped.
    pub(super) cut: bool,
    /// Every frame our NIC sent.
    pub(super) framed: Vec<Vec<u8>>,
}

impl Wire {
    pub(super) fn new(cap: usize) -> Wire {
        Wire::sending(cap, 1514)
    }

    /// A wire whose peer sends frames of up to `mtu` bytes, its interface made for them.
    pub(super) fn sending(cap: usize, mtu: usize) -> Wire {
        let now = Instant::from_secs(1);
        let state = State { mac: HOST_MAC.0, link: true, full_duplex: true, mbits: 1000, changes: 0 };
        let mut nic = Nic::new(state, 1, now);
        // The DHCP client's first poll says it is unconfigured, which would drop a lease set before.
        nic.poll(now, &mut Vec::new());
        nic.lease_for_test(Ipv4Cidr::new(OURS, 24), Some(PEER), &[PEER]);
        let mut link = Link::new();
        link.mtu = mtu;
        let mut config = Config::new(HardwareAddress::Ethernet(PEER_MAC));
        config.random_seed = 2;
        let mut peer = Interface::new(config, &mut link, now);
        peer.update_ip_addrs(|a| {
            a.push(IpCidr::new(PEER.into(), 24)).unwrap();
            a.push(IpCidr::new(PEER_TOO.into(), 24)).unwrap();
        });
        let peer_sockets = SocketSet::new(Vec::new());
        let lo = Nic::loopback(3, now);
        let framed = Vec::new();
        Wire { nic, lo, sockets: Sockets::new(cap, 7), peer, peer_sockets, link, now, cut: false, framed }
    }

    /// **One exchange, then `ms` pass**: what the peer sent read by our interface, what ours sent
    /// read by the peer's.
    pub(super) fn step(&mut self, ms: u64) {
        if self.nic.port.drained() && !self.link.tx.is_empty() {
            let mut stage = Stage::new();
            while stage.has_room() && !self.link.tx.is_empty() {
                let f = self.link.tx.remove(0);
                stage.push(f.len(), |b| b.copy_from_slice(&f));
            }
            let bytes = stage.bytes().to_vec();
            assert!(self.nic.port.load(bytes.len(), |b| {
                b.copy_from_slice(&bytes);
                true
            }));
        }
        self.nic.poll(self.now, &mut Vec::new());
        let mut at = 0;
        while let Some(r) = records::next(self.nic.port.stage().bytes(), &mut at) {
            if let Record::Frame(f) = r {
                self.framed.push(f.to_vec());
                if !self.cut {
                    self.link.rx.push_back(f.to_vec());
                }
            }
        }
        self.nic.port.clear_stage();
        self.peer.poll(self.now, &mut self.link, &mut self.peer_sockets);
        self.lo.poll(self.now, &mut Vec::new());
        if self.cut {
            self.link.tx.clear();
        }
        self.now += Duration::from_millis(ms);
    }

    /// The pass's answers, none sent.
    pub(super) fn offered(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        self.sockets.progress(&mut all(&mut self.nic, &mut self.lo), self.now, &mut out);
        out
    }

    /// The pass's answers, each sent.
    pub(super) fn pass(&mut self) -> Vec<Out> {
        let out = self.offered();
        for o in &out {
            self.sent(o);
        }
        out
    }

    pub(super) fn sent(&mut self, o: &Out) {
        self.sockets.sent(o, &mut all(&mut self.nic, &mut self.lo), self.now);
    }

    pub(super) fn open(&mut self, asked: Asked) -> Result<usize, Refusal> {
        self.sockets.open(asked, &mut all(&mut self.nic, &mut self.lo), self.now)
    }

    /// A request, and what it was answered at once.
    pub(super) fn ask(&mut self, chan: usize, op: u16, id: u64, body: &[u8]) -> Vec<Out> {
        let mut out = Vec::new();
        self.sockets.request(chan, op, id, body, &mut all(&mut self.nic, &mut self.lo), &mut out);
        for o in &out {
            self.sent(o);
        }
        out
    }

    /// A name's lookup, and its table if the cache answered at once.
    pub(super) fn resolve(&mut self, key: u64, asked: Asked<'_>) -> Result<Option<Vec<u8>>, KError> {
        self.sockets.resolve(key, asked, &mut all(&mut self.nic, &mut self.lo), self.now)
    }

    /// The names' lookups that ended this pass.
    pub(super) fn resolved(&mut self) -> Vec<(u64, crate::dns::Answered)> {
        let mut out = Vec::new();
        self.sockets.resolved(&mut all(&mut self.nic, &mut self.lo), self.now, &mut out);
        out
    }

    pub(super) fn close(&mut self, chan: usize) {
        self.close_beside(chan, &mut Vec::new());
    }

    /// `chan` closed, with `out` the pass's answers taken so far.
    pub(super) fn close_beside(&mut self, chan: usize, out: &mut Vec<Out>) {
        self.sockets.closed(chan, out, &mut all(&mut self.nic, &mut self.lo), self.now);
    }

    /// A request, its answer at once into `out`, none sent.
    pub(super) fn ask_into(&mut self, chan: usize, op: u16, id: u64, body: &[u8], out: &mut Vec<Out>) {
        self.sockets.request(chan, op, id, body, &mut all(&mut self.nic, &mut self.lo), out);
    }

    /// **Step and pass until an answer to `chan` for `op` comes**, within `steps` steps of `ms`.
    pub(super) fn until(&mut self, chan: usize, op: u16, steps: usize, ms: u64) -> Option<Out> {
        for _ in 0..steps {
            self.step(ms);
            if let Some(o) = self.pass().into_iter().find(|o| o.chan == chan && o.op == op) {
                return Some(o);
            }
        }
        None
    }
}
