//! The file a URL names, for `-O`: the last part of the URL asked for, not of one a redirect
//! leads to, so the server cannot choose it.

use libhttps::ureq;

/// The name `url`'s path ends in, its `%XX` escapes decoded; `index.html` for one ending in `/`.
/// A name that would leave the working directory, or holds a control character, is refused.
pub fn named(url: &str) -> Result<String, String> {
    let refused = |why: &str| format!("{url}: {why}, so give the file with -o");
    let uri: ureq::http::Uri = url.parse().map_err(|e| refused(&format!("{e}")))?;
    let last = uri.path().rsplit('/').next().unwrap_or("");
    let name = decoded(last).ok_or_else(|| refused("its name's escapes do not decode to UTF-8"))?;
    match name.as_str() {
        "" => Ok(String::from("index.html")),
        "." | ".." => Err(refused("it names a directory")),
        n if n.contains('/') || n.chars().any(char::is_control) => {
            Err(refused("its name holds a slash or a control character"))
        }
        n => Ok(n.to_string()),
    }
}

fn decoded(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let (hi, lo) = (bytes.next()?, bytes.next()?);
                let digit = |d: u8| (d as char).to_digit(16);
                (digit(hi)? * 16 + digit(lo)?) as u8
            }
            b => b,
        });
    }
    String::from_utf8(out).ok()
}
