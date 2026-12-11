//! **What `test-qemu` serves boot-probe's sockets on the host** (`bootprobe/sockets.rs`), through
//! the first NIC's network, which calls the host's loopback `10.0.2.2`: an echo server, a port
//! nothing listens on, and a connection to the guest's listener when boot-probe asks for one.
//!
//! The ports are fixed: no two gates run at once, and CI runs each group on a machine of its own.

use crate::*;
use std::io::Read as _;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

const ECHO_PORT: u16 = 47_007;
const CLOSED_PORT: u16 = 47_009;
/// The host's port QEMU forwards to the guest's [`GUEST_LISTEN`].
const FORWARD_PORT: u16 = 47_080;
const GUEST_LISTEN: u16 = 8080;
/// boot-probe's line asking to be connected to, and what crosses each way (`bootprobe/sockets.rs`).
const CONNECT_ASK: &str = "boot-probe: net: listening on 8080; connect";
const FROM_HOST: &[u8] = b"from the host\n";
const FROM_GUEST: &[u8] = b"from the guest\n";

/// The `hostfwd` the first NIC's network takes.
pub(crate) fn forward() -> String {
    format!("hostfwd=tcp:127.0.0.1:{FORWARD_PORT}-:{GUEST_LISTEN}")
}

/// The echo server, running until this drops, and the connection boot-probe asked for.
pub(crate) struct Peers {
    stop: Arc<AtomicBool>,
    connect: Option<JoinHandle<Result<(), String>>>,
}

impl Peers {
    /// **Serve**: refused if the echo server's port is taken or something listens on the closed
    /// one, each said.
    pub(crate) fn start() -> R<Peers> {
        if TcpStream::connect_timeout(&([127, 0, 0, 1], CLOSED_PORT).into(), Duration::from_secs(1)).is_ok() {
            return Err(format!("something listens on 127.0.0.1:{CLOSED_PORT}, which test-qemu needs refused").into());
        }
        let echo = TcpListener::bind(("127.0.0.1", ECHO_PORT))
            .map_err(|e| format!("test-qemu's echo server cannot take 127.0.0.1:{ECHO_PORT}: {e}"))?;
        echo.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                match echo.accept() {
                    Ok((conn, _)) => {
                        std::thread::spawn(move || echo_back(conn));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        });
        Ok(Peers { stop, connect: None })
    }

    /// Connect to the guest's listener once boot-probe has asked, in a whole line.
    pub(crate) fn step(&mut self, transcript: &[u8]) {
        let text = String::from_utf8_lossy(transcript);
        let whole = &text[..text.rfind('\n').map_or(0, |at| at + 1)];
        let asked = whole.lines().any(|l| l.trim_end().ends_with(CONNECT_ASK));
        if asked && self.connect.is_none() {
            self.connect = Some(std::thread::spawn(connect_to_guest));
        }
    }
}

impl Drop for Peers {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn echo_back(mut conn: TcpStream) {
    let _ = conn.set_nonblocking(false);
    let _ = conn.set_read_timeout(Some(Duration::from_secs(60)));
    let mut buf = [0u8; 16_384];
    while let Ok(n) = conn.read(&mut buf) {
        if n == 0 || conn.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    let _ = conn.shutdown(Shutdown::Both);
}

/// [`FROM_HOST`] to the guest's listener, and [`FROM_GUEST`] read back to its end.
fn connect_to_guest() -> Result<(), String> {
    let addr = ([127, 0, 0, 1], FORWARD_PORT).into();
    let mut conn = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| format!("connect: {e}"))?;
    conn.set_read_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    conn.write_all(FROM_HOST).map_err(|e| format!("write: {e}"))?;
    let mut got = Vec::new();
    conn.read_to_end(&mut got).map_err(|e| format!("read: {e}"))?;
    if got != FROM_GUEST {
        return Err(format!("read {:?}, not {:?}", String::from_utf8_lossy(&got), String::from_utf8_lossy(FROM_GUEST)));
    }
    Ok(())
}

impl Peers {
    /// How the host's connection to the guest's listener went, for a failed run's report.
    pub(crate) fn report(&mut self) {
        match self.connect.take().map(JoinHandle::join) {
            None => println!("xtask: boot-probe never asked the host to connect to its listener"),
            Some(Ok(Ok(()))) => println!("xtask: the host's connection to the guest's listener crossed both ways"),
            Some(Ok(Err(why))) => println!("xtask: the host's connection to the guest's listener failed: {why}"),
            Some(Err(_)) => println!("xtask: the host's connection to the guest's listener panicked"),
        }
    }
}

/// **The host connected to the guest's listener when asked**, and both lines crossed.
pub(crate) fn check_peers(peers: &mut Peers) -> R<()> {
    let connect = peers.connect.take().ok_or("boot-probe never asked the host to connect to its listener")?;
    match connect.join() {
        Ok(Ok(())) => {
            println!("xtask: the host connected to the guest's listener and a line crossed each way ✓");
            Ok(())
        }
        Ok(Err(why)) => Err(format!("the host's connection to the guest's listener failed: {why}").into()),
        Err(_) => Err("the host's connection to the guest's listener panicked".into()),
    }
}
