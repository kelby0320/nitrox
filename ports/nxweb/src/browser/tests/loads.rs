//! When a page is fetched, stopped, posted, kept and drawn.

use super::*;

/// **A frame comes when Blitz asks to be woken, or an animation's next is due**, though nothing
/// else came.
#[test]
fn a_frame_comes_when_blitz_or_an_animation_asks_for_one() {
    let dir = scratch("due");
    site(&dir);
    fs::write(
        dir.join("spin.html"),
        "<style>@keyframes spin { from { background: red } to { background: blue } }\
         div { width: 100px; height: 100px; animation: spin 1s infinite }</style><div></div>",
    )
    .unwrap();
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/second.html", served.port));
    settled(&mut browser);
    let at = PointerEvent { kind: POINTER_MOTION, x: 300, y: 200, ..Default::default() };
    browser.pointer(&at, (0, 0));
    browser.pointer(&PointerEvent { kind: librsproto::surface::POINTER_WHEEL, wheel: 1, ..at }, (0, 0));
    quiet(&mut browser);
    std::thread::sleep(Duration::from_millis(600));
    assert!(browser.needs_frame(false), "the wheel's gesture ends in a frame");
    quiet(&mut browser);
    assert!(browser.wake_at().is_none(), "and then nothing is due");
    browser.open(&format!("http://127.0.0.1:{}/spin.html", served.port));
    let first = settled(&mut browser);
    browser.wants_frame();
    std::thread::sleep(Duration::from_millis(50));
    assert!(browser.needs_frame(false), "an animation's next frame");
    assert!(browser.frame().unwrap() != first.as_slice(), "and it moved");
}

/// Turn the browser as the window does, while each turn asks for a frame.
fn quiet(browser: &mut Browser) {
    for _ in 0..50 {
        let changed = browser.take();
        if !browser.needs_frame(changed) {
            return;
        }
        browser.frame();
    }
    panic!("a frame every turn: the window would never rest");
}

/// **A form whose answer failed is not sent again** by back, forward or reload: its page of failure
/// is kept for its entry.
#[test]
fn a_post_that_failed_is_not_sent_again() {
    let dir = scratch("cut");
    site(&dir);
    let served = serve(dir.clone());
    let mut browser = browser(false);
    let cut = format!("http://127.0.0.1:{}/cut", served.port);
    let body = Some((String::from("application/x-www-form-urlencoded"), b"word=x".to_vec()));
    browser.go(Asked { method: Method::POST, url: cut.clone(), body }, Kind::New);
    settled(&mut browser);
    let failed = browser.title();
    assert!(failed.starts_with("Cannot open"), "{failed}");
    browser.open(&format!("http://127.0.0.1:{}/second.html", served.port));
    settled(&mut browser);
    browser.back();
    settled(&mut browser);
    assert_eq!((browser.url(), browser.title()), (cut.as_str(), failed.clone()), "back shows the failure again");
    browser.reload();
    settled(&mut browser);
    browser.forward();
    settled(&mut browser);
    assert_eq!(asked(&served, "/cut"), 1, "posted once");
}

