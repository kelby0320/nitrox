//! A cookie jar held in memory, by RFC 6265's rules: what a response sets, and what a request sends.

use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ureq::http::{HeaderMap, Uri, header};

/// How many cookies a jar holds: past it, the one set longest ago goes.
pub const MAX_COOKIES: usize = 512;

/// How long a name and value may be together, as browsers hold them.
const MAX_PAIR: usize = 4096;

/// One cookie, as a response set it.
#[derive(Clone, Debug, PartialEq)]
struct Cookie {
    name: String,
    value: String,
    /// The host it was set by, or the domain it names.
    domain: String,
    /// Sent to `domain` alone, not to its subdomains.
    host_only: bool,
    path: String,
    secure: bool,
    /// Kept from scripts: they neither read it, nor replace or delete it, nor push it out.
    http_only: bool,
    expires: Option<SystemTime>,
}

/// The cookies the responses to a program's requests set, kept until it ends.
#[derive(Default)]
pub struct Jar {
    cookies: Mutex<Vec<Cookie>>,
}

impl Jar {
    /// An empty jar.
    pub fn new() -> Jar {
        Jar::default()
    }

    /// Take each `Set-Cookie` in `headers`, which answered a request to `uri`.
    pub fn take(&self, uri: &Uri, headers: &HeaderMap) {
        for line in headers.get_all(header::SET_COOKIE) {
            self.set(uri, &String::from_utf8_lossy(line.as_bytes()), SystemTime::now(), false);
        }
    }

    /// The `Cookie` header a request to `uri` carries, if any cookie is for it.
    pub fn header(&self, uri: &Uri) -> Option<String> {
        self.header_at(uri, SystemTime::now(), false)
    }

    /// The cookies a page's script reads for `uri`, `document.cookie`: those a request would carry
    /// but the `HttpOnly`, RFC 6265 § 5.4.
    pub fn script_cookies(&self, uri: &Uri) -> String {
        self.header_at(uri, SystemTime::now(), true).unwrap_or_default()
    }

    /// Take a cookie a page's script sets for `uri`, as a `Set-Cookie` line from it would set it:
    /// refused if `HttpOnly` (RFC 6265 § 5.3 step 10), or if it names an `HttpOnly` cookie's name,
    /// domain and path, which a script may neither replace nor, set expired, delete (step 11.2).
    pub fn set_by_script(&self, uri: &Uri, line: &str) {
        self.set(uri, line, SystemTime::now(), true);
    }

    /// Take one `Set-Cookie` line, answering a request to `uri` at `now`, or from a page's script
    /// for it. A line that does not parse, or names a domain `uri`'s host may not set, is dropped.
    fn set(&self, uri: &Uri, line: &str, now: SystemTime, script: bool) {
        let Some(cookie) = parse(uri, line, now) else { return };
        if script && cookie.http_only {
            return;
        }
        let Ok(mut cookies) = self.cookies.lock() else { return };
        let same = |c: &Cookie| c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path;
        let old = cookies.iter().position(same);
        if script && old.is_some_and(|at| cookies[at].http_only) {
            return;
        }
        match (old, cookie.expires.is_some_and(|at| at <= now)) {
            (Some(at), true) => drop(cookies.remove(at)),
            (None, true) => {}
            // In the old one's place: a cookie set again keeps when it was first set (§ 5.3).
            (Some(at), false) => cookies[at] = cookie,
            (None, false) => {
                if cookies.len() == MAX_COOKIES {
                    // A script's cookie lets go the oldest a script could have set, or none, so
                    // that 512 of them cannot push a session out for the script to set its own.
                    let oldest = match script {
                        true => cookies.iter().position(|c| !c.http_only),
                        false => Some(0),
                    };
                    let Some(oldest) = oldest else { return };
                    cookies.remove(oldest);
                }
                cookies.push(cookie);
            }
        }
    }

    fn header_at(&self, uri: &Uri, now: SystemTime, script: bool) -> Option<String> {
        let host = uri.host()?.to_ascii_lowercase();
        let secure = uri.scheme_str() == Some("https");
        let mut cookies = self.cookies.lock().ok()?;
        cookies.retain(|c| c.expires.is_none_or(|at| at > now));
        let mut sent: Vec<&Cookie> = cookies
            .iter()
            .filter(|c| if c.host_only { c.domain == host } else { domain_matches(&host, &c.domain) })
            .filter(|c| path_matches(uri.path(), &c.path) && (secure || !c.secure) && !(script && c.http_only))
            .collect();
        // Longer paths first, then by when each was set: RFC 6265 § 5.4.
        sent.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        let pairs: Vec<String> = sent.iter().map(|c| format!("{}={}", c.name, c.value)).collect();
        (!pairs.is_empty()).then(|| pairs.join("; "))
    }
}

