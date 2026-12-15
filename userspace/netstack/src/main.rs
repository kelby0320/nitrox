//! `netstack` — the network stack's server, at `/svc/net`.
//!
//! Decisions live in the library half ([`netstack`]); this file reads and writes the NICs' nodes,
//! keeps time and serves resolves.
//!
//! 1. `Meta::Ready` first, handing the supervisor the endpoint it binds at `/svc/net`; then the
//!    session endpoint it asks for, before any NIC is taken.
//! 2. Subscribe to `/svc/devices/net`: the manager replays every NIC as an `Arrived` carrying its
//!    node, then `Settled` (`docs/spec/rsproto-devices-ops.md`). Each NIC, queried for its MAC,
//!    becomes an interface of its own.
//! 3. One loop: a `WaitSet` of the control channel, the subscription, the endpoint, each NIC's
//!    read and write, and each socket's channel, with a deadline at the earliest an interface or a
//!    socket must be looked at. Each pass harvests, takes the sockets' requests and the endpoint's
//!    lookups, polls every interface, sends what the sockets answer and the names resolved, arms the
//!    reads, and only then writes what was staged, so an answer comes to a read already parked.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use libkern::abi::CTRL_OP_SHUTDOWN;
use libkern::device::DeviceRecord;
use libkern::error::KError;
use libkern::net::{NET_IO_MAX, NET_STATE_RECORD_LEN};
use libkern::{IO_OPCODE_QUERY, IO_OPCODE_READ, IO_OPCODE_WRITE, IoOp, MAX_WAIT_HANDLES, Rights};
use libos::boot::Start;
use libos::control::{self, Control};
use libos::entropy::Source;
use libos::log::{self, Line};
use libos::refused::{self, Next, Refusals, Submit};
use libos::{
    Carried, Channel, Deadline, Handle, MapReadWrite, Mapping, Memory, Msg, Namespace, Notify, NsReadOnly, Only, Op,
    ReadWrite, Resource, Signalled, WaitSet, block_on, time,
};
use librsproto::error::{ERROR_BODY_LEN, error_body};
use librsproto::meta::DERIVE_TIMEOUT_NS;
use librsproto::namespace::parse_resolve_request;
use librsproto::net::OP_NET_OUTCOME;
use librsproto::server;
use librsproto::{OP_NS_RESOLVE, RS_FLAG_ERROR, RS_FLAG_REPLY, decode};
use netstack::devices::{Notice, notice};
use netstack::nic::{News, Nic};
use netstack::path::{self, Asked, Unasked};
use netstack::records::State;
use netstack::settings;
use netstack::sockets::{Answer, Out, Refusal, Sockets};
use netstack::table;
use netstack::watched;
use netstack::{LOOPBACK, MAX_INTERFACES, MAX_NICS};
use smoltcp::time::Instant;
use smoltcp::wire::IpEndpoint;

#[global_allocator]
static ALLOC: libheap::Heap = libheap::Heap;

type Endpoint = Handle<Channel, Only>;
type Node = Handle<Resource, ReadWrite>;
type Buffer = Handle<Memory, MapReadWrite>;

/// Where the device manager hands over NICs: resolving it is the subscription.
const SUBSCRIPTION: &str = "/svc/devices/net";
/// A predecessor's subscription may outlive it a moment, so a refusal `AlreadyExists` is asked
/// again, this often, for this long.
const SUBSCRIBE_RETRY_NS: u64 = 10_000_000;
const SUBSCRIBE_WINDOW_NS: u64 = 1_000_000_000;
const SETTLE_TIMEOUT_NS: u64 = 5_000_000_000;
/// How long a NIC's query, answered at once, is waited for.
const QUERY_NS: u64 = 1_000_000_000;
/// A write refused at submission, for memory or beside a dead server's, is asked again after this.
const WRITE_RETRY_NS: u64 = 10_000_000;
/// A NIC that could not be taken, for want of its state, a seed or buffers, is asked again after
/// this.
const ARRIVE_RETRY_NS: u64 = 1_000_000_000;
/// The endpoint's ring: served whole each pass, so the kernel's eight held lookups never fill it.
const ENDPOINT_DEPTH: u32 = 32;
/// A socket's channel's ring, each way: an outcome, a read's and a write's answer, and room.
const SOCKET_DEPTH: u32 = 8;
/// The session endpoint's end: one is minted at a time.
const SESSION_ENDPOINTS: usize = 1;
/// A held name's key: its request's id, this bit set for one asked on the session endpoint.
const ON_SESSION: u64 = 1 << 63;
/// **Sockets are watched, not waited on**, so their count is set by memory: an open TCP socket costs
/// about 200 KiB, its channel's two rings in the kernel and its two buffers here.
const MAX_SOCKETS: usize = 128;
/// The wait's fixed handles: the endpoint, the control channel, the subscription, two operations
/// for each NIC, the session endpoint and the notification queue.
const _: () = assert!(3 + 2 * MAX_NICS + SESSION_ENDPOINTS < MAX_WAIT_HANDLES);

