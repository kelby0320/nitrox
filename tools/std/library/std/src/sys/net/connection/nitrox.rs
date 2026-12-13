//! **Sockets, by `netstack`** (`docs/spec/rsproto-net-ops.md`), through `libnet`: a socket is the
//! channel the stack answers a path with, under `/dev/net` where the program's namespace binds it,
//! else `/svc/net`. IPv4 alone: IPv6 is `Unsupported`.
//!
//! **A socket two threads share is handed between them on a doorbell.** One thread at a time waits
//! on its channel, the leader, and the others on a condition variable. A thread with a request to
//! ask rings: the leader's wait ends, its own request still held at the stack, the ringer asks
//! without waiting, and the leader waits again. A reply the leader keeps for another's request ends
//! its wait too, and it tells the others, as it does when it is done and after a request answered
//! at once, whose wait may keep one: **only those wake them**, as a follower that looks rings the
//! leader, and a leader telling at each ring would keep the two handing the socket to and fro. Two
//! readers take turns, as do two writers, so two requests of a kind never share the stack's one
//! slot for them.

use libkern::{KError, Rights};
use libnet::{Addresses, Error as NetError, NetEndpoint, Socket};
use libos::{Carried, Channel, Deadline, File, Handle, MapRead, Msg, Only, block_on};
use librsproto::net::{
    NET_ERR_ADDR_IN_USE, NET_ERR_MALFORMED, NET_ERR_OUTSTANDING, NET_ERR_REFUSED, NET_ERR_RESET, NET_ERR_SHUT_DOWN,
    NET_ERR_TOO_MANY, NET_ERR_UNREACHABLE, NET_OPT_NO_DELAY,
};

use crate::fmt;
use crate::io::{self, BorrowedCursor, IoSlice, IoSliceMut};
use crate::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, SocketAddrV4, ToSocketAddrs};
use crate::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use crate::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use crate::sys::pal::names::{error as kernel_error, root};
use crate::sys::unsupported;
use crate::time::{Duration, Instant};

const READING: usize = 0;
const WRITING: usize = 1;
/// **How long a nonblocking request waits for the stack's answer**, which comes a pass after it is
/// asked: a write that fits is then taken, not cut short and withdrawn every time.
const BRIEF: Duration = Duration::from_millis(5);

/// **The stack's endpoint in the program's namespace**, found once: a session's, else the root's.
fn base() -> io::Result<&'static str> {
    static BASE: OnceLock<&'static str> = OnceLock::new();
    if let Some(b) = BASE.get() {
        return Ok(b);
    }
    let ns = root()?;
    for b in ["/dev/net", "/svc/net"] {
        let table = format!("{b}/interfaces.tsm");
        if block_on(ns.lookup::<File, MapRead>(&table, Rights::MAP_READ | Rights::INSPECT)).is_ok() {
            return Ok(BASE.get_or_init(|| b));
        }
    }
    Err(io::const_error!(io::ErrorKind::NotFound, "no network stack in this program's namespace"))
}

/// **The socket at `path`**, its stack's refusal told by `refused`: a namespace with no stack is
/// its own error, not the stack's.
fn open(path: &str, deadline: Deadline, refused: fn(NetError) -> io::Error) -> io::Result<(Socket, Addresses)> {
    let full = format!("{}/{path}", base()?);
    Socket::open(root()?, &full, deadline).map_err(refused)
}

fn v4(addr: &SocketAddr) -> io::Result<SocketAddrV4> {
    match addr {
        SocketAddr::V4(a) => Ok(*a),
        SocketAddr::V6(_) => Err(io::const_error!(io::ErrorKind::Unsupported, "IPv6 is not supported")),
    }
}

fn ours(e: NetEndpoint) -> SocketAddr {
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::from(e.addr), e.port))
}

