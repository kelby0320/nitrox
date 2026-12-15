//! **Sockets, as `netstack` serves them** (`docs/spec/rsproto-net-ops.md`): a channel each, looked
//! up by its path under netstack's endpoint, its first message its outcome.
//!
//! **A request a deadline cut short stays held at the server**, so the next of its kind waits for
//! that one's reply rather than asking again, and a reply that comes while another is awaited is
//! kept for it: a `Read`'s bytes are taken from the connection once its reply is sent. **One of
//! another kind in the same slot** (an `Echo` of another number, or `Recv` after `RecvFrom`) waits
//! the held one's reply out and drops it, as the server holds one request a slot; **but a `Write`
//! is asked again only by bytes beginning with its own**, and others refused, as no count could
//! then say what was sent.
//!
//! **A socket two threads share** is handed between them on a doorbell ([`Socket::set_bell`]): a
//! wait for a request the server may hold ends when it rings, the request still held.

#![cfg_attr(not(test), no_std)]
#![deny(missing_docs)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use libkern::{KError, Rights};
use libos::{
    CanLookup, Carried, Channel, Deadline, File, Handle, MapRead, Msg, Namespace, Only, Ref, WaitSet, block_on,
};
use librsproto::error::parse_error;
use librsproto::net::{
    NET_BYTES_MAX, NET_ERR_ADDR_IN_USE, NET_ERR_MALFORMED, NET_ERR_OUTSTANDING, NET_ERR_REFUSED, NET_ERR_RESET,
    NET_ERR_SHUT_DOWN, NET_ERR_TOO_MANY, NET_ERR_UNREACHABLE, OP_NET_ACCEPT, OP_NET_CANCEL, OP_NET_CLONE, OP_NET_ECHO,
    OP_NET_INFO, OP_NET_OUTCOME, OP_NET_READ, OP_NET_RECV, OP_NET_RECV_FROM, OP_NET_SEND, OP_NET_SEND_TO,
    OP_NET_SET_OPTION, OP_NET_SHUTDOWN, OP_NET_WRITE, build_cancel, build_count, build_datagram, build_echo,
    build_option, parse_addresses, parse_count, parse_datagram, parse_info, parse_round_trip,
};
use librsproto::{RS_MAX_BODY, decode, encode};
use libstream::wire::{Table, Value};

pub use librsproto::net::NetEndpoint;

#[cfg(test)]
mod tests;

/// netstack's endpoint in the root namespace.
pub const ROOT: &str = "/svc/net";

/// The most bytes of a path the server sees, past its endpoint.
const SUFFIX_MAX: usize = libkern::abi::LOOKUP_SUFFIX_MAX as usize;

/// A refusal: its `KError`, and the server's code beside it, a `NET_ERR_*` or 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    /// The error.
    pub kerror: KError,
    /// The server's code.
    pub code: u32,
}

impl Error {
    /// **A wait the doorbell ended**, the request still held: not the server's, and no `NET_ERR_*`.
    pub const RUNG: Error = Error { kerror: KError::WouldBlock, code: u32::MAX };
    /// **A wait a reply for another held request ended**, kept for it, this request still held.
    pub const KEPT: Error = Error { kerror: KError::WouldBlock, code: u32::MAX - 2 };
    /// **A wait a deadline ended**, the request still held: `TimedOut`, as the server's own refusal
    /// is, but told apart from it.
    pub const LATE: Error = Error { kerror: KError::TimedOut, code: u32::MAX - 1 };
    const OUTSTANDING: Error = Error { kerror: KError::WouldBlock, code: NET_ERR_OUTSTANDING };

    fn kernel(kerror: KError) -> Error {
        Error { kerror, code: 0 }
    }

