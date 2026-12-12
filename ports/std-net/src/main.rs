//! **`std::net`**, through `netstack`: a name looked up, a connection to the host's echo server, a
//! port nothing listens on, a listener over loopback, two threads on one stream, a clone, UDP over
//! loopback, and what is not supported. Each line printed is matched by boot-probe, and each check
//! that fails panics.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// The host's echo server, which QEMU's network calls `10.0.2.2`.
const ECHO: &str = "10.0.2.2:47007";
/// A host port nothing listens on.
const CLOSED: &str = "10.0.2.2:47009";

fn main() {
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