fn now_ns() -> u64 {
    time::now().unwrap_or(0)
}

fn instant(ns: u64) -> Instant {
    Instant::from_micros((ns / 1000) as i64)
}

/// A buffer for a NIC's reads or writes, and its mapping.
struct Io {
    mem: Buffer,
    map: Mapping<MapReadWrite>,
}

impl Io {
    fn new() -> Option<Io> {
        let mem = Buffer::create(NET_IO_MAX).ok()?;
        let map = mem.map(NET_IO_MAX).ok()?;
        Some(Io { mem, map })
    }

    fn io(&self, opcode: u32, length: usize) -> IoOp {
        IoOp { opcode, flags: 0, buffer: self.mem.raw().0, buf_offset: 0, offset: 0, length: length as u64 }
    }

    /// **Stop waiting on `op`, giving it this buffer**: a NIC's read may never complete, and a
    /// write may wait on a ring a link down never drains, so a drop, which waits, would hang.
    fn abandon(self, op: Option<Op>) {
        drop(self.map);
        match op {
            Some(op) => op.abandon(self.mem),
            None => drop(self.mem),
        }
    }
}

/// One NIC: its node, its interface, and the read and write it has out.
struct Slot {
    id: u32,
    name: String,
    node: Node,
    nic: Nic,
    read: Option<Op>,
    rx: Io,
    write: Option<Op>,
    tx: Io,
    refusals: Refusals,
    /// When a write refused at submission is asked again.
    write_at: Option<u64>,
    /// `false` once the node has said its device has gone.
    reading: bool,
}

impl Slot {
    /// Let the NIC go, its operations abandoned.
    fn retire(self) {
        let Slot { read, rx, write, tx, .. } = self;
        rx.abandon(read);
        tx.abandon(write);
    }

    fn say(&self, what: &str) {
        Line::new().s(b"netstack: ").s(self.name.as_bytes()).s(b" ").s(what.as_bytes()).end();
    }

    /// Submit a read if none is out, the last one's frames are all handed over, and its node is
    /// still read.
    // TODO(netstack-stuck-write): a full stage whose write never completes stops the reads.
    fn arm(&mut self) {
        if self.read.is_some() || !self.reading || !self.nic.port.drained() {
            return;
        }
        let submit = match Op::submit(self.node.raw(), &self.rx.io(IO_OPCODE_READ, NET_IO_MAX)) {
            Ok(op) => {
                self.read = Some(op);
                Submit::Taken
            }
            Err(e) => Submit::refused(e.code()),
        };
        match self.refusals.after(submit, now_ns()) {
            Next::Closed => self.reading = false,
            Next::GiveUp => self.say("is refused its reads; it is read only when something else wakes the server"),
            Next::Failed => self.say("refused a read"),
            Next::Wait | Next::Retry | Next::Quiet => {}
        }
    }

    /// Take a completed read into the interface's port.
    fn harvest_read(&mut self, signalled: &Signalled<MAX_WAIT_HANDLES>) {
        let Some(done) = self.read.as_mut().and_then(|op| op.completion_in(signalled)) else { return };
        self.read = None;
        match done {
            Ok(done) => {
                let n = (done.result as usize).min(NET_IO_MAX);
                if !self.nic.port.load(n, |buf| self.rx.map.read_into(0, buf).is_ok()) {
                    self.say("read could not be copied out; its frames are lost");
                }
            }
            Err(e) if e.code() == KError::PeerClosed => self.reading = false,
            Err(_) => self.say("read completed with an error; its frames are lost"),
        }
    }

    fn harvest_write(&mut self, signalled: &Signalled<MAX_WAIT_HANDLES>) {
        let Some(done) = self.write.as_mut().and_then(|op| op.completion_in(signalled)) else { return };
        self.write = None;
        if done.is_err() {
            self.say("write completed with an error; its frames are lost");
        }
    }

    /// **Write what is staged**, if no write is out: refused for memory or beside a dead server's
    /// write, it is asked again in [`WRITE_RETRY_NS`]; refused as malformed, it is this server's
    /// fault, and its frames are dropped.
    fn flush(&mut self, now: u64) {
        let staged = self.nic.port.stage().bytes();
        if self.write.is_some() || staged.is_empty() || self.write_at.is_some_and(|t| now < t) {
            return;
        }
        if self.tx.map.write_from(0, staged).is_err() {
            return self.say("write could not be staged");
        }
        self.write_at = None;
        match Op::submit(self.node.raw(), &self.tx.io(IO_OPCODE_WRITE, staged.len())) {
            Ok(op) => {
                self.write = Some(op);
                self.nic.port.clear_stage();
            }
            Err(e) if matches!(e.code(), KError::WouldBlock | KError::OutOfMemory) => {
                self.write_at = Some(now.saturating_add(WRITE_RETRY_NS));
            }
            Err(e) if e.code() == KError::PeerClosed => self.nic.port.clear_stage(),
            Err(_) => {
                self.nic.port.clear_stage();
                self.say("write was refused as malformed; its frames are dropped");
            }
        }
    }

