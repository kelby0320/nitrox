//! The page's document, plain or running its scripts, and what its scripts reach: their own
//! scripts fetched ahead, the network, the jar, storage, and the log.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use libpage::blitz_dom::{DocGuard, DocGuardMut, Document};
use libpage::blitz_html::HtmlDocument;
use libpage::blitz_traits::events::UiEvent;
use libpage::blitz_traits::net::{Bytes, NetHandler, Url};
use libpage::blitz_traits::time::Timestamp;
use libpage::blitz_vibey_script::{
    AREA_MAX, FetchAnswer, FetchError, Fetched, ScriptDocument, ScriptFetcher, ScriptRequest, SharedArea,
};
use url::Origin;

use crate::net::{Net, Provider};

/// The most a window's storage holds, every origin's two areas together: past it, the origin used
/// longest ago is let go. An area's own most alone would let a few sites fill the machine.
pub const STORAGE_MAX: usize = 16 << 20;

/// How much of a line of a script's the log takes.
pub const LINE_MAX: usize = 200;

/// A page's document: plain, or running its scripts.
pub enum Doc {
    /// Its scripts not run.
    Plain(HtmlDocument),
    /// Its scripts run.
    Scripted(ScriptDocument),
}

impl Doc {
    /// Its document.
    pub fn base(&self) -> DocGuard<'_> {
        match self {
            Doc::Plain(doc) => doc.inner(),
            Doc::Scripted(doc) => doc.inner(),
        }
    }

    /// Its document, to change.
    pub fn base_mut(&mut self) -> DocGuardMut<'_> {
        match self {
            Doc::Plain(doc) => doc.inner_mut(),
            Doc::Scripted(doc) => doc.inner_mut(),
        }
    }

    /// `event` given to it, its scripts' listeners first, within the turn's `deadline`.
    pub fn handle_ui_event(&mut self, event: UiEvent, deadline: Instant) {
        match self {
            Doc::Plain(doc) => doc.handle_ui_event(event),
            Doc::Scripted(doc) => {
                doc.set_deadline(Some(deadline));
                doc.handle_ui_event(event);
            }
        }
    }

    /// Polled, within the turn's `deadline`: its scripts run the first time, and its due timers,
    /// queued jobs and `fetch()` answers after.
    pub fn poll(&mut self, deadline: Instant) {
        match self {
            Doc::Plain(doc) => {
                doc.poll(None);
            }
            Doc::Scripted(doc) => {
                doc.set_deadline(Some(deadline));
                doc.poll(None);
            }
        }
    }

    /// When its next timer is due.
    pub fn next_timer(&self) -> Option<Timestamp> {
        match self {
            Doc::Plain(_) => None,
            Doc::Scripted(doc) => doc.next_timer_deadline(),
        }
    }

    /// Whether its scripts have work a deadline left for the next turn.
    pub fn left_over(&self, deadline: Instant) -> bool {
        matches!(self, Doc::Scripted(doc) if doc.fetches_waiting() > 0 || Instant::now() >= deadline)
    }

    /// Its scripts' errors since the last call, each cut for the log.
    pub fn take_errors(&mut self) -> Vec<String> {
        match self {
            Doc::Plain(_) => Vec::new(),
            Doc::Scripted(doc) => doc.take_js_errors().iter().map(|e| cut(e)).collect(),
        }
    }
}

/// The external scripts a page names, by URL, as they come: their text, or why there is none.
pub type Scripts = Arc<Mutex<HashMap<String, Result<String, String>>>>;

/// Fetch `url`, a script the page names, through the page's provider, as its other resources
/// are, into `scripts`.
pub fn fetch_ahead(provider: &Provider, url: &Url, scripts: &Scripts) {
    use libpage::blitz_traits::net::{NetProvider, Request};
    let handler = Box::new(Ahead { url: url.to_string(), scripts: scripts.clone() });
    provider.fetch(0, Request::get(url.clone()), handler);
}

/// Where a script fetched ahead goes.
struct Ahead {
    url: String,
    scripts: Scripts,
}

