use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use libhttps::servers::{self, Heard};
use libpage::blitz_traits::net::AbortController;

use super::*;

/// A ring that counts its rings, and says how many of a provider's fetches were running at each.
#[derive(Default)]
struct Counted {
    rings: AtomicUsize,
    provider: OnceLock<Arc<Provider>>,
    running: Mutex<Vec<usize>>,
}

impl Ring for Counted {
    fn ring(&self) {
        self.rings.fetch_add(1, Ordering::SeqCst);
        if let Some(provider) = self.provider.get() {
            self.running.lock().unwrap().push(provider.running());
        }
    }
}

/// A handler keeping what it was answered with.
struct Kept(Arc<Mutex<Vec<(String, Result<Vec<u8>, String>)>>>);

impl NetHandler for Kept {
    fn bytes(self: Box<Self>, resolved_url: String, bytes: Bytes) {
        self.0.lock().unwrap().push((resolved_url, Ok(bytes.to_vec())));
    }
    fn error(self: Box<Self>, url: String, error: String) {
        self.0.lock().unwrap().push((url, Err(error)));
    }
}

fn net(ring: Arc<dyn Ring>) -> Net {
    Net::start(libhttps::trust::read(Path::new("/nowhere")), Vec::new(), ring)
}

fn answered(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let head = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    [head.as_bytes(), body].concat()
}

/// Wait until `done`, at most ten seconds.
fn until(done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "not done in ten seconds");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn fetch(
    provider: &Provider,
    url: &str,
    signal: Option<AbortSignal>,
) -> Arc<Mutex<Vec<(String, Result<Vec<u8>, String>)>>> {
    let answers = Arc::new(Mutex::new(Vec::new()));
    let mut request = Request::get(Url::parse(url).unwrap());
    request.signal = signal;
    provider.fetch(0, request, Box::new(Kept(answers.clone())));
    answers
}

/// **Every request ends in `bytes` or `error` once, and only then is it counted done and the
/// window rung**: a body, a status, a file a page from the network may not read, a scheme not
/// fetched, `data:`, and a request stopped.
#[test]
fn every_request_is_answered_once_then_counted_done_and_rung() {
    let site = servers::serving(|heard: &Heard| match heard.path.as_str() {
        "/ok" => answered("200 OK", "", b"body"),
        _ => answered("404 Not Found", "", b"missing"),
    });
    let ring = Arc::new(Counted::default());
    let net = net(ring.clone());
    let provider = net.provider(true);
    let _ = ring.provider.set(provider.clone());
    let base = format!("http://127.0.0.1:{}", site.port);
    let stopped = AbortController::default();
    let signal = stopped.signal.clone();
    stopped.abort();
    let answers: Vec<_> = [
        (format!("{base}/ok"), None),
        (format!("{base}/gone"), None),
        (String::from("file:///etc/hostname"), None),
        (String::from("ftp://x/"), None),
        (String::from("data:text/plain,hi"), None),
        (format!("{base}/ok"), Some(signal)),
    ]
    .into_iter()
    .map(|(url, signal)| fetch(&provider, &url, signal))
    .collect();
    until(|| answers.iter().all(|a| !a.lock().unwrap().is_empty()) && provider.running() == 0);
    let got: Vec<Result<Vec<u8>, String>> = answers.iter().map(|a| a.lock().unwrap()[0].1.clone()).collect();
    assert_eq!(got[0], Ok(b"body".to_vec()));
    assert_eq!(got[1], Err(String::from("the server answered 404")));
    assert_eq!(got[2], Err(String::from("a page from the network may not read files")));
    assert_eq!(got[3], Err(String::from("nxweb fetches no ftp: URL")));
    assert_eq!(got[4], Ok(b"hi".to_vec()));
    assert_eq!(got[5], Err(String::from("stopped")));
    assert!(answers.iter().all(|a| a.lock().unwrap().len() == 1), "each once");
    // Two answers on two threads may each count themselves done before either rings.
    let running = ring.running.lock().unwrap().clone();
    assert_eq!(running.len(), 6, "a ring each: {running:?}");
    assert_eq!(running.last(), Some(&0), "the last ring finds nothing running");
}

