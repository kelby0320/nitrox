//! The pages of `nxweb`'s own: `about:blank`, an error said, and an answer that is not a page shown
//! as one.

/// `about:blank`.
pub const BLANK: &str = "<!DOCTYPE html><html><head><title></title></head><body></body></html>";

/// An answer's own text, escaped for HTML.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// A page of ours saying `heading` and `said`, titled `title`.
fn ours(title: &str, heading: &str, said: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><title>{}</title><style>body {{ font-family: sans-serif; margin: 48px; \
         color: #333 }} h1 {{ font-size: 22px }} p {{ font-size: 15px }}</style></head><body><h1>{}</h1>\
         <p>{}</p></body></html>",
        escaped(title),
        escaped(heading),
        escaped(said)
    )
}

/// The page saying a fetch of `url` failed, `why` in `libhttps`'s words.
pub fn failed(url: &str, why: &str) -> String {
    ours(&format!("Cannot open {url}"), &format!("Cannot open {url}"), why)
}

/// A page showing `text`, an answer of `text/plain`.
pub fn text(text: &str) -> String {
    format!("<!DOCTYPE html><html><head><title></title></head><body><pre>{}</pre></body></html>", escaped(text))
}

/// A page showing the image at `url`.
pub fn image(url: &str) -> String {
    format!("<!DOCTYPE html><html><head><title></title></head><body><img src=\"{}\"></body></html>", escaped(url))
}

/// The page saying `url` answered with `kind`, which `nxweb` does not show.
pub fn unshown(url: &str, kind: &str) -> String {
    let said = format!("{url} is {kind}, and nxweb shows pages, text and images. There are no downloads.");
    ours(&format!("Not shown: {url}"), "Not a page", &said)
}

/// The page shown for a form's answer the cache has let go: the form is not sent again.
pub fn gone(url: &str) -> String {
    let said = format!("The answer {url} gave to a form is no longer kept, and the form was not sent again.");
    ours("Answer gone", "The answer is gone", &said)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **An answer's text is escaped**, so a page of ours shows it rather than running it.
    #[test]
    fn an_answers_text_is_escaped() {
        assert!(text("<b>&\"x\"</b>").contains("<pre>&lt;b&gt;&amp;&quot;x&quot;&lt;/b&gt;</pre>"));
        assert!(failed("https://x/<", "a <reason>").contains("<p>a &lt;reason&gt;</p>"));
        assert!(image("a\"b").contains("src=\"a&quot;b\""));
    }
}
