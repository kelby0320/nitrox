//! A request made, its redirects followed here, and its body read to a limit; and why one failed.

use std::io::{self, Read};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ureq::config::AutoHeaderValue;
use ureq::http::{self, HeaderMap, Method, StatusCode, Uri};

use crate::jar::Jar;
use crate::trust::Trust;

/// Why a fetch failed: before its body, while its body was read, or while it was written.
#[derive(Debug)]
pub enum Failure {
    /// Before the body: no connection, a certificate refused, a status of 400 or more.
    Asked(ureq::Error),
    /// While the body was read: cut short, or out of time.
    Body(io::Error),
    /// While it was written to the place named.
    Written(String, io::Error),
    /// More redirects than the caller follows, which it names.
    Redirects(u32),
    /// A redirect whose `Location` is missing, or is no URL.
    Location(String),
    /// A body past the caller's limit, which it names.
    TooLarge(u64),
    /// A URL of another origin than the one the request must keep, its first or a redirect's,
    /// which it names: never asked.
    Origin(String),
    /// Given up by the caller.
    Stopped,
}

/// What a program chooses of its requests.
#[derive(Clone, Debug)]
pub struct Choices {
    /// How long a step may make no progress: a name, a connection, a read or a write. No limit
    /// holds the whole fetch, which a large body on a slow link outlasts.
    pub timeout: Duration,
    /// How many redirects are followed; one more is a failure.
    pub redirects: u32,
    /// Whether a status of 400 or more is a failure, rather than an answer to read.
    pub statuses_fail: bool,
    /// Whether gzip is offered: `ureq` undoes it, offered or not, where the build has it.
    pub gzip: bool,
    /// The `User-Agent` sent, or `ureq`'s own.
    pub user_agent: Option<String>,
}

/// A request to make: its method, URL, headers and body.
#[derive(Clone, Debug)]
pub struct Request {
    /// `GET`, `POST` and the rest.
    pub method: Method,
    /// Where to.
    pub url: String,
    /// Headers beside those `ureq` and the jar add.
    pub headers: Vec<(String, String)>,
    /// Its body's type and bytes, if it has one.
    pub body: Option<(String, Vec<u8>)>,
    /// The origin it and each of its redirects must keep, if any: a page's script fetches its own
    /// alone, so that a redirect cannot carry it to another site with that site's cookies.
    pub origin: Option<Origin>,
    /// The time past which it fails, however far it has come, its body's read among it: a fetch
    /// the window waits on, where a stall would hold it for the timeout of each step.
    pub deadline: Option<Instant>,
}

impl Request {
    /// A `GET` of `url`, with no headers of its own, following redirects anywhere.
    pub fn get(url: &str) -> Request {
        Request {
            method: Method::GET,
            url: url.to_string(),
            headers: Vec::new(),
            body: None,
            origin: None,
            deadline: None,
        }
    }
}

/// An origin: a URL's scheme, host and port, the port its scheme's when it names none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    scheme: String,
    host: String,
    port: u16,
}

impl Origin {
    /// `url`'s origin, if it has an `http` or `https` one.
    pub fn of(url: &str) -> Option<Origin> {
        Origin::of_uri(&url.parse().ok()?)
    }

    fn of_uri(uri: &Uri) -> Option<Origin> {
        let scheme = uri.scheme_str()?.to_ascii_lowercase();
        let port = uri.port_u16().or(match scheme.as_str() {
            "http" => Some(80),
            "https" => Some(443),
            _ => None,
        })?;
        Some(Origin { scheme, host: uri.host()?.to_ascii_lowercase(), port })
    }
}

/// An answer that is not a redirect: where it came from at last, its status and headers, and its
/// body, unread.
pub struct Answer {
    /// The URL the last redirect led to, or the one asked, with the fragment the last that named one
    /// gave (RFC 9110 § 10.2.2).
    pub url: String,
    /// Its status.
    pub status: u16,
    /// Its headers.
    pub headers: HeaderMap,
    body: ureq::Body,
}

impl Answer {
    /// The body, to read as it comes.
    pub fn reader(&mut self) -> impl Read + '_ {
        self.body.as_reader()
    }

    /// The body whole, read in pieces of at most 64 KiB, `stop` asked before each: past `limit`
    /// bytes it is refused.
    pub fn read(mut self, limit: u64, stop: &dyn Fn() -> bool) -> Result<Vec<u8>, Failure> {
        let mut reader = self.body.as_reader();
        let (mut whole, mut piece) = (Vec::new(), vec![0u8; 64 * 1024]);
        loop {
            if stop() {
                return Err(Failure::Stopped);
            }
            let n = reader.read(&mut piece).map_err(Failure::Body)?;
            if n == 0 {
                return Ok(whole);
            }
            if (whole.len() + n) as u64 > limit {
                return Err(Failure::TooLarge(limit));
            }
            whole.extend_from_slice(&piece[..n]);
        }
    }
}

