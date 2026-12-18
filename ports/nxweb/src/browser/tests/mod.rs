use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use libhttps::servers::{self, Heard};
use libkern::abi::BTN_LEFT;
use libpage::{Page, render};
use librsproto::surface::{KEY_DOWN, KeyEvent, POINTER_BUTTON, POINTER_MOTION, POINTER_PRESSED, PointerEvent};

use super::*;

const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");
const SIZE: (u32, u32) = (600, 400);

struct Quiet;

impl Ring for Quiet {
    fn ring(&self) {}
}

/// The site the tests browse, in `dir`: an index with a stylesheet, an image, a link that a redirect
/// leads on, and a form below the fold.
/// A band of many colours, as the host's render refuses a picture of fewer than 256.
const INK: &str = "<div style='height:24px;background:conic-gradient(red,lime,blue,red)'></div>";

fn site(dir: &Path) {
    let ink = INK;
    let index = format!(
        "<html><head><title>Index</title><link rel=stylesheet href=style.css></head><body>{ink}\
         <p>The gate's index.</p><img src=dot.png class=dot><a class=next href=next>Next page</a>\
         <div class=top></div><form method=post action=posted><input name=word class=word></form></body></html>"
    );
    fs::write(dir.join("index.html"), index).unwrap();
    let css = "body { margin: 0; background: rgb(240, 236, 220) } .dot { position: absolute; left: 300px; top: 80px }\
               .next { position: absolute; left: 20px; top: 120px; font-size: 20px }\
               .top { height: 880px } form { margin: 0 } .word { display: block; margin: 0 0 0 20px; width: 200px; height: 24px }";
    fs::write(dir.join("style.css"), css).unwrap();
    let second = format!(
        "<html><head><title>Second</title></head><body>{ink}<p>The second page.</p>\
                          <div style='height:2000px'></div></body></html>"
    );
    fs::write(dir.join("second.html"), second).unwrap();
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 24, 24);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().unwrap().write_image_data(&[30, 120, 200].repeat(24 * 24)).unwrap();
    fs::write(dir.join("dot.png"), png).unwrap();
}