    /// When this NIC must be served next, if it must: its interface's poll, unless its stage is
    /// full, when it waits on its write; and a refused read or write asked again.
    fn due(&mut self, now: u64) -> Option<u64> {
        let poll = (!self.nic.port.full()).then(|| self.nic.poll_at(instant(now))).flatten();
        let poll = poll.map(|t| (t.total_micros().max(0) as u64).saturating_mul(1000));
        let read = self.refusals.due().then(|| now.saturating_add(refused::RETRY_NS));
        [poll, read, self.write_at].into_iter().flatten().min()
    }
}

/// What woke the loop.
#[derive(Clone, Copy)]
enum Waited {
    Endpoint,
    Control,
    Subscription,
    Read(usize),
    Write(usize),
    Queue,
    Session,
}

struct Server {
    slots: [Option<Slot>; MAX_NICS],
    /// The loopback, an interface no node backs.
    lo: Nic,
    subscription: Option<Endpoint>,
    control: Option<Endpoint>,
    entropy: Option<Source>,
    /// NICs handed over and not yet taken, and when they are asked again.
    waiting: Vec<(DeviceRecord, Node)>,
    retry_at: Option<u64>,
    sockets: Sockets,
    /// The server's end of each socket's channel, where [`Sockets`] says it is.
    chans: [Option<Endpoint>; MAX_SOCKETS],
    /// Each slot's generation, moved on as a channel is put there, for its watch's key.
    generations: [u32; MAX_SOCKETS],
    /// Where each channel's watch posts its `Ready`.
    notify: Option<Handle<Notify, Only>>,
    /// Whether the first drop has been said.
    dropped: bool,
    /// Our end of the session endpoint, which answers what a session may ask.
    session: Option<Endpoint>,
}

/// Each NIC's interface, by slot, and the loopback's after them.
fn nics<'a>(slots: &'a mut [Option<Slot>; MAX_NICS], lo: &'a mut Nic) -> [Option<&'a mut Nic>; MAX_INTERFACES] {
    let mut all = [const { None }; MAX_INTERFACES];
    for (i, slot) in slots.iter_mut().enumerate() {
        all[i] = slot.as_mut().map(|s| &mut s.nic);
    }
    all[LOOPBACK] = Some(lo);
    all
}

/// **The name servers `/system/network.toml` names**: none without the file, and none, said, for
/// one this server cannot read.
fn name_servers(root: Option<&Handle<Namespace, NsReadOnly>>) -> Vec<IpEndpoint> {
    let read = root.map_or(Err(libfs::FileError::NotFound), |r| libfs::read(r, settings::PATH));
    match settings::from_read(read) {
        Ok(servers) => {
            if !servers.is_empty() {
                Line::new()
                    .s(b"netstack: ")
                    .u(servers.len() as u64)
                    .s(b" name server(s) from ")
                    .s(settings::PATH.as_bytes())
                    .end();
            }
            servers
        }
        _ => {
            Line::new()
                .s(b"netstack: ")
                .s(settings::PATH.as_bytes())
                .s(b" does not read; no name server from it")
                .end();
            Vec::new()
        }
    }
}

/// A socket's channel: the client's end, which cannot be duplicated, and the server's.
fn socket_pair() -> Option<(Endpoint, Endpoint)> {
    let (client, ours) = Handle::pair(SOCKET_DEPTH).ok()?;
    Some((client.without_duplicate().ok()?, ours))
}

fn send_body(ch: &Endpoint, op: u16, id: u64, body: &[u8], handle: Option<Endpoint>) -> bool {
    let mut carried = Carried::new();
    if let Some(h) = handle
        && carried.push(h).is_err()
    {
        return false;
    }
    server::send(ch, op, id, RS_FLAG_REPLY, body, &mut carried).is_ok()
}

fn send_refused(ch: &Endpoint, op: u16, id: u64, r: Refusal) -> bool {
    let mut body = [0u8; ERROR_BODY_LEN];
    let Some(n) = error_body(&mut body, r.kerror.as_i32(), r.code, b"") else { return false };
    server::send(ch, op, id, RS_FLAG_REPLY | RS_FLAG_ERROR, &body[..n], &mut Carried::new()).is_ok()
}

