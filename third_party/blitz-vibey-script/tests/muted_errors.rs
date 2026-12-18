//! Nitrox: an error of another origin's script is muted for the page, as browsers mute it, and
//! kept whole for the embedder; the origin is that of the URL its answer came from. A module of
//! another origin is refused unsent.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use blitz_dom::{Document, DocumentConfig};
use blitz_traits::events::{DomEvent, EventDispatchSource};
use blitz_vibey_script::{FetchError, Fetched, ScriptDocument, ScriptFetcher};
use keyboard_types::Modifiers;
use url::Url;

/// What a page asked its fetcher for: each URL, and the origin each hop was held to.
type Asked = Rc<RefCell<Vec<(String, Option<url::Origin>)>>>;

/// Scripts served by URL, a redirect's where `REDIRECTS` names it; what was asked kept.
struct Served(HashMap<&'static str, &'static str>, Asked);

/// URLs whose answers come from another.
const REDIRECTS: [(&str, &str); 2] = [
    ("https://a.example/hop.js", "https://b.example/token.js"),
    ("https://a.example/hop.mjs", "https://b.example/exports.mjs"),
];

impl ScriptFetcher for Served {
    fn fetch(&self, url: &Url, origin: Option<&url::Origin>) -> Result<Fetched, FetchError> {
        self.1.borrow_mut().push((url.to_string(), origin.cloned()));
        let to = REDIRECTS.iter().find(|(from, _)| *from == url.as_str());
        let url = to.map_or(url.clone(), |(_, to)| Url::parse(to).unwrap());
        let text = self.0.get(url.as_str()).map(|code| code.to_string());
        let text = text.ok_or_else(|| FetchError::InvalidData(format!("not served: {url}")))?;
        Ok(Fetched { url, text })
    }
}

/// A page at `https://a.example/` running `scripts` after one that says, by message, what each
/// error it hears of tells it.
fn page(scripts: &str) -> ScriptDocument {
    page_asking(scripts, &Asked::default())
}

/// [`page`], what it asks kept in `asked`.
fn page_asking(scripts: &str, asked: &Asked) -> ScriptDocument {
    let served = Served(
        HashMap::from([
            (
                "https://b.example/exports.mjs",
                "export const secret = 'exported_secret';",
            ),
            ("https://a.example/own.mjs", "export const own = 'own';"),
            ("https://b.example/token.js", "sessionToken_9f8e7d"),
            (
                "https://b.example/broken.js",
                "{\"user\": \"alice\", \"back\": 1}",
            ),
            (
                "https://b.example/listens.js",
                "b.addEventListener('click', () => { listenerSecret_42; });",
            ),
            ("https://a.example/own.js", "ownToken_1234"),
        ]),
        asked.clone(),
    );
    let html = format!(
        "<html><head><script>window.onerror = (m, s, l, c, e) => \
         __blitz_send_message(m + '|' + (e === null ? 'null' : 'error'));</script>{scripts}\
         </head><body><button id=b>b</button></body></html>"
    );
    let config = DocumentConfig {
        base_url: Some("https://a.example/".into()),
        ..Default::default()
    };
    let mut doc = ScriptDocument::from_html(&html, config).with_fetcher(served);
    doc.execute_scripts();
    doc
}

#[test]
fn an_error_in_another_origins_script_is_muted_and_kept_whole() {
    let mut doc = page("<script src='https://b.example/token.js'></script>");
    assert_eq!(doc.take_messages(), ["Script error.|null"]);
    let errors = doc.take_js_errors();
    assert!(errors[0].contains("sessionToken_9f8e7d"), "{errors:?}");
}

#[test]
fn a_parse_error_in_another_origins_script_is_muted() {
    let mut doc = page("<script src='https://b.example/broken.js'></script>");
    assert_eq!(doc.take_messages(), ["Script error.|null"]);
    assert_eq!(doc.take_js_errors().len(), 1);
}

#[test]
fn an_error_thrown_later_in_another_origins_code_is_muted() {
    let mut doc = page("<script src='https://b.example/listens.js'></script>");
    assert_eq!(doc.take_messages(), Vec::<String>::new());
    let click = {
        let inner = doc.inner();
        let b = inner.query_selector("#b").unwrap().unwrap();
        DomEvent::new(
            b,
            inner
                .get_node(b)
                .unwrap()
                .synthetic_click_event(Modifiers::empty()),
            EventDispatchSource::UserAgent,
            doc.clock_now(),
        )
    };
    doc.dispatch_dom_event(click);
    assert_eq!(doc.take_messages(), ["Script error.|null"]);
    let errors = doc.take_js_errors();
    assert!(errors[0].contains("listenerSecret_42"), "{errors:?}");
}

#[test]
fn an_error_in_the_pages_own_scripts_is_told() {
    let mut doc =
        page("<script src='https://a.example/own.js'></script><script>inlineToken_5678</script>");
    assert_eq!(
        doc.take_messages(),
        [
            "ownToken_1234 is not defined|error",
            "inlineToken_5678 is not defined|error"
        ]
    );
}

#[test]
fn a_script_whose_answer_came_from_another_origin_is_muted() {
    let mut doc = page("<script src='https://a.example/hop.js'></script>");
    assert_eq!(doc.take_messages(), ["Script error.|null"]);
}

#[test]
fn a_module_of_another_origin_is_refused_unsent() {
    let asked = Asked::default();
    let mut doc = page_asking(
        "<script type=module src='https://b.example/broken.js'></script>\
         <script type=module>import 'https://b.example/broken.js';</script>\
         <script>import('https://b.example/exports.mjs').then((m) => __blitz_send_message(m.secret), \
         (e) => __blitz_send_message('refused ' + e.message));</script>",
        &asked,
    );
    assert_eq!(doc.external_script_urls(), Vec::new());
    let told = doc.take_messages().join(" ");
    assert!(told.contains("refused failed to fetch module"), "{told}");
    assert!(
        !told.contains("alice") && !told.contains("exported_secret"),
        "{told}"
    );
    assert_eq!(asked.borrow().len(), 0, "{:?}", asked.borrow());
}

#[test]
fn a_module_whose_answer_came_from_another_origin_is_refused() {
    let mut doc = page(
        "<script type=module src='https://a.example/hop.mjs'></script>\
         <script>import('/hop.mjs').then((m) => __blitz_send_message(m.secret), \
         () => __blitz_send_message('refused'));</script>",
    );
    assert_eq!(doc.take_messages(), ["refused"]);
    let errors = doc.take_js_errors();
    assert!(
        errors[0].contains("failed to fetch script https://a.example/hop.mjs"),
        "{errors:?}"
    );
}

#[test]
fn a_modules_fetch_is_held_to_the_documents_origin_and_a_classic_scripts_is_not() {
    let asked = Asked::default();
    let mut doc = page_asking(
        "<script type=module src='https://a.example/own.mjs'></script>\
         <script src='https://a.example/own.js'></script>",
        &asked,
    );
    let a = Url::parse("https://a.example/").unwrap().origin();
    let urls = doc.external_script_urls();
    assert_eq!(
        urls.iter().map(|(_, o)| o.clone()).collect::<Vec<_>>(),
        [Some(a.clone()), None]
    );
    assert_eq!(
        asked
            .borrow()
            .iter()
            .map(|(_, o)| o.clone())
            .collect::<Vec<_>>(),
        [Some(a), None]
    );
    assert_eq!(doc.take_messages(), ["ownToken_1234 is not defined|error"]);
}