/// Whether `/held.png` may be answered: a test lets it go once it has what it needs before.
static HELD_GOES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The site at `dir`, served: its files, a redirect setting a cookie, and the form's answer.
fn serve(dir: PathBuf) -> servers::Serving {
    servers::serving(move |heard: &Heard| {
        let reply = |status: &str, headers: &str, body: &[u8]| {
            let head =
                format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            [head.as_bytes(), body].concat()
        };
        match (heard.method.as_str(), heard.path.as_str()) {
            ("GET", "/next") => reply("302 Found", "Location: /second.html\r\nSet-Cookie: hop=1\r\n", b""),
            ("GET", "/away") => {
                let elsewhere = heard.header("host").unwrap_or_default().replace("127.0.0.1", "localhost");
                reply("302 Found", &format!("Location: http://{elsewhere}/taken\r\n"), b"")
            }
            ("GET", "/kept-elsewhere") => {
                let elsewhere = heard.header("host").unwrap_or_default().replace("127.0.0.1", "localhost");
                reply("302 Found", &format!("Location: http://{elsewhere}/kept.txt\r\n"), b"")
            }
            ("GET", "/kept.txt") => {
                reply("200 OK", "Content-Type: text/plain\r\nCache-Control: max-age=600\r\n", b"kept")
            }
            ("GET", path) if path.starts_with("/httponly/") => {
                let cookies = "Content-Type: text/html\r\nSet-Cookie: gate=1\r\nSet-Cookie: secret=1; HttpOnly\r\n";
                reply("200 OK", cookies, &fs::read(dir.join(&path[10..])).unwrap_or_default())
            }
            ("GET", "/hop") => reply("302 Found", "Location: /dot.png\r\n", b""),
            ("GET", "/tofrag") => reply("302 Found", "Location: /frag.html#deep\r\n", b""),
            ("GET", "/hopfrag") => reply("302 Found", "Location: /frag.html\r\n", b""),
            ("GET", "/held.png") => {
                while !HELD_GOES.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                reply("200 OK", "", &fs::read(dir.join("dot.png")).unwrap_or_default())
            }
            ("GET", "/slow.png") => {
                std::thread::sleep(Duration::from_millis(600));
                reply("200 OK", "", &fs::read(dir.join("dot.png")).unwrap_or_default())
            }
            ("GET", path) if path.starts_with("/slow/") => {
                std::thread::sleep(Duration::from_millis(600));
                reply("200 OK", "", &fs::read(dir.join(&path[1..])).unwrap_or_default())
            }
            ("GET", path) if path.starts_with("/wait") => {
                std::thread::sleep(Duration::from_millis(path[5..].parse().unwrap_or(0)));
                reply("200 OK", "Content-Type: text/html\r\n", format!("<title>{path}</title>").as_bytes())
            }
            ("POST", "/cut") => {
                b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 100\r\n\r\nshort".to_vec()
            }
            ("POST", "/posted") => {
                reply("200 OK", "Content-Type: text/html\r\n", b"<title>Posted</title><p>Posted.</p>")
            }
            ("GET", path) => match fs::read(dir.join(path.trim_start_matches('/'))) {
                Ok(body) if path.ends_with(".html") => {
                    reply("200 OK", "Content-Type: text/html\r\nSet-Cookie: gate=1\r\n", &body)
                }
                Ok(body) => reply("200 OK", "", &body),
                Err(_) => reply("404 Not Found", "", b""),
            },
            _ => reply("405 Method Not Allowed", "", b""),
        }
    })
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nxweb-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn browser(report: bool) -> Browser {
    let level = libpage::level(None).unwrap();
    let net = Net::start(libhttps::trust::read(Path::new("/nowhere")), Vec::new(), Arc::new(Quiet));
    Browser::new(net, libpage::fonts(ASSETS).unwrap(), level, SIZE, Arc::new(Quiet), report)
}

/// Turn the browser's loop until the page shown has settled: its pixels.
fn settled(browser: &mut Browser) -> Vec<u8> {
    settled_within(browser, Duration::from_secs(20))
}

/// [`settled`], failing past `limit`.
fn settled_within(browser: &mut Browser, limit: Duration) -> Vec<u8> {
    let start = Instant::now();
    loop {
        browser.take();
        let pixels = browser.frame().map(<[u8]>::to_vec);
        if !browser.loading()
            && let Some(pixels) = pixels
        {
            return pixels;
        }
        assert!(start.elapsed() < limit, "not settled in {limit:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The host's render of `file` in `dir`, at the size the browser draws, scrolled `scroll` down.
fn rendered(dir: &Path, file: &str, scroll: f64) -> Vec<u8> {
    rendered_at(dir, file, scroll, SIZE)
}

/// [`rendered`] at `size`.
fn rendered_at(dir: &Path, file: &str, scroll: f64, size: (u32, u32)) -> Vec<u8> {
    let html = fs::read_to_string(dir.join(file)).unwrap();
    let url = format!("file://{}/{file}", dir.display());
    let page = Page { url: Some(&url), size, scroll, ..Page::new(&html) };
    render(&page, ASSETS, libpage::level(None).unwrap()).unwrap().pixels
}

/// The page `body` makes, written to `dir` as `name`.
fn page(dir: &Path, name: &str, body: &str) {
    fs::write(dir.join(name), format!("<html><body style='margin:0'>{INK}{body}</body></html>")).unwrap();
}

/// A server that holds each connection, answering nothing, for a minute.
fn hung() -> servers::Serving {
    servers::serving(|_: &Heard| {
        std::thread::sleep(Duration::from_secs(60));
        Vec::new()
    })
}

/// How many requests for `path` the server heard whole.
fn asked(served: &servers::Serving, path: &str) -> usize {
    served.heard.lock().unwrap().iter().filter(|h| h.path == path).count()
}

fn click(browser: &mut Browser, x: i32, y: i32) {
    let moved = PointerEvent { kind: POINTER_MOTION, x, y, ..Default::default() };
    let pressed = PointerEvent { kind: POINTER_BUTTON, button: BTN_LEFT, buttons: 1, flags: POINTER_PRESSED, ..moved };
    for event in [moved, pressed, PointerEvent { buttons: 0, flags: 0, ..pressed }] {
        browser.pointer(&event, (0, 0));
    }
}

/// **The page served is the host's render of the same files, pixel for pixel**; a link through a
/// redirect is followed, and Back shows the index again, as it was.
#[test]
fn a_page_served_is_the_hosts_render_and_a_link_and_back_are_followed() {
    let dir = scratch("browse");
    site(&dir);
    let served = serve(dir.clone());
    let mut browser = browser(true);
    browser.open(&format!("http://127.0.0.1:{}/index.html", served.port));
    let index = settled(&mut browser);
    assert!(index == rendered(&dir, "index.html", 0.0), "the index is not the host's render");
    assert_eq!(browser.title(), "Index");
    click(&mut browser, 40, 130);
    browser.frame();
    let second = settled(&mut browser);
    assert_eq!(browser.url(), format!("http://127.0.0.1:{}/second.html", served.port));
    assert!(second == rendered(&dir, "second.html", 0.0), "the second page is not the host's render");
    browser.back();
    assert!(settled(&mut browser) == index, "back is not the index as it was");
    assert_eq!(browser.can_go(), (false, true));
    let said = browser.said.join("\n");
    assert!(said.contains("nxweb: shown http://127.0.0.1:") && said.contains("nxweb: bands "), "{said}");
}

/// **A form is posted once, with every cookie the site set, a redirect's among them**; Back and
/// Forward show its answer again without posting it.
#[test]
fn a_form_is_posted_once_with_its_cookies_and_its_answer_kept() {
    let dir = scratch("post");
    site(&dir);
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/index.html", served.port));
    settled(&mut browser);
    click(&mut browser, 40, 130);
    browser.frame();
    settled(&mut browser);
    browser.back();
    settled(&mut browser);
    click(&mut browser, 500, 300);
    browser.key(&KeyEvent { window: 1, keycode: 107, pressed: KEY_DOWN, modifiers: 0, locks: 0 });
    let (scroll, page, document) = browser.scrolled();
    assert!(scroll > 0.0 && scroll == document - page, "End took the page to its end: {:?}", browser.scrolled());
    click(&mut browser, 60, (document - scroll) as i32 - 12);
    for keycode in [17, 18, 19, 28] {
        browser.key(&KeyEvent { window: 1, keycode, pressed: KEY_DOWN, modifiers: 0, locks: 0 });
        browser.frame();
    }
    browser.take();
    settled(&mut browser);
    assert_eq!(browser.title(), "Posted");
    browser.back();
    settled(&mut browser);
    browser.forward();
    settled(&mut browser);
    assert_eq!(browser.title(), "Posted", "the answer kept");
    let heard = served.heard.lock().unwrap();
    let posts: Vec<&Heard> = heard.iter().filter(|h| h.method == "POST").collect();
    assert_eq!(posts.len(), 1, "posted once");
    assert_eq!(posts[0].body, b"word=wer");
    assert_eq!(posts[0].header("cookie"), Some("gate=1; hop=1"));
}

/// **A reload takes nothing from the cache, and Stop before an answer changes nothing.**
#[test]
fn a_reload_fetches_again_and_stop_before_an_answer_changes_nothing() {
    let dir = scratch("reload");
    site(&dir);
    let served = serve(dir.clone());
    let mut browser = browser(false);
    let index = format!("http://127.0.0.1:{}/index.html", served.port);
    browser.open(&index);
    settled(&mut browser);
    let asked = |path: &str| served.heard.lock().unwrap().iter().filter(|h| h.path == path).count();
    assert_eq!((asked("/index.html"), asked("/style.css")), (1, 1));
    browser.reload();
    settled(&mut browser);
    assert_eq!((asked("/index.html"), asked("/style.css")), (2, 2));
    let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    browser.open(&format!("http://127.0.0.1:{}/", quiet.local_addr().unwrap().port()));
    browser.stop();
    settled(&mut browser);
    assert_eq!((browser.url(), browser.can_go()), (index.as_str(), (false, false)));
}

/// **The wheel over a page scrolls it three lines a detent**, as Blitz counts a line 20 pixels.
#[test]
fn the_wheel_over_a_page_scrolls_it() {
    let dir = scratch("wheel");
    site(&dir);
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/second.html", served.port));
    settled(&mut browser);
    let at = PointerEvent { kind: POINTER_MOTION, x: 300, y: 200, ..Default::default() };
    browser.pointer(&at, (0, 0));
    browser.frame();
    for _ in 0..3 {
        browser.pointer(&PointerEvent { kind: librsproto::surface::POINTER_WHEEL, wheel: 1, ..at }, (0, 0));
        browser.frame();
    }
    assert_eq!(browser.scrolled().0, 180.0);
}

/// **End and Home scroll the page to its ends**, and the arrows by a line.
#[test]
fn end_and_home_scroll_the_page_to_its_ends() {
    let dir = scratch("keys");
    site(&dir);
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/second.html", served.port));
    settled(&mut browser);
    let key = |keycode| KeyEvent { window: 1, keycode, pressed: KEY_DOWN, modifiers: 0, locks: 0 };
    let (_, page, document) = browser.scrolled();
    browser.key(&key(107));
    assert_eq!(browser.scrolled().0, document - page, "End");
    browser.key(&key(103));
    assert_eq!(browser.scrolled().0, document - page - 40.0, "Up");
    browser.key(&key(102));
    assert_eq!(browser.scrolled().0, 0.0, "Home");
}

mod fetches;
mod loads;
mod origins;
mod pages;
mod scripts;
mod switch;