/// **At most six of a page's resources are fetched at once, and a navigation is not queued behind
/// them**: it has a thread of its own.
#[test]
fn six_resources_at_once_and_a_navigation_beside_them() {
    let slow = servers::serving(|_: &Heard| {
        std::thread::sleep(Duration::from_millis(300));
        answered("200 OK", "Cache-Control: no-store\r\n", b"late")
    });
    let fast = servers::serving(|_: &Heard| answered("200 OK", "Content-Type: text/html\r\n", b"<p>page</p>"));
    let ring = Arc::new(Counted::default());
    let net = net(ring);
    let provider = net.provider(true);
    let answers: Vec<_> =
        (0..10).map(|i| fetch(&provider, &format!("http://127.0.0.1:{}/{i}", slow.port), None)).collect();
    until(|| slow.most.load(Ordering::SeqCst) == RESOURCE_THREADS);
    let asked = Instant::now();
    net.go(1, Asked::get(&format!("http://127.0.0.1:{}/", fast.port)), AbortSignal::default(), false);
    until(|| net.shared.arrived.lock().unwrap().is_some());
    assert!(asked.elapsed() < Duration::from_millis(150), "the page waited on a resource: {:?}", asked.elapsed());
    assert!(provider.running() > 0, "the page came while its resources were still running");
    let arrived = net.arrived().unwrap();
    assert_eq!(arrived.outcome.map(|(status, kept)| (status, kept.body.to_vec())), Ok((200, b"<p>page</p>".to_vec())));
    until(|| answers.iter().all(|a| !a.lock().unwrap().is_empty()));
    assert_eq!(slow.most.load(Ordering::SeqCst), RESOURCE_THREADS);
}

/// **A `GET` answered 200 is reused while fresh, unless `no-store`; one that names no freshness is
/// fetched again; a reload's forgetting fetches it again.**
#[test]
fn a_get_is_kept_unless_no_store_and_forgotten_for_a_reload() {
    let site = servers::serving(|heard: &Heard| match heard.path.as_str() {
        "/kept" => answered("200 OK", "Cache-Control: max-age=60\r\n", b"kept"),
        "/not" => answered("200 OK", "Cache-Control: no-store, max-age=60\r\n", b"not"),
        "/stale" => answered("200 OK", "", b"stale"),
        _ => answered("404 Not Found", "", b""),
    });
    let net = net(Arc::new(Counted::default()));
    let provider = net.provider(true);
    let fetched = |path: &str| {
        let a = fetch(&provider, &format!("http://127.0.0.1:{}{path}", site.port), None);
        until(|| !a.lock().unwrap().is_empty());
        a.lock().unwrap()[0].1.clone()
    };
    let asked = |path: &str| site.heard.lock().unwrap().iter().filter(|h| h.path == path).count();
    assert_eq!((fetched("/kept"), fetched("/kept")), (Ok(b"kept".to_vec()), Ok(b"kept".to_vec())), "from the cache");
    for path in ["/not", "/not", "/stale", "/stale", "/gone", "/gone"] {
        let _ = fetched(path);
    }
    assert_eq!((asked("/kept"), asked("/not"), asked("/stale"), asked("/gone")), (1, 2, 2, 2));
    net.forget_gets();
    let _ = fetched("/kept");
    assert_eq!(asked("/kept"), 2);
}

/// **An image past the pixel limit goes to `error` from its header**, before anything decodes it.
#[test]
fn an_image_past_the_limit_is_refused_by_its_header() {
    let header = |width: u32, height: u32| {
        let chunk = |kind: &[u8], data: &[u8]| {
            let typed = [kind, data].concat();
            [&(data.len() as u32).to_be_bytes()[..], &typed, &crc32(&typed).to_be_bytes()].concat()
        };
        let ihdr = [&width.to_be_bytes()[..], &height.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
        [&b"\x89PNG\r\n\x1a\n"[..], &chunk(b"IHDR", &ihdr), &chunk(b"IDAT", &[])].concat()
    };
    assert_eq!(oversized(&header(4096, 4096)), None, "16 million pixels, at the limit");
    assert_eq!(oversized(&header(4097, 4096)), Some(String::from("an image of 4097 by 4096 pixels, past 16 million")));
    assert_eq!(oversized(b"body { color: red }"), None, "not an image");
}

/// PNG's CRC-32 of `bytes`.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { 0xedb8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    !crc
}