/// **A refusal by its server code**, else by its `KError`, as every other call's.
fn error(e: NetError) -> io::Error {
    use io::ErrorKind::*;
    match e.code {
        NET_ERR_REFUSED => io::const_error!(ConnectionRefused, "connection refused"),
        NET_ERR_RESET => io::const_error!(ConnectionReset, "connection reset"),
        NET_ERR_UNREACHABLE => io::const_error!(HostUnreachable, "no interface reaches the address"),
        NET_ERR_ADDR_IN_USE => io::const_error!(AddrInUse, "the port is in use"),
        NET_ERR_TOO_MANY => io::const_error!(ResourceBusy, "the network stack holds as many sockets as it can"),
        NET_ERR_SHUT_DOWN => io::const_error!(BrokenPipe, "the socket's writing half is shut down"),
        NET_ERR_OUTSTANDING => {
            io::const_error!(InvalidInput, "a write a timeout cut short is asked again only with its own bytes")
        }
        NET_ERR_MALFORMED => io::const_error!(InvalidInput, "a request the network stack could not read"),
        _ => io::Error::from_raw_os_error(e.kerror.as_i32()),
    }
}

/// A bind's refusal: an address no interface holds, and a listen a session's endpoint refuses.
fn bind_error(e: NetError) -> io::Error {
    match (e.kerror, e.code) {
        (_, NET_ERR_UNREACHABLE) => io::const_error!(io::ErrorKind::AddrNotAvailable, "no interface holds the address"),
        (KError::NotFound, 0) => {
            io::const_error!(io::ErrorKind::PermissionDenied, "listening needs the net-listen grant")
        }
        _ => error(e),
    }
}

fn timed_out() -> io::Error {
    io::const_error!(io::ErrorKind::TimedOut, "timed out")
}

fn would_block() -> io::Error {
    io::const_error!(io::ErrorKind::WouldBlock, "nothing yet")
}

/// A timeout to set: `std` refuses a zero one.
fn timeout(t: Option<Duration>) -> io::Result<Option<Duration>> {
    match t {
        Some(Duration::ZERO) => Err(io::const_error!(io::ErrorKind::InvalidInput, "a zero timeout")),
        t => Ok(t),
    }
}

/// When a wait of `t` from now ends.
fn until(t: Option<Duration>) -> Option<Instant> {
    t.and_then(|t| Instant::now().checked_add(t))
}

/// What is left of a wait until `at`: `None` for none at all, and `TimedOut` past it.
fn left(at: Option<Instant>) -> io::Result<Option<Duration>> {
    match at {
        None => Ok(None),
        Some(at) => at.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).map(Some).ok_or_else(timed_out),
    }
}

fn deadline(left: Option<Duration>) -> Deadline {
    let ns = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
    left.map_or(Deadline::NEVER, |d| Deadline::after(ns(d)).unwrap_or(Deadline::NEVER))
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a wait for a request ended: answered or refused, or cut short, by the deadline or by
/// nonblocking, with the request perhaps still held at the stack.
enum Ran<T> {
    Done(io::Result<T>),
    Cut(io::Error),
}

/// **One socket, and how its threads share it.**
struct Shared {
    socket: Mutex<Socket>,
    /// Rung by a thread that wants the socket while the leader waits on it.
    ring: Handle<Channel, Only>,
    /// Whether a thread leads, waiting on the channel, and a count of what the followers waiting on
    /// `changed` are told, so none misses one between looking and waiting.
    leading: Mutex<(bool, u64)>,
    changed: Condvar,
    /// Threads ringing for the socket, which a leader that was rung lets take it first.
    wanting: AtomicUsize,
    /// Whether a reader's turn and a writer's are taken, and the condition the next waits on.
    turns: Mutex<[bool; 2]>,
    turned: Condvar,
}

/// A direction's turn, given back as it drops.
struct Turn<'a> {
    shared: &'a Shared,
    turn: usize,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        lock(&self.shared.turns)[self.turn] = false;
        self.shared.turned.notify_all();
    }
}

