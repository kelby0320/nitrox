//! The network as Blitz asks it: a page's resources fetched on six threads, and a navigation on a
//! thread of its own. Every request a page makes ends in its handler's `bytes` or `error`, once, and
//! only then is it counted done and the window rung.

use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use libhttps::jar::Jar;
use libhttps::trust::Trust;
use libhttps::ureq::http::Method;
use libhttps::{Answer, Choices, Client, Failure, said};
use libpage::blitz_traits::net::{AbortSignal, Bytes, NetHandler, NetProvider, Request, Url};
use libpage::local;

use crate::cache::{self, Cache, Kept, Key};
use crate::forms;
use crate::history::Asked;

/// How many of a page's resources are fetched at once, from one host or from all.
pub const RESOURCE_THREADS: usize = 6;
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
    jobs: Mutex<VecDeque<Job>>,
    job_ready: Condvar,
    navigation: Mutex<Option<(u64, Asked, AbortSignal)>>,
    navigation_ready: Condvar,
    arrived: Mutex<Option<Arrived>>,
    ring: Arc<dyn Ring>,
}

/// The network: its client, jar and cache, and the threads that fetch.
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
            jobs: Mutex::new(VecDeque::new()),
            job_ready: Condvar::new(),
            navigation: Mutex::new(None),
            navigation_ready: Condvar::new(),
            arrived: Mutex::new(None),
            ring,
        });
        for _ in 0..RESOURCE_THREADS {
            let shared = shared.clone();
            std::thread::spawn(move || shared.fetch_resources());
        }
        let navigator = shared.clone();
        std::thread::spawn(move || navigator.navigate());
        Net { shared }
    }

    /// A provider for one document: `remote` if its page came over the network, so `file:` is
    /// refused it.
    pub fn provider(&self, remote: bool) -> Arc<Provider> {
        Arc::new(Provider { shared: self.shared.clone(), remote, running: Arc::new(AtomicUsize::new(0)) })
    }

    /// Fetch `asked` as navigation `generation`, in place of any not yet started; `stop` ends it.
    pub fn go(&self, generation: u64, asked: Asked, stop: AbortSignal) {
        if let Ok(mut slot) = self.shared.navigation.lock() {
            *slot = Some((generation, asked, stop));
            self.shared.navigation_ready.notify_one();
        }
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

    /// Keep `kept` under `key`.
    pub fn keep(&self, key: Key, kept: Kept) {
        if let Ok(mut cache) = self.shared.cache.lock() {
            cache.put(key, kept);
        }
    }

    /// What is kept under `key`.
    pub fn kept(&self, key: &Key) -> Option<Kept> {
        self.shared.cache.lock().ok()?.get(key)
    }
}

/// One document's provider: its fetches counted until each is answered.
pub struct Provider {
    shared: Arc<Shared>,
    remote: bool,
    running: Arc<AtomicUsize>,
}

impl Provider {
    /// How many of its document's requests are not yet answered.
    pub fn running(&self) -> usize {
        self.running.load(Ordering::Acquire)
    }
}

impl NetProvider for Provider {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        self.running.fetch_add(1, Ordering::AcqRel);
        let job = Job { request, handler, running: self.running.clone() };
        let refusal = match job.request.url.scheme() {
            "file" if self.remote => Some(String::from("a page from the network may not read files")),
            "data" => None,
            "file" | "http" | "https" => {
                if let Ok(mut jobs) = self.shared.jobs.lock() {
                    jobs.push_back(job);
                    self.shared.job_ready.notify_one();
                }
                return;
            }
            scheme => Some(format!("nxweb fetches no {scheme}: URL")),
        };
        match refusal {
            Some(why) => self.shared.answer(job, Err(why)),
            None => {
                let result = local(&job.request.url).unwrap_or_else(|| Err(String::from("not data")));
                let url = job.request.url.to_string();
                self.shared.answer(job, result.map(|bytes| (url, bytes)))
            }
        }
    }
}

impl Shared {
    /// A resource thread: each request queued, fetched and answered.
    fn fetch_resources(&self) {
        loop {
            let Ok(mut jobs) = self.jobs.lock() else { return };
            let job = loop {
                match jobs.pop_front() {
                    Some(job) => break job,
                    None => match self.job_ready.wait(jobs) {
                        Ok(woken) => jobs = woken,
                        Err(_) => return,
                    },
                }
            };
            drop(jobs);
            let stop = job.request.signal.clone();
            let stopped = || stop.as_ref().is_some_and(AbortSignal::aborted);
            let result = if stopped() { Err(String::from("stopped")) } else { self.resource(&job.request, &stopped) };
            self.answer(job, result);
        }
    }