/// The navigation `asked`, fetched on `net` and waited for.
fn navigated(net: &Net, asked: Asked, stop: AbortSignal) -> Result<(u16, crate::cache::Kept), String> {
    net.go(1, asked, stop, false);
    let start = Instant::now();
    loop {
        if let Some(arrived) = net.arrived() {
            return arrived.outcome;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no answer in ten seconds");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// **The cache answers a `GET` alone**: a `POST` to a URL kept is sent.
#[test]
fn a_post_to_a_url_kept_is_sent() {
    let site = servers::serving(|_: &Heard| answered("200 OK", "Cache-Control: max-age=60\r\n", b"kept"));
    let net = net(Arc::new(Counted::default()));
    let url = format!("http://127.0.0.1:{}/x", site.port);
    navigated(&net, Asked::get(&url), AbortSignal::default()).unwrap();
    let posted = Asked { method: Method::POST, url, body: Some((String::from("text/plain"), b"y".to_vec())) };
    navigated(&net, posted, AbortSignal::default()).unwrap();
    let methods: Vec<String> = site.heard.lock().unwrap().iter().map(|h| h.method.clone()).collect();
    assert_eq!(methods, ["GET", "POST"]);
}

/// **What each request says it takes**: a navigation HTML first, a resource anything, both in
/// English.
#[test]
fn a_navigation_and_a_resource_say_what_they_take() {
    let site = servers::serving(|_: &Heard| answered("200 OK", "", b"x"));
    let net = net(Arc::new(Counted::default()));
    let base = format!("http://127.0.0.1:{}", site.port);
    navigated(&net, Asked::get(&format!("{base}/page")), AbortSignal::default()).unwrap();
    let provider = net.provider(true);
    let answers = fetch(&provider, &format!("{base}/resource"), None);
    until(|| !answers.lock().unwrap().is_empty());
    let heard = site.heard.lock().unwrap();
    let said = |at: usize, name: &str| heard[at].header(name).map(String::from);
    assert_eq!(said(0, "accept").as_deref(), Some("text/html,application/xhtml+xml,*/*;q=0.8"));
    assert_eq!(said(1, "accept").as_deref(), Some("*/*"));
    assert_eq!((said(0, "accept-language"), said(1, "accept-language")), (Some("en".into()), Some("en".into())));
}

/// **With a CPU missing what TLS needs, HTTPS fails saying so**, and HTTP is fetched.
#[test]
fn https_fails_on_a_cpu_missing_what_tls_needs() {
    let site = servers::serving(|_: &Heard| answered("200 OK", "", b"plain"));
    let net = Net::start(libhttps::trust::read(Path::new("/nowhere")), vec!["AVX2"], Arc::new(Counted::default()));
    let refused = navigated(&net, Asked::get("https://127.0.0.1:1/"), AbortSignal::default());
    assert_eq!(refused.err().as_deref(), Some("this CPU lacks AVX2, which TLS here needs"));
    let plain = navigated(&net, Asked::get(&format!("http://127.0.0.1:{}/", site.port)), AbortSignal::default());
    assert_eq!(plain.map(|(_, kept)| kept.body.to_vec()), Ok(b"plain".to_vec()));
}

/// **A navigation stopped while its body comes ends at the next piece**, not with the body.
#[test]
fn a_navigation_stopped_mid_body_ends() {
    let port = servers::plain(1, |mut stream, _| {
        use std::io::Write;
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 400\r\n\r\n");
        for _ in 0..400 {
            if stream.write_all(b"x").is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    });
    let net = net(Arc::new(Counted::default()));
    let stop = AbortController::default();
    net.go(1, Asked::get(&format!("http://127.0.0.1:{port}/")), stop.signal.clone(), false);
    std::thread::sleep(Duration::from_millis(200));
    let stopped = Instant::now();
    stop.abort();
    until(|| net.shared.arrived.lock().unwrap().is_some());
    assert!(stopped.elapsed() < Duration::from_secs(2), "it ran on {:?}", stopped.elapsed());
    assert!(net.arrived().unwrap().outcome.is_err());
}
