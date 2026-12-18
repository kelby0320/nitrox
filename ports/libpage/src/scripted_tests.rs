//! A page whose scripts run, as the host renders it for a gate.

use std::fs;
use std::time::Instant;

use crate::{Input, LIMIT, Level, Page, TIMERS_MAX, TIMERS_WITHIN, render};

const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");

/// Text and a gradient, so a picture holds the colours [`render`] asks of one.
const INKED: &str =
    "<p>Text in DejaVu Sans.</p><div style='height:40px;background:conic-gradient(red,lime,blue,red)'></div>";

/// The box of the element `find` names in `html` rendered with its scripts or without, if any.
fn found(html: &str, scripts: bool, input: &[Input], url: Option<&str>, find: &str) -> Option<[f64; 4]> {
    let html = format!("{INKED}{html}");
    let page = Page { scripts, input, url, find: Some(find), size: (400, 300), ..Page::new(&html) };
    render(&page, ASSETS, Level::new()).unwrap().found
}

/// **`<noscript>` is hidden while scripts run, and shown without them**: Blitz hides it under
/// `@media (scripting)`, which Stylo's Servo build does not evaluate. No picture can hold this,
/// the host's render taking the same rule.
#[test]
fn noscript_is_hidden_while_scripts_run_and_shown_without() {
    let html = "<noscript><p id=n style='height:30px'>no scripts</p></noscript>";
    let height = |scripts| found(html, scripts, &[], None, "#n").map_or(0.0, |[_, _, _, h]| h);
    assert_eq!((height(false), height(true)), (30.0, 0.0));
}

/// **A page's scripts build it, and its timers run on virtual time**, a timer 200 ms away among
/// them, before the picture.
#[test]
fn a_pages_scripts_build_it_and_its_timers_run() {
    let html = "<script>const p = document.createElement('p'); p.id = 'built'; document.body.append(p);
        setTimeout(() => { const q = document.createElement('p'); q.id = 'later'; q.textContent = 'later';
        document.body.append(q); }, 200);</script>";
    assert!(found(html, false, &[], None, "#built").is_none());
    assert!(found(html, true, &[], None, "#built").is_some());
    assert!(found(html, true, &[], None, "#later").is_some(), "the timer ran");
}

/// **`innerHTML` is parsed**, the document given Blitz's HTML parser as `nxweb`'s is.
#[test]
fn inner_html_is_parsed() {
    let html = "<ul id=u></ul><script>u.innerHTML = '<li id=made>made</li>';</script>";
    assert!(found(html, true, &[], None, "#made").is_some());
}

/// **A page of an origin has storage, and one of none is denied it**, as `nxweb` gives it.
#[test]
fn a_page_of_an_origin_has_storage() {
    let html = "<script>localStorage.setItem('k', 'stored'); const p = document.createElement('p');
        p.id = localStorage.getItem('k'); document.body.append(p);</script>";
    assert!(found(html, true, &[], Some("file:///nowhere/page.html"), "#stored").is_some());
    assert!(found(html, true, &[], None, "#stored").is_none(), "storage for a page of no origin");
}

/// **A click and typed text reach the page as `nxweb` gives them**: the field takes the keyboard,
/// its text, and Enter.
#[test]
fn a_click_and_typed_text_reach_the_page() {
    let html = "<input id=i style='position:absolute;left:10px;top:80px;width:200px;height:30px'><script>
        i.addEventListener('keydown', (e) => { if (e.key === 'Enter') {
            const p = document.createElement('p'); p.id = i.value; p.textContent = i.value;
            document.body.append(p); } });</script>";
    let input = [Input::Click(20.0, 90.0), Input::Type("typed\n")];
    assert!(found(html, true, &input, None, "#typed").is_some());
    assert!(found(html, true, &input[1..], None, "#typed").is_none(), "nothing typed without the click");
}

/// **A page's scripts and `fetch()`es are read beside it**, as its other resources are.
#[test]
fn a_pages_scripts_and_fetches_are_read_beside_it() {
    let dir = std::env::temp_dir().join(format!("libpage-scripted-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("data.txt"), "fetched").unwrap();
    fs::write(
        dir.join("page.js"),
        "fetch('data.txt').then((r) => r.text()).then((t) => {
            const p = document.createElement('p'); p.id = t; document.body.append(p); });",
    )
    .unwrap();
    let url = format!("file://{}/page.html", dir.display());
    assert!(found("<script src='page.js'></script>", true, &[], Some(&url), "#fetched").is_some());
    let _ = fs::remove_dir_all(&dir);
}