impl Shared {
    fn new(mut socket: Socket) -> io::Result<Shared> {
        let (ring, bell) = Handle::<Channel, Only>::pair(1).map_err(kernel_error)?;
        socket.set_bell(bell);
        let (turns, turned) = (Mutex::new([false; 2]), Condvar::new());
        let (leading, changed, wanting) = (Mutex::new((false, 0)), Condvar::new(), AtomicUsize::new(0));
        Ok(Shared { socket: Mutex::new(socket), ring, leading, changed, wanting, turns, turned })
    }

    /// **The socket**, ringing for it if a leader waits on it.
    fn take(&self) -> MutexGuard<'_, Socket> {
        match self.socket.try_lock() {
            Ok(s) => return s,
            Err(TryLockError::Poisoned(p)) => return p.into_inner(),
            Err(TryLockError::WouldBlock) => {}
        }
        self.wanting.fetch_add(1, Ordering::SeqCst);
        let _ = self.ring.send(&Msg::new(), &mut Carried::new());
        let s = lock(&self.socket);
        self.wanting.fetch_sub(1, Ordering::SeqCst);
        s
    }

    /// **Tell the followers**: a reply kept for one, or the leader done.
    fn tell(&self) {
        lock(&self.leading).1 += 1;
        self.changed.notify_all();
    }

    /// What the followers have been told so far.
    fn told(&self) -> u64 {
        lock(&self.leading).1
    }

    /// **The direction's turn**, waited for until `at`, and not at all when `nonblocking`.
    fn turn(&self, turn: usize, at: Option<Instant>, nonblocking: bool) -> io::Result<Turn<'_>> {
        let mut taken = lock(&self.turns);
        while taken[turn] {
            if nonblocking {
                return Err(would_block());
            }
            taken = match left(at)? {
                None => self.turned.wait(taken).unwrap_or_else(PoisonError::into_inner),
                Some(d) => self.turned.wait_timeout(taken, d).unwrap_or_else(PoisonError::into_inner).0,
            };
        }
        taken[turn] = true;
        Ok(Turn { shared: self, turn })
    }

    /// **`ask` in the direction `turn`, until `at`**: asked without waiting, then waited for by the
    /// leader, or by a follower until the leader says something changed. `nonblocking`, waited for
    /// [`BRIEF`]ly, for the stack's answer and no more. **A wait cut short gives `cut` the socket**,
    /// to withdraw what it asked: what it returns is the answer, and `None` the cut's error, nothing
    /// of the request done.
    fn run<T>(
        &self,
        turn: usize,
        at: Option<Instant>,
        nonblocking: bool,
        mut ask: impl FnMut(&mut Socket, Deadline) -> Result<T, NetError>,
        cut: impl FnOnce(&mut Socket) -> Option<Result<T, NetError>>,
    ) -> io::Result<T> {
        let _turn = self.turn(turn, at, nonblocking)?;
        let (at, why): (_, fn() -> io::Error) =
            if nonblocking { (until(Some(BRIEF)), would_block) } else { (at, timed_out) };
        match self.wait(at, why, &mut ask) {
            Ran::Done(done) => done,
            Ran::Cut(why) => {
                let withdrawn = cut(&mut self.take());
                self.tell();
                withdrawn.map_or(Err(why), |done| done.map_err(error))
            }
        }
    }

    fn wait<T>(
        &self,
        at: Option<Instant>,
        why: fn() -> io::Error,
        ask: &mut dyn FnMut(&mut Socket, Deadline) -> Result<T, NetError>,
    ) -> Ran<T> {
        // Each ask is a statement of its own: the socket's guard, a temporary, lives to the end of
        // the statement, and a `match` on the ask would hold it through the arms.
        let look = |ask: &mut dyn FnMut(&mut Socket, Deadline) -> Result<T, NetError>| {
            let asked = ask(&mut *self.take(), Deadline::POLL);
            match asked {
                Err(e) if e == NetError::LATE || e == NetError::RUNG => None,
                Err(e) if e == NetError::KEPT => {
                    self.tell();
                    None
                }
                done => Some(done.map_err(error)),
            }
        };
        let mut seen = self.told();
        if let Some(done) = look(ask) {
            return Ran::Done(done);
        }
        loop {
            let Ok(wait) = left(at) else { return Ran::Cut(why()) };
            let mut state = lock(&self.leading);
            if !state.0 {
                state.0 = true;
                drop(state);
                return self.lead(at, why, ask);
            }
            if state.1 == seen {
                state = match wait {
                    None => self.changed.wait(state).unwrap_or_else(PoisonError::into_inner),
                    Some(d) => self.changed.wait_timeout(state, d).unwrap_or_else(PoisonError::into_inner).0,
                };
            }
            seen = state.1;
            drop(state);
            if let Some(done) = look(ask) {
                return Ran::Done(done);
            }
        }
    }

    /// **Wait on the channel for `ask`'s reply**, letting a ringer in each time the bell rings and
    /// waiting again, and telling the followers when a reply comes for one of theirs.
    fn lead<T>(
        &self,
        at: Option<Instant>,
        why: fn() -> io::Error,
        ask: &mut dyn FnMut(&mut Socket, Deadline) -> Result<T, NetError>,
    ) -> Ran<T> {
        let done = loop {
            let Ok(wait) = left(at) else { break Ran::Cut(why()) };
            let asked = ask(&mut *self.take(), deadline(wait));
            match asked {
                Err(e) if e == NetError::RUNG || e == NetError::KEPT => {
                    if e == NetError::KEPT {
                        self.tell();
                    }
                    while self.wanting.load(Ordering::SeqCst) > 0 {
                        crate::thread::yield_now();
                    }
                }
                Err(e) if e == NetError::LATE => break Ran::Cut(why()),
                done => break Ran::Done(done.map_err(error)),
            }
        };
        lock(&self.leading).0 = false;
        self.tell();
        done
    }

    /// **A request answered at once**: the socket taken, ringing for it if need be. Its wait may
    /// keep a follower's reply, so the followers are told.
    fn call<T>(&self, ask: impl FnOnce(&mut Socket) -> Result<T, NetError>) -> io::Result<T> {
        let done = ask(&mut self.take());
        self.tell();
        done.map_err(error)
    }
}

