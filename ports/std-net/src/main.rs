//! **`std::net`**, through `netstack`: a name looked up, a connection to the host's echo server, a
//! port nothing listens on, a listener over loopback, two threads on one stream, a clone, UDP over
//! loopback, what is not supported, and a hundred connections at once. Each line printed is matched
//! by boot-probe, and each check that fails panics.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

/// The host's echo server, which QEMU's network calls `10.0.2.2`.
const ECHO: &str = "10.0.2.2:47007";
/// A host port nothing listens on.
const CLOSED: &str = "10.0.2.2:47009";

fn main() {
    if std::env::args().nth(1).as_deref() == Some("no-stack") {
        return no_stack();
    }
    looks_up();
    echoes();
    let refused = TcpStream::connect(CLOSED).map(|_| ()).map_err(|e| e.kind());
    assert_eq!(refused, Err(ErrorKind::ConnectionRefused));
    println!("a port nothing listens on: connection refused");
    let (ours, theirs) = loopback();
    two_threads(ours, theirs);
    datagrams();
    let (ours, _theirs) = loopback();
    ours.set_nodelay(true).expect("nodelay set");
    assert!(ours.nodelay().expect("nodelay read"));
    let v6 = TcpStream::connect("[::1]:80").map(|_| ()).map_err(|e| e.kind());
    assert_eq!(v6, Err(ErrorKind::Unsupported));
    println!("nodelay set and read back; IPv6 unsupported");
    cut_writes();
    cut_datagrams();
    turns_and_the_rest();
    bulk();
    a_hundred_at_once();
}

/// **A hundred connections to the echo server at once**, each its own 4 KiB there and back: more
/// sockets than netstack's wait once held, and more opens than the kernel holds for it at once.
fn a_hundred_at_once() {
    const N: usize = 100;
    let start = Arc::new(Barrier::new(N));
    let threads: Vec<_> = (0..N)
        .map(|i| {
            let start = start.clone();
            thread::spawn(move || {
                let mine: Vec<u8> = (0..4096).map(|j| (i * 31 + j / 7) as u8).collect();
                start.wait();
                let mut s = TcpStream::connect(ECHO).unwrap_or_else(|e| panic!("connection {i}: {e}"));
                s.set_read_timeout(Some(Duration::from_secs(30))).expect("a read timeout");
                s.write_all(&mine).expect("its bytes sent");
                let mut back = vec![0u8; mine.len()];
                s.read_exact(&mut back).unwrap_or_else(|e| panic!("connection {i}'s bytes back: {e}"));
                assert!(back == mine, "connection {i}: its own bytes");
            })
        })
        .collect();
    for t in threads {
        t.join().expect("a connection's thread");
    }
    println!("a hundred connections to the echo server at once, each its own bytes back");
}

/// The bytes the peer of `ours` reads to its end, read on a thread while `write` runs.
fn read_all_while(ours: TcpStream, theirs: TcpStream, write: impl FnOnce(&TcpStream) -> Vec<u8>) -> (Vec<u8>, Vec<u8>) {
    let reader = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        let mut got = Vec::new();
        (&theirs).read_to_end(&mut got).expect("read to the end");
        got
    });
    let sent = write(&ours);
    ours.shutdown(Shutdown::Write).expect("shut down");
    (sent, reader.join().expect("the reader"))
}

