//! A page's scripts and other origins: another origin's classic script runs muted, known by where
//! its answer came from; a module of another origin is refused unsent, at every hop.

use super::scripts::{adds, found, has};
use super::*;

/// The page `body` makes, after a script that keeps each error the page hears of in `#heard`.
fn hearing(dir: &Path, name: &str, body: &str) {
    let listens = "window.onerror = (m) => { const e = document.createElement('p'); e.id = 'heard'; \
                   e.textContent = (document.getElementById('heard')?.textContent ?? '') + m + ';'; \
                   document.getElementById('heard')?.remove(); document.body.append(e); };";
    page(dir, name, &format!("<script>{listens}</script>{body}"));
}

/// What the page shown heard of its errors, `""` if nothing.
fn heard(browser: &Browser) -> String {
    let Some(shown) = &browser.shown else { return String::new() };
    let base = shown.doc.base();
    let heard = base.query_selector("#heard").unwrap();
    heard.map(|at| base.get_node(at).unwrap().text_content()).unwrap_or_default()
}

/// **An error of a script whose answer came from another origin is muted**, though the page named
/// it by a URL of its own that redirected there: the origin is the answer's.
#[test]
fn a_script_redirected_to_another_origin_has_its_errors_muted() {
    let dir = scratch("redirected");
    hearing(
        &dir,
        "page.html",
        &format!("<script src=/kept-elsewhere></script><script>{}</script>", adds("done", "'d'")),
    );
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    found(&mut browser, "#done");
    assert_eq!(asked(&served, "/kept.txt"), 1, "the redirect was followed");
    assert_eq!(heard(&browser), "Script error.;");
}

/// **A module of another origin is refused unsent**, by `src`, by a static import and by a dynamic
/// one, and so is a module of the page's origin whose answer redirects to another: the page hears
/// nothing of the other site's answer, and the other site is asked nothing.
#[test]
fn a_module_of_another_origin_is_refused_unsent() {
    let dir = scratch("modules-elsewhere");
    fs::create_dir_all(dir.join("secret")).unwrap();
    fs::write(dir.join("secret/one.txt"), "Welcome alice_secret, your balance").unwrap();
    fs::write(dir.join("secret/two.txt"), "Welcome bob_secret, your balance").unwrap();
    fs::write(dir.join("secret/three.txt"), "Welcome carol_secret, your balance").unwrap();
    let served = serve(dir.clone());
    let other = format!("http://localhost:{}", served.port);
    let caught = "(x) => { const e = document.createElement('p'); e.id = 'caught'; e.textContent = x.message; \
                  document.body.append(e); }";
    let body = format!(
        "<script type=module src='{other}/secret/one.txt'></script>\
         <script type=module src=/away></script>\
         <script type=module>import '{other}/secret/two.txt';</script>\
         <script type=module>import '/kept-elsewhere';</script>\
         <script>import('{other}/httponly/secret/three.txt').catch({caught});</script>"
    );
    hearing(&dir, "page.html", &body);
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/page.html", served.port));
    found(&mut browser, "#caught");
    settled(&mut browser);
    let base = browser.shown.as_ref().unwrap().doc.base();
    let caught = base.get_node(base.query_selector("#caught").unwrap().unwrap()).unwrap().text_content();
    drop(base);
    let told = format!("{} {caught}", heard(&browser));
    assert!(!told.contains("_secret") && !told.contains("balance"), "the page read the other site: {told}");
    let other_asked = ["/secret/one.txt", "/secret/two.txt", "/httponly/secret/three.txt", "/taken", "/kept.txt"];
    let other_asked: Vec<usize> = other_asked.iter().map(|path| asked(&served, path)).collect();
    assert_eq!(other_asked, [0, 0, 0, 0, 0], "another origin was asked");
    assert!(has(&browser, "#caught"));
}
