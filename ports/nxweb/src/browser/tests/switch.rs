//! The `JS` switch and a page waiting for its scripts: the switch builds again what is shown or
//! coming, asking nothing again; a resize reaches a page waiting.

use super::scripts::{adds, found, has, waits};
use super::*;

/// The page's size as its document has it.
fn viewport(browser: &Browser) -> (u32, u32) {
    browser.shown.as_ref().unwrap().doc.base().viewport().window_size
}

/// **The switch pressed while a page waits for its scripts builds it again as the switch says**:
/// off, it is shown at once and its script never runs.
#[test]
fn the_switch_reaches_a_page_waiting_for_its_scripts() {
    let dir = scratch("switch-waiting");
    page(&dir, "slow.html", "<p>Slow.</p><script src=/slow/built.js></script>");
    fs::create_dir_all(dir.join("slow")).unwrap();
    fs::write(dir.join("slow/built.js"), adds("built", "'built'")).unwrap();
    let served = serve(dir.clone());
    let mut browser = browser(false);
    let url = format!("http://127.0.0.1:{}/slow.html", served.port);
    browser.open(&url);
    waits(&mut browser);
    browser.switch_scripts();
    assert!(!browser.scripts());
    settled(&mut browser);
    assert_eq!(browser.url(), url);
    std::thread::sleep(Duration::from_millis(800));
    browser.take();
    browser.frame();
    assert!(!has(&browser, "#built"), "its script ran with the switch off");
}

/// **The switch builds the page shown again from its answer, asking nothing again**, and keeps
/// where it was scrolled; pressed while a navigation is under way, it lets the navigation go on,
/// its page built as the switch says.
#[test]
fn the_switch_asks_nothing_again_and_lets_a_navigation_go_on() {
    let dir = scratch("switch-again");
    page(&dir, "page.html", "<div style='height:2000px'></div><script src=built.js></script>");
    fs::write(dir.join("built.js"), adds("built", "'built'")).unwrap();
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    settled(&mut browser);
    for _ in 0..3 {
        browser.key(&KeyEvent { window: 1, keycode: 108, pressed: KEY_DOWN, modifiers: 0, locks: 0 });
    }
    let scroll = browser.scrolled().0;
    assert!(scroll > 0.0);
    for on in [false, true, false] {
        browser.switch_scripts();
        settled(&mut browser);
        assert_eq!((browser.scripts(), has(&browser, "#built")), (on, on));
        assert_eq!(browser.scrolled().0, scroll, "the scroll kept");
    }
    assert_eq!(asked(&served, "/page.html"), 1, "the page asked again");

    // Switched on, the page shown would wait for its script, in the navigation's place.
    let coming = format!("http://127.0.0.1:{}/wait300", served.port);
    browser.open(&coming);
    browser.switch_scripts();
    settled(&mut browser);
    assert_eq!(browser.url(), coming, "the navigation under way dropped");
    assert!(matches!(browser.shown.as_ref().unwrap().doc, Doc::Scripted(_)), "built with scripts on");
}

/// **A resize reaches a page waiting for its scripts**, which is shown at the window's size.
#[test]
fn a_resize_reaches_a_page_waiting_for_its_scripts() {
    let dir = scratch("resize-waiting");
    page(&dir, "slow.html", "<p>Slow.</p><script src=/slow/built.js></script>");
    fs::create_dir_all(dir.join("slow")).unwrap();
    fs::write(dir.join("slow/built.js"), adds("built", "'built'")).unwrap();
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/slow.html", served.port));
    waits(&mut browser);
    browser.resize((800, 500));
    found(&mut browser, "#built");
    assert_eq!(viewport(&browser), (800, 500));
}