/// **A write cut short sends nothing**: one that ends `WouldBlock` or `TimedOut` is withdrawn, so
/// the peer reads exactly the bytes each write said it took.
fn cut_writes() {
    let (ours, theirs) = loopback_quiet();
    ours.set_nonblocking(true).expect("nonblocking");
    let (sent, got) = read_all_while(ours, theirs, |s| {
        let (mut sent, mut blocked) = (Vec::new(), 0);
        for k in 0..200u32 {
            let block = [k as u8; 512];
            match (&*s).write(&block) {
                Ok(n) => sent.extend_from_slice(&block[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => blocked += 1,
                Err(e) => panic!("{e}"),
            }
        }
        assert!(blocked > 0, "a nonblocking write was refused while the peer did not read");
        assert!(sent.len() >= 32 * 1024, "and others taken: {}", sent.len());
        sent
    });
    assert_eq!(got, sent, "what was said sent, and only that");
    let (ours, theirs) = loopback_quiet();
    ours.set_write_timeout(Some(Duration::from_millis(50))).expect("timeout set");
    let (sent, got) = read_all_while(ours, theirs, |s| {
        let (mut sent, mut timed_out) = (Vec::new(), false);
        let block = vec![7u8; 4096];
        while !timed_out {
            match (&*s).write(&block) {
                Ok(n) => sent.extend_from_slice(&block[..n]),
                Err(e) if e.kind() == ErrorKind::TimedOut => timed_out = true,
                Err(e) => panic!("{e}"),
            }
        }
        sent
    });
    assert_eq!(got.len(), sent.len(), "a timed-out write sent nothing");
    println!("writes cut short: nonblocking and timed out, each sent only what it said it took");
}

/// **A datagram that cannot leave** ends `WouldBlock` or `TimedOut`, not a wait for good.
fn cut_datagrams() {
    let s = UdpSocket::bind("0.0.0.0:0").expect("bound");
    let silent: SocketAddr = "10.0.2.77:9".parse().unwrap();
    s.set_nonblocking(true).expect("nonblocking");
    let refused =
        (0..64).map(|_| s.send_to(&[1u8; 1400], silent)).any(|r| r.map_err(|e| e.kind()) == Err(ErrorKind::WouldBlock));
    assert!(refused, "a full buffer refuses a nonblocking send");
    s.set_nonblocking(false).expect("blocking");
    s.set_write_timeout(Some(Duration::from_millis(100))).expect("timeout set");
    assert_eq!(s.send_to(&[1u8; 1400], silent).map_err(|e| e.kind()), Err(ErrorKind::TimedOut));
    println!("datagrams that cannot leave: refused nonblocking, and timed out");
}

/// A loopback pair, no line exchanged.
fn loopback_quiet() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let at = listener.local_addr().unwrap();
    let dialer = thread::spawn(move || TcpStream::connect(at).expect("connected"));
    let (theirs, _) = listener.accept().expect("accepted");
    (dialer.join().expect("the dialer"), theirs)
}

/// **A second acceptor waits its turn**, or not at all when nonblocking; and the rest of the API.
fn turns_and_the_rest() {
    let listener = Arc::new(TcpListener::bind("127.0.0.1:0").expect("bound"));
    let at = listener.local_addr().unwrap();
    let first = {
        let listener = Arc::clone(&listener);
        thread::spawn(move || listener.accept().map(|(s, _)| s))
    };
    thread::sleep(Duration::from_millis(200));
    listener.set_nonblocking(true).expect("nonblocking");
    assert_eq!(listener.accept().map(|_| ()).map_err(|e| e.kind()), Err(ErrorKind::WouldBlock), "the turn taken");
    listener.set_nonblocking(false).expect("blocking");
    let dialed = TcpStream::connect(("localhost", at.port())).expect("localhost, connected");
    let theirs = first.join().expect("the first acceptor").expect("accepted");
    let clone = listener.try_clone().expect("the listener cloned");
    assert_eq!(clone.local_addr().unwrap(), at);
    let resolved: Vec<SocketAddr> = ("localhost", 80).to_socket_addrs().expect("localhost").collect();
    assert_eq!(resolved, [SocketAddr::from((Ipv4Addr::LOCALHOST, 80))]);
    (&theirs).write_all(b"peeked\n").expect("written");
    let mut buf = [0u8; 7];
    assert_eq!(dialed.peek(&mut buf).expect("peeked"), 7);
    read_back(&dialed, b"peeked\n");
    dialed.shutdown(Shutdown::Read).expect("read half shut");
    assert_eq!((&dialed).read(&mut buf).expect("read"), 0, "a read past a read shutdown");
    let timed = TcpStream::connect_timeout(&"10.0.2.2:47009".parse().unwrap(), Duration::from_secs(5));
    assert_eq!(timed.map(|_| ()).map_err(|e| e.kind()), Err(ErrorKind::ConnectionRefused));
    let taken = TcpListener::bind(at).map(|_| ()).map_err(|e| e.kind());
    assert_eq!(taken, Err(ErrorKind::AddrInUse));
    let u = UdpSocket::bind("127.0.0.1:0").expect("bound");
    u.set_read_timeout(Some(Duration::from_millis(50))).expect("timeout");
    assert_eq!(u.recv_from(&mut buf).map(|_| ()).map_err(|e| e.kind()), Err(ErrorKind::TimedOut));
    u.set_nonblocking(true).expect("nonblocking");
    assert_eq!(u.recv_from(&mut buf).map(|_| ()).map_err(|e| e.kind()), Err(ErrorKind::WouldBlock));
    println!(
        "a second acceptor's turn, localhost, peek, a read shutdown, connect_timeout, an address in use, and UDP's timeouts"
    );
}

/// **256 KiB over loopback**, written on one thread and read on another.
fn bulk() {
    let (ours, theirs) = loopback_quiet();
    let sent: Vec<u8> = (0..256 * 1024).map(|i| (i % 251) as u8).collect();
    let copy = sent.clone();
    let writer = thread::spawn(move || {
        (&ours).write_all(&copy).expect("written");
        ours.shutdown(Shutdown::Write).expect("shut down");
    });
    let mut got = Vec::new();
    (&theirs).read_to_end(&mut got).expect("read");
    writer.join().expect("the writer");
    assert!(got == sent, "256 KiB whole");
    println!("256 KiB over loopback, whole");
}

/// **In a namespace with no stack**, each socket says there is none, and asks for no grant.
fn no_stack() {
    let none = Err(ErrorKind::NotFound);
    assert_eq!(TcpListener::bind("127.0.0.1:0").map(|_| ()).map_err(|e| e.kind()), none, "a listener");
    assert_eq!(UdpSocket::bind("0.0.0.0:0").map(|_| ()).map_err(|e| e.kind()), none, "a datagram socket");
    assert_eq!(TcpStream::connect(ECHO).map(|_| ()).map_err(|e| e.kind()), none, "a dial");
    println!("no stack in the namespace: a listener, a datagram socket and a dial each say so");
}

/// The gate's names, through the server the test image's `network.toml` names.
fn looks_up() {
    let found: Vec<SocketAddr> = ("gate.nitrox.test", 80).to_socket_addrs().expect("looked up").collect();
    assert_eq!(found, [SocketAddr::from((Ipv4Addr::new(10, 0, 2, 99), 80))]);
    let none = ("none.nitrox.test", 80).to_socket_addrs().map(|_| ()).map_err(|e| e.kind());
    assert_eq!(none, Err(ErrorKind::NotFound));
    println!("gate.nitrox.test is 10.0.2.99, and none.nitrox.test is not found");
}

/// `want` read from `s`, whole.
fn read_back(mut s: &TcpStream, want: &[u8]) {
    let mut got = vec![0u8; want.len()];
    s.read_exact(&mut got).expect("read back");
    assert_eq!(got, want);
}

/// A line to the echo server and back; a read with nothing due timed out, and one that would block;
/// and the server's end after ours.
fn echoes() {
    let mut s = TcpStream::connect(ECHO).expect("connected");
    assert_eq!(s.peer_addr().expect("peer"), ECHO.parse::<SocketAddr>().unwrap());
    s.write_all(b"over std\n").expect("written");
    read_back(&s, b"over std\n");
    s.set_read_timeout(Some(Duration::from_millis(100))).expect("timeout set");
    assert_eq!(s.read(&mut [0u8; 8]).map_err(|e| e.kind()), Err(ErrorKind::TimedOut));
    s.set_nonblocking(true).expect("nonblocking");
    assert_eq!(s.read(&mut [0u8; 8]).map_err(|e| e.kind()), Err(ErrorKind::WouldBlock));
    s.set_nonblocking(false).expect("blocking");
    s.set_read_timeout(None).expect("no timeout");
    s.write_all(b"the end\n").expect("written");
    s.shutdown(Shutdown::Write).expect("shut down");
    let mut rest = Vec::new();
    s.read_to_end(&mut rest).expect("read to the end");
    assert_eq!(rest, b"the end\n");
    println!(
        "the echo server: a line there and back, a read timed out and one that would block, and its end after ours"
    );
}

/// A listener on `127.0.0.1`, at a port it is given, connected to from a thread; a line each way,
/// and each end's addresses.
fn loopback() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let at = listener.local_addr().expect("its address");
    assert!(at.ip() == Ipv4Addr::LOCALHOST && at.port() != 0, "{at}");
    let dialer = thread::spawn(move || {
        let s = TcpStream::connect(at).expect("connected over loopback");
        (&s).write_all(b"ping\n").expect("written");
        read_back(&s, b"pong\n");
        s
    });
    let (theirs, from) = listener.accept().expect("accepted");
    read_back(&theirs, b"ping\n");
    (&theirs).write_all(b"pong\n").expect("written");
    let ours = dialer.join().expect("the dialer");
    assert_eq!((ours.peer_addr().unwrap(), theirs.local_addr().unwrap()), (at, at));
    assert_eq!(from, ours.local_addr().unwrap());
    println!("over loopback: a listener at a port it was given, a line each way, and each end's addresses");
    (ours, theirs)
}

