//! **What `test-qemu` serves `fetch` on the host** (`bootprobe/https.rs`): three `openssl
//! s_server`s on the host's loopback, which the first NIC's network calls `10.0.2.2`, each serving
//! one page, and the certificates they present, made by the `openssl` command line.
//!
//! The servers are OpenSSL's, a TLS implementation other than the client's, so a fault the two
//! shared would not pass unseen.

use crate::*;
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The name the leaves are for, which the gate's DNS server answers with `10.0.2.2`.
pub(crate) const NAME: &str = "https.nitrox.test";

/// Each server: its port, the TLS versions it is held to, and the leaf it presents.
const SERVERS: [(u16, &[&str], &str); 3] =
    [(47_443, &["-tls1_3"], "leaf"), (47_444, &["-tls1_2"], "leaf"), (47_445, &[], "stranger-leaf")];

/// A port that takes a connection and never answers, for `fetch --timeout`.
pub(crate) const SILENT: u16 = 47_446;

/// What the test package carries as `tls/nitrox-test.pem`: the authority that signed `leaf`.
pub(crate) const AUTHORITY: &str = "authority.pem";

/// Written last into a set made whole; a set without it is made again.
const STAMP: &str = "made";

/// How near its end a certificate is made again.
const MONTH_S: &str = "2592000";

fn dir() -> PathBuf {
    build_cache().join("tls")
}

/// **The certificate set**, made if it is not whole: an authority and a leaf it signs for [`NAME`],
/// and a second authority no image trusts with a leaf of its own; and the page they serve.
pub(crate) fn certificates() -> R<PathBuf> {
    let dir = dir();
    if !whole(&dir)? {
        make(&dir)?;
        if !whole(&dir)? {
            return Err(format!("{}: a certificate set made but not whole", dir.display()).into());
        }
    }
    Ok(dir)
}

/// Whether the set at `dir` was made whole, each leaf verifies against its authority, and none is
/// within a month of its end.
fn whole(dir: &Path) -> R<bool> {
    if !dir.join(STAMP).is_file() {
        return Ok(false);
    }
    for (authority, leaf) in [("authority", "leaf"), ("stranger", "stranger-leaf")] {
        let ca = format!("{authority}.pem");
        if !openssl(dir, &["verify", "-CAfile", &ca, &format!("{leaf}.pem")])? {
            return Ok(false);
        }
    }
    for cert in ["authority", "leaf", "stranger", "stranger-leaf"] {
        if !openssl(dir, &["x509", "-noout", "-checkend", MONTH_S, "-in", &format!("{cert}.pem")])? {
            return Ok(false);
        }
    }
    Ok(fs::read(dir.join("www/page.txt")).is_ok_and(|p| p == page()))
}

/// Make the set beside `dir`, and rename it in once whole.
fn make(dir: &Path) -> R<()> {
    let new = dir.with_extension("new");
    let _ = fs::remove_dir_all(&new);
    fs::create_dir_all(new.join("www"))?;
    let ec = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes"];
    for (name, subject) in [("authority", "Nitrox test authority"), ("stranger", "An authority no image trusts")] {
        let mut args = vec!["req", "-x509"];
        args.extend(ec);
        let (key, pem, subj) = (format!("{name}.key"), format!("{name}.pem"), format!("/CN={subject}"));
        args.extend(["-keyout", &key, "-out", &pem, "-days", "3650", "-subj", &subj]);
        args.extend([
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-addext",
            "keyUsage=critical,keyCertSign,cRLSign",
        ]);
        made(&new, &args)?;
    }
    let ext = format!("subjectAltName=DNS:{NAME}\nbasicConstraints=critical,CA:FALSE\nextendedKeyUsage=serverAuth\n");
    fs::write(new.join("leaf.ext"), ext)?;
    for (serial, (leaf, authority)) in [("leaf", "authority"), ("stranger-leaf", "stranger")].into_iter().enumerate() {
        let mut args = vec!["req"];
        args.extend(ec);
        let (key, csr, subj) = (format!("{leaf}.key"), format!("{leaf}.csr"), format!("/CN={NAME}"));
        args.extend(["-keyout", &key, "-out", &csr, "-subj", &subj]);
        made(&new, &args)?;
        let (ca, ca_key, pem, serial) =
            (format!("{authority}.pem"), format!("{authority}.key"), format!("{leaf}.pem"), (serial + 1).to_string());
        let sign = ["x509", "-req", "-in", &csr, "-CA", &ca, "-CAkey", &ca_key, "-set_serial", &serial];
        made(&new, &[&sign[..], &["-out", &pem, "-days", "3650", "-extfile", "leaf.ext"]].concat())?;
    }
    fs::write(new.join("www/page.txt"), page())?;
    fs::write(new.join(STAMP), "made whole\n")?;
    let _ = fs::remove_dir_all(dir);
    fs::rename(&new, dir)?;
    println!("xtask: made the TLS gate's certificates in {}", dir.display());
    Ok(())
}