impl Server {
    /// **A NIC handed over**: queried for its state, seeded, and made an interface of its own. One
    /// that cannot be yet waits, asked again each second; `again` says it was, and is not said twice.
    fn arrive(&mut self, r: DeviceRecord, node: Node, again: bool) {
        let name = format!("net-{}", r.id);
        let say = |what: &[u8]| Line::new().s(b"netstack: ").s(name.as_bytes()).s(what).end();
        if !again && (self.slots.iter().flatten().any(|s| s.id == r.id) || self.waiting.iter().any(|w| w.0.id == r.id))
        {
            return say(b" arrived again; the second node closed");
        }
        let Some(free) = self.slots.iter().position(Option::is_none) else {
            return say(b": every slot is taken; not driven");
        };
        let taken = query(&node).ok_or(&b" answered no state to a query"[..]).and_then(|state| {
            // Waited for until the pool is seeded: an interface's sequence numbers come from it.
            let mut seed = [0u8; 8];
            if !self.entropy.as_ref().is_some_and(|e| e.fill(&mut seed).is_ok()) {
                return Err(&b" has no seed: /dev/entropy did not answer"[..]);
            }
            match (Io::new(), Io::new()) {
                (Some(rx), Some(tx)) => Ok((state, seed, rx, tx)),
                _ => Err(&b" has no buffers"[..]),
            }
        });
        let (state, seed, rx, tx) = match taken {
            Ok(t) => t,
            Err(why) => {
                if !again {
                    Line::new().s(b"netstack: ").s(name.as_bytes()).s(why).s(b"; asked again each second").end();
                }
                self.waiting.push((r, node));
                self.retry_at.get_or_insert(now_ns().saturating_add(ARRIVE_RETRY_NS));
                return;
            }
        };
        self.sockets.mix(u64::from_le_bytes(seed));
        let nic = Nic::new(state, u64::from_le_bytes(seed), instant(now_ns()));
        let slot = Slot {
            id: r.id,
            name,
            node,
            nic,
            read: None,
            rx,
            write: None,
            tx,
            refusals: Refusals::default(),
            write_at: None,
            reading: true,
        };
        slot.say(&format!("{} driven, {}", table::mac_text(&state.mac), link_words(state)));
        self.slots[free] = Some(slot);
    }

    /// Ask again for each NIC waiting to be taken, once its second is up.
    fn retry_arrivals(&mut self, now: u64) {
        if self.retry_at.is_none_or(|t| now < t) {
            return;
        }
        self.retry_at = None;
        for (r, node) in core::mem::take(&mut self.waiting) {
            self.arrive(r, node, true);
        }
    }

    fn depart(&mut self, id: u32) {
        self.waiting.retain(|w| w.0.id != id);
        let Some(i) = self.slots.iter().position(|s| s.as_ref().is_some_and(|s| s.id == id)) else { return };
        if let Some(slot) = self.slots[i].take() {
            self.sockets.nic_gone(i);
            slot.say("departed");
            slot.retire();
        }
    }

    /// Take every message waiting on the subscription. Whether one of them was `Settled`.
    fn take_notices(&mut self) -> bool {
        let mut settled = false;
        while let Some(subscription) = &self.subscription {
            let mut msg = Msg::new();
            let mut handles = match subscription.recv(&mut msg) {
                Ok(handles) => handles,
                Err(e) if e.code() == KError::PeerClosed => {
                    log::write(b"netstack: the device manager has gone; the NICs already driven stay driven\n");
                    self.subscription = None;
                    break;
                }
                Err(_) => break,
            };
            let n = match decode(msg.payload()) {
                Ok(m) => notice(m.op, m.body, handles.len()),
                Err(_) => Notice::Malformed,
            };
            match n {
                Notice::Arrived(r) => match handles.take(0) {
                    Some(node) => self.arrive(r, node, false),
                    None => log::write(b"netstack: a NIC arrived with no node\n"),
                },
                Notice::NotNet(id, _) => {
                    Line::new().s(b"netstack: device ").u(u64::from(id)).s(b" is no NIC; refused").end();
                }
                Notice::Settled(_) => settled = true,
                Notice::Departed(id) => self.depart(id),
                Notice::Malformed => log::write(b"netstack: a malformed message from the device manager; ignored\n"),
            }
        }
        settled
    }

    /// Take the manager's replay until `Settled` or [`SETTLE_TIMEOUT_NS`]. Whether it settled.
    fn settle(&mut self) -> bool {
        let deadline = Deadline::at(now_ns().saturating_add(SETTLE_TIMEOUT_NS));
        while self.subscription.is_some() {
            if self.take_notices() {
                return true;
            }
            let Some(subscription) = &self.subscription else { break };
            let mut set = WaitSet::<1>::new();
            if set.add(subscription).is_err() || !set.wait(deadline).is_ok_and(|s| !s.is_empty()) {
                break;
            }
        }
        false
    }