/// **A fetch stuck waiting for its answer holds up nothing once stopped**: neither the next
/// navigation, nor the next page's resources when six of the last page's hang.
#[test]
fn a_stuck_fetch_holds_up_nothing_once_stopped() {
    let dir = scratch("stuck");
    site(&dir);
    let (served, hung) = (serve(dir.clone()), hung());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/", hung.port));
    std::thread::sleep(Duration::from_millis(200));
    browser.stop();
    browser.open(&format!("http://127.0.0.1:{}/second.html", served.port));
    settled_within(&mut browser, Duration::from_secs(5));
    let images: String = (0..6).map(|i| format!("<img src=http://127.0.0.1:{}/{i}.png>", hung.port)).collect();
    fs::write(dir.join("six.html"), images).unwrap();
    browser.open(&format!("http://127.0.0.1:{}/six.html", served.port));
    while hung.most.load(std::sync::atomic::Ordering::SeqCst) < 7 {
        browser.take();
        browser.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    browser.open(&format!("http://127.0.0.1:{}/index.html", served.port));
    let index = settled_within(&mut browser, Duration::from_secs(5));
    assert!(index == rendered(&dir, "index.html", 0.0), "the next page whole");
}

/// **A page typed again that is not fresh is fetched again**; going back shows what was kept,
/// whatever its age (RFC 9111 § 6).
#[test]
fn a_page_not_fresh_is_fetched_again_and_back_shows_it_kept() {
    let visits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = visits.clone();
    let live = servers::serving(move |heard: &Heard| {
        let visit = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let body = format!("<title>{} {visit}</title>", heard.path);
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-cache, max-age=0\r\n";
        format!("{head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
    });
    let mut browser = browser(false);
    let to = |path: &str| format!("http://127.0.0.1:{}{path}", live.port);
    for path in ["/live", "/other", "/live"] {
        browser.open(&to(path));
        settled(&mut browser);
    }
    assert_eq!((browser.title(), asked(&live, "/live")), (String::from("/live 3"), 2), "typed again");
    browser.back();
    settled(&mut browser);
    browser.back();
    settled(&mut browser);
    assert_eq!((browser.title(), asked(&live, "/live")), (String::from("/live 3"), 2), "back, from what was kept");
}

/// **Stopping a navigation leaves the page shown loading**, and Stop on a page leaves it able to
/// fetch what it asks for after.
#[test]
fn stopping_a_navigation_leaves_the_page_shown_loading() {
    let dir = scratch("stop");
    site(&dir);
    page(&dir, "slow.html", "<img src=slow.png>");
    page(
        &dir,
        "hover.html",
        "<style>a { display: block; height: 40px } a:hover { background-image: url(dot.png) }</style><a href=x>x</a>",
    );
    let (served, hung) = (serve(dir.clone()), hung());
    let whole = {
        let mut browser = browser(false);
        browser.open(&format!("http://127.0.0.1:{}/slow.html", served.port));
        settled(&mut browser)
    };
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/slow.html", served.port));
    while !browser.take() {
        std::thread::sleep(Duration::from_millis(5));
    }
    browser.frame();
    browser.open(&format!("http://127.0.0.1:{}/", hung.port));
    std::thread::sleep(Duration::from_millis(100));
    browser.stop();
    assert!(settled(&mut browser) == whole, "the page shown loaded whole");
    browser.open(&format!("http://127.0.0.1:{}/hover.html", served.port));
    settled(&mut browser);
    browser.stop();
    browser.pointer(&PointerEvent { kind: POINTER_MOTION, x: 10, y: 40, ..Default::default() }, (0, 0));
    let start = Instant::now();
    while asked(&served, "/dot.png") == 0 {
        assert!(start.elapsed() < Duration::from_secs(5), "the hovered image never asked");
        browser.take();
        browser.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// **A page from the network opens no file**: neither a link to one nor an image from one.
#[test]
fn a_page_from_the_network_opens_no_file() {
    let dir = scratch("nofile");
    site(&dir);
    let file = format!("file://{}", dir.display());
    page(
        &dir,
        "file.html",
        &format!("<a href={file}/index.html style='display:block;height:40px'>x</a><img src={file}/dot.png>"),
    );
    page(&dir, "none.html", "<a href=missing.html style='display:block;height:40px'>x</a><img src=missing.png>");
    let served = serve(dir.clone());
    let mut browser = browser(false);
    let url = format!("http://127.0.0.1:{}/file.html", served.port);
    browser.open(&url);
    let pixels = settled(&mut browser);
    let mut none = super::browser(false);
    none.open(&format!("http://127.0.0.1:{}/none.html", served.port));
    assert!(pixels == settled(&mut none), "the file's image refused, as a missing one is");
    click(&mut browser, 10, 40);
    browser.take();
    settled(&mut browser);
    assert_eq!(browser.url(), url, "the link to a file refused");
}

/// **Only the navigation under way may build a page**: an earlier one's answer, coming after it was
/// replaced, is dropped.
#[test]
fn an_answer_to_a_navigation_replaced_is_dropped() {
    let dir = scratch("replaced");
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/wait200", served.port));
    while served.most.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(2));
    }
    browser.open(&format!("http://127.0.0.1:{}/wait800", served.port));
    settled(&mut browser);
    assert_eq!(browser.title(), "/wait800");
}

/// **A reload keeps the page's scroll**, and a page settles only once a resource its stylesheet
/// asked for has come.
#[test]
fn a_reload_keeps_the_scroll_and_a_late_resource_is_waited_for() {
    let dir = scratch("late");
    site(&dir);
    fs::write(dir.join("late.css"), "body { margin: 0; background: url(slow.png) }").unwrap();
    fs::write(
        dir.join("late.html"),
        format!("<html><head><link rel=stylesheet href=late.css></head><body>{INK}Late</body></html>"),
    )
    .unwrap();
    fs::copy(dir.join("dot.png"), dir.join("slow.png")).unwrap();
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/late.html", served.port));
    assert!(settled(&mut browser) == rendered(&dir, "late.html", 0.0), "the stylesheet's image waited for");
    browser.open(&format!("http://127.0.0.1:{}/second.html", served.port));
    settled(&mut browser);
    browser.scroll_to(500.0);
    browser.reload();
    settled(&mut browser);
    assert_eq!(browser.scrolled().0, 500.0);
}

/// Prose to wrap around a float.
const PROSE: &str = "<p style='font:16px/20px sans-serif'>Lorem ipsum dolor sit amet, consectetur adipiscing \
                     elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim \
                     veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. \
                     Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla \
                     pariatur. Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia.</p>";

/// The page `body` at `dir`, its `slow.png` the site's dot, served and opened in a new browser.
fn late(dir: &Path, body: &str) -> (servers::Serving, Browser) {
    site(dir);
    fs::copy(dir.join("dot.png"), dir.join("slow.png")).unwrap();
    page(dir, "late.html", body);
    let served = serve(dir.to_path_buf());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/late.html", served.port));
    (served, browser)
}

/// **Text beside a float wraps around an image that comes late with no size of its own**: the
/// page settles as the host's render, which has its image from the start.
#[test]
fn text_beside_a_float_wraps_around_an_image_that_comes_late() {
    let dir = scratch("float");
    let float =
        "<div style='float:right;margin:0 0 8px 8px'><img src=slow.png style='display:block;width:120px'></div>";
    let (_served, mut browser) = late(&dir, &format!("{float}{PROSE}{PROSE}"));
    assert!(settled(&mut browser) == rendered(&dir, "late.html", 0.0), "the text wrapped around the float");
}

/// **An image with a width and a height keeps its place before it comes**: beside Wikipedia's
/// thumbnail, its picture's own style `height: auto` and its attributes its file's size, the text
/// in the first frame is wrapped as it is once the picture is drawn. The picture is held until
/// the first frame is taken.
#[test]
fn an_image_with_a_width_and_height_keeps_its_place_before_it_comes() {
    let dir = scratch("place");
    let figure = "<figure style='display:table;float:right;margin:0 0 8px 8px;border-collapse:collapse'>\
                  <a style='display:block'><img src=held.png width=120 height=120 \
                  style='display:block;margin:3px;height:auto;max-width:100%'></a>\
                  <figcaption style='display:table-caption;caption-side:bottom'>A caption</figcaption></figure>";
    let (_served, mut browser) = late(&dir, &format!("{figure}{PROSE}{PROSE}"));
    fs::copy(dir.join("dot.png"), dir.join("held.png")).unwrap();
    let drawn = |pixels: &[u8]| pixels.chunks(4).any(|p| p[..3] == [30, 120, 200]);
    let early = loop {
        browser.take();
        if let Some(pixels) = browser.frame()
            && pixels[..4 * 600].chunks(4).any(|p| p[..3] != [255, 255, 255])
        {
            break pixels.to_vec();
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(!drawn(&early), "the first frame came before the picture");
    HELD_GOES.store(true, Ordering::Release);
    let whole = settled(&mut browser);
    assert!(drawn(&whole) && whole == rendered(&dir, "late.html", 0.0), "the page settled whole");
    let text = |pixels: &[u8]| pixels.chunks(600 * 4).map(|row| row[..440 * 4].to_vec()).collect::<Vec<_>>();
    assert!(text(&early) == text(&whole), "the text wrapped before the picture came");
}

/// **An image arriving at the size its attributes gave leaves the page as it was laid out**, which
/// was right: beside a float, the page settles as the host's render.
#[test]
fn an_image_arriving_at_its_attributes_size_leaves_the_page_right() {
    let dir = scratch("same");
    fs::create_dir_all(dir.join("slow")).unwrap();
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 120, 120);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().unwrap().write_image_data(&[30, 120, 200].repeat(120 * 120)).unwrap();
    fs::write(dir.join("slow/square.png"), png).unwrap();
    let float = "<div style='float:right;margin:0 0 8px 8px'>\
                 <img src=slow/square.png width=120 height=120 style='display:block'></div>";
    let (_served, mut browser) = late(&dir, &format!("{float}{PROSE}{PROSE}"));
    assert!(settled(&mut browser) == rendered(&dir, "late.html", 0.0), "the text wrapped around the float");
}