/// `openssl args` in `dir`, required to succeed.
fn made(dir: &Path, args: &[&str]) -> R<()> {
    if !openssl(dir, args)? {
        return Err(format!("openssl {} failed in {}", args.join(" "), dir.display()).into());
    }
    Ok(())
}

/// Whether `openssl args` in `dir` succeeded; a host without `openssl` is said so.
fn openssl(dir: &Path, args: &[&str]) -> R<bool> {
    let ran = Command::new("openssl").args(args).current_dir(dir).stdin(Stdio::null()).output().map_err(|e| {
        format!("the openssl command line, which a test image's certificates and test-qemu's TLS servers need: {e}")
    })?;
    Ok(ran.status.success())
}

/// **The page the servers serve**: 1,024 numbered lines of 64 bytes, 64 KiB, which cross several
/// TLS records.
pub(crate) fn page() -> Vec<u8> {
    let mut page = Vec::new();
    for n in 1..=1024 {
        let line = format!("line {n:04} of the gate's page, crossing several TLS records");
        page.extend_from_slice(format!("{line:.<63}\n").as_bytes());
    }
    page
}

/// What boot-probe must say of each page it fetched: its length and its FNV-1a, so the expected
/// answer is the served file's.
pub(crate) fn page_said() -> String {
    let page = page();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in &page {
        hash = (hash ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("boot-probe: fetch: the gate's page, {} bytes, FNV-1a {hash:016x}", page.len())
}

/// Require [`page_said`] in `transcript`.
pub(crate) fn check_page(transcript: &[u8]) -> R<()> {
    let said = page_said();
    if !String::from_utf8_lossy(transcript).lines().any(|line| line.trim_end() == said) {
        return Err(format!("no line says `{said}`: boot-probe did not fetch the page whole").into());
    }
    Ok(())
}

/// The servers, and the silent listener, running until this drops.
pub(crate) struct TlsPeers {
    servers: Vec<Child>,
    silent: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
}

impl TlsPeers {
    /// **Serve**: each port refused if taken first, as `s_server` that cannot bind ends `0`; each
    /// server answering a connection, and still running, before the boot.
    pub(crate) fn start() -> R<TlsPeers> {
        let dir = certificates()?;
        let mut peers = TlsPeers { servers: Vec::new(), silent: Some(silent()?) };
        for (port, versions, leaf) in SERVERS {
            if TcpListener::bind(("127.0.0.1", port)).is_err() {
                return Err(format!("something holds 127.0.0.1:{port}, which test-qemu's TLS server needs").into());
            }
            let log = fs::File::create(dir.join(format!("server-{port}.log")))?;
            let (cert, key) = (format!("{leaf}.pem"), format!("{leaf}.key"));
            let accept = format!("127.0.0.1:{port}");
            let mut server = Command::new("openssl");
            server.args(["s_server", "-quiet", "-WWW", "-accept", &accept]).args(versions);
            server.args(["-cert", &dir.join(cert).display().to_string(), "-key", &dir.join(key).display().to_string()]);
            let child = server.current_dir(dir.join("www")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
            peers.servers.push(child.spawn().map_err(|e| format!("openssl s_server on {port}: {e}"))?);
        }
        for ((port, _, _), server) in SERVERS.iter().zip(&mut peers.servers) {
            let answered = answers(*port, server);
            if !answered {
                let said = fs::read_to_string(dir.join(format!("server-{port}.log"))).unwrap_or_default();
                return Err(format!("openssl s_server on 127.0.0.1:{port} did not answer: {said}").into());
            }
        }
        Ok(peers)
    }
}

/// A listener on [`SILENT`] holding each connection it takes, unanswered, until told to stop.
fn silent() -> R<(Arc<AtomicBool>, std::thread::JoinHandle<()>)> {
    let listener = TcpListener::bind(("127.0.0.1", SILENT))
        .map_err(|e| format!("127.0.0.1:{SILENT}, which test-qemu's silent server needs: {e}"))?;
    listener.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let held = std::thread::spawn(move || {
        let mut connections = Vec::new();
        while !stopped.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => connections.push(stream),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    });
    Ok((stop, held))
}

/// Whether `server` takes a connection on `port` within 5 s, and is still running.
pub(crate) fn answers(port: u16, server: &mut Child) -> bool {
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if !matches!(server.try_wait(), Ok(None)) {
            return false;
        }
        if TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(200)).is_ok() {
            return matches!(server.try_wait(), Ok(None));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

impl Drop for TlsPeers {
    fn drop(&mut self) {
        if let Some((stop, held)) = self.silent.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = held.join();
        }
        for server in &mut self.servers {
            let _ = server.kill();
            let _ = server.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_64_kib_of_lines_of_64_bytes() {
        let page = page();
        assert_eq!(page.len(), 65_536);
        assert!(page.split_inclusive(|&b| b == b'\n').all(|line| line.len() == 64));
        assert!(page.starts_with(b"line 0001 of the gate's page, crossing several TLS records.....\n"));
        assert!(page_said().starts_with("boot-probe: fetch: the gate's page, 65536 bytes, FNV-1a "));
    }
}