    /// `interfaces.tsm` as it is now.
    fn table(&self) -> Vec<u8> {
        let now = instant(now_ns());
        table::table(self.slots.iter().flatten().map(|s| table::row(&s.name, &s.nic, now)).collect())
    }

    /// **Answer every lookup waiting on `endpoint`**, as a session's if `session`. `false` if the
    /// endpoint is gone.
    fn serve(&mut self, endpoint: &Endpoint, session: bool) -> bool {
        loop {
            let mut msg = Msg::new();
            if let Err(e) = endpoint.recv(&mut msg) {
                return e.code() != KError::PeerClosed;
            }
            let Ok(m) = decode(msg.payload()) else { continue };
            let id = m.request_id;
            let refuse = |err| server::reply_error(endpoint, OP_NS_RESOLVE, id, err, b"");
            let asked = parse_resolve_request(m.body).filter(|_| m.op == OP_NS_RESOLVE).map(|r| path::parse(r.suffix));
            match asked {
                Some(Ok(asked)) if session && !asked.sessions() => refuse(KError::NotFound),
                Some(Ok(Asked::SessionEndpoint)) => self.mint(endpoint, id),
                Some(Ok(Asked::Interfaces)) => server::reply_object(endpoint, id, &self.table()),
                Some(Ok(asked @ (Asked::Dns(_) | Asked::DnsVia(..)))) => {
                    self.resolve(endpoint, id, if session { id | ON_SESSION } else { id }, asked)
                }
                Some(Ok(asked)) => self.open(endpoint, id, asked),
                Some(Err(Unasked::Malformed)) => refuse(KError::InvalidArgument),
                Some(Err(Unasked::NotFound)) | None => refuse(KError::NotFound),
            };
        }
    }

    /// **The session endpoint**, minted for `service-mgr`, which binds it in every session; one at a
    /// time, as its end takes a slot of the wait set.
    fn mint(&mut self, endpoint: &Endpoint, id: u64) -> bool {
        let refuse = |err| server::reply_error(endpoint, OP_NS_RESOLVE, id, err, b"");
        if self.session.is_some() {
            return refuse(KError::WouldBlock);
        }
        let Ok((kernel_end, ours)) = Handle::pair(ENDPOINT_DEPTH) else { return refuse(KError::OutOfMemory) };
        let minted = server::reply_channel(endpoint, id, kernel_end);
        if minted {
            self.session = Some(ours);
            log::write(b"netstack: a session endpoint minted\n");
        }
        minted
    }

    /// **Serve the endpoint until the session endpoint is minted**, for at most `service-mgr`'s wait
    /// for it: the NICs are taken after, so its wait never meets theirs.
    fn mint_first(&mut self, endpoint: &Endpoint) {
        let by = Deadline::at(now_ns().saturating_add(DERIVE_TIMEOUT_NS));
        while self.session.is_none() {
            let mut set = WaitSet::<1>::new();
            if set.add(endpoint).is_err() || !set.wait(by).is_ok_and(|s| !s.is_empty()) {
                return log::write(b"netstack: no session endpoint was asked for; sessions reach no network\n");
            }
            if !self.serve(endpoint, false) {
                log::write(b"netstack: its endpoint closed\n");
                libos::exit(1);
            }
        }
    }

    /// **A name's lookup**: answered from the cache or refused at once, or held under `key` until
    /// [`Sockets::resolved`] ends it.
    fn resolve(&mut self, endpoint: &Endpoint, id: u64, key: u64, asked: Asked<'_>) -> bool {
        match self.sockets.resolve(key, asked, &mut nics(&mut self.slots, &mut self.lo), instant(now_ns())) {
            Ok(Some(table)) => server::reply_object(endpoint, id, &table),
            Ok(None) => true,
            Err(err) => server::reply_error(endpoint, OP_NS_RESOLVE, id, err, b""),
        }
    }

    /// **A socket for a lookup**, answered with its channel at once. A refusal is the channel's
    /// outcome, its server end closed.
    fn open(&mut self, endpoint: &Endpoint, id: u64, asked: Asked<'_>) -> bool {
        let now = instant(now_ns());
        let opened = self.sockets.open(asked, &mut nics(&mut self.slots, &mut self.lo), now);
        let Some((client, ours)) = socket_pair() else {
            if let Ok(chan) = opened {
                self.sockets.closed(chan, &mut Vec::new(), &mut nics(&mut self.slots, &mut self.lo), now);
            }
            return server::reply_error(endpoint, OP_NS_RESOLVE, id, KError::OutOfMemory, b"");
        };
        match opened {
            Ok(chan) => {
                let answered = server::reply_channel(endpoint, id, client);
                if answered {
                    self.place(chan, ours);
                } else {
                    self.sockets.closed(chan, &mut Vec::new(), &mut nics(&mut self.slots, &mut self.lo), now);
                }
                answered
            }
            Err(r) => {
                send_refused(&ours, OP_NET_OUTCOME, 0, r);
                drop(ours);
                server::reply_channel(endpoint, id, client)
            }
        }
    }

