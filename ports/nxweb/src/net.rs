//! The network as Blitz asks it: six of a page's resources fetched at once, and a navigation on a
//! thread of its own. Every request a page makes ends in its handler's `bytes` or `error`, once, and
//! only then is it counted done and the window rung.

use std::io::Cursor;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use libhttps::jar::Jar;
use libhttps::trust::Trust;
use libhttps::ureq::http::Method;
use libhttps::{Answer, Choices, Client, Failure, said};
use libpage::blitz_traits::net::{AbortSignal, Bytes, NetHandler, NetProvider, Request, Url};
use libpage::blitz_vibey_script::{FetchAnswer, ScriptCookies, ScriptRequest, ScriptResponse};
use libpage::{kind, local};
use url::Origin;

use crate::cache::{self, Cache, Kept, Key, Said};
use crate::forms;
use crate::history::Asked;
use crate::pool::{Pool, Stopped, Work};

/// How many of a page's resources are fetched at once, from one host or from all.
pub const RESOURCE_THREADS: usize = 6;
/// How many threads more each pool may start in place of those a fetch stopped still holds: a
/// blocked read cannot be woken, and ends at its timeout.
pub const STUCK_THREADS: usize = 18;
/// The longest body taken, in bytes.
pub const BODY_LIMIT: u64 = 16 * 1024 * 1024;
/// The most pixels an image may have, so that it decodes to at most 64 MiB.
pub const PIXELS_LIMIT: u64 = 16 * 1024 * 1024;
/// What `nxweb` is asked as.
pub const USER_AGENT: &str = "nxweb/0.1 (Nitrox)";

/// What wakes the window: a fetch done, or Blitz asking for a frame.
pub trait Ring: Send + Sync {
    /// Wake the window, or leave it to a wake already waiting.
    fn ring(&self);
}

/// A navigation's answer, or why there is none.
pub struct Arrived {
    /// The navigation it answers.
    pub generation: u64,
    /// What it asked.
    pub asked: Asked,
    /// Its status, where it came by HTTP, and what it said; or the failure, said.
    pub outcome: Result<(u16, Kept), String>,
}

struct Job {
    request: Request,
    handler: Box<dyn NetHandler>,
    running: Arc<AtomicUsize>,
}

struct Shared {
    client: Client,
    trust: Trust,
    missing: Vec<&'static str>,
    jar: Jar,
    cache: Mutex<Cache>,
    resources: Arc<Pool>,
    navigations: Arc<Pool>,
    arrived: Mutex<Option<Arrived>>,
    ring: Arc<dyn Ring>,
}

/// The network: its client, jar and cache, and the threads that fetch.
#[derive(Clone)]
pub struct Net {
    shared: Arc<Shared>,
}

impl Net {
    /// The network, trusting `trust`, ringing `ring`; its threads started. `missing` are the CPU
    /// features TLS here needs that this CPU lacks: with any, every HTTPS fetch fails saying so.
    pub fn start(trust: Trust, missing: Vec<&'static str>, ring: Arc<dyn Ring>) -> Net {
        let choices = Choices {
            timeout: Duration::from_secs(30),
            redirects: 20,
            statuses_fail: false,
            gzip: true,
            user_agent: Some(USER_AGENT.to_string()),
        };
        let shared = Arc::new(Shared {
            client: Client::new(&trust, choices),
            trust,
            missing,
            jar: Jar::new(),
            cache: Mutex::new(Cache::new(cache::LIMIT)),
            resources: Pool::new(RESOURCE_THREADS, STUCK_THREADS),
            navigations: Pool::new(1, STUCK_THREADS),
            arrived: Mutex::new(None),
            ring,
        });
        Net { shared }
    }