/// **A script that never ends is stopped at the limit, and the page drawn with what it built.**
#[test]
fn a_script_that_never_ends_is_stopped_and_the_page_drawn() {
    let started = Instant::now();
    let html = "<script>const p = document.createElement('p'); p.id = 'first'; document.body.append(p);
        while (true) {}</script>";
    assert!(found(html, true, &[], None, "#first").is_some());
    assert!(started.elapsed() >= LIMIT, "it ran to its limit");
}

/// **A `fetch()` a timer starts is answered before the picture**: its answer comes after the poll
/// that ran the timer had settled its answers, so the render polls again while answers wait.
#[test]
fn a_fetch_a_timer_starts_is_answered_before_the_picture() {
    let html = "<script>setTimeout(() => fetch('data:,late').then((r) => r.text()).then((t) => {
        const p = document.createElement('p'); p.id = t; document.body.append(p); }), 100);</script>";
    assert!(found(html, true, &[], None, "#late").is_some());
}

/// A script that adds an element named `id`, in a function `mark` the page's other scripts call.
const MARK: &str = "<script>const mark = (id) => { const p = document.createElement('p'); p.id = id; \
                    p.textContent = id; document.body.append(p); };</script>";

/// **Timers run while due within [`TIMERS_WITHIN`], [`TIMERS_MAX`] of them at most**, each bound
/// held at its neighbours: an endless interval ends the render.
#[test]
fn timers_run_within_their_bounds() {
    let within = TIMERS_WITHIN.as_millis();
    let html = format!(
        "{MARK}<script>setTimeout(() => mark('at'), {within}); setTimeout(() => mark('past'), {});</script>",
        within + 1
    );
    assert!(found(&html, true, &[], None, "#at").is_some());
    assert!(found(&html, true, &[], None, "#past").is_none());
    let html = format!("{MARK}<script>let n = 0; setInterval(() => mark('n' + ++n), 1);</script>");
    assert!(found(&html, true, &[], None, &format!("#n{TIMERS_MAX}")).is_some());
    assert!(found(&html, true, &[], None, &format!("#n{}", TIMERS_MAX + 1)).is_none());
}

/// **The timers an input sets run before the picture**, as those of the load do.
#[test]
fn an_inputs_timers_run_before_the_picture() {
    let html = format!(
        "{MARK}<div id=d style='height:200px'></div><script>d.addEventListener('click', () => setTimeout(() => mark('later'), 100));</script>"
    );
    assert!(found(&html, true, &[Input::Click(20.0, 100.0)], None, "#later").is_some());
}

/// **A scripted page is drawn scrolled as asked**, what it finds placed in the window's points.
#[test]
fn a_scripted_page_is_drawn_scrolled() {
    let html = format!(
        "<div style='height:150px'></div>{INKED}<p id=p style='height:20px'>p</p><div style='height:600px'></div>"
    );
    let top = |scroll| {
        let page = Page { scripts: true, find: Some("#p"), size: (400, 300), scroll, ..Page::new(&html) };
        render(&page, ASSETS, Level::new()).unwrap().found.map(|[_, y, _, _]| y)
    };
    let (unscrolled, scrolled) = (top(0.0).unwrap(), top(100.0).unwrap());
    assert_eq!(unscrolled - scrolled, 100.0);
}

/// **A click and keys reach the page whole, as `nxweb` gives them**: the pointer moved there, then
/// pressed and released, at the page's point under it however the page is scrolled; each key
/// pressed and released, Enter by its code.
#[test]
fn a_click_and_keys_reach_the_page_whole() {
    let html = format!(
        "{MARK}<div style='height:600px'></div>\
         <input id=i style='position:absolute;left:10px;top:380px;width:200px;height:30px'><script>
         i.addEventListener('pointermove', () => mark('moved'), {{ once: true }});
         i.addEventListener('click', () => mark('clicked'));
         i.addEventListener('keyup', () => mark('released'), {{ once: true }});
         i.addEventListener('keydown', (e) => {{ if (e.code === 'Enter') mark('enter'); }});
         window.scrollTo(0, 300);</script>"
    );
    let input = [Input::Click(20.0, 90.0), Input::Type("a\n")];
    for id in ["#moved", "#clicked", "#released", "#enter"] {
        assert!(found(&html, true, &input, None, id).is_some(), "no {id}");
    }
}

/// **A turn leaves no deadline behind it**: a script run after one, once its limit has passed, is
/// not stopped.
#[test]
fn a_turn_leaves_no_deadline_behind() {
    let mut doc = crate::scripted("<p>turns</p>", blitz_dom::DocumentConfig::default());
    crate::in_turn(&mut doc, |doc| doc.execute_scripts());
    std::thread::sleep(LIMIT + std::time::Duration::from_millis(50));
    doc.eval("let s = 0; for (let i = 0; i < 5000; i++) { s += i; }");
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
}
