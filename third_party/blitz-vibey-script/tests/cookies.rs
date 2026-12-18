//! Nitrox: `document.cookie`, through the embedder's cookie jar.

use std::cell::RefCell;
use std::rc::Rc;

use blitz_dom::DocumentConfig;
use blitz_vibey_script::{ScriptCookies, ScriptDocument};
use url::Url;

/// A jar that answers every read with `held`, and records what it is asked.
#[derive(Clone, Default)]
struct Jar(Rc<RefCell<Vec<String>>>);

impl ScriptCookies for Jar {
    fn read(&self, url: &Url) -> String {
        self.0.borrow_mut().push(format!("read {url}"));
        "a=1; b=2".into()
    }

    fn write(&self, url: &Url, line: &str) {
        self.0.borrow_mut().push(format!("write {url} {line}"));
    }
}

fn page(url: &str, jar: Option<&Jar>) -> ScriptDocument {
    let config = DocumentConfig {
        base_url: Some(url.into()),
        ..Default::default()
    };
    let doc = ScriptDocument::from_html(
        "<script>__blitz_send_message(document.cookie); document.cookie = 'c=3; Path=/';</script>",
        config,
    );
    let mut doc = match jar {
        Some(jar) => doc.with_cookies(jar.clone()),
        None => doc,
    };
    doc.execute_scripts();
    doc
}

#[test]
fn a_page_reads_and_sets_cookies_for_its_url_through_the_jar() {
    let jar = Jar::default();
    let mut doc = page("https://a.example/dir/page.html", Some(&jar));
    assert_eq!(doc.take_messages(), ["a=1; b=2"]);
    assert_eq!(
        *jar.0.borrow(),
        [
            "read https://a.example/dir/page.html",
            "write https://a.example/dir/page.html c=3; Path=/"
        ]
    );
}

#[test]
fn a_page_of_no_http_url_reads_none_and_sets_nothing() {
    for url in ["data:text/html,x", "about:blank", "file:///tmp/page.html"] {
        let jar = Jar::default();
        let mut doc = page(url, Some(&jar));
        assert_eq!(doc.take_messages(), [""], "{url}");
        assert!(jar.0.borrow().is_empty(), "{url}");
    }
}

#[test]
fn a_page_with_no_jar_reads_none() {
    let mut doc = page("https://a.example/", None);
    assert_eq!(doc.take_messages(), [""]);
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
}
