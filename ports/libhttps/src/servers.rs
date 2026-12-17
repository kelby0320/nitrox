//! Servers on the host's loopback, each answering a few connections as a test scripts them.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use rustls::{ServerConfig, ServerConnection, StreamOwned};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};

/// A plain server for `connections` connections, each handed to `answer` with its request's path
/// once the request's head is read whole.
pub fn plain(connections: usize, answer: impl Fn(TcpStream, &str) + Send + 'static) -> u16 {
    serve(connections, move |stream| {
        let mut reader = BufReader::new(stream);
        let path = head(&mut reader);
        answer(reader.into_inner(), &path);
    })
}

/// A plain server whose one connection reads four bytes of the request, answers `said`, and
/// closes with the request unread, which the kernel answers with a reset.
pub fn resetting(said: &'static [u8]) -> u16 {
    serve(1, move |mut stream| {
        let _ = stream.read_exact(&mut [0u8; 4]);
        let _ = stream.write_all(said);
        thread::sleep(Duration::from_millis(200));
    })
}

/// A plain server for two connections: the first answered as [`resetting`]'s, the second `then`,
/// once its request's head is read whole.
pub fn resetting_then(said: &'static [u8], then: &'static [u8]) -> u16 {
    let first = AtomicBool::new(true);
    serve(2, move |mut stream| {
        if first.swap(false, Ordering::Relaxed) {
            let _ = stream.read_exact(&mut [0u8; 4]);
            let _ = stream.write_all(said);
            thread::sleep(Duration::from_millis(200));
        } else {
            let mut reader = BufReader::new(stream);
            head(&mut reader);
            let _ = reader.into_inner().write_all(then);
        }
    })
}

/// A TLS server, the fixtures' leaf for `127.0.0.1`, for one connection: it answers `said` and
/// closes, with `close_notify` if `notify`.
pub fn tls(said: &'static [u8], notify: bool) -> u16 {
    let chain = vec![CertificateDer::from_pem_slice(include_bytes!("tests/data/leaf.pem")).unwrap()];
    let key = PrivateKeyDer::from_pem_slice(include_bytes!("tests/data/leaf.key")).unwrap();
    let provider = Arc::new(rustls_graviola::default_provider());
    let config = ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap();
    let config = Arc::new(config.with_no_client_auth().with_single_cert(chain, key).unwrap());
    serve(1, move |stream| {
        let mut tls = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), stream);
        let mut request = Vec::new();
        let mut byte = [0u8; 1];
        while !request.ends_with(b"\r\n\r\n") && tls.read(&mut byte).unwrap_or(0) == 1 {
            request.push(byte[0]);
        }
        let _ = tls.write_all(said);
        if notify {
            tls.conn.send_close_notify();
        }
        let _ = tls.flush();
    })
}

/// A request as a server heard it: its method, path, headers and body.
#[derive(Clone, Debug, Default)]
pub struct Heard {
    /// `GET`, `POST` and the rest.
    pub method: String,
    /// The path asked for, with its query.
    pub path: String,
    /// Each header, its name lowercased.
    pub headers: Vec<(String, String)>,
    /// The body its `Content-Length` gave.
    pub body: Vec<u8>,
}

impl Heard {
    /// The value of the header `name`, lowercase, if it came.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// A plain server for `connections` connections, each request heard whole and answered with what
/// `answer` makes of it, then the connection closed; every request heard is kept in the list.
pub fn hearing(
    connections: usize,
    answer: impl Fn(&Heard) -> Vec<u8> + Send + 'static,
) -> (u16, Arc<std::sync::Mutex<Vec<Heard>>>) {
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = heard.clone();
    let port = serve(connections, move |stream| {
        let mut reader = BufReader::new(stream);
        let request = heard_whole(&mut reader);
        let said = answer(&request);
        kept.lock().unwrap().push(request);
        let _ = reader.into_inner().write_all(&said);
    });
    (port, heard)
}

/// A plain server for as many connections as come, each on a thread of its own, its request heard
/// whole and answered with what `answer` makes of it, then closed: what it heard, and the most
/// connections it held at once.
pub struct Serving {
    /// Its port on the loopback.
    pub port: u16,
    /// Every request heard, in the order each was heard whole.
    pub heard: Arc<std::sync::Mutex<Vec<Heard>>>,
    /// The most connections it held at once.
    pub most: Arc<std::sync::atomic::AtomicUsize>,
}

/// Start a [`Serving`].
pub fn serving(answer: impl Fn(&Heard) -> Vec<u8> + Send + Sync + 'static) -> Serving {
    use std::sync::atomic::AtomicUsize;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (heard, most, open) =
        (Arc::new(std::sync::Mutex::new(Vec::new())), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (kept, peak, answer) = (heard.clone(), most.clone(), Arc::new(answer));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (kept, peak, open, answer) = (kept.clone(), peak.clone(), open.clone(), answer.clone());
            thread::spawn(move || {
                peak.fetch_max(open.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream);
                let request = heard_whole(&mut reader);
                let said = answer(&request);
                kept.lock().unwrap().push(request);
                let _ = reader.into_inner().write_all(&said);
                open.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Serving { port, heard, most }
}

/// The request `reader` reads whole: its line, its headers, and the body its length says.
fn heard_whole(reader: &mut BufReader<TcpStream>) -> Heard {
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    let mut words = first.split_whitespace();
    let (method, path) = (words.next().unwrap_or("").to_string(), words.next().unwrap_or("/").to_string());
    let mut request = Heard { method, path, ..Heard::default() };
    let mut line = String::new();
    while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
        if let Some((name, value)) = line.trim_end().split_once(':') {
            request.headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
        }
        line.clear();
    }
    let length = request.header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
    request.body = vec![0; length];
    let _ = reader.read_exact(&mut request.body);
    request
}

/// A fresh directory for the test `name`, in this process's temporary space.
pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("libhttps-tests-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn serve(connections: usize, each: impl Fn(TcpStream) + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().take(connections).flatten() {
            each(stream);
        }
    });
    port
}

/// The path of the request whose head `reader` reads whole.
fn head(reader: &mut BufReader<TcpStream>) -> String {
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    let mut line = String::new();
    while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
        line.clear();
    }
    first.split_whitespace().nth(1).unwrap_or("/").to_string()
}
