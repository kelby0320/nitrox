//! What each answer is shown as, and where a page is drawn and scrolled.

use super::*;

/// **An image reached through a redirect, or named with a fragment, is shown**: Blitz matches an
/// answer to the image waiting for it by the URL it asked.
#[test]
fn an_image_through_a_redirect_or_with_a_fragment_is_shown() {
    let dir = scratch("hop");
    site(&dir);
    for (name, src) in [("direct", "dot.png"), ("hop", "hop"), ("fragment", "dot.png#x")] {
        page(&dir, &format!("{name}.html"), &format!("<img src={src}>"));
    }
    let served = serve(dir.clone());
    let shown = |name: &str| {
        let mut browser = browser(false);
        browser.open(&format!("http://127.0.0.1:{}/{name}.html", served.port));
        settled(&mut browser)
    };
    let direct = shown("direct");
    assert!(direct == rendered(&dir, "direct.html", 0.0), "the image itself");
    assert!(shown("hop") == direct, "an image through a redirect");
    assert!(shown("fragment") == direct, "an image with a fragment");
}

/// **A fragment is scrolled to and kept in the URL**: typed, led to by a redirect, and kept
/// through a redirect that names none (RFC 9110 § 10.2.2).
#[test]
fn a_fragment_is_scrolled_to_and_kept_through_a_redirect() {
    let dir = scratch("fragment");
    site(&dir);
    page(&dir, "frag.html", "<div style='height:2000px'></div><p id=deep>Deep</p><div style='height:2000px'></div>");
    let served = serve(dir.clone());
    let base = format!("http://127.0.0.1:{}", served.port);
    let mut browser = browser(false);
    for asked in ["/frag.html#deep", "/tofrag", "/hopfrag#deep"] {
        browser.open(&format!("{base}{asked}"));
        settled(&mut browser);
        assert_eq!(browser.url(), format!("{base}/frag.html#deep"), "{asked}");
        assert_eq!(browser.scrolled().0, 24.0 + 2000.0 + 16.0, "{asked} scrolled to its fragment");
    }
}

/// **`file:` and `data:` are shown by their type**, as an answer over HTTP is: text in a `pre`, an
/// image in an `img`, HTML as it is.
#[test]
fn a_local_answer_is_shown_by_its_type() {
    let dir = scratch("local");
    site(&dir);
    fs::write(dir.join("note.txt"), "<b>bold</b>").unwrap();
    fs::write(dir.join("empty.html"), "").unwrap();
    let file = |name: &str| format!("file://{}/{name}", dir.display());
    let mut browser = browser(false);
    let mut shows = |url: &str, element: &str| {
        browser.open(url);
        settled(&mut browser);
        let doc = browser.shown.as_ref().unwrap().doc.base();
        (doc.query_selector(element).unwrap().is_some(), doc.query_selector("b").unwrap().is_some())
    };
    assert_eq!(shows("data:text/plain,%3Cb%3Ebold%3C/b%3E", "pre"), (true, false), "data: text");
    assert_eq!(shows(&file("note.txt"), "pre"), (true, false), "a text file");
    assert_eq!(shows(&file("dot.png"), "img"), (true, false), "an image file");
    assert_eq!(shows("data:text/html,%3Cb%3Ebold%3C/b%3E", "b"), (true, true), "data: HTML");
}

/// **`about:blank` is a blank page of ours, and an empty local file a blank page, not a failure.**
#[test]
fn about_blank_and_an_empty_file_are_blank() {
    let dir = scratch("blank");
    fs::write(dir.join("empty.html"), "").unwrap();
    for url in [String::from("about:blank"), format!("file://{}/empty.html", dir.display())] {
        let mut browser = browser(false);
        browser.open(&url);
        let pixels = settled(&mut browser);
        assert_eq!(browser.url(), url);
        assert!(pixels.iter().all(|&b| b == 255), "{url} is white");
    }
}

/// **A path typed after `file:` alone is opened as a file**, not taken for a host.
#[test]
fn a_file_url_typed_with_one_slash_is_opened() {
    let dir = scratch("typed");
    site(&dir);
    let mut browser = browser(false);
    browser.open(&format!("file:{}/index.html", dir.display()));
    settled(&mut browser);
    assert_eq!(browser.title(), "Index");
}

/// **An answer's page**: an error with no body says its status, and `text/plain` is text.
#[test]
fn an_error_with_no_body_says_its_status_and_text_is_text() {
    let kept = |kind: &str, body: &str| Kept {
        url: String::from("http://x/"),
        kind: Some(kind.to_string()),
        body: Arc::new(body.as_bytes().to_vec()),
    };
    assert_eq!(page_of(404, &kept("text/html", "")), crate::pages::failed("http://x/", "the server answered 404"));
    assert_eq!(page_of(404, &kept("text/html", "<p>gone</p>")), "<p>gone</p>");
    assert_eq!(page_of(200, &kept("text/plain; charset=utf-8", "<b>")), crate::pages::text("<b>"));
}

/// **A page laid out again at a new size is the host's render at it**, and a size given again keeps
/// its scroll.
#[test]
fn a_resize_lays_the_page_out_again() {
    let dir = scratch("resize");
    site(&dir);
    let served = serve(dir.clone());
    let mut browser = browser(false);
    browser.open(&format!("http://127.0.0.1:{}/second.html", served.port));
    settled(&mut browser);
    browser.resize((400, 300));
    let pixels = browser.frame().unwrap().to_vec();
    assert!(pixels == rendered_at(&dir, "second.html", 0.0, (400, 300)), "the host's render at 400 by 300");
    browser.scroll_to(300.0);
    browser.frame();
    browser.resize((400, 300));
    browser.frame();
    assert_eq!(browser.scrolled().0, 300.0, "the same size again keeps the scroll");
}