    /// Hand `result` to the job's handler, then count it done and ring: a ring before the count
    /// could find it running and leave the window waiting.
    fn answer(&self, job: Job, result: Result<(String, Vec<u8>), String>) {
        let url = job.request.url.to_string();
        match result.and_then(|(at, bytes)| oversized(&bytes).map_or(Ok((at, bytes)), Err)) {
            Ok((at, bytes)) => job.handler.bytes(at, Bytes::from(bytes)),
            Err(why) => job.handler.error(url, why),
        }
        job.running.fetch_sub(1, Ordering::AcqRel);
        self.ring.ring();
    }

    /// A page's resource: read from a file, taken from the cache, or fetched.
    fn resource(&self, request: &Request, stopped: &dyn Fn() -> bool) -> Result<(String, Vec<u8>), String> {
        if let Some(read) = local(&request.url) {
            return read.map(|bytes| (request.url.to_string(), bytes));
        }
        let mut headers: Vec<(String, String)> = request
            .headers
            .iter()
            .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_string())))
            .collect();
        if !headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("accept")) {
            headers.push((String::from("accept"), String::from("*/*")));
        }
        let body = forms::encoded(&request.body, request.content_type.as_deref());
        let (status, kept) =
            self.fetch(Asked { method: request.method.clone(), url: request.url.to_string(), body }, headers, stopped)?;
        if !(200..300).contains(&status) {
            return Err(format!("the server answered {status}"));
        }
        Ok((kept.url, kept.body.to_vec()))
    }

    /// The navigation thread: each navigation asked, fetched, and left for the window.
    fn navigate(&self) {
        loop {
            let Ok(mut slot) = self.navigation.lock() else { return };
            let (generation, asked, stop) = loop {
                match slot.take() {
                    Some(job) => break job,
                    None => match self.navigation_ready.wait(slot) {
                        Ok(woken) => slot = woken,
                        Err(_) => return,
                    },
                }
            };
            drop(slot);
            let stopped = || stop.aborted();
            let outcome = match Url::parse(&asked.url).ok().as_ref().and_then(local) {
                Some(read) => read.map(|bytes| (0, Kept { url: asked.url.clone(), kind: None, body: Arc::new(bytes) })),
                None => {
                    let accept = (String::from("accept"), String::from("text/html,application/xhtml+xml,*/*;q=0.8"));
                    self.fetch(asked.clone(), vec![accept], &stopped)
                }
            };
            if let Ok(mut arrived) = self.arrived.lock() {
                *arrived = Some(Arrived { generation, asked, outcome });
            }
            self.ring.ring();
        }
    }

    /// `asked` over HTTP, its body whole; a `GET`'s answer taken from the cache, or kept in it.
    fn fetch(
        &self,
        asked: Asked,
        mut headers: Vec<(String, String)>,
        stopped: &dyn Fn() -> bool,
    ) -> Result<(u16, Kept), String> {
        let key = Key::Get(asked.url.clone());
        if asked.method == Method::GET
            && let Some(kept) = self.cache.lock().ok().and_then(|mut cache| cache.get(&key))
        {
            return Ok((200, kept));
        }
        if !self.missing.is_empty() && asked.url.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:")) {
            return Err(format!("this CPU lacks {}, which TLS here needs", self.missing.join(", ")));
        }
        headers.push((String::from("accept-language"), String::from("en")));
        let request =
            libhttps::Request { method: asked.method.clone(), url: asked.url.clone(), headers, body: asked.body };
        let said = |failure: Failure| said::failure(&failure, &self.trust);
        let answer: Answer = self.client.send(request, Some(&self.jar), stopped).map_err(said)?;
        let header = |name: &str| answer.headers.get(name).and_then(|v| v.to_str().ok()).map(String::from);
        let (status, url, kind, control) =
            (answer.status, answer.url.clone(), header("content-type"), header("cache-control"));
        let body = Arc::new(answer.read(BODY_LIMIT, stopped).map_err(said)?);
        let kept = Kept { url, kind, body };
        if asked.method == Method::GET
            && cache::keeps(status, control.as_deref())
            && let Ok(mut cache) = self.cache.lock()
        {
            cache.put(key, kept.clone());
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