/// **One stream, two threads**: one reads with no timeout while the other writes twice what the
/// peer waits for before it answers that read, the second only once the first's count, which the
/// reading thread keeps, is told to it. And a clone reads what the peer writes.
fn two_threads(ours: TcpStream, theirs: TcpStream) {
    let ours = Arc::new(ours);
    let reader = {
        let ours = Arc::clone(&ours);
        thread::spawn(move || {
            let mut got = [0u8; 5];
            (&*ours).read_exact(&mut got).expect("read while another writes");
            got
        })
    };
    let peer = thread::spawn(move || {
        read_back(&theirs, b"go\non\n");
        (&theirs).write_all(b"done\n").expect("answered");
        theirs
    });
    thread::sleep(Duration::from_millis(200));
    (&*ours).write_all(b"go\n").expect("written while another reads");
    (&*ours).write_all(b"on\n").expect("written again, its first count told to it");
    assert_eq!(&reader.join().expect("the reader"), b"done\n");
    let theirs = peer.join().expect("the peer");
    println!("two threads on one stream: a read waiting with no timeout, and a write the peer waits for");
    let clone = ours.try_clone().expect("cloned");
    (&theirs).write_all(b"to the clone\n").expect("written");
    read_back(&clone, b"to the clone\n");
    println!("a stream's clone reads what its peer writes");
}

/// UDP over loopback: sent, peeked, received with its sender; and a connected socket hearing its
/// peer alone.
fn datagrams() {
    let bind = || UdpSocket::bind("127.0.0.1:0").expect("bound");
    let (one, two, stray) = (bind(), bind(), bind());
    let to = two.local_addr().unwrap();
    one.send_to(b"dgram", to).expect("sent");
    let mut buf = [0u8; 16];
    assert_eq!(two.peek_from(&mut buf).expect("peeked"), (5, one.local_addr().unwrap()));
    assert_eq!(two.recv_from(&mut buf).expect("received"), (5, one.local_addr().unwrap()));
    assert_eq!(&buf[..5], b"dgram");
    two.connect(one.local_addr().unwrap()).expect("connected");
    stray.send_to(b"stray", to).expect("sent");
    one.send_to(b"wanted", to).expect("sent");
    assert_eq!(two.recv(&mut buf).expect("received"), 6);
    assert_eq!(&buf[..6], b"wanted", "the stray dropped");
    println!("UDP over loopback: sent, peeked, received from its sender, and a connected socket's stray dropped");
}