/// **A write or a datagram cut short, withdrawn**: `None` when nothing of it was sent, else what
/// `taken` makes of the answer the stack gave first.
fn withdraw<T>(s: &mut Socket, taken: impl FnOnce(&[u8]) -> Option<T>) -> Option<Result<T, NetError>> {
    let unread = NetError { kerror: KError::InvalidArgument, code: 0 };
    match s.withdraw() {
        Ok(None) => None,
        Ok(Some(reply)) => Some(taken(&reply).ok_or(unread)),
        Err(e) => Some(Err(e)),
    }
}

/// A read, an accept or a datagram received, cut short: its request stays held, and its answer,
/// when it comes, is the next one's.
fn keep<T>(_: &mut Socket) -> Option<Result<T, NetError>> {
    None
}

/// A socket's timeouts and modes, as `std` keeps them.
#[derive(Default)]
struct Modes {
    read: Mutex<Option<Duration>>,
    write: Mutex<Option<Duration>>,
    nonblocking: AtomicBool,
}

impl Modes {
    fn read_until(&self) -> Option<Instant> {
        until(*lock(&self.read))
    }

    fn write_until(&self) -> Option<Instant> {
        until(*lock(&self.write))
    }

    fn nonblocking(&self) -> bool {
        self.nonblocking.load(Ordering::Relaxed)
    }

    fn copy(&self) -> Modes {
        let read = Mutex::new(*lock(&self.read));
        let write = Mutex::new(*lock(&self.write));
        Modes { read, write, nonblocking: AtomicBool::new(self.nonblocking()) }
    }
}

