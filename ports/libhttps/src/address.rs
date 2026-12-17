//! What a URL typed with no scheme is fetched over.

/// `url`, over HTTPS if it names no scheme: never plain HTTP unasked, which anyone on the path
/// could force by refusing HTTPS. A scheme is letters, digits, `+`, `-` and `.` before the first
/// `://`; one later, in a path or a query, names none.
pub fn with_scheme(url: &str) -> String {
    let named = url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    match url {
        _ if named => url.to_string(),
        _ if url.starts_with("//") => format!("https:{url}"),
        _ => format!("https://{url}"),
    }
}