    /// A provider for one document: `remote` if its page came over the network, so `file:` is
    /// refused it.
    pub fn provider(&self, remote: bool) -> Arc<Provider> {
        Arc::new(Provider {
            shared: self.shared.clone(),
            remote,
            running: Arc::new(AtomicUsize::new(0)),
            stops: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Fetch `asked` as navigation `generation`, in place of any not yet started; `stop` ends it.
    /// With `any_age`, as history asks, an answer kept is shown however old.
    pub fn go(&self, generation: u64, asked: Asked, stop: AbortSignal, any_age: bool) {
        let shared = self.shared.clone();
        let signal = stop.clone();
        let stopped: Stopped = Arc::new(move || signal.aborted());
        let run = Box::new(move || shared.navigate(generation, asked, stop, any_age));
        self.shared.navigations.replace(Work { stopped, run });
    }

    /// A navigation was stopped: what waits need not wait on its thread.
    pub fn stopped(&self) {
        self.shared.navigations.stopped();
    }

    /// The last navigation's answer, if one has come.
    pub fn arrived(&self) -> Option<Arrived> {
        self.shared.arrived.lock().ok()?.take()
    }

    /// Forget every `GET` the cache holds, as a reload asks.
    pub fn forget_gets(&self) {
        if let Ok(mut cache) = self.shared.cache.lock() {
            cache.forget_gets();
        }
    }

    /// Keep `kept` under `key`, for history alone.
    pub fn keep(&self, key: Key, kept: Kept) {
        if let Ok(mut cache) = self.shared.cache.lock() {
            cache.put(key, kept, None);
        }
    }

    /// What is kept under `key`.
    pub fn kept(&self, key: &Key) -> Option<Kept> {
        self.shared.cache.lock().ok()?.get(key)
    }

    /// `url`'s script, a module's import, fetched while the window waits, until `deadline`; held
    /// to `origin` at every hop, where it names one. Its text, and the URL its answer came from.
    pub fn fetch_now(&self, url: &Url, origin: Option<&Origin>, deadline: Instant) -> Result<(String, String), String> {
        let request = ScriptRequest {
            url: url.clone(),
            method: String::from("GET"),
            origin: origin.cloned(),
            before_load: false,
        };
        let stopped = || Instant::now() >= deadline;
        let held = origin.and_then(|o| libhttps::Origin::of(&o.ascii_serialization()));
        script_text(self.shared.script(&request, held, &stopped, Some(deadline)))
    }

    /// `document.cookie` over the window's jar.
    pub fn cookies(&self) -> Cookies {
        Cookies(self.shared.clone())
    }
}

/// `document.cookie` over the window's jar, which keeps `HttpOnly` cookies from it.
pub struct Cookies(Arc<Shared>);

impl ScriptCookies for Cookies {
    fn read(&self, url: &Url) -> String {
        url.as_str().parse().map(|uri| self.0.jar.script_cookies(&uri)).unwrap_or_default()
    }

    fn write(&self, url: &Url, line: &str) {
        if let Ok(uri) = url.as_str().parse() {
            self.0.jar.set_by_script(&uri, line);
        }
    }
}

/// One document's provider: its fetches counted until each is answered.
pub struct Provider {
    shared: Arc<Shared>,
    remote: bool,
    running: Arc<AtomicUsize>,
    stops: Arc<AtomicU64>,
}

impl Provider {
    /// How many of its document's requests are not yet answered.
    pub fn running(&self) -> usize {
        self.running.load(Ordering::Acquire)
    }

    /// Stop every request its document has made so far; those it makes after are fetched.
    pub fn stop(&self) {
        self.stops.fetch_add(1, Ordering::AcqRel);
        self.shared.resources.stopped();
    }

    /// A page's script's `fetch()` on the resource threads, held to its origin at every hop;
    /// `counted` among the page's requests until answered, as one before its load event is.
    pub fn script_fetch(&self, request: ScriptRequest, answer: FetchAnswer, counted: bool) {
        self.script(request, counted, Box::new(move |result| answer.send(result)));
    }

    /// `url`, a script the page names, fetched ahead on the resource threads, among the page's
    /// requests until it comes; held to `origin` at every hop, a module's. `done` is handed its
    /// text and the URL its answer came from.
    pub fn script_ahead(
        &self,
        url: &Url,
        origin: Option<&Origin>,
        done: impl FnOnce(Result<(String, String), String>) + Send + 'static,
    ) {
        let request =
            ScriptRequest { url: url.clone(), method: String::from("GET"), origin: origin.cloned(), before_load: true };
        self.script(request, true, Box::new(move |result| done(script_text(result))));
    }

    /// `request` on the resource threads, its answer handed to `done`, then counted done if
    /// `counted`, then the window rung.
    fn script(
        &self,
        request: ScriptRequest,
        counted: bool,
        done: Box<dyn FnOnce(Result<ScriptResponse, String>) + Send>,
    ) {
        let origin = request.origin.as_ref().and_then(|o| libhttps::Origin::of(&o.ascii_serialization()));
        if counted {
            self.running.fetch_add(1, Ordering::AcqRel);
        }
        let running = counted.then(|| self.running.clone());
        let (stops, asked_at) = (self.stops.clone(), self.stops.load(Ordering::Acquire));
        let stopped: Stopped = Arc::new(move || stops.load(Ordering::Acquire) != asked_at);
        let (shared, check) = (self.shared.clone(), stopped.clone());
        let run = Box::new(move || {
            let result =
                if check() { Err(String::from("stopped")) } else { shared.script(&request, origin, &*check, None) };
            done(result);
            if let Some(running) = running {
                running.fetch_sub(1, Ordering::AcqRel);
            }
            shared.ring.ring();
        });
        self.shared.resources.push(Work { stopped, run });
    }
}

/// A script's answer as its text, and the URL it came from: refused unless its status is a success.
fn script_text(result: Result<ScriptResponse, String>) -> Result<(String, String), String> {
    let answer = result?;
    if !(200..300).contains(&answer.status) {
        return Err(format!("the server answered {}", answer.status));
    }
    Ok((answer.url, answer.text))
}

impl NetProvider for Provider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        self.running.fetch_add(1, Ordering::AcqRel);
        let job = Job { request, handler, running: self.running.clone() };
        let refusal = match job.request.url.scheme() {
            "file" if self.remote => Some(String::from("a page from the network may not read files")),
            "data" => None,
            "file" | "http" | "https" => {
                let (signal, stops) = (job.request.signal.clone(), self.stops.clone());
                let asked_at = stops.load(Ordering::Acquire);
                let stopped: Stopped = Arc::new(move || {
                    signal.as_ref().is_some_and(AbortSignal::aborted) || stops.load(Ordering::Acquire) != asked_at
                });
                let (shared, check) = (self.shared.clone(), stopped.clone());
                let run = Box::new(move || {
                    let result =
                        if check() { Err(String::from("stopped")) } else { shared.resource(&job.request, &*check) };
                    shared.answer(job, result);
                });
                self.shared.resources.push(Work { stopped, run });
                return;
            }
            scheme => Some(format!("nxweb fetches no {scheme}: URL")),
        };
        match refusal {
            Some(why) => self.shared.answer(job, Err(why)),
            None => {
                let result = local(&job.request.url).unwrap_or_else(|| Err(String::from("not data")));
                self.shared.answer(job, result)
            }
        }
    }
}

impl Shared {
    /// Hand `result` to the job's handler under the URL it asked, by which Blitz finds what waits
    /// for it; then count it done and ring: a ring before the count could find it running and leave
    /// the window waiting.
    fn answer(&self, job: Job, result: Result<Vec<u8>, String>) {
        let url = job.request.url.to_string();
        match result.and_then(|bytes| oversized(&bytes).map_or(Ok(bytes), Err)) {
            Ok(bytes) => job.handler.bytes(url, Bytes::from(bytes)),
            Err(why) => job.handler.error(url, why),
        }
        job.running.fetch_sub(1, Ordering::AcqRel);
        self.ring.ring();
    }