pub struct TcpStream {
    inner: Shared,
    modes: Modes,
    addresses: Option<Addresses>,
    nodelay: AtomicBool,
    read_shut: AtomicBool,
}

impl TcpStream {
    fn of(socket: Socket, addresses: Option<Addresses>, modes: Modes) -> io::Result<TcpStream> {
        let (nodelay, read_shut) = (AtomicBool::new(false), AtomicBool::new(false));
        Ok(TcpStream { inner: Shared::new(socket)?, modes, addresses, nodelay, read_shut })
    }

    fn connect_by(addr: &SocketAddr, by: Deadline) -> io::Result<TcpStream> {
        let a = v4(addr)?;
        let (socket, addresses) = open(&format!("tcp/{}:{}", a.ip(), a.port()), by, error)?;
        TcpStream::of(socket, Some(addresses), Modes::default())
    }

    pub fn connect<A: ToSocketAddrs>(addr: A) -> io::Result<TcpStream> {
        super::each_addr(addr, |a| TcpStream::connect_by(a, Deadline::NEVER))
    }

    pub fn connect_timeout(addr: &SocketAddr, t: Duration) -> io::Result<TcpStream> {
        let t = timeout(Some(t))?;
        TcpStream::connect_by(addr, deadline(t))
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        *lock(&self.modes.read) = timeout(t)?;
        Ok(())
    }

    pub fn set_write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        *lock(&self.modes.write) = timeout(t)?;
        Ok(())
    }

    pub fn read_timeout(&self) -> io::Result<Option<Duration>> {
        Ok(*lock(&self.modes.read))
    }

    pub fn write_timeout(&self) -> io::Result<Option<Duration>> {
        Ok(*lock(&self.modes.write))
    }

    pub fn peek(&self, buf: &mut [u8]) -> io::Result<usize> {
        if self.read_shut.load(Ordering::Relaxed) {
            return Ok(0);
        }
        self.inner.run(READING, self.modes.read_until(), self.modes.nonblocking(), |s, d| s.peek(buf, d), keep)
    }

    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        if self.read_shut.load(Ordering::Relaxed) {
            return Ok(0);
        }
        self.inner.run(READING, self.modes.read_until(), self.modes.nonblocking(), |s, d| s.read(buf, d), keep)
    }

    pub fn read_buf(&self, cursor: BorrowedCursor<'_, u8>) -> io::Result<()> {
        crate::io::default_read_buf(|buf| self.read(buf), cursor)
    }

    pub fn read_vectored(&self, bufs: &mut [IoSliceMut<'_>]) -> io::Result<usize> {
        crate::io::default_read_vectored(|b| self.read(b), bufs)
    }

    pub fn is_read_vectored(&self) -> bool {
        false
    }

    pub fn write(&self, buf: &[u8]) -> io::Result<usize> {
        let taken = |s: &mut Socket| withdraw(s, |r| librsproto::net::parse_count(r).map(|n| n as usize));
        self.inner.run(WRITING, self.modes.write_until(), self.modes.nonblocking(), |s, d| s.write(buf, d), taken)
    }

    pub fn write_vectored(&self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        crate::io::default_write_vectored(|b| self.write(b), bufs)
    }

    pub fn is_write_vectored(&self) -> bool {
        false
    }

    fn addresses(&self) -> io::Result<Addresses> {
        match self.addresses {
            Some(a) => Ok(a),
            None => self.inner.call(|s| s.info()).map(|i| i.0),
        }
    }

    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.addresses().map(|a| ours(a.peer))
    }

    pub fn socket_addr(&self) -> io::Result<SocketAddr> {
        self.addresses().map(|a| ours(a.local))
    }

    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        if matches!(how, Shutdown::Read | Shutdown::Both) {
            self.read_shut.store(true, Ordering::Relaxed);
        }
        match how {
            Shutdown::Write | Shutdown::Both => self.inner.call(|s| s.shutdown()),
            Shutdown::Read => Ok(()),
        }
    }

    pub fn duplicate(&self) -> io::Result<TcpStream> {
        let socket = self.inner.call(|s| s.try_clone())?;
        let copy = TcpStream::of(socket, self.addresses, self.modes.copy())?;
        copy.nodelay.store(self.nodelay.load(Ordering::Relaxed), Ordering::Relaxed);
        copy.read_shut.store(self.read_shut.load(Ordering::Relaxed), Ordering::Relaxed);
        Ok(copy)
    }

    pub fn set_linger(&self, _: Option<Duration>) -> io::Result<()> {
        unsupported()
    }

    pub fn linger(&self) -> io::Result<Option<Duration>> {
        unsupported()
    }

    pub fn set_keepalive(&self, _: bool) -> io::Result<()> {
        unsupported()
    }

    pub fn keepalive(&self) -> io::Result<bool> {
        unsupported()
    }

    pub fn set_nodelay(&self, on: bool) -> io::Result<()> {
        self.inner.call(|s| s.set_option(NET_OPT_NO_DELAY, u32::from(on)))?;
        self.nodelay.store(on, Ordering::Relaxed);
        Ok(())
    }

    pub fn nodelay(&self) -> io::Result<bool> {
        Ok(self.nodelay.load(Ordering::Relaxed))
    }

    pub fn set_ttl(&self, _: u32) -> io::Result<()> {
        unsupported()
    }

    pub fn ttl(&self) -> io::Result<u32> {
        unsupported()
    }

    pub fn take_error(&self) -> io::Result<Option<io::Error>> {
        Ok(None)
    }

    pub fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        self.modes.nonblocking.store(on, Ordering::Relaxed);
        Ok(())
    }
}