    /// Put `ours` in slot `i` and watch it, its key the slot's next generation.
    fn place(&mut self, i: usize, ours: Endpoint) {
        self.generations[i] = self.generations[i].wrapping_add(1);
        self.chans[i] = Some(ours);
        self.watch(i);
    }

    /// Watch slot `i`'s channel, after its requests are taken or as it is placed.
    fn watch(&self, i: usize) {
        if let Some(ch) = &self.chans[i]
            && libos::watch(ch, watched::key(i, self.generations[i])).is_err()
        {
            log::write(b"netstack: a socket's watch FAILED\n");
        }
    }

    /// **Read the queue whole**, marking the sockets each `Ready` names, or all on a drop: whether
    /// one was dropped.
    fn heard(&self, asked: &mut [bool; MAX_SOCKETS]) -> bool {
        let mut dropped = false;
        while let Some(Ok(Some(n))) = self.notify.as_ref().map(|q| q.recv()) {
            dropped |= watched::mark(libos::Notice::of(&n), &self.generations, asked);
        }
        dropped
    }

    /// Take every request waiting on socket channel `i`, answering into `out`.
    fn take_requests(&mut self, i: usize, out: &mut Vec<Out>) {
        while let Some(ch) = &self.chans[i] {
            let mut msg = Msg::new();
            match ch.recv(&mut msg) {
                Ok(_) => {
                    let Ok(m) = decode(msg.payload()) else { continue };
                    self.sockets.request(i, m.op, m.request_id, m.body, &mut nics(&mut self.slots, &mut self.lo), out);
                }
                Err(e) if e.code() == KError::PeerClosed => {
                    self.chans[i] = None;
                    self.sockets.closed(i, out, &mut nics(&mut self.slots, &mut self.lo), instant(now_ns()));
                }
                Err(_) => return,
            }
        }
    }

    /// **Send the sockets' answers**, each told to [`Sockets`] once it is sent, or that it was not;
    /// a channel whose socket has let it go is closed.
    fn send(&mut self, outs: &[Out]) {
        let now = instant(now_ns());
        for o in outs {
            let Some(ch) = &self.chans[o.chan] else { continue };
            let made = match &o.answer {
                Answer::Body(body) => send_body(ch, o.op, o.request_id, body, None).then_some(None),
                Answer::Refused(r) => send_refused(ch, o.op, o.request_id, *r).then_some(None),
                Answer::Channel { body, .. } => socket_pair().and_then(|(client, ours)| {
                    send_body(ch, o.op, o.request_id, body, Some(client)).then_some(Some(ours))
                }),
            };
            let Some(made) = made else {
                self.sockets.unsent(now);
                continue;
            };
            if let (Answer::Channel { at, .. }, Some(ours)) = (&o.answer, made) {
                self.place(*at, ours);
            }
            self.sockets.sent(o, &mut nics(&mut self.slots, &mut self.lo), now);
        }
        for (i, ch) in self.chans.iter_mut().enumerate() {
            if ch.is_some() && !self.sockets.has(i) {
                *ch = None;
            }
        }
    }
}

/// The NIC's state, from a `Query`, which a node answers at once.
fn query(node: &Node) -> Option<State> {
    let buf = Buffer::create(NET_STATE_RECORD_LEN).ok()?;
    let io = IoOp {
        opcode: IO_OPCODE_QUERY,
        flags: 0,
        buffer: buf.raw().0,
        buf_offset: 0,
        offset: 0,
        length: NET_STATE_RECORD_LEN as u64,
    };
    let mut op = Op::submit(node.raw(), &io).ok()?;
    let mut set = WaitSet::<1>::new();
    set.add_op(&op).ok()?;
    let done = set.wait(Deadline::at(now_ns().saturating_add(QUERY_NS))).ok().and_then(|s| op.completion_in(&s));
    let Some(Ok(done)) = done else {
        op.abandon(buf);
        return None;
    };
    drop(op);
    let mut record = [0u8; NET_STATE_RECORD_LEN];
    let n = (done.result as usize).min(record.len());
    buf.map(NET_STATE_RECORD_LEN).ok()?.read_into(0, &mut record[..n]).ok()?;
    State::parse_record(&record[..n])
}

