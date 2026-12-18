//! Nitrox: `document.cookie`, through the embedder's cookie jar.

use url::Url;

/// A document's cookies as `document.cookie` reads and writes them, which the embedder keeps.
/// A document of no `http:` or `https:` URL reads none, and what it sets is dropped.
pub trait ScriptCookies: 'static {
    /// The cookies a script may read for `url`, as a `Cookie` header joins them: none that is
    /// `HttpOnly`.
    fn read(&self, url: &Url) -> String;

    /// A cookie a script sets for `url`, as a `Set-Cookie` line from it: refused if `HttpOnly`,
    /// or if it names an `HttpOnly` cookie, which a script may neither replace nor delete.
    fn write(&self, url: &Url, line: &str);
}