impl NetHandler for Ahead {
    fn bytes(self: Box<Self>, _: String, bytes: Bytes) {
        if let Ok(mut scripts) = self.scripts.lock() {
            scripts.insert(self.url, Ok(String::from_utf8_lossy(&bytes).into_owned()));
        }
    }

    fn error(self: Box<Self>, _: String, why: String) {
        if let Ok(mut scripts) = self.scripts.lock() {
            scripts.insert(self.url, Err(why));
        }
    }
}

/// A page's scripts' way to the network: its scripts fetched ahead, a module's import fetched
/// while the window waits, no longer than the turn's deadline, and `fetch()` on the resource
/// threads, one made before the page's load event among its requests until answered.
pub struct PageFetcher {
    /// The network.
    pub net: Net,
    /// The page's provider, which counts its requests.
    pub provider: Arc<Provider>,
    /// Its scripts fetched ahead.
    pub scripts: Scripts,
    /// The turn's deadline.
    pub deadline: Rc<Cell<Instant>>,
}

impl ScriptFetcher for PageFetcher {
    fn fetch(&self, url: &Url, _: Option<&Origin>) -> Result<Fetched, FetchError> {
        // TODO(imports-ahead): a module's import, never fetched ahead, is fetched here while the
        // window waits.
        let ahead = self.scripts.lock().ok().and_then(|scripts| scripts.get(url.as_str()).cloned());
        let fetched = ahead.unwrap_or_else(|| self.net.fetch_now(url, self.deadline.get()));
        fetched.map(|text| Fetched { url: url.clone(), text }).map_err(FetchError::InvalidData)
    }

    fn fetch_async(&self, request: ScriptRequest, answer: FetchAnswer) {
        let counted = request.before_load;
        self.provider.script_fetch(request, answer, counted);
    }
}

/// A window's storage: each origin's two areas, `localStorage`'s and `sessionStorage`'s, for the
/// window's life, as its jar is, and when each was last handed out.
#[derive(Default)]
pub struct Stores {
    origins: Vec<(String, SharedArea, SharedArea, u64)>,
    handed: u64,
}

impl Stores {
    /// The areas of `url`'s origin, made if new; `None` for a page of no origin, `data:` or
    /// `about:`. `file:` pages share one. Past [`STORAGE_MAX`] in all, the origins handed out
    /// longest ago are let go, never this one.
    pub fn areas(&mut self, url: &Url) -> Option<(SharedArea, SharedArea)> {
        let origin = match url.scheme() {
            "http" | "https" => url.origin().ascii_serialization(),
            "file" => String::from("file:"),
            _ => return None,
        };
        self.handed += 1;
        let at = match self.origins.iter().position(|(o, ..)| *o == origin) {
            Some(at) => at,
            None => {
                self.origins.push((origin.clone(), SharedArea::default(), SharedArea::default(), 0));
                self.origins.len() - 1
            }
        };
        self.origins[at].3 = self.handed;
        while self.bytes() > STORAGE_MAX {
            let oldest = self.origins.iter().enumerate().filter(|(_, (o, ..))| *o != origin).min_by_key(|(_, e)| e.3);
            let Some((oldest, _)) = oldest else { break };
            self.origins.remove(oldest);
        }
        let (_, local, session, _) = self.origins.iter().find(|(o, ..)| *o == origin)?;
        Some((local.clone(), session.clone()))
    }

    /// The bytes every area holds.
    fn bytes(&self) -> usize {
        self.origins.iter().map(|(_, local, session, _)| local.borrow().bytes() + session.borrow().bytes()).sum()
    }
}

const _: () = assert!(2 * AREA_MAX < STORAGE_MAX, "one origin's areas fit beside another's");

/// The console's lines, which the script layer logs under `js_console`, on standard error.
pub struct ConsoleLog;

impl log::Log for ConsoleLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target() == "js_console"
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("nxweb: console: {}", cut(&record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

/// `line`'s first line, cut at [`LINE_MAX`] characters.
pub fn cut(line: &str) -> String {
    let first = line.lines().next().unwrap_or_default();
    match first.char_indices().nth(LINE_MAX) {
        Some((at, _)) => format!("{}…", &first[..at]),
        None => first.to_string(),
    }
}
