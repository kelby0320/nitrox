//! A request made, its redirects followed here, and its body read to a limit; and why one failed.

use std::io::{self, Read};
use std::sync::Arc;
use std::time::Duration;

use ureq::config::AutoHeaderValue;
use ureq::http::uri::{Parts, PathAndQuery};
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
}

impl Request {
    /// A `GET` of `url`, with no headers of its own.
    pub fn get(url: &str) -> Request {
        Request { method: Method::GET, url: url.to_string(), headers: Vec::new(), body: None }
    }
}

/// An answer that is not a redirect: where it came from at last, its status and headers, and its
/// body, unread.
pub struct Answer {
    /// The URL the last redirect led to, or the one asked.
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
        let Request { mut method, url, headers, mut body } = request;
        let mut uri: Uri = url.parse().map_err(|_| Failure::Asked(ureq::Error::BadUri(url.clone())))?;
        for hop in 0..=self.choices.redirects {
            if stop() {
                return Err(Failure::Stopped);
            }
            let mut asked = http::Request::builder().method(method.clone()).uri(uri.clone());
            for (name, value) in &headers {
                asked = asked.header(name, value);
            }
            if let Some(cookies) = jar.and_then(|jar| jar.header(&uri)) {
                asked = asked.header(http::header::COOKIE, cookies);
            }
            let answered = match &body {
                Some((kind, bytes)) => {
                    let asked = asked.header(http::header::CONTENT_TYPE, kind).body(bytes.as_slice());
                    self.agent.run(asked.map_err(|e| Failure::Asked(ureq::Error::Http(e)))?)
                }
                None => self.agent.run(asked.body(()).map_err(|e| Failure::Asked(ureq::Error::Http(e)))?),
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
                return Ok(Answer { url: uri.to_string(), status: status.as_u16(), headers: parts.headers, body });
            }
            if hop == self.choices.redirects {
                break;
            }
            let location = answer.headers().get(http::header::LOCATION).map(|l| String::from_utf8_lossy(l.as_bytes()));
            let location = location.ok_or_else(|| Failure::Location(String::new()))?;
            uri = join(&uri, &location).ok_or_else(|| Failure::Location(location.to_string()))?;
            if status == StatusCode::SEE_OTHER || (status.as_u16() < 303 && method == Method::POST) {
                (method, body) = (Method::GET, None);
            }
        }
        Err(Failure::Redirects(self.choices.redirects))
    }
}

/// Whether `status` is a redirect this client follows.
fn followed(status: StatusCode) -> bool {
    matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308)
}

/// `location` read against `base`, as RFC 3986 § 5.2 reads a reference: a URL whole, a network
/// path taking the base's scheme, an absolute path its authority, and a relative path its
/// directory, with `.` and `..` resolved. `None` for one that leaves the root or is no URL.
pub fn join(base: &Uri, location: &str) -> Option<Uri> {
    if let Ok(whole) = location.parse::<Uri>()
        && whole.scheme().is_some()
    {
        return Some(whole);
    }
    if let Some(rest) = location.strip_prefix("//") {
        return format!("{}://{rest}", base.scheme_str()?).parse().ok();
    }
    let mut parts = Parts::from(base.clone());
    let path = if location.starts_with('/') {
        location.to_string()
    } else {
        let (relative, query) = location.split_once('?').map_or((location, None), |(p, q)| (p, Some(q)));
        let mut segments: Vec<&str> = base.path().split('/').collect();
        segments.pop();
        for segment in relative.split('/') {
            match segment {
                "." => {}
                ".." if segments.len() > 1 => {
                    segments.pop();
                }
                ".." => return None,
                segment => segments.push(segment),
            }
        }
        let joined = segments.join("/");
        query.map_or(joined.clone(), |q| format!("{joined}?{q}"))
    };
    parts.path_and_query = Some(path.parse::<PathAndQuery>().ok()?);
    Uri::from_parts(parts).ok()
}