/// A client trusting what a [`Trust`] holds, making requests as its [`Choices`] say.
pub struct Client {
    agent: ureq::Agent,
    choices: Choices,
}

impl Client {
    /// A client trusting `trust`, as `choices` say. `ureq` follows no redirect, and takes no status
    /// for an error: [`send`](Self::send) does both, as the choices say.
    pub fn new(trust: &Trust, choices: Choices) -> Client {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(Arc::new(rustls_graviola::default_provider()))
            .root_certs(ureq::tls::RootCerts::new_with_certs(&trust.certificates))
            .build();
        let stall = Some(choices.timeout);
        // ureq's default takes a proxy from the environment.
        let config = ureq::Agent::config_builder().tls_config(tls).proxy(None).max_redirects(0);
        let config = config.http_status_as_error(false).max_idle_connections_per_host(6);
        let config = config.timeout_resolve(stall).timeout_connect(stall);
        let config = config.timeout_per_read(stall).timeout_per_write(stall);
        let encoding = if choices.gzip { AutoHeaderValue::Default } else { AutoHeaderValue::None };
        let agent = match &choices.user_agent {
            Some(name) => {
                config.accept_encoding(encoding).user_agent(AutoHeaderValue::Provided(Arc::new(name.clone())))
            }
            None => config.accept_encoding(encoding),
        };
        Client { agent: agent.build().into(), choices }
    }

    /// The agent's configuration, for a test to read.
    pub fn config(&self) -> &ureq::config::Config {
        self.agent.config()
    }

    /// Make `request`, following its redirects: each hop's cookies sent from `jar` and taken into
    /// it, and `stop` asked before each.
    ///
    /// A 301, 302 or 303 turns a `POST` into a `GET`, its body dropped; a 307 or 308 keeps both. A
    /// redirect's own body is dropped unread, with its connection, so a body cut short cannot fail
    /// the hop it leads on.
    pub fn send(&self, request: Request, jar: Option<&Jar>, stop: &dyn Fn() -> bool) -> Result<Answer, Failure> {
        let Request { mut method, url, headers, mut body, origin, deadline } = request;
        let (target, mut fragment) = without_fragment(&url);
        let mut uri: Uri = target.parse().map_err(|_| Failure::Asked(ureq::Error::BadUri(url.clone())))?;
        for hop in 0..=self.choices.redirects {
            if stop() {
                return Err(Failure::Stopped);
            }
            if origin.as_ref().is_some_and(|origin| Origin::of_uri(&uri).as_ref() != Some(origin)) {
                return Err(Failure::Origin(uri.to_string()));
            }
            let mut asked = http::Request::builder().method(method.clone()).uri(uri.clone());
            for (name, value) in &headers {
                asked = asked.header(name, value);
            }
            if let Some(cookies) = jar.and_then(|jar| jar.header(&uri)) {
                asked = asked.header(http::header::COOKIE, cookies);
            }
            let left = deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
            let answered = match &body {
                Some((kind, bytes)) => {
                    let asked = asked.header(http::header::CONTENT_TYPE, kind).body(bytes.as_slice());
                    self.run(asked.map_err(|e| Failure::Asked(ureq::Error::Http(e)))?, left)
                }
                None => self.run(asked.body(()).map_err(|e| Failure::Asked(ureq::Error::Http(e)))?, left),
            };
            let answer = answered.map_err(Failure::Asked)?;
            if let Some(jar) = jar {
                jar.take(&uri, answer.headers());
            }
            let status = answer.status();
            if !followed(status) {
                if self.choices.statuses_fail && status.as_u16() >= 400 {
                    return Err(Failure::Asked(ureq::Error::StatusCode(status.as_u16())));
                }
                let (parts, body) = answer.into_parts();
                let url = fragment.map_or_else(|| uri.to_string(), |f| format!("{uri}#{f}"));
                return Ok(Answer { url, status: status.as_u16(), headers: parts.headers, body });
            }
            if hop == self.choices.redirects {
                break;
            }
            let location = answer.headers().get(http::header::LOCATION).map(|l| String::from_utf8_lossy(l.as_bytes()));
            let location = location.ok_or_else(|| Failure::Location(String::new()))?;
            let joined = join(&uri.to_string(), &location);
            let (target, named) = without_fragment(&joined);
            fragment = named.or(fragment);
            uri = target.parse().map_err(|_| Failure::Location(location.to_string()))?;
            if status == StatusCode::SEE_OTHER || (status.as_u16() < 303 && method == Method::POST) {
                (method, body) = (Method::GET, None);
            }
        }
        Err(Failure::Redirects(self.choices.redirects))
    }