impl fmt::Debug for TcpStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut d = f.debug_struct("TcpStream");
        if let Some(a) = self.addresses {
            d.field("addr", &ours(a.local)).field("peer", &ours(a.peer));
        }
        d.finish_non_exhaustive()
    }
}

/// `tcp-listen/…` or `udp-bind/…`'s rest for `a`: its port alone on every interface, else its
/// address too.
fn bound(a: SocketAddrV4) -> String {
    if a.ip().is_unspecified() { format!("{}", a.port()) } else { format!("{}:{}", a.ip(), a.port()) }
}

pub struct TcpListener {
    inner: Shared,
    nonblocking: AtomicBool,
    local: SocketAddr,
}

impl TcpListener {
    pub fn bind<A: ToSocketAddrs>(addr: A) -> io::Result<TcpListener> {
        super::each_addr(addr, |a| {
            let (socket, addresses) = open(&format!("tcp-listen/{}", bound(v4(a)?)), Deadline::NEVER, bind_error)?;
            let local = ours(addresses.local);
            Ok(TcpListener { inner: Shared::new(socket)?, nonblocking: AtomicBool::new(false), local })
        })
    }

    pub fn socket_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local)
    }

    pub fn accept(&self) -> io::Result<(TcpStream, SocketAddr)> {
        let nonblocking = self.nonblocking.load(Ordering::Relaxed);
        let (socket, addresses) = self.inner.run(READING, None, nonblocking, |s, d| s.accept(d), keep)?;
        Ok((TcpStream::of(socket, Some(addresses), Modes::default())?, ours(addresses.peer)))
    }

    pub fn duplicate(&self) -> io::Result<TcpListener> {
        let socket = self.inner.call(|s| s.try_clone())?;
        let nonblocking = AtomicBool::new(self.nonblocking.load(Ordering::Relaxed));
        Ok(TcpListener { inner: Shared::new(socket)?, nonblocking, local: self.local })
    }

    pub fn set_ttl(&self, _: u32) -> io::Result<()> {
        unsupported()
    }

    pub fn ttl(&self) -> io::Result<u32> {
        unsupported()
    }

    pub fn set_only_v6(&self, _: bool) -> io::Result<()> {
        unsupported()
    }

    pub fn only_v6(&self) -> io::Result<bool> {
        unsupported()
    }

    pub fn take_error(&self) -> io::Result<Option<io::Error>> {
        Ok(None)
    }

    pub fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        self.nonblocking.store(on, Ordering::Relaxed);
        Ok(())
    }
}

