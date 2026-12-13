//! **What `test-qemu` serves boot-probe's sockets on the host** (`bootprobe/sockets.rs`), through
//! the first NIC's network, which calls the host's loopback `10.0.2.2`: an echo server, a DNS
//! server, a port nothing listens on, and a connection to the guest's listener when boot-probe asks
//! for one.
//!
//! The ports are fixed: no two gates run at once, and CI runs each group on a machine of its own.

use crate::*;
use std::io::Read as _;
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

const ECHO_PORT: u16 = 47_007;
/// The DNS server's, over UDP and TCP.
pub(crate) const DNS_PORT: u16 = 47_053;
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
        let taken = |e: std::io::Error| format!("test-qemu's DNS server cannot take 127.0.0.1:{DNS_PORT}: {e}");
        let dns_udp = UdpSocket::bind(("127.0.0.1", DNS_PORT)).map_err(taken)?;
        let dns_tcp = TcpListener::bind(("127.0.0.1", DNS_PORT)).map_err(taken)?;
        dns_udp.set_read_timeout(Some(Duration::from_millis(50)))?;
        dns_tcp.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || serve_dns(dns_udp, dns_tcp, stopped));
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

/// **The gate's names**, the same over UDP and TCP but one: `gate.nitrox.test` is `10.0.2.99`;
/// `alias.nitrox.test` an alias of it; `many.nitrox.test` three addresses, too many for UDP, so its
/// answer there is cut short and asked again over TCP; `https.nitrox.test` the host, where the TLS
/// servers are (`tls_peers.rs`); any other, no such name.
fn dns_answer(query: &[u8], over_tcp: bool) -> Option<Vec<u8>> {
    let mut at = 12;
    let mut labels = Vec::new();
    while *query.get(at)? != 0 {
        let n = usize::from(query[at]);
        labels.push(String::from_utf8_lossy(query.get(at + 1..at + 1 + n)?).to_ascii_lowercase());
        at += 1 + n;
    }
    let question = query.get(12..at + 5)?;
    let name = labels.join(".");
    let a = |ip: [u8; 4]| [&[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4][..], &ip].concat();
    let (rcode, truncated, records): (u16, bool, Vec<Vec<u8>>) = match name.as_str() {
        "gate.nitrox.test" => (0, false, vec![a([10, 0, 2, 99])]),
        crate::tls_peers::NAME => (0, false, vec![a([10, 0, 2, 2])]),
        "alias.nitrox.test" => {
            let target = [&[4][..], b"gate", &[0xC0, 18]].concat();
            let cname = [&[0xC0, 12, 0, 5, 0, 1, 0, 0, 0, 60, 0, target.len() as u8][..], &target].concat();
            let owner = [&[4][..], b"gate", &[6], b"nitrox", &[4], b"test", &[0]].concat();
            let gate = [&owner[..], &[0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 10, 0, 2, 99]].concat();
            (0, false, vec![cname, gate])
        }
        "many.nitrox.test" if !over_tcp => (0, true, Vec::new()),
        "many.nitrox.test" => (0, false, vec![a([10, 0, 2, 7]), a([10, 0, 2, 8]), a([10, 0, 2, 9])]),
        _ => (3, false, Vec::new()),
    };
    let flags = 0x8180 | if truncated { 0x0200 } else { 0 } | rcode;
    let mut m = query[..2].to_vec();
    m.extend_from_slice(&flags.to_be_bytes());
    m.extend_from_slice(&[0, 1, 0, records.len() as u8, 0, 0, 0, 0]);
    m.extend_from_slice(question);
    records.iter().for_each(|r| m.extend_from_slice(r));
    Some(m)
}

fn serve_dns(udp: UdpSocket, tcp: TcpListener, stop: Arc<AtomicBool>) {
    let mut buf = [0u8; 512];
    while !stop.load(Ordering::Relaxed) {
        if let Ok((n, from)) = udp.recv_from(&mut buf)
            && let Some(answer) = dns_answer(&buf[..n], false)
        {
            let _ = udp.send_to(&answer, from);
        }
        if let Ok((mut conn, _)) = tcp.accept() {
            std::thread::spawn(move || {
                let _ = conn.set_nonblocking(false);
                let _ = conn.set_read_timeout(Some(Duration::from_secs(10)));
                let mut len = [0u8; 2];
                let mut query = vec![0u8; 512];
                if conn.read_exact(&mut len).is_err() || usize::from(u16::from_be_bytes(len)) > query.len() {
                    return;
                }
                query.truncate(usize::from(u16::from_be_bytes(len)));
                if conn.read_exact(&mut query).is_ok()
                    && let Some(answer) = dns_answer(&query, true)
                {
                    let _ = conn.write_all(&[&(answer.len() as u16).to_be_bytes()[..], &answer].concat());
                }
            });
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn query(name: &str) -> Vec<u8> {
        let mut q = vec![0xAB, 0xCD, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in name.split('.') {
            q.push(l.len() as u8);
            q.extend_from_slice(l.as_bytes());
        }
        q.extend_from_slice(&[0, 0, 1, 0, 1]);
        q
    }

    /// `(flags, answers)` of the answer to `name`.
    fn said(name: &str, over_tcp: bool) -> (u16, u8) {
        let a = dns_answer(&query(name), over_tcp).unwrap();
        assert_eq!(&a[..2], &[0xAB, 0xCD]);
        (u16::from_be_bytes([a[2], a[3]]), a[7])
    }

    #[test]
    fn the_gates_names_answer_as_the_guest_checks() {
        assert_eq!(said("gate.nitrox.test", false), (0x8180, 1));
        assert_eq!(said("GATE.nitrox.test", false), (0x8180, 1), "case is not a name's");
        assert_eq!(said("alias.nitrox.test", false), (0x8180, 2));
        assert_eq!(said("many.nitrox.test", false), (0x8380, 0), "cut short over UDP");
        assert_eq!(said("many.nitrox.test", true), (0x8180, 3));
        assert_eq!(said("https.nitrox.test", false), (0x8180, 1));
        let answer = dns_answer(&query("https.nitrox.test"), false).unwrap();
        assert!(answer.ends_with(&[10, 0, 2, 2]), "the host");
        assert_eq!(said("none.nitrox.test", false), (0x8183, 0), "no such name");
        assert_eq!(dns_answer(&query("gate.nitrox.test")[..20], false), None, "a query cut short");
    }
}
