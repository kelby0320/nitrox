//! A page's scripts: built through the network as the host renders it, the switch, the wait for a
//! page's scripts, `fetch()`'s origin, cookies, storage, timers and the time limit.

use super::*;

/// The host's render of `file` in `dir` with its scripts run.
fn rendered_scripted(dir: &Path, file: &str) -> Vec<u8> {
    let html = fs::read_to_string(dir.join(file)).unwrap();
    let url = format!("file://{}/{file}", dir.display());
    let page = Page { url: Some(&url), size: SIZE, scripts: true, ..Page::new(&html) };
    render(&page, ASSETS, libpage::level(None).unwrap()).unwrap().pixels
}

/// Turn the browser's loop until the page shown is `expected`, failing past ten seconds.
fn shows(browser: &mut Browser, expected: &[u8]) {
    let start = Instant::now();
    loop {
        browser.take();
        if browser.frame().is_some_and(|pixels| pixels == expected) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "not the expected picture");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Turn the loop until `find` matches in the page shown, failing past ten seconds.
pub(super) fn found(browser: &mut Browser, find: &str) {
    let start = Instant::now();
    loop {
        browser.take();
        browser.frame();
        let shown = browser.shown.as_ref().map(|s| s.doc.base().query_selector(find).unwrap().is_some());
        if shown == Some(true) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no {find}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Turn the loop until a page waits for its scripts.
pub(super) fn waits(browser: &mut Browser) {
    let start = Instant::now();
    while browser.waiting.is_none() {
        browser.take();
        assert!(start.elapsed() < Duration::from_secs(10), "no page waits");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether `find` matches in the page shown.
pub(super) fn has(browser: &Browser, find: &str) -> bool {
    browser.shown.as_ref().is_some_and(|s| s.doc.base().query_selector(find).unwrap().is_some())
}

/// A script that adds an element named `id` holding `text`.
pub(super) fn adds(id: &str, text: &str) -> String {
    format!("const e = document.createElement('p'); e.id = '{id}'; e.textContent = {text}; document.body.append(e);")
}

/// **A page its scripts build is the host's render of it with scripts**: an external script, a
/// `fetch()` and a timer 200 ms away. The switch shows it as the host renders it without, and back.
#[test]
fn a_page_its_scripts_build_is_the_hosts_render_and_the_switch_turns_them_off() {
    let dir = scratch("scripted");
    page(&dir, "page.html", "<p>Before.</p><script src=built.js></script>");
    let fetched = adds("fetched", "t");
    let built = format!(
        "{} fetch('data.txt').then((r) => r.text()).then((t) => {{ {fetched} }}); setTimeout(() => {{ {} }}, 200);",
        adds("built", "'built'"),
        adds("later", "'later'")
    );
    fs::write(dir.join("built.js"), built).unwrap();
    fs::write(dir.join("data.txt"), "fetched").unwrap();
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    let scripted = rendered_scripted(&dir, "page.html");
    shows(&mut browser, &scripted);
    let plain = rendered(&dir, "page.html", 0.0);
    assert!(plain != scripted, "the scripts built nothing the picture shows");
    browser.switch_scripts();
    assert!(!browser.scripts());
    shows(&mut browser, &plain);
    browser.switch_scripts();
    shows(&mut browser, &scripted);
    assert_eq!(browser.can_go(), (false, false), "the switch enters nothing in the history");
}

/// **Scripts off from the start, as `--no-scripts` asks**, build nothing.
#[test]
fn scripts_off_build_nothing() {
    let dir = scratch("unscripted");
    page(&dir, "page.html", &format!("<script>{}</script>", adds("built", "'built'")));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.set_scripts(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    assert!(settled(&mut browser) == rendered(&dir, "page.html", 0.0));
    assert!(!has(&browser, "#built"));
}

/// **A page waits for its scripts as its navigation**: the page before stays shown and the
/// history unentered until they come; Back cancels the wait, and Stop shows the page without them.
#[test]
fn a_page_waits_for_its_scripts_as_its_navigation() {
    let dir = scratch("waiting");
    page(&dir, "first.html", "<p>First.</p>");
    page(&dir, "slow.html", "<p>Slow.</p><script src=/slow/built.js></script>");
    fs::create_dir_all(dir.join("slow")).unwrap();
    fs::write(dir.join("slow/built.js"), adds("built", "'built'")).unwrap();
    let served = serve(dir.clone());
    let at = |file: &str| format!("http://127.0.0.1:{}/{file}", served.port);
    let mut browser = browser(false);
    browser.open(&at("first.html"));
    settled(&mut browser);

    browser.open(&at("slow.html"));
    browser.take();
    browser.frame();
    assert_eq!(browser.url(), at("first.html"), "the page before stays shown");
    assert!(browser.loading());
    assert_eq!(browser.can_go(), (false, false), "nothing entered yet");
    found(&mut browser, "#built");
    assert_eq!((browser.url().to_string(), browser.can_go()), (at("slow.html"), (true, false)));

    // Back, from a page waiting for its scripts, cancels the wait and enters nothing.
    page(&dir, "slow2.html", "<p>Slow again.</p><script src=/slow/built2.js></script>");
    fs::write(dir.join("slow/built2.js"), adds("built2", "'built2'")).unwrap();
    browser.open(&at("slow2.html"));
    waits(&mut browser);
    browser.back();
    settled(&mut browser);
    assert_eq!((browser.url().to_string(), browser.can_go()), (at("first.html"), (false, true)));
    browser.forward();
    settled(&mut browser);
    assert_eq!(browser.url(), at("slow.html"), "forward is the page before the wait, not the one waiting");

    // Stop shows a waiting page at once, without the scripts not come.
    page(&dir, "slow3.html", "<p>Slow once more.</p><script src=/slow/built3.js></script>");
    fs::write(dir.join("slow/built3.js"), adds("built3", "'built3'")).unwrap();
    browser.open(&at("slow3.html"));
    waits(&mut browser);
    browser.stop();
    assert_eq!(browser.url(), at("slow3.html"), "shown at once");
    browser.frame();
    assert!(!has(&browser, "#built3"), "without the script not come");
}

/// **`fetch()` reaches the page's own origin alone, at every hop**: another origin and a redirect
/// to one are refused unasked; the page's own is answered.
#[test]
fn fetch_reaches_the_pages_origin_alone() {
    let dir = scratch("origin");
    fs::write(dir.join("data.txt"), "data").unwrap();
    let mark = |id: &str| adds(id, "'x'");
    let served = serve(dir.clone());
    let script = format!(
        "fetch('data.txt').then(() => {{ {} }}); \
         fetch('http://localhost:{port}/data.txt').catch(() => {{ {} }}); \
         fetch('away').catch(() => {{ {} }});",
        mark("own"),
        mark("other"),
        mark("away"),
        port = served.port
    );
    page(&dir, "page.html", &format!("<script>{script}</script>"));
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    for id in ["#own", "#other", "#away"] {
        found(&mut browser, id);
    }
    assert_eq!((asked(&served, "/data.txt"), asked(&served, "/taken")), (1, 0), "nothing asked of another origin");
}

/// **A script reads no `HttpOnly` cookie, nor replaces or sets one, and a cookie it sets goes with
/// the page's requests**, under the path the page's cookies were set for.
#[test]
fn a_script_reads_no_http_only_cookie_and_its_own_go_out() {
    let dir = scratch("cookies");
    fs::write(dir.join("data.txt"), "data").unwrap();
    let script = format!(
        "document.cookie = 'script=1'; document.cookie = 'secret=stolen'; document.cookie = 'made=1; HttpOnly'; \
         {} fetch('/httponly/data.txt');",
        adds("read", "document.cookie")
    );
    page(&dir, "page.html", &format!("<script>{script}</script>"));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/httponly/page.html", served.port));
    found(&mut browser, "#read");
    let base = browser.shown.as_ref().unwrap().doc.base();
    let read = base.get_node(base.query_selector("#read").unwrap().unwrap()).unwrap().text_content();
    assert_eq!(read, "gate=1; script=1");
    drop(base);
    settled(&mut browser);
    let heard = served.heard.lock().unwrap();
    let sent = heard.iter().find(|h| h.path == "/httponly/data.txt").and_then(|h| h.header("cookie")).unwrap();
    assert_eq!(sent, "gate=1; secret=1; script=1");
}

/// **Storage is the origin's, kept across its pages, and another origin's is its own.**
#[test]
fn storage_is_the_origins_across_its_pages() {
    let dir = scratch("storage");
    page(&dir, "set.html", "<script>localStorage.kept = 'yes';</script>");
    page(&dir, "get.html", &format!("<script>{}</script>", adds("got", "String(localStorage.kept)")));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    let got = |browser: &mut Browser, host: &str| {
        let url = format!("http://{host}:{}/get.html", served.port);
        browser.open(&url);
        settled(browser);
        assert_eq!(browser.url(), url);
        let base = browser.shown.as_ref().unwrap().doc.base();
        base.get_node(base.query_selector("#got").unwrap().unwrap()).unwrap().text_content()
    };
    browser.open(&format!("http://127.0.0.1:{}/set.html", served.port));
    settled(&mut browser);
    assert_eq!(got(&mut browser, "127.0.0.1"), "yes");
    assert_eq!(got(&mut browser, "localhost"), "undefined");
}

/// **A page's timers wake the loop**: the next is among the times it names, and its work is done
/// when it comes.
#[test]
fn a_pages_timers_wake_the_loop() {
    let dir = scratch("timers");
    let listens = format!(
        "document.body.addEventListener('click', () => setTimeout(() => {{ {} }}, 300));",
        adds("later", "'later'")
    );
    page(&dir, "page.html", &format!("<div style='height:300px'></div><script>{listens}</script>"));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    settled(&mut browser);
    browser.take();
    click(&mut browser, 100, 100);
    let wake = browser.wake_at().expect("the timer is a time to wake at");
    assert!(wake > browser.now() && wake <= browser.now() + Duration::from_millis(300));
    assert!(!has(&browser, "#later"));
    found(&mut browser, "#later");
}

/// **A turn's time runs from when its page is built**: building a page is no script's.
#[test]
fn a_turns_time_runs_from_when_its_page_is_built() {
    let dir = scratch("built-turn");
    let long: String = (0..20_000).map(|n| format!("<p>{n}</p>")).collect();
    page(&dir, "page.html", &format!("{long}<script>{}</script>", adds("ran", "'ran'")));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    let start = Instant::now();
    while !browser.take() {
        assert!(start.elapsed() < Duration::from_secs(10), "no page built");
        std::thread::sleep(Duration::from_millis(5));
    }
    let built = Instant::now();
    assert!(browser.turn() + Duration::from_millis(20) >= built + libpage::LIMIT, "the build took the turn's time");
}

/// **A script that never ends is stopped at the limit**, and a module so before a top-level
/// `await`: each page shown with what it built, its stop said under `--report`, and the loop
/// answers after.
#[test]
fn a_script_that_never_ends_is_stopped_at_the_limit() {
    let dir = scratch("looping");
    page(&dir, "page.html", &format!("<script>{} while (true) {{}}</script>", adds("first", "'first'")));
    let module = format!("<script type=\"module\">{} for (;;) {{}} await 0;</script>", adds("first", "'first'"));
    page(&dir, "module.html", &module);
    page(&dir, "next.html", "<p>Next.</p>");
    let served = serve(dir.clone());
    let mut browser = browser(true);
    let stops = |browser: &Browser| browser.said.iter().filter(|l| l.contains("ran past its time limit")).count();
    for (file, said) in [("page.html", 1), ("module.html", 2)] {
        let started = Instant::now();
        browser.open(&format!("http://127.0.0.1:{}/{file}", served.port));
        settled(&mut browser);
        assert!(started.elapsed() >= libpage::LIMIT);
        assert!(has(&browser, "#first"));
        assert_eq!(stops(&browser), said, "{:?}", browser.said);
    }
    browser.open(&format!("http://127.0.0.1:{}/next.html", served.port));
    settled(&mut browser);
    assert!(browser.url().ends_with("/next.html"));
}

/// **A fetch made before the load event holds the page from settling; one made after does not**,
/// so a page polling its server forever still settles.
#[test]
fn a_fetch_before_load_holds_settling_and_one_after_does_not() {
    let dir = scratch("settling");
    page(&dir, "before.html", "<script>fetch('/wait700');</script>");
    page(&dir, "after.html", "<script>window.onload = () => setTimeout(() => fetch('/wait30000'), 0);</script>");
    let served = serve(dir.clone());
    let mut browser = browser(false);
    let started = Instant::now();
    browser.open(&format!("http://127.0.0.1:{}/before.html", served.port));
    settled(&mut browser);
    assert!(started.elapsed() >= Duration::from_millis(700), "settled before its fetch came");
    let started = Instant::now();
    browser.open(&format!("http://127.0.0.1:{}/after.html", served.port));
    settled_within(&mut browser, Duration::from_secs(10));
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// **A module's import is fetched while the window waits**, as the script layer asks for it.
#[test]
fn a_modules_import_is_fetched() {
    let dir = scratch("modules");
    fs::write(dir.join("value.js"), "export const value = 'imported';").unwrap();
    let module = format!("import {{ value }} from './value.js'; {}", adds("imported", "value"));
    page(&dir, "page.html", &format!("<script type=module>{module}</script>"));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    found(&mut browser, "#imported");
}

/// **An answer the cache keeps from another origin is not a script's**: a navigation's redirect
/// led to it, and the page's `fetch()` of the same URL is refused as a hop to it would be, though
/// the network is not asked again.
#[test]
fn an_answer_kept_from_another_origin_is_not_a_scripts() {
    let dir = scratch("kept");
    let script = "fetch('/kept-elsewhere').then(() => window.answered = 1).catch(() => {}).then(() => { \
                  const e = document.createElement('p'); e.id = window.answered ? 'answered' : 'refused'; \
                  document.body.append(e); });";
    page(&dir, "page.html", &format!("<script>{script}</script>"));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/kept-elsewhere", served.port));
    settled(&mut browser);
    assert!(browser.url().starts_with("http://localhost:"), "the redirect was followed: {}", browser.url());
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    found(&mut browser, "#refused");
    assert_eq!(asked(&served, "/kept-elsewhere"), 1, "the cache answered the script");
}

/// **A window's storage holds 16 MiB at most**: past it, the other origin handed its areas
/// longest ago is let go, never the one handed them, though it was handed them before the rest.
#[test]
fn a_windows_storage_lets_go_the_origin_used_longest_ago() {
    let dir = scratch("stores");
    let fill = "const big = 'x'.repeat(1310500); localStorage.big = big; sessionStorage.big = big;";
    page(&dir, "fill.html", &format!("<script>{fill}</script>"));
    page(&dir, "get.html", &format!("<script>{}</script>", adds("got", "String(localStorage.big?.length)")));
    let (first, second) = (serve(dir.clone()), serve(dir.clone()));
    let mut browser = browser(false);
    let mut open = |served: &servers::Serving, host: &str, file: &str| {
        let url = format!("http://{host}:{}/{file}", served.port);
        browser.open(&url);
        settled(&mut browser);
        assert_eq!(browser.url(), url);
        let base = browser.shown.as_ref().unwrap().doc.base();
        let got = base.query_selector("#got").unwrap();
        got.map(|at| base.get_node(at).unwrap().text_content()).unwrap_or_default()
    };
    let (a, b, c, d) = ((&first, "127.0.0.1"), (&first, "localhost"), (&second, "127.0.0.1"), (&second, "localhost"));
    for (served, host) in [a, b, c] {
        open(served, host, "fill.html");
    }
    assert_eq!(open(a.0, a.1, "get.html"), "1310500", "three origins' areas fit");
    open(d.0, d.1, "fill.html");
    assert_eq!(open(b.0, b.1, "get.html"), "1310500", "the origin handed its areas kept");
    assert_eq!(open(a.0, a.1, "get.html"), "1310500", "the origin handed its areas since kept");
    assert_eq!(open(c.0, c.1, "get.html"), "undefined", "the origin handed its areas longest ago let go");
}

/// **A module's import from a listener is held to the turn it runs in**, not to the last frame's: a
/// click after the page has drawn nothing for longer than the limit imports.
#[test]
fn an_import_from_a_listener_is_held_to_its_own_turn() {
    let dir = scratch("import-later");
    fs::write(dir.join("value.js"), "export const value = 'imported';").unwrap();
    let listens = format!(
        "document.body.addEventListener('click', () => import('./value.js').then((m) => {{ {} }}));",
        adds("imported", "m.value")
    );
    page(&dir, "page.html", &format!("<div style='height:300px'></div><script>{listens}</script>"));
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    settled(&mut browser);
    std::thread::sleep(libpage::LIMIT + Duration::from_millis(200));
    browser.take();
    click(&mut browser, 100, 100);
    found(&mut browser, "#imported");
}

/// **A module's import holds the window no longer than the turn's limit**, however long its server
/// takes to answer.
#[test]
fn an_import_holds_the_window_no_longer_than_the_limit() {
    let dir = scratch("import-slow");
    page(&dir, "page.html", "<script type=module>import '/wait6000';</script>");
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    let (start, mut longest) = (Instant::now(), Duration::ZERO);
    while browser.loading() || browser.shown.is_none() {
        browser.take();
        let turn = Instant::now();
        browser.frame();
        longest = longest.max(turn.elapsed());
        assert!(start.elapsed() < Duration::from_secs(20), "not settled");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(longest < libpage::LIMIT + Duration::from_millis(500), "a frame took {longest:?}");
}

/// **A turn whose scripts ran out of time wakes the loop at once**, for the work it left; a turn
/// that ran long for anything else does not.
#[test]
fn a_turn_that_ran_out_wakes_the_loop_at_once_and_a_slow_one_does_not() {
    let dir = scratch("left-over");
    let later = format!("Promise.resolve().then(() => {{ {} }});", adds("later", "'later'"));
    page(&dir, "loops.html", &format!("<script>setTimeout(() => {{ {later} for (;;) {{}} }}, 50);</script>"));
    page(&dir, "quiet.html", "<p>Quiet.</p>");
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/loops.html", served.port));
    let start = Instant::now();
    while !browser.due() || !browser.shown.as_ref().is_some_and(|s| s.doc.left_over()) {
        browser.take();
        browser.frame();
        assert!(start.elapsed() < Duration::from_secs(10), "no turn ran out");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!has(&browser, "#later"), "the job waits for the next turn");
    browser.take();
    browser.frame();
    assert!(has(&browser, "#later"));

    browser.open(&format!("http://127.0.0.1:{}/quiet.html", served.port));
    settled(&mut browser);
    browser.take();
    browser.frame();
    std::thread::sleep(libpage::LIMIT + Duration::from_millis(100));
    assert_eq!((browser.wake_at(), browser.due()), (None, false), "a turn past its time with no script left");
}