impl fmt::Debug for TcpListener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TcpListener").field("addr", &self.local).finish_non_exhaustive()
    }
}

pub struct UdpSocket {
    inner: Shared,
    modes: Modes,
    local: SocketAddr,
    /// The peer `connect` named, which `std` keeps: `send` goes to it, and `recv` hears it alone.
    peer: Mutex<Option<SocketAddrV4>>,
}

impl UdpSocket {
    pub fn bind<A: ToSocketAddrs>(addr: A) -> io::Result<UdpSocket> {
        super::each_addr(addr, |a| {
            let a = v4(a)?;
            let path = if a.ip().is_unspecified() && a.port() == 0 {
                String::from("udp")
            } else {
                format!("udp-bind/{}", bound(a))
            };
            let (socket, addresses) = open(&path, Deadline::NEVER, bind_error)?;
            let local = ours(addresses.local);
            Ok(UdpSocket { inner: Shared::new(socket)?, modes: Modes::default(), local, peer: Mutex::new(None) })
        })
    }

    fn connected(&self) -> io::Result<SocketAddrV4> {
        (*lock(&self.peer)).ok_or(io::const_error!(io::ErrorKind::NotConnected, "no peer: connect first"))
    }

    pub fn peer_addr(&self) -> io::Result<SocketAddr> {
        self.connected().map(SocketAddr::V4)
    }