    /// What it means, in a few words.
    pub fn words(&self) -> &'static str {
        match (self.code, self.kerror) {
            (NET_ERR_REFUSED, _) => "connection refused",
            (NET_ERR_RESET, _) => "connection reset",
            (NET_ERR_UNREACHABLE, _) => "no interface reaches the address",
            (NET_ERR_ADDR_IN_USE, _) => "the port is in use",
            (NET_ERR_TOO_MANY, _) => "the network stack holds as many sockets as it can",
            (NET_ERR_OUTSTANDING, _) => "another request is outstanding",
            (NET_ERR_SHUT_DOWN, _) => "the socket's writing half is shut down",
            (NET_ERR_MALFORMED, _) => "a malformed request",
            (u32::MAX, _) => "handed to another thread",
            (c, _) if c == Error::KEPT.code => "a reply kept for another thread",
            (_, KError::TimedOut) => "timed out",
            (_, KError::NotFound) => "not found",
            (_, KError::PeerClosed) => "the socket has closed",
            (_, KError::InvalidArgument) => "invalid",
            (_, KError::TooLarge) => "too long",
            _ => "failed",
        }
    }
}

/// A socket's two ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Addresses {
    /// This end.
    pub local: NetEndpoint,
    /// The other.
    pub peer: NetEndpoint,
}

/// A reply's body, and the channel it carried.
type Reply = (Vec<u8>, Option<Handle<Channel, Only>>);

/// How a wait for a reply ended.
enum Waited {
    Answered(Vec<u8>, Option<Handle<Channel, Only>>),
    Refused(Error),
    Late,
    /// The doorbell rang.
    Rung,
    /// A reply for another held request was kept.
    Kept,
}

impl Waited {
    fn into_result(self) -> Result<Reply, Error> {
        match self {
            Waited::Answered(body, handle) => Ok((body, handle)),
            Waited::Refused(e) => Err(e),
            Waited::Late => Err(Error::LATE),
            Waited::Rung => Err(Error::RUNG),
            Waited::Kept => Err(Error::KEPT),
        }
    }

    /// Whether the request is still held at the server.
    fn held(&self) -> bool {
        matches!(self, Waited::Late | Waited::Rung | Waited::Kept)
    }
}

/// A request a deadline left held at the server, and its reply once it has come.
struct Pending {
    op: u16,
    id: u64,
    body: Vec<u8>,
    reply: Option<Waited>,
}

impl Pending {
    /// Whether asking `op` with `body` is asking this again: a `Read` whatever its count, a
    /// `Write` with bytes beginning with its own, any other only with its own body.
    fn asks(&self, op: u16, body: &[u8]) -> bool {
        self.op == op
            && match op {
                OP_NET_READ => true,
                OP_NET_WRITE => body.starts_with(&self.body),
                _ => self.body == body,
            }
    }
}

/// The slot an op is held in at the server: the reading ops' or the writing ops'.
fn slot(op: u16) -> usize {
    usize::from(matches!(op, OP_NET_WRITE | OP_NET_SEND | OP_NET_SEND_TO | OP_NET_ECHO))
}

/// One socket: its channel, and the requests a deadline left held, a slot each.
pub struct Socket {
    ch: Handle<Channel, Only>,
    next: u64,
    pending: [Option<Pending>; 2],
    /// Bytes read and not yet taken.
    spill: Vec<u8>,
    /// A `RecvFrom`'s reply peeked and not yet taken.
    kept: Option<Vec<u8>>,
    bell: Option<Handle<Channel, Only>>,
    addresses: Option<Addresses>,
}

fn rights() -> Rights {
    Rights::SEND | Rights::RECV | Rights::WAIT | Rights::TRANSFER
}

/// How long a name lookup, which takes no deadline, waits out its refusals: past a held name's 6 s.
const NAME_RETRY_NS: u64 = 12_000_000_000;

/// **A lookup refused `WouldBlock`, asked again** until `deadline`, 1 ms and doubling to 16 ms
/// apart: the kernel holds 8 forwarded lookups an endpoint and refuses a ninth so.
fn retried<T>(deadline: Deadline, mut look: impl FnMut() -> libos::Result<T>) -> Result<T, Error> {
    let mut wait = 1_000_000;
    loop {
        match look() {
            Err(e) if e.code() == KError::WouldBlock && libos::time::now().is_ok_and(|now| now < deadline.ns()) => {
                let _ = libos::time::sleep(wait);
                wait = (wait * 2).min(16_000_000);
            }
            r => return r.map_err(|e| Error::kernel(e.code())),
        }
    }
}

