//! Nitrox: an error of another origin's script is muted for the page, as browsers mute it, and
//! kept whole for the embedder.

use std::collections::HashMap;

use blitz_dom::{Document, DocumentConfig};
use blitz_traits::events::{DomEvent, EventDispatchSource};
use blitz_vibey_script::{FetchError, ScriptDocument, ScriptFetcher};
use keyboard_types::Modifiers;
use url::Url;

/// Scripts served by URL.
struct Served(HashMap<&'static str, &'static str>);

impl ScriptFetcher for Served {
    fn fetch(&self, url: &Url) -> Result<String, FetchError> {
        self.0
            .get(url.as_str())
            .map(|code| code.to_string())
            .ok_or_else(|| FetchError::InvalidData(format!("not served: {url}")))
    }
}

/// A page at `https://a.example/` running `scripts` after one that says, by message, what each
/// error it hears of tells it.
fn page(scripts: &str) -> ScriptDocument {
    let served = Served(HashMap::from([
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
    ]));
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