    pub fn socket_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local)
    }

    pub fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let (n, from) = self.inner.run(
            READING,
            self.modes.read_until(),
            self.modes.nonblocking(),
            |s, d| s.recv_from(buf, d),
            keep,
        )?;
        Ok((n, ours(from)))
    }

    pub fn peek_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let (n, from) = self.inner.run(
            READING,
            self.modes.read_until(),
            self.modes.nonblocking(),
            |s, d| s.peek_from(buf, d),
            keep,
        )?;
        Ok((n, ours(from)))
    }

    pub fn send_to(&self, buf: &[u8], addr: &SocketAddr) -> io::Result<usize> {
        let to = v4(addr)?;
        let to = NetEndpoint { addr: to.ip().octets(), port: to.port() };
        let (at, nonblocking) = (self.modes.write_until(), self.modes.nonblocking());
        let sent = |s: &mut Socket| withdraw(s, |_| Some(()));
        self.inner.run(WRITING, at, nonblocking, |s, d| s.send_to(to, buf, d), sent)?;
        Ok(buf.len())
    }

    pub fn duplicate(&self) -> io::Result<UdpSocket> {
        let socket = self.inner.call(|s| s.try_clone())?;
        let peer = Mutex::new(*lock(&self.peer));
        Ok(UdpSocket { inner: Shared::new(socket)?, modes: self.modes.copy(), local: self.local, peer })
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        *lock(&self.modes.read) = timeout(t)?;
        Ok(())
    }

    pub fn set_write_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        *lock(&self.modes.write) = timeout(t)?;
        Ok(())
    }

    pub fn read_timeout(&self) -> io::Result<Option<Duration>> {
        Ok(*lock(&self.modes.read))
    }

    pub fn write_timeout(&self) -> io::Result<Option<Duration>> {
        Ok(*lock(&self.modes.write))
    }

    pub fn set_broadcast(&self, on: bool) -> io::Result<()> {
        if on { unsupported() } else { Ok(()) }
    }

    pub fn broadcast(&self) -> io::Result<bool> {
        Ok(false)
    }

    pub fn set_multicast_loop_v4(&self, _: bool) -> io::Result<()> {
        unsupported()
    }

    pub fn multicast_loop_v4(&self) -> io::Result<bool> {
        unsupported()
    }

    pub fn set_multicast_ttl_v4(&self, _: u32) -> io::Result<()> {
        unsupported()
    }

    pub fn multicast_ttl_v4(&self) -> io::Result<u32> {
        unsupported()
    }

    pub fn set_multicast_loop_v6(&self, _: bool) -> io::Result<()> {
        unsupported()
    }

    pub fn multicast_loop_v6(&self) -> io::Result<bool> {
        unsupported()
    }

    pub fn join_multicast_v4(&self, _: &Ipv4Addr, _: &Ipv4Addr) -> io::Result<()> {
        unsupported()
    }

    pub fn join_multicast_v6(&self, _: &Ipv6Addr, _: u32) -> io::Result<()> {
        unsupported()
    }

    pub fn leave_multicast_v4(&self, _: &Ipv4Addr, _: &Ipv4Addr) -> io::Result<()> {
        unsupported()
    }

    pub fn leave_multicast_v6(&self, _: &Ipv6Addr, _: u32) -> io::Result<()> {
        unsupported()
    }

    pub fn set_ttl(&self, _: u32) -> io::Result<()> {
        unsupported()
    }

    pub fn ttl(&self) -> io::Result<u32> {
        unsupported()
    }

    pub fn take_error(&self) -> io::Result<Option<io::Error>> {
        Ok(None)
    }

    pub fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        self.modes.nonblocking.store(on, Ordering::Relaxed);
        Ok(())
    }

    /// **The next datagram from the peer**, any other's taken and dropped; `peek`, kept.
    fn from_peer(&self, buf: &mut [u8], peek: bool) -> io::Result<usize> {
        let peer = self.connected()?;
        let peer = NetEndpoint { addr: peer.ip().octets(), port: peer.port() };
        self.inner.run(
            READING,
            self.modes.read_until(),
            self.modes.nonblocking(),
            |s, d| {
                loop {
                    let (n, from) = s.peek_from(buf, d)?;
                    if from == peer {
                        if !peek {
                            s.recv_from(buf, d)?;
                        }
                        return Ok(n);
                    }
                    s.recv_from(&mut [], d)?;
                }
            },
            keep,
        )
    }

    pub fn recv(&self, buf: &mut [u8]) -> io::Result<usize> {
        self.from_peer(buf, false)
    }

    pub fn peek(&self, buf: &mut [u8]) -> io::Result<usize> {
        self.from_peer(buf, true)
    }

    pub fn send(&self, buf: &[u8]) -> io::Result<usize> {
        self.send_to(buf, &SocketAddr::V4(self.connected()?))
    }

    pub fn connect<A: ToSocketAddrs>(&self, addr: A) -> io::Result<()> {
        super::each_addr(addr, |a| {
            *lock(&self.peer) = Some(v4(a)?);
            Ok(())
        })
    }
}

impl fmt::Debug for UdpSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UdpSocket").field("addr", &self.local).finish_non_exhaustive()
    }
}

pub struct LookupHost(crate::vec::IntoIter<SocketAddr>);

impl Iterator for LookupHost {
    type Item = SocketAddr;

    fn next(&mut self) -> Option<SocketAddr> {
        self.0.next()
    }
}

/// **`host`'s addresses, with `port`**, as the stack resolves names: its servers in turn, and its
/// cache.
pub fn lookup_host(host: &str, port: u16) -> io::Result<LookupHost> {
    let found = libnet::lookup(root()?, base()?, host, None).map_err(|e| match e.kerror {
        KError::NotFound => io::const_error!(io::ErrorKind::NotFound, "no such name, or none with an address"),
        KError::IoError => io::const_error!(io::ErrorKind::Other, "the name server failed to answer"),
        _ => error(e),
    })?;
    let addrs: crate::vec::Vec<SocketAddr> =
        found.into_iter().map(|(addr, _)| ours(NetEndpoint { addr, port })).collect();
    Ok(LookupHost(addrs.into_iter()))
}