/// **`name`'s addresses**, each with the seconds it is good for, asked of the lease's servers through
/// the endpoint at `base`, or of `server` alone. A name whose path is longer than the server can be
/// asked is refused `TooLarge` here, before the kernel refuses it without saying why. A refused
/// lookup, the kernel's or netstack's past six held names, which say the same, is asked for 12 s.
pub fn lookup<'a, M: CanLookup + 'a>(
    ns: impl Into<Ref<'a, Namespace, M>>,
    base: &str,
    name: &str,
    server: Option<NetEndpoint>,
) -> Result<Vec<([u8; 4], u32)>, Error> {
    let suffix = name_suffix(name, server)?;
    let (ns, path, rights) = (ns.into(), format!("{base}/{suffix}"), Rights::MAP_READ | Rights::INSPECT);
    let until = Deadline::after(NAME_RETRY_NS).unwrap_or(Deadline::POLL);
    let file: Handle<File, MapRead> = retried(until, || block_on(ns.lookup(&path, rights)))?;
    let bad = Error::kernel(KError::InvalidArgument);
    let size = file.stat().map_err(|e| Error::kernel(e.code()))?.size as usize;
    let mut bytes = alloc::vec![0u8; size];
    file.map(size).and_then(|m| m.read_into(0, &mut bytes)).map_err(|e| Error::kernel(e.code()))?;
    let table = Table::decode(&bytes).map_err(|_| bad)?;
    let col = |n: &str| table.schema.fields.iter().position(|f| f.name == n).ok_or(bad);
    let (address, ttl) = (col("address")?, col("ttl")?);
    table
        .rows
        .iter()
        .map(|row| match (&row[address], &row[ttl]) {
            (Value::Str(a), Value::Int(t)) => Ok((parse_address(a).ok_or(bad)?, u32::try_from(*t).map_err(|_| bad)?)),
            _ => Err(bad),
        })
        .collect()
}

/// A name's path past the endpoint; `TooLarge` past what the kernel passes a server.
fn name_suffix(name: &str, server: Option<NetEndpoint>) -> Result<String, Error> {
    let suffix = match server {
        Some(s) => format!("dns-via/{}/{name}.tsm", endpoint_text(s)),
        None => format!("dns/{name}.tsm"),
    };
    if suffix.len() > SUFFIX_MAX { Err(Error::kernel(KError::TooLarge)) } else { Ok(suffix) }
}

/// A dotted quad's four bytes.
pub fn parse_address(s: &str) -> Option<[u8; 4]> {
    s.parse::<core::net::Ipv4Addr>().ok().map(|a| a.octets())
}

/// `a.b.c.d:port`.
pub fn endpoint_text(e: NetEndpoint) -> String {
    let [a, b, c, d] = e.addr;
    format!("{a}.{b}.{c}.{d}:{}", e.port)
}

impl Socket {
    /// **Look up `path`** in `ns`, as `tcp/10.0.2.2:7`'s whole path, and wait until `deadline` for
    /// its outcome, through the kernel's refusals of the lookup; netstack's own is the outcome's.
    pub fn open<'a, M: CanLookup + 'a>(
        ns: impl Into<Ref<'a, Namespace, M>>,
        path: &str,
        deadline: Deadline,
    ) -> Result<(Socket, Addresses), Error> {
        let ns = ns.into();
        let ch = retried(deadline, || block_on(ns.lookup(path, rights())))?;
        let mut s = Socket::from_channel(ch);
        let (body, _) = s.answer(OP_NET_OUTCOME, 0, deadline, false).into_result()?;
        let (local, peer) = parse_addresses(&body).ok_or(Error::kernel(KError::InvalidArgument))?;
        s.addresses = Some(Addresses { local, peer });
        Ok((s, Addresses { local, peer }))
    }

    /// A socket on a channel that is ready: one an `Accept` or a `Clone` answered with.
    pub fn from_channel(ch: Handle<Channel, Only>) -> Socket {
        Socket { ch, next: 1, pending: [None, None], spill: Vec::new(), kept: None, bell: None, addresses: None }
    }

    /// Its addresses, as its outcome or its `Accept` said them; `None` for a `Clone`'s.
    pub fn addresses(&self) -> Option<Addresses> {
        self.addresses
    }

    /// **The doorbell**: the receiving end of a channel another thread sends on when it wants
    /// this socket. A wait for a request the server may hold then ends at a ring, or when a reply
    /// for another held request is kept, [`Error::KEPT`], the request still held; a request
    /// answered at once is never cut short.
    pub fn set_bell(&mut self, bell: Handle<Channel, Only>) {
        self.bell = Some(bell);
    }

