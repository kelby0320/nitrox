//! A page's scripts' fetches: the method asked, a fetch stopped before it starts, the window rung
//! when one is answered, a failed import, and a page waiting for its scripts let go.

use std::sync::atomic::AtomicUsize;

use super::scripts::{adds, found, has, waits};
use super::*;

/// A ring that counts.
#[derive(Default)]
struct Counted(AtomicUsize);

impl Ring for Counted {
    fn ring(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

/// **A `HEAD` is asked as one**, and **a failed import is refused**, its error page not taken for
/// a module.
#[test]
fn a_head_is_asked_as_one_and_a_failed_import_refused() {
    let dir = scratch("head");
    fs::write(dir.join("data.txt"), "data").unwrap();
    let script = format!(
        "fetch('data.txt', {{ method: 'HEAD' }}); import('./missing.js').then(() => {{ {} }}, () => {{ {} }});",
        adds("imported", "'imported'"),
        adds("refused", "'refused'")
    );
    page(&dir, "page.html", &format!("<script>{script}</script>"));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    found(&mut browser, "#refused");
    settled(&mut browser);
    assert!(!has(&browser, "#imported"));
    let heard = served.heard.lock().unwrap();
    let methods: Vec<&str> = heard.iter().filter(|h| h.path == "/data.txt").map(|h| h.method.as_str()).collect();
    assert_eq!(methods, ["HEAD"]);
}

/// **A fetch the page's Stop came before is stopped**, though the cache could answer it: the
/// seventh of seven, waiting for a thread when Stop is pressed.
#[test]
fn a_fetch_stopped_before_it_starts_is_stopped() {
    let dir = scratch("stopped-fetch");
    let script = format!(
        "fetch('/kept.txt').then(() => {{ for (let i = 0; i < 6; i++) fetch('/wait' + (900 + i)); \
         fetch('/kept.txt').then(() => {{ {} }}, () => {{ {} }}); {} }});",
        adds("answered", "'answered'"),
        adds("stopped", "'stopped'"),
        adds("asked", "'asked'")
    );
    page(&dir, "page.html", &format!("<script>{script}</script>"));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    found(&mut browser, "#asked");
    browser.stop();
    found(&mut browser, "#stopped");
    assert!(!has(&browser, "#answered"));
    assert_eq!(asked(&served, "/kept.txt"), 1, "the cache kept it");
}

/// **A fetch answered rings the window**, which waits on nothing else for it.
#[test]
fn a_fetch_answered_rings_the_window() {
    let dir = scratch("rung");
    let listens = "document.body.addEventListener('click', () => fetch('/wait300'));";
    page(&dir, "page.html", &format!("<div style='height:300px'></div><script>{listens}</script>"));
    let served = serve(dir.clone());
    let level = libpage::level(None).unwrap();
    let ring = Arc::new(Counted::default());
    let net = Net::start(libhttps::trust::read(Path::new("/nowhere")), Vec::new(), ring.clone());
    let mut browser = Browser::new(net, libpage::fonts(ASSETS).unwrap(), level, SIZE, ring.clone(), false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    settled(&mut browser);
    browser.take();
    click(&mut browser, 100, 100);
    let before = ring.0.load(Ordering::Acquire);
    let start = Instant::now();
    while !matches!(&browser.shown.as_ref().unwrap().doc, Doc::Scripted(doc) if doc.fetches_waiting() > 0) {
        assert!(start.elapsed() < Duration::from_secs(10), "no answer came");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ring.0.load(Ordering::Acquire) > before, "the answer rang nothing");
}

/// **A page waiting for its scripts, left for another, lets its fetches go**: the next page's
/// resources do not wait behind them for a thread.
#[test]
fn a_page_waiting_left_for_another_lets_its_fetches_go() {
    let dir = scratch("left-waiting");
    let scripts: String = (0..6).map(|n| format!("<script src=/wait{}></script>", 4000 + n)).collect();
    page(&dir, "held.html", &scripts);
    site(&dir);
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/held.html", served.port));
    waits(&mut browser);
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    browser.open(&format!("http://127.0.0.1:{}/index.html", served.port));
    settled(&mut browser);
    assert!(browser.url().ends_with("/index.html"));
    assert!(started.elapsed() < Duration::from_secs(3), "the index waited {:?}", started.elapsed());
}
