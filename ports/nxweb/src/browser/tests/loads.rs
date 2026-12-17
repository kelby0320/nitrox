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
