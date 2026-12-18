//! Nitrox: `fetch()` is asynchronous, held to the document's origin, and answered through the
//! embedder's hook at the document's next poll.

use std::cell::RefCell;
use std::rc::Rc;

use blitz_dom::{Document, DocumentConfig};
use blitz_vibey_script::{
    FetchAnswer, FetchError, ScriptDocument, ScriptFetcher, ScriptRequest, ScriptResponse,
};
use url::Url;

/// A hook that holds each request until the test answers it.
#[derive(Clone, Default)]
struct Held(Rc<RefCell<Vec<(ScriptRequest, FetchAnswer)>>>);

impl ScriptFetcher for Held {
    fn fetch(&self, url: &Url) -> Result<String, FetchError> {
        Err(FetchError::InvalidData(format!(
            "{url} asked synchronously"
        )))
    }

    fn fetch_async(&self, request: ScriptRequest, answer: FetchAnswer) {
        self.0.borrow_mut().push((request, answer));
    }
}

impl Held {
    /// The request numbered `n` in the order asked, answered with `text`.
    fn answer(&self, n: usize, text: &str) {
        let (request, answer) = self.0.borrow_mut().remove(n);
        answer.send(Ok(ScriptResponse {
            status: 200,
            url: request.url.to_string(),
            headers: vec![("Content-Type".into(), "text/plain".into())],
            text: text.into(),
        }));
    }
}

/// A page at `https://a.example/dir/page.html` running `script`, fetching through `held`.
fn page(script: &str, held: &Held) -> ScriptDocument {
    let config = DocumentConfig {
        base_url: Some("https://a.example/dir/page.html".into()),
        ..Default::default()
    };
    let html = format!("<html><body><script>{script}</script></body></html>");
    let mut doc = ScriptDocument::from_html(&html, config).with_fetcher(held.clone());
    doc.execute_scripts();
    doc
}

const SAY: &str = "const say = (what) => (r) => r.text().then((t) => __blitz_send_message(what + ' ' + t + ' ' + r.headers.get('content-type')));";

#[test]
fn answers_settle_at_the_next_poll_in_the_order_they_came() {
    let held = Held::default();
    let mut doc = page(
        &format!("{SAY} fetch('one').then(say('one')); fetch('/two').then(say('two'));"),
        &held,
    );
    let asked: Vec<String> = held
        .0
        .borrow()
        .iter()
        .map(|(r, _)| r.url.to_string())
        .collect();
    assert_eq!(
        asked,
        ["https://a.example/dir/one", "https://a.example/two"]
    );
    held.answer(1, "2");
    held.answer(0, "1");
    assert_eq!(
        doc.take_messages(),
        Vec::<String>::new(),
        "nothing before the poll"
    );
    doc.poll(None);
    assert_eq!(
        doc.take_messages(),
        ["two 2 text/plain", "one 1 text/plain"]
    );
}

#[test]
fn the_hook_is_handed_the_pages_origin() {
    let held = Held::default();
    page("fetch('x', { method: 'head' });", &held);
    let held = held.0.borrow();
    let (request, _) = &held[0];
    assert_eq!(request.method, "HEAD");
    assert!(
        request.before_load,
        "made by the page's script, before its load event"
    );
    let origin = Url::parse("https://a.example/").unwrap().origin();
    assert_eq!(request.origin, Some(origin));
}

#[test]
fn another_origin_is_refused_unsent() {
    let held = Held::default();
    let mut doc = page(
        "for (const to of ['https://b.example/', 'http://a.example/', 'https://a.example:444/']) \
         fetch(to).catch((e) => __blitz_send_message(e.name));",
        &held,
    );
    assert!(held.0.borrow().is_empty(), "nothing sent");
    doc.poll(None);
    assert_eq!(doc.take_messages(), ["TypeError", "TypeError", "TypeError"]);
}

#[test]
fn a_network_error_rejects_and_data_is_answered_here() {
    let held = Held::default();
    let mut doc = page(
        "fetch('gone').catch((e) => __blitz_send_message(e.name + ': ' + e.message)); \
         fetch('data:,here').then((r) => r.text()).then((t) => __blitz_send_message(t));",
        &held,
    );
    let (_, answer) = held.0.borrow_mut().remove(0);
    answer.send(Err("the network is down".into()));
    doc.poll(None);
    // The rejection's handler is a job nearer than the text's, so order is not asked.
    let mut said = doc.take_messages();
    said.sort();
    assert_eq!(said, ["TypeError: the network is down", "here"]);
}

#[test]
fn past_the_deadline_answers_wait_for_the_next_poll() {
    let held = Held::default();
    let mut doc = page(
        "fetch('one').then((r) => __blitz_send_message(String(r.status)));",
        &held,
    );
    held.answer(0, "1");
    doc.set_deadline(Some(std::time::Instant::now()));
    doc.poll(None);
    assert_eq!(doc.take_messages(), Vec::<String>::new());
    assert_eq!(doc.fetches_waiting(), 1, "the answer is not taken");
    doc.set_deadline(None);
    doc.poll(None);
    assert_eq!(doc.fetches_waiting(), 0);
    assert_eq!(doc.take_messages(), ["200"]);
}

#[test]
fn the_natives_behind_fetch_are_out_of_reach() {
    let held = Held::default();
    let mut doc = page(
        "__blitz_send_message(typeof __blitz_fetch_sync + ' ' + typeof __blitz_fetch_register); \
         try { __blitz_fetch_start('https://b.example/', 'GET'); } \
         catch (e) { __blitz_send_message(e.name); }",
        &held,
    );
    assert!(held.0.borrow().is_empty(), "nothing sent");
    assert_eq!(doc.take_messages(), ["undefined undefined", "TypeError"]);
}

#[test]
fn a_fetch_made_once_the_page_has_loaded_says_so() {
    let held = Held::default();
    page(
        "fetch('before'); window.addEventListener('load', () => fetch('at-load'));",
        &held,
    );
    let said: Vec<(String, bool)> = held
        .0
        .borrow()
        .iter()
        .map(|(r, _)| (r.url.path().to_string(), r.before_load))
        .collect();
    assert_eq!(
        said,
        [("/dir/before".into(), true), ("/dir/at-load".into(), false)]
    );
}