fn link_words(s: State) -> String {
    if s.link {
        let duplex = if s.full_duplex { "full" } else { "half" };
        format!("link up, {} Mbit/s {duplex} duplex, {} change(s)", s.mbits, s.changes)
    } else {
        format!("link down, {} change(s)", s.changes)
    }
}

/// Say what a pass did to `slot`'s interface.
fn tell(slot: &Slot, news: &[News]) {
    for n in news {
        match n {
            News::Link(s) => slot.say(&link_words(*s)),
            News::Leased => {
                let Some(l) = slot.nic.lease() else { continue };
                let router = l.router.map_or(String::from("none"), |r| format!("{r}"));
                let dns: Vec<String> = l.dns.iter().map(|d| format!("{d}")).collect();
                slot.say(&format!("leased {}, router {router}, DNS {}", l.address, dns.join(", ")));
            }
            News::Lost => slot.say("lost its lease"),
            News::RouterRefused(r) => slot.say(&format!("was offered router {r}, off its subnet; no default route")),
            News::AddressRefused(a) => slot.say(&format!("was offered {a}, which no NIC may hold; not taken")),
        }
    }
}

/// Subscribe to the NIC class, asking again while a predecessor's subscription is still held.
fn subscribe(root: &Handle<Namespace, NsReadOnly>) -> Option<Endpoint> {
    let until = now_ns().saturating_add(SUBSCRIBE_WINDOW_NS);
    loop {
        match block_on(root.lookup(SUBSCRIPTION, Rights::SEND | Rights::RECV | Rights::WAIT)) {
            Ok(s) => return Some(s),
            Err(e) if e.code() == KError::AlreadyExists && now_ns() < until => {
                let _ = time::sleep(SUBSCRIBE_RETRY_NS);
            }
            Err(_) => return None,
        }
    }
}

fn serve_loop(endpoint: &Endpoint, srv: &mut Server) -> ! {
    log::write(b"netstack: serving /svc/net\n");
    let mut news = Vec::new();
    let mut outs = Vec::new();
    let mut resolved = Vec::new();
    loop {
        let now = now_ns();
        for slot in srv.slots.iter_mut().flatten() {
            slot.arm();
        }
        let ns = |t: Instant| (t.total_micros().max(0) as u64).saturating_mul(1000);
        let sockets_due = srv.sockets.due().map(ns).into_iter().chain(srv.lo.poll_at(instant(now)).map(ns));
        let due =
            srv.slots.iter_mut().flatten().filter_map(|s| s.due(now)).chain(srv.retry_at).chain(sockets_due).min();
        let mut names = [Waited::Endpoint; MAX_WAIT_HANDLES];
        let signalled = {
            let mut set = WaitSet::<MAX_WAIT_HANDLES>::new();
            let mut watch = |at: Result<usize, _>, what| {
                if let Ok(i) = at {
                    names[i] = what;
                }
            };
            watch(set.add(endpoint), Waited::Endpoint);
            if let Some(c) = &srv.control {
                watch(set.add(c), Waited::Control);
            }
            if let Some(s) = &srv.subscription {
                watch(set.add(s), Waited::Subscription);
            }
            for (i, slot) in srv.slots.iter().enumerate() {
                let Some(slot) = slot else { continue };
                if let Some(op) = &slot.read {
                    watch(set.add_op(op), Waited::Read(i));
                }
                if let Some(op) = &slot.write {
                    watch(set.add_op(op), Waited::Write(i));
                }
            }
            if let Some(q) = &srv.notify {
                watch(set.add(q), Waited::Queue);
            }
            if let Some(s) = &srv.session {
                watch(set.add(s), Waited::Session);
            }
            set.wait(due.map_or(Deadline::NEVER, Deadline::at))
        };
        let signalled = match signalled {
            Ok(s) => s,
            // Retrying an error at once would spin the loop.
            Err(_) => {
                log::write(b"netstack: sys_wait FAILED\n");
                let _ = time::sleep(WRITE_RETRY_NS);
                continue;
            }
        };
        let (mut serve, mut notices, mut sessions, mut heard) = (false, false, false, false);
        let mut asked = [false; MAX_SOCKETS];
        for (i, _) in signalled.iter() {
            match names[i] {
                Waited::Endpoint => serve = true,
                Waited::Control => {
                    if control::recv(&mut srv.control) == Control::Op(CTRL_OP_SHUTDOWN) {
                        // Exiting abandons every NIC's operations: the next server takes them over.
                        log::write(b"netstack: asked to stop, exiting\n");
                        libos::exit(0);
                    }
                }
                Waited::Subscription => notices = true,
                Waited::Read(slot) => {
                    if let Some(s) = srv.slots[slot].as_mut() {
                        s.harvest_read(&signalled);
                    }
                }
                Waited::Write(slot) => {
                    if let Some(s) = srv.slots[slot].as_mut() {
                        s.harvest_write(&signalled);
                    }
                }
                Waited::Queue => heard = true,
                Waited::Session => sessions = true,
            }
        }
        // After the harvest: a departure abandons a NIC's operations, which this wait may name.
        if notices {
            srv.take_notices();
        }
        srv.retry_arrivals(now_ns());
        let dropped = heard && srv.heard(&mut asked);
        outs.clear();
        for i in (0..MAX_SOCKETS).filter(|&i| asked[i]) {
            srv.take_requests(i, &mut outs);
            srv.watch(i);
        }
        if dropped && !core::mem::replace(&mut srv.dropped, true) {
            log::write(b"netstack: a notification dropped; every socket looked at\n");
        }
        if serve && !srv.serve(endpoint, false) {
            log::write(b"netstack: its endpoint closed\n");
            libos::exit(1);
        }
        if sessions && let Some(s) = srv.session.take() {
            if srv.serve(&s, true) {
                srv.session = Some(s);
            } else {
                log::write(b"netstack: the session endpoint closed; another may be minted\n");
            }
        }
        let now = now_ns();
        for slot in srv.slots.iter_mut().flatten() {
            news.clear();
            slot.nic.poll(instant(now), &mut news);
            tell(slot, &news);
        }
        srv.lo.poll(instant(now), &mut news);
        srv.sockets.progress(&mut nics(&mut srv.slots, &mut srv.lo), instant(now), &mut outs);
        srv.send(&outs);
        srv.sockets.resolved(&mut nics(&mut srv.slots, &mut srv.lo), instant(now), &mut resolved);
        for (key, answer) in resolved.drain(..) {
            let (to, id) = match key & ON_SESSION {
                0 => (Some(endpoint), key),
                _ => (srv.session.as_ref(), key & !ON_SESSION),
            };
            match (to, answer) {
                (Some(to), Ok(table)) => server::reply_object(to, id, &table),
                (Some(to), Err(err)) => server::reply_error(to, OP_NS_RESOLVE, id, err, b""),
                (None, _) => false,
            };
        }
        for slot in srv.slots.iter_mut().flatten() {
            slot.arm();
            slot.flush(now);
        }
    }
}