    /// Its channel, to wait on beside others.
    pub fn channel(&self) -> Ref<'_, Channel, Only> {
        self.ch.as_ref()
    }

    fn send(&mut self, op: u16, body: &[u8]) -> Result<u64, Error> {
        let id = self.next;
        self.next += 1;
        let mut msg = Msg::new();
        let n = encode(msg.payload_mut(), op, id, 0, body, 0).ok_or(Error::kernel(KError::TooLarge))?;
        msg.set_len(n).map_err(|e| Error::kernel(e.code()))?;
        self.ch.send(&msg, &mut Carried::new()).map_err(|e| Error::kernel(e.code()))?;
        Ok(id)
    }

    /// **The reply to `id`**: one to the request a deadline left held is kept for it, any other
    /// skipped. `ringable` with a bell set, a ring ends the wait once no reply waits, and so does a
    /// reply kept for another held request, so the thread that asked it can be told.
    fn answer(&mut self, op: u16, id: u64, deadline: Deadline, ringable: bool) -> Waited {
        let (mut rung, mut kept) = (false, false);
        loop {
            let mut msg = Msg::new();
            match self.ch.recv(&mut msg) {
                Ok(mut handles) => {
                    let Ok(m) = decode(msg.payload()) else { continue };
                    let waited = if m.is_error() {
                        let e = parse_error(m.body);
                        Waited::Refused(e.map_or(Error::kernel(KError::KernelError), |e| Error {
                            kerror: KError::from_i32(e.kerror),
                            code: e.server_code,
                        }))
                    } else {
                        Waited::Answered(m.body.to_vec(), handles.take(0))
                    };
                    if (m.op, m.request_id) == (op, id) {
                        return waited;
                    }
                    if let Some(p) = self.pending.iter_mut().flatten().find(|p| (p.op, p.id) == (m.op, m.request_id)) {
                        p.reply = Some(waited);
                        kept |= ringable && self.bell.is_some();
                    }
                    continue;
                }
                Err(e) if e.code() == KError::PeerClosed => return Waited::Refused(Error::kernel(KError::PeerClosed)),
                Err(_) => {}
            }
            if kept {
                return Waited::Kept;
            }
            if rung {
                return Waited::Rung;
            }
            let bell = self.bell.as_ref().filter(|_| ringable);
            let mut set = WaitSet::<2>::new();
            if let Err(e) = set.add(&self.ch).and_then(|_| bell.map_or(Ok(0), |b| set.add(b))) {
                return Waited::Refused(Error::kernel(e.code()));
            }
            match set.wait(deadline) {
                Ok(s) if s.is_empty() => return Waited::Late,
                Ok(s) => rung = s.iter().any(|(i, _)| i == 1) && self.drain_bell(),
                Err(e) => return Waited::Refused(Error::kernel(e.code())),
            }
        }
    }

    /// Take every ring; whether there was one. A bell whose other end has closed is let go.
    fn drain_bell(&mut self) -> bool {
        let Some(bell) = &self.bell else { return false };
        let mut rang = false;
        loop {
            match bell.recv(&mut Msg::new()) {
                Ok(_) => rang = true,
                Err(e) if e.code() == KError::PeerClosed => {
                    self.bell = None;
                    return rang;
                }
                Err(_) => return rang,
            }
        }
    }

    /// A request answered at once.
    fn call(&mut self, op: u16, body: &[u8]) -> Result<Reply, Error> {
        let id = self.send(op, body)?;
        self.answer(op, id, Deadline::NEVER, false).into_result()
    }

    /// **A request the server may hold**: the one a deadline left held is waited for again, not
    /// asked anew; another in its slot is waited out first, its reply dropped, but for a `Write`,
    /// whose other bytes are refused `OUTSTANDING`.
    fn held(&mut self, op: u16, body: &[u8], deadline: Deadline) -> Result<Reply, Error> {
        let at = slot(op);
        if let Some(p) = &self.pending[at]
            && !p.asks(op, body)
        {
            let (other, id, replied) = (p.op, p.id, p.reply.is_some());
            if other == OP_NET_WRITE {
                return Err(Error::OUTSTANDING);
            }
            if !replied {
                let waited = self.answer(other, id, deadline, true);
                if waited.held() {
                    return waited.into_result();
                }
            }
            self.pending[at] = None;
        }
        let (id, asked) = match self.pending[at].take() {
            Some(Pending { reply: Some(w), .. }) => return w.into_result(),
            Some(p) => (p.id, p.body),
            None => (self.send(op, body)?, body.to_vec()),
        };
        let waited = self.answer(op, id, deadline, true);
        if waited.held() {
            self.pending[at] = Some(Pending { op, id, body: asked, reply: None });
        }
        waited.into_result()
    }

    /// **Up to `buf`'s length of bytes**, by `deadline`; 0 at the peer's end.
    pub fn read(&mut self, buf: &mut [u8], deadline: Deadline) -> Result<usize, Error> {
        let n = self.peek(buf, deadline)?;
        self.spill.drain(..n);
        Ok(n)
    }

    /// **[`read`](Self::read), the bytes kept** for the next read.
    pub fn peek(&mut self, buf: &mut [u8], deadline: Deadline) -> Result<usize, Error> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.spill.is_empty() {
            let mut count = [0u8; 4];
            let _ = build_count(&mut count, buf.len().min(NET_BYTES_MAX) as u32);
            self.spill = self.held(OP_NET_READ, &count, deadline)?.0;
        }
        let n = self.spill.len().min(buf.len());
        buf[..n].copy_from_slice(&self.spill[..n]);
        Ok(n)
    }

    /// **Write what fits of `bytes`**, waiting while none does, until `deadline`; how many were
    /// taken. A write the deadline cut short stays held: **ask again with the same bytes**, as its
    /// count, when it comes, is of the bytes first asked, or [`withdraw`](Self::withdraw) it. No
    /// bytes are taken at once, and asked for nothing.
    pub fn write(&mut self, bytes: &[u8], deadline: Deadline) -> Result<usize, Error> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let (body, _) = self.held(OP_NET_WRITE, &bytes[..bytes.len().min(NET_BYTES_MAX)], deadline)?;
        parse_count(&body).map(|n| n as usize).ok_or(Error::kernel(KError::InvalidArgument))
    }

    /// Write all of `bytes`, however long it waits.
    pub fn write_all(&mut self, mut bytes: &[u8]) -> Result<(), Error> {
        while !bytes.is_empty() {
            let n = self.write(bytes, Deadline::NEVER)?;
            bytes = &bytes[n.min(bytes.len())..];
        }
        Ok(())
    }

    /// End the writing half: the peer reads its end.
    pub fn shutdown(&mut self) -> Result<(), Error> {
        self.call(OP_NET_SHUTDOWN, &[]).map(|_| ())
    }

    /// Its addresses and its state, a `NET_STATE_*`.
    pub fn info(&mut self) -> Result<(Addresses, u32), Error> {
        let (body, _) = self.call(OP_NET_INFO, &[])?;
        let (local, peer, state) = parse_info(&body).ok_or(Error::kernel(KError::InvalidArgument))?;
        Ok((Addresses { local, peer }, state))
    }

    /// Set an option, a `NET_OPT_*`.
    pub fn set_option(&mut self, option: u32, value: u32) -> Result<(), Error> {
        let mut body = [0u8; 8];
        let _ = build_option(&mut body, option, value);
        self.call(OP_NET_SET_OPTION, &body).map(|_| ())
    }

    /// A second socket on the same connection, listener or port.
    pub fn try_clone(&mut self) -> Result<Socket, Error> {
        match self.call(OP_NET_CLONE, &[])? {
            (_, Some(ch)) => Ok(Socket::from_channel(ch)),
            (_, None) => Err(Error::kernel(KError::InvalidArgument)),
        }
    }

    /// A listener's next connection, by `deadline`.
    pub fn accept(&mut self, deadline: Deadline) -> Result<(Socket, Addresses), Error> {
        let (body, ch) = self.held(OP_NET_ACCEPT, &[], deadline)?;
        let (local, peer) = parse_addresses(&body).ok_or(Error::kernel(KError::InvalidArgument))?;
        let ch = ch.ok_or(Error::kernel(KError::InvalidArgument))?;
        let mut accepted = Socket::from_channel(ch);
        accepted.addresses = Some(Addresses { local, peer });
        Ok((accepted, Addresses { local, peer }))
    }

    /// **A datagram to `to`**, held while it does not fit the interface's buffer, until `deadline`.
    /// One the deadline cut short stays held, as a write does.
    pub fn send_to(&mut self, to: NetEndpoint, bytes: &[u8], deadline: Deadline) -> Result<(), Error> {
        let mut body = [0u8; RS_MAX_BODY];
        let n = build_datagram(&mut body, to, bytes).ok_or(Error::kernel(KError::TooLarge))?;
        self.held(OP_NET_SEND_TO, &body[..n], deadline).map(|_| ())
    }

    /// The next datagram into `buf`, by `deadline`: its length, cut to `buf`'s, and its sender. One
    /// whose reply does not read is taken and refused, not kept.
    pub fn recv_from(&mut self, buf: &mut [u8], deadline: Deadline) -> Result<(usize, NetEndpoint), Error> {
        let got = self.peek_from(buf, deadline)?;
        self.kept = None;
        Ok(got)
    }

    /// **[`recv_from`](Self::recv_from), the datagram kept** for the next.
    pub fn peek_from(&mut self, buf: &mut [u8], deadline: Deadline) -> Result<(usize, NetEndpoint), Error> {
        if self.kept.is_none() {
            self.kept = Some(self.held(OP_NET_RECV_FROM, &[], deadline)?.0);
        }
        let body = self.kept.as_deref().unwrap_or_default();
        let Some((from, bytes)) = parse_datagram(body) else {
            self.kept = None;
            return Err(Error::kernel(KError::InvalidArgument));
        };
        let n = bytes.len().min(buf.len());
        buf[..n].copy_from_slice(&bytes[..n]);
        Ok((n, from))
    }

    /// A datagram to the default peer, as [`send_to`](Self::send_to).
    pub fn send_datagram(&mut self, bytes: &[u8], deadline: Deadline) -> Result<(), Error> {
        self.held(OP_NET_SEND, bytes, deadline).map(|_| ())
    }

    /// **Withdraw the write, datagram or echo a deadline left held**: `Ok(None)` when the server
    /// dropped it, nothing of it done; `Ok(Some(reply))` when the server had answered it first,
    /// the reply's body; `Ok(None)` too when none is held. A write that is to end with an error
    /// rather than be asked again ends here, so the error means nothing was sent.
    pub fn withdraw(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let Some(held) = self.pending[1].as_ref() else { return Ok(None) };
        let (op, id, answered) = (held.op, held.id, held.reply.is_some());
        if !answered {
            let mut body = [0u8; 8];
            let _ = build_cancel(&mut body, id);
            match self.call(OP_NET_CANCEL, &body) {
                Ok(_) => {
                    self.pending[1] = None;
                    return Ok(None);
                }
                Err(e) if e.kerror == KError::NotFound && e.code == 0 => {}
                Err(e) => return Err(e),
            }
        }
        match self.pending[1].take().and_then(|p| p.reply) {
            Some(reply) => reply.into_result().map(|r| Some(r.0)),
            None => self.answer(op, id, Deadline::NEVER, false).into_result().map(|r| Some(r.0)),
        }
    }

    /// The next datagram from the default peer into `buf`, by `deadline`, cut to `buf`'s length.
    pub fn recv_datagram(&mut self, buf: &mut [u8], deadline: Deadline) -> Result<usize, Error> {
        let (body, _) = self.held(OP_NET_RECV, &[], deadline)?;
        let n = body.len().min(buf.len());
        buf[..n].copy_from_slice(&body[..n]);
        Ok(n)
    }

    /// An echo of `payload` numbered `seq`; its round trip in nanoseconds.
    pub fn echo(&mut self, seq: u16, payload: &[u8], deadline: Deadline) -> Result<u64, Error> {
        let mut body = [0u8; RS_MAX_BODY];
        let n = build_echo(&mut body, seq, payload).ok_or(Error::kernel(KError::TooLarge))?;
        let (reply, _) = self.held(OP_NET_ECHO, &body[..n], deadline)?;
        parse_round_trip(&reply).ok_or(Error::kernel(KError::InvalidArgument))
    }
}