    /// One hop of a request, within `left`, if it has a deadline.
    fn run<S: ureq::AsSendBody>(
        &self,
        asked: http::Request<S>,
        left: Option<Duration>,
    ) -> Result<http::Response<ureq::Body>, ureq::Error> {
        match left {
            Some(left) => self.agent.run(self.agent.configure_request(asked).timeout_global(Some(left)).build()),
            None => self.agent.run(asked),
        }
    }
}

/// Whether `status` is a redirect this client follows.
fn followed(status: StatusCode) -> bool {
    matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308)
}

/// `url` without its fragment, and the fragment.
fn without_fragment(url: &str) -> (&str, Option<String>) {
    url.split_once('#').map_or((url, None), |(url, fragment)| (url, Some(fragment.to_string())))
}

/// A URI reference's parts, as RFC 3986 Appendix B splits one.
struct Parts<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path: &'a str,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

impl Parts<'_> {
    fn of(reference: &str) -> Parts<'_> {
        let (rest, fragment) = reference.split_once('#').map_or((reference, None), |(r, f)| (r, Some(f)));
        let (rest, query) = rest.split_once('?').map_or((rest, None), |(r, q)| (r, Some(q)));
        let (scheme, rest) = match rest.find(':') {
            Some(at) if at > 0 && !rest[..at].contains('/') => (Some(&rest[..at]), &rest[at + 1..]),
            _ => (None, rest),
        };
        let (authority, path) = match rest.strip_prefix("//") {
            Some(rest) => rest.find('/').map_or((Some(rest), ""), |at| (Some(&rest[..at]), &rest[at..])),
            None => (None, rest),
        };
        Parts { scheme, authority, path, query, fragment }
    }
}

/// `reference` read against the absolute URL `base`, as RFC 3986 § 5.2 reads a reference: a URL
/// whole, a network path taking the base's scheme, an absolute path its authority, a relative path
/// its directory, and a query or fragment alone the base's path; `.` and `..` resolved, never
/// above the root.
pub fn join(base: &str, reference: &str) -> String {
    let (base, r) = (Parts::of(base), Parts::of(reference));
    let (authority, path, query) = if r.scheme.is_some() || r.authority.is_some() {
        (r.authority, without_dots(r.path), r.query)
    } else if r.path.is_empty() {
        (base.authority, base.path.to_string(), r.query.or(base.query))
    } else if r.path.starts_with('/') {
        (base.authority, without_dots(r.path), r.query)
    } else {
        let merged = match base.path.rfind('/') {
            _ if base.authority.is_some() && base.path.is_empty() => format!("/{}", r.path),
            Some(at) => format!("{}{}", &base.path[..=at], r.path),
            None => r.path.to_string(),
        };
        (base.authority, without_dots(&merged), r.query)
    };
    let mut joined = r.scheme.or(base.scheme).map(|s| format!("{s}:")).unwrap_or_default();
    if let Some(authority) = authority {
        joined += &format!("//{authority}");
    }
    joined += &path;
    for (mark, part) in [('?', query), ('#', r.fragment)] {
        if let Some(part) = part {
            joined.push(mark);
            joined += part;
        }
    }
    joined
}

/// `path` with its `.` and `..` segments resolved: RFC 3986 § 5.2.4.
fn without_dots(path: &str) -> String {
    let (mut input, mut output) = (path, String::new());
    let up = |output: &mut String| output.truncate(output.rfind('/').unwrap_or(0));
    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("../").or_else(|| input.strip_prefix("./")) {
            input = rest;
        } else if input.starts_with("/./") || input == "/." {
            input = if input == "/." { "/" } else { &input[2..] };
        } else if input.starts_with("/../") || input == "/.." {
            input = if input == "/.." { "/" } else { &input[3..] };
            up(&mut output);
        } else if input == "." || input == ".." {
            input = "";
        } else {
            let end = input[1..].find('/').map_or(input.len(), |at| at + 1);
            output += &input[..end];
            input = &input[end..];
        }
    }
    output
}