/// The cookie `line` sets, answering a request to `uri` at `now`, by RFC 6265 § 5.2 and § 5.3.
fn parse(uri: &Uri, line: &str, now: SystemTime) -> Option<Cookie> {
    let host = uri.host()?.to_ascii_lowercase();
    let mut attributes = line.split(';');
    let (name, value) = attributes.next()?.split_once('=')?;
    let (name, value) = (name.trim(), value.trim());
    if name.is_empty() || name.len() + value.len() > MAX_PAIR {
        return None;
    }
    let (mut domain, mut path, mut secure, mut http_only, mut max_age, mut expires) =
        (None, None, false, false, None, None);
    for attribute in attributes {
        let (key, value) = attribute.split_once('=').map_or((attribute, ""), |(k, v)| (k, v));
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "domain" if !value.is_empty() => domain = Some(value.trim_start_matches('.').to_ascii_lowercase()),
            "path" if value.starts_with('/') => path = Some(value.to_string()),
            "secure" => secure = true,
            "httponly" => http_only = true,
            "max-age" => max_age = value.parse::<i64>().ok().or(max_age),
            "expires" => expires = date(value).or(expires),
            _ => {}
        }
    }
    let https = uri.scheme_str() == Some("https");
    if secure && !https {
        return None;
    }
    // A `Domain` naming the host reaches its subdomains (§ 5.3 step 6), but a host of one label is
    // taken for a public suffix, and an address has no subdomains: either keeps it to the host.
    let host_only = domain.as_ref().is_none_or(|d| *d == host && (!d.contains('.') || host.parse::<IpAddr>().is_ok()));
    if let Some(d) = &domain
        && !host_only
        && (host.parse::<IpAddr>().is_ok() || !d.contains('.') || !domain_matches(&host, d))
    {
        return None;
    }
    let expires = match max_age {
        Some(secs) if secs <= 0 => Some(UNIX_EPOCH),
        Some(secs) => now.checked_add(Duration::from_secs(secs as u64)),
        None => expires,
    };
    let path = path.unwrap_or_else(|| default_path(uri.path()));
    let (name, value) = (name.to_string(), value.to_string());
    Some(Cookie {
        name,
        value,
        domain: domain.filter(|_| !host_only).unwrap_or(host),
        host_only,
        path,
        secure,
        http_only,
        expires,
    })
}

/// Whether `host` is `domain` or a name under it: RFC 6265 § 5.1.3.
fn domain_matches(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|under| under.ends_with('.'))
}

/// Whether a request's `path` is under a cookie's `path`: RFC 6265 § 5.1.4.
fn path_matches(path: &str, cookie: &str) -> bool {
    path == cookie || path.strip_prefix(cookie).is_some_and(|rest| cookie.ends_with('/') || rest.starts_with('/'))
}

/// The directory of a request's path, a cookie's path when it names none: RFC 6265 § 5.1.4.
fn default_path(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => String::from("/"),
        Some(at) => path[..at].to_string(),
    }
}

/// The time `text` names, read as RFC 6265 § 5.1.1 reads a cookie's date: its tokens a time, a day,
/// a month and a year, in any order. Each of HTTP's three date forms reads so too.
pub fn date(text: &str) -> Option<SystemTime> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let delimiter = |c: char| !(c.is_ascii_alphanumeric() || c == ':');
    let (mut time, mut day, mut month, mut year): (Option<(u64, u64, u64)>, Option<u64>, Option<u64>, Option<u64>) =
        (None, None, None, None);
    for token in text.split(delimiter).filter(|t| !t.is_empty()) {
        let lower = token.to_ascii_lowercase();
        let numbers: Vec<u64> = token.split(':').filter_map(|n| n.parse().ok()).collect();
        if time.is_none() && numbers.len() == 3 && token.split(':').count() == 3 {
            time = Some((numbers[0], numbers[1], numbers[2]));
        } else if day.is_none() && (1..=2).contains(&token.len()) && token.parse::<u64>().is_ok() {
            day = token.parse().ok();
        } else if month.is_none() && MONTHS.iter().any(|m| lower.starts_with(m)) {
            month = MONTHS.iter().position(|m| lower.starts_with(m)).map(|m| m as u64 + 1);
        } else if year.is_none() && (2..=4).contains(&token.len()) && token.parse::<u64>().is_ok() {
            year = token.parse::<u64>().ok().map(|y| match y {
                0..=69 => y + 2000,
                70..=99 => y + 1900,
                y => y,
            });
        }
    }
    let ((hour, minute, second), day, month, year) = (time?, day?, month?, year?);
    if !(1..=31).contains(&day) || year < 1601 || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    // Days from 1970-01-01 to the date, by Howard Hinnant's `days_from_civil`.
    let (y, m) = if month <= 2 { (year as i64 - 1, month + 9) } else { (year as i64, month - 3) };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * m + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year as i64;
    let days = era * 146_097 + of_cycle - 719_468;
    let secs = days * 86_400 + (hour * 3600 + minute * 60 + second) as i64;
    match u64::try_from(secs) {
        Ok(secs) => UNIX_EPOCH.checked_add(Duration::from_secs(secs)),
        Err(_) => Some(UNIX_EPOCH),
    }
}

#[cfg(test)]
mod tests;