/// ELF entry; `rdx` is the control channel the supervisor spawned this server with.
#[unsafe(no_mangle)]
pub extern "C" fn _start(notif: u64, root_ns: u64, ctrl: u64, arg0: u64) -> ! {
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let mut start = unsafe { Start::from_registers(notif, root_ns, ctrl, arg0) };
    let notify = start.notify.take();
    log::write(b"netstack: up\n");
    let control: Option<Endpoint> = start.take_handle0();
    // **Ready before the NICs**, so bring-up waits on nothing the device manager or a NIC decides,
    // and what fails after is a restart of its own, never bring-up's.
    let Ok((kernel_end, endpoint)) = Handle::pair(ENDPOINT_DEPTH) else {
        log::write(b"netstack: channel create FAIL\n");
        libos::exit(1);
    };
    if !control.as_ref().is_some_and(|c| server::ready(c, b"netstack", kernel_end)) {
        log::write(b"netstack: Ready send FAIL\n");
        libos::exit(1);
    }
    let root = start.root.as_ref();
    let entropy = root.and_then(|r| Source::open(r).ok());
    let mut seed = now_ns().to_le_bytes();
    if let Some(e) = &entropy {
        let _ = e.fill(&mut seed);
    }
    let mut srv = Server {
        slots: [const { None }; MAX_NICS],
        lo: Nic::loopback(u64::from_le_bytes(seed).rotate_left(29), instant(now_ns())),
        subscription: None,
        control,
        entropy,
        waiting: Vec::new(),
        retry_at: None,
        sockets: Sockets::new(MAX_SOCKETS, u64::from_le_bytes(seed)),
        chans: [const { None }; MAX_SOCKETS],
        generations: [0; MAX_SOCKETS],
        notify,
        dropped: false,
        session: None,
    };
    srv.sockets.name_servers(name_servers(root));
    srv.mint_first(&endpoint);
    srv.subscription = root.and_then(subscribe);
    // Exited, for the policy to start it again: a server that drives no NIC serves nothing.
    if srv.subscription.is_none() {
        Line::new().s(b"netstack: could not subscribe at ").s(SUBSCRIPTION.as_bytes()).s(b"; exiting").end();
        libos::exit(1);
    }
    let settled = srv.settle();
    let n = srv.slots.iter().flatten().count();
    Line::new()
        .s(b"netstack: ")
        .u(n as u64)
        .s(b" NIC(s) from the device manager")
        .s(if settled { b"" } else { b", which did not settle; serving them" })
        .end();
    serve_loop(&endpoint, &mut srv);
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    log::write(b"netstack: panic\n");
    libos::exit(2);
}