    /// A page's resource: read from a file, taken from the cache while fresh, or fetched.
    fn resource(&self, request: &Request, stopped: &dyn Fn() -> bool) -> Result<Vec<u8>, String> {
        if let Some(read) = local(&request.url) {
            return read;
        }
        let headers: Vec<(String, String)> = request
            .headers
            .iter()
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_string())))
            .collect();
        let body = forms::encoded(&request.body, request.content_type.as_deref());
        let asked = Asked { method: request.method.clone(), url: request.url.to_string(), body };
        let (status, kept) = self.fetch(asked, headers, stopped, false, None, None)?;
        if !(200..300).contains(&status) {
            return Err(format!("the server answered {status}"));
        }
        Ok(kept.body.to_vec())
    }

    /// A page's script, or its script's `fetch()`, held to `origin`, a `file:` page's read from a
    /// file; ended at `deadline`, if it has one. A cached answer from another origin is refused as
    /// a hop to it would be.
    fn script(
        &self,
        request: &ScriptRequest,
        origin: Option<libhttps::Origin>,
        stopped: &dyn Fn() -> bool,
        deadline: Option<Instant>,
    ) -> Result<ScriptResponse, String> {
        let response = |status, url: String, kind: Option<String>, body: &[u8]| ScriptResponse {
            status,
            url,
            headers: kind.map(|kind| vec![(String::from("content-type"), kind)]).unwrap_or_default(),
            text: String::from_utf8_lossy(body).into_owned(),
        };
        if let Some(read) = local(&request.url) {
            return read.map(|bytes| response(200, request.url.to_string(), kind(&request.url), &bytes));
        }
        // TODO(fetch-bodies): `GET` and `HEAD` alone, no body. TODO(xhr): no `XMLHttpRequest`.
        let method = if request.method == "HEAD" { Method::HEAD } else { Method::GET };
        let asked = Asked { method, url: request.url.to_string(), body: None };
        let accept = vec![(String::from("accept"), String::from("*/*"))];
        let (status, kept) = self.fetch(asked, accept, stopped, false, origin.clone(), deadline)?;
        // TODO(cors): another origin is refused, though its server would allow the page to read it.
        if origin.is_some_and(|origin| libhttps::Origin::of(&kept.url) != Some(origin)) {
            return Err(format!("{}, of another origin than the page's", kept.url));
        }
        Ok(response(status, kept.url, kept.kind, &kept.body))
    }

    /// Navigation `generation`: `asked` fetched, and its answer left for the window.
    fn navigate(&self, generation: u64, asked: Asked, stop: AbortSignal, any_age: bool) {
        let stopped = || stop.aborted();
        let url = Url::parse(&asked.url).ok();
        let outcome = match url.as_ref().and_then(local) {
            Some(read) => read.map(|bytes| {
                let kind = url.as_ref().and_then(kind);
                (200, Kept { url: asked.url.clone(), kind, body: Arc::new(bytes) })
            }),
            None => {
                let accept = (String::from("accept"), String::from("text/html,application/xhtml+xml,*/*;q=0.8"));
                self.fetch(asked.clone(), vec![accept], &stopped, any_age, None, None)
            }
        };
        if let Ok(mut arrived) = self.arrived.lock() {
            *arrived = Some(Arrived { generation, asked, outcome });
        }
        self.ring.ring();
    }

    /// `asked` over HTTP, its body whole; a `GET`'s answer taken from the cache while fresh, or
    /// whatever its age with `any_age`, or kept in it. With an `origin`, each hop must keep it;
    /// with a `deadline`, it ends there.
    fn fetch(
        &self,
        asked: Asked,
        mut headers: Vec<(String, String)>,
        stopped: &dyn Fn() -> bool,
        any_age: bool,
        origin: Option<libhttps::Origin>,
        deadline: Option<Instant>,
    ) -> Result<(u16, Kept), String> {
        let key = Key::Get(asked.url.split_once('#').map_or(asked.url.as_str(), |(url, _)| url).to_string());
        if asked.method == Method::GET
            && let Some(kept) = self.cache.lock().ok().and_then(|mut cache| match any_age {
                true => cache.get(&key),
                false => cache.fresh(&key, Instant::now()),
            })
        {
            return Ok((200, kept));
        }
        if !self.missing.is_empty() && asked.url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:")) {
            return Err(format!("this CPU lacks {}, which TLS here needs", self.missing.join(", ")));
        }
        headers.push((String::from("accept-language"), String::from("en")));
        let request = libhttps::Request {
            method: asked.method.clone(),
            url: asked.url.clone(),
            headers,
            body: asked.body,
            origin,
            deadline,
        };
        let said = |failure: Failure| said::failure(&failure, &self.trust);
        let answer: Answer = self.client.send(request, Some(&self.jar), stopped).map_err(said)?;
        let header = |name: &str| answer.headers.get(name).and_then(|v| v.to_str().ok()).map(String::from);
        let (status, url, kind) = (answer.status, answer.url.clone(), header("content-type"));
        let (control, expires, date, age) = (header("cache-control"), header("expires"), header("date"), header("age"));
        let came = (Instant::now(), SystemTime::now());
        let body = Arc::new(answer.read(BODY_LIMIT, stopped).map_err(said)?);
        let kept = Kept { url, kind, body };
        if asked.method == Method::GET
            && cache::keeps(status, control.as_deref())
            && let Ok(mut cache) = self.cache.lock()
        {
            let said = Said {
                control: control.as_deref(),
                expires: expires.as_deref(),
                date: date.as_deref(),
                age: age.as_deref(),
            };
            let until = cache::freshness(said, came.1).and_then(|fresh| came.0.checked_add(fresh));
            cache.put(key, kept.clone(), until);
        }
        Ok((status, kept))
    }
}

/// Why `bytes` will not be decoded, if they are an image past [`PIXELS_LIMIT`]: its header says its
/// size before anything is decoded.
fn oversized(bytes: &[u8]) -> Option<String> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    reader.format()?;
    let (width, height) = reader.into_dimensions().ok()?;
    let limit = PIXELS_LIMIT >> 20;
    (u64::from(width) * u64::from(height) > PIXELS_LIMIT)
        .then(|| format!("an image of {width} by {height} pixels, past {limit} million"))
}

#[cfg(test)]
mod tests;
