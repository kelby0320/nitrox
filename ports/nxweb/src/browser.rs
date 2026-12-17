//! The browser without its window: the page shown, navigation and history, and each frame painted.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use libhttps::ureq::http::Method;
use libpage::blitz_dom::{Document, DocumentConfig, FontContext};
use libpage::blitz_html::{HtmlDocument, HtmlProvider};
use libpage::blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use libpage::blitz_traits::net::{AbortController, Url};
use libpage::blitz_traits::shell::{ClipboardError, ColorScheme, ShellProvider, Viewport};
use libpage::blitz_traits::time::Timestamp;
use libpage::{Level, Painter, bands, fnv1a};

use crate::cache::{Kept, Key};
use crate::history::{Asked, Entry, History};
use crate::net::{Arrived, Net, Provider, Ring};
use crate::{forms, pages};

/// What Blitz asks of the window, kept until the window's loop takes it.
pub struct Shell {
    ring: Arc<dyn Ring>,
    redraw: AtomicBool,
    paste: AtomicBool,
    copied: Mutex<Option<String>>,
}

impl ShellProvider for Shell {
    fn request_redraw(&self) {
        self.redraw.store(true, Ordering::Release);
        self.ring.ring();
    }
    fn request_clipboard_text(&self) -> Result<(), ClipboardError> {
        self.paste.store(true, Ordering::Release);
        Ok(())
    }
    fn set_clipboard_text(&self, text: String) -> Result<(), ClipboardError> {
        *self.copied.lock().map_err(|_| ClipboardError)? = Some(text);
        Ok(())
    }
}

/// The navigation a page asked for last, by a link or a form, until the window's loop takes it.
struct Navigations {
    ring: Arc<dyn Ring>,
    asked: Mutex<Option<NavigationOptions>>,
}

impl NavigationProvider for Navigations {
    fn navigate_to(&self, options: NavigationOptions) {
        if let Ok(mut asked) = self.asked.lock() {
            *asked = Some(options);
        }
        self.ring.ring();
    }
}

/// How a navigation enters the history once its page is built.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// A new entry.
    New,
    /// Entry `index`, by back or forward.
    Entry(usize),
    /// The entry shown, again.
    Reload,
}

/// A navigation under way.
struct Pending {
    generation: u64,
    kind: Kind,
    stop: AbortController,
    started: Instant,
}

/// The page shown: its document, and what is known of it.
pub(crate) struct Shown {
    pub(crate) doc: HtmlDocument,
    provider: Arc<Provider>,
    stop: AbortController,
    pub(crate) url: String,
    started: Instant,
    settled: bool,
    restore: f64,
    reported: Option<u64>,
}

/// The browser: its network, faces and painter, the page shown and its history.
pub struct Browser {
    net: Net,
    fonts: FontContext,
    painter: Painter,
    pub(crate) history: History,
    shell: Arc<Shell>,
    navigations: Arc<Navigations>,
    pub(crate) shown: Option<Shown>,
    pending: Option<Pending>,
    generation: u64,
    posts: u64,
    pub(crate) size: (u32, u32),
    pixels: Vec<u8>,
    clock: Instant,
    drawn: Timestamp,
    report: bool,
    /// `--report`'s lines, for the window to print.
    pub said: Vec<String>,
}

impl Browser {
    /// A browser over `net`, drawing in `fonts` at `level`, its page `size`, ringing `ring`; with
    /// `report`, each page it shows is said with its pixels' hash.
    pub fn new(
        net: Net,
        fonts: FontContext,
        level: Level,
        size: (u32, u32),
        ring: Arc<dyn Ring>,
        report: bool,
    ) -> Browser {
        let shell = Arc::new(Shell {
            ring: ring.clone(),
            redraw: AtomicBool::new(false),
            paste: AtomicBool::new(false),
            copied: Mutex::new(None),
        });
        let navigations = Arc::new(Navigations { ring, asked: Mutex::new(None) });
        Browser {
            net,
            fonts,
            painter: Painter::new(level),
            history: History::new(),
            shell,
            navigations,
            shown: None,
            pending: None,
            generation: 0,
            posts: 0,
            size,
            pixels: Vec::new(),
            clock: Instant::now(),
            drawn: Timestamp::from_duration(std::time::Duration::ZERO),
            report,
            said: Vec::new(),
        }
    }

    /// The time on the browser's clock, as Blitz takes it.
    pub(crate) fn now(&self) -> Timestamp {
        Timestamp::from_duration(self.clock.elapsed())
    }

    /// Open what was typed: `about:`, `data:` and `file:` as typed, anything else by `libhttps`'s
    /// rule, no scheme meaning HTTPS.
    pub fn open(&mut self, typed: &str) {
        let typed = typed.trim();
        if typed.is_empty() {
            return;
        }
        let local = ["about:", "data:", "file:"]
            .iter()
            .any(|s| typed.len() >= s.len() && typed[..s.len()].eq_ignore_ascii_case(s));
        let url = if local { typed.to_string() } else { libhttps::with_scheme(typed) };
        self.go(Asked::get(&url), Kind::New);
    }

    /// Go back an entry.
    pub fn back(&mut self) {
        if let Some(index) = self.history.back() {
            self.to_entry(index);
        }
    }

    /// Go forward an entry.
    pub fn forward(&mut self) {
        if let Some(index) = self.history.forward() {
            self.to_entry(index);
        }
    }

    /// Show the entry shown again: a `GET` fetched anew, taking nothing from the cache; a `POST`'s
    /// answer shown again, the form not sent.
    pub fn reload(&mut self) {
        let Some(entry) = self.history.current().cloned() else { return };
        if entry.answer.is_none() {
            self.net.forget_gets();
        }
        self.leave();
        self.go_entry(entry, Kind::Reload);
    }

    /// Stop the navigation under way, the page shown left as it was; or, with none, the page's
    /// fetches under way, though it may fetch what it asks for after.
    pub fn stop(&mut self) {
        if !self.cancel()
            && let Some(shown) = &self.shown
        {
            shown.provider.stop();
        }
    }

    /// Stop the navigation under way, if there is one.
    fn cancel(&mut self) -> bool {
        let Some(pending) = self.pending.take() else { return false };
        pending.stop.abort();
        self.net.stopped();
        true
    }

    /// Whether a page is loading: a navigation under way, or the page shown not settled.
    pub fn loading(&self) -> bool {
        self.pending.is_some() || self.shown.as_ref().is_some_and(|s| !s.settled)
    }

    /// The URL of the page shown, or of the one coming.
    pub fn url(&self) -> &str {
        self.shown.as_ref().map_or("", |s| s.url.as_str())
    }

    /// The page's title, or its host where it has none.
    pub fn title(&self) -> String {
        let Some(shown) = &self.shown else { return String::from("nxweb") };
        let title = shown.doc.find_title_node().map(|n| n.text_content()).unwrap_or_default();
        let title = title.trim();
        if !title.is_empty() {
            return title.to_string();
        }
        Url::parse(&shown.url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| shown.url.clone())
    }

    /// Whether there is an entry to go back or forward to.
    #[cfg(test)]
    pub fn can_go(&self) -> (bool, bool) {
        (self.history.back().is_some(), self.history.forward().is_some())
    }

    /// The page's new size, laid out again at it.
    pub fn resize(&mut self, size: (u32, u32)) {
        if size == self.size {
            return;
        }
        self.size = size;
        if let Some(shown) = &mut self.shown {
            shown.doc.set_viewport(Viewport::new(size.0, size.1, 1.0, ColorScheme::Light));
        }
    }

    /// Take what has come since the last turn: a navigation a page asked for, and a navigation's
    /// answer. `true` if a page was built.
    pub fn take(&mut self) -> bool {
        let asked = self.navigations.asked.lock().ok().and_then(|mut a| a.take());
        if let Some(options) = asked {
            self.asked_by_page(options);
        }
        match self.net.arrived() {
            Some(arrived) if self.pending.as_ref().is_some_and(|p| p.generation == arrived.generation) => {
                self.arrive(arrived);
                true
            }
            _ => false,
        }
    }

    /// The text Blitz copied, for the window to put on the clipboard.
    pub fn copied(&self) -> Option<String> {
        self.shell.copied.lock().ok()?.take()
    }

    /// Whether Blitz asked for the clipboard's text, which the window hands to [`paste`](Self::paste).
    pub fn wants_paste(&self) -> bool {
        self.shell.paste.swap(false, Ordering::AcqRel)
    }

    /// Whether Blitz asked for a frame since the last.
    pub fn wants_frame(&self) -> bool {
        self.shell.redraw.swap(false, Ordering::AcqRel)
    }

    /// Whether to draw a frame this turn, `changed` if something came.
    pub fn needs_frame(&self, changed: bool) -> bool {
        changed | self.wants_frame() || self.due()
    }

    /// Whether a frame is due though nothing came: the time [`wake_at`](Self::wake_at) named has
    /// come.
    pub fn due(&self) -> bool {
        self.wake_at().is_some_and(|at| at <= self.now())
    }

    /// A navigation a page asked for, by a link or a form.
    fn asked_by_page(&mut self, options: NavigationOptions) {
        let to_file = options.url.scheme() == "file";
        if to_file && !self.url().starts_with("file:") {
            eprintln!("nxweb: refused {}: a page from the network may not open files", options.url);
            return;
        }
        let body = forms::encoded(&options.document_resource, options.content_type.as_deref());
        self.go(Asked { method: options.method, url: options.url.to_string(), body }, Kind::New);
    }

    fn to_entry(&mut self, index: usize) {
        let Some(entry) = self.history.entry(index).cloned() else { return };
        self.leave();
        self.go_entry(entry, Kind::Entry(index));
    }

    /// The scroll of the page left kept in its entry.
    fn leave(&mut self) {
        if let Some(shown) = &self.shown {
            self.history.keep_scroll(shown.doc.viewport_scroll().y);
        }
    }

    /// Show `entry` again: a `POST`'s kept answer, or its request made again.
    fn go_entry(&mut self, entry: Entry, kind: Kind) {
        let Some(id) = entry.answer else { return self.go(entry.asked, kind) };
        self.cancel();
        self.generation += 1;
        let stop = AbortController::default();
        self.pending = Some(Pending { generation: self.generation, kind, stop, started: Instant::now() });
        let outcome = match self.net.kept(&Key::Post(id)) {
            Some(kept) => Ok((200, kept)),
            None => Err(String::new()),
        };
        self.arrive(Arrived { generation: self.generation, asked: entry.asked, outcome });
    }

    /// Start `asked` in place of the navigation under way; the page shown loads on until the answer
    /// replaces it.
    fn go(&mut self, asked: Asked, kind: Kind) {
        self.cancel();
        if kind == Kind::New {
            self.leave();
        }
        self.generation += 1;
        let stop = AbortController::default();
        let signal = stop.signal.clone();
        self.pending = Some(Pending { generation: self.generation, kind, stop, started: Instant::now() });
        if asked.url.eq_ignore_ascii_case("about:blank") {
            let kept = Kept {
                url: asked.url.clone(),
                kind: Some(String::from("text/html")),
                body: Arc::new(pages::BLANK.into()),
            };
            return self.arrive(Arrived { generation: self.generation, asked, outcome: Ok((200, kept)) });
        }
        self.net.go(self.generation, asked, signal, matches!(kind, Kind::Entry(_)));
    }

    /// Build the page a navigation's answer makes, and enter it in the history as it asked.
    fn arrive(&mut self, arrived: Arrived) {
        let Some(pending) = self.pending.take() else { return };
        let Arrived { asked, outcome, .. } = arrived;
        let (html, url) = match &outcome {
            Ok((status, kept)) => (page_of(*status, kept), kept.url.clone()),
            Err(why) if why.is_empty() => (pages::gone(&asked.url), asked.url.clone()),
            Err(why) => (pages::failed(&asked.url, why), asked.url.clone()),
        };
        let restore = match pending.kind {
            Kind::New => {
                // A failed answer is kept too: its form may have been taken before the failure.
                let answer = (asked.method == Method::POST).then(|| {
                    self.posts += 1;
                    let kept = match &outcome {
                        Ok((_, kept)) => kept.clone(),
                        Err(_) => Kept { url: url.clone(), kind: None, body: Arc::new(html.clone().into_bytes()) },
                    };
                    self.net.keep(Key::Post(self.posts), kept);
                    self.posts
                });
                self.history.enter(Entry { asked, scroll: 0.0, answer });
                0.0
            }
            Kind::Entry(index) => {
                self.history.arrive(index);
                self.history.current().map_or(0.0, |e| e.scroll)
            }
            Kind::Reload => self.history.current().map_or(0.0, |e| e.scroll),
        };
        self.build(&html, &url, restore, pending.started);
    }

    /// The document for `html` from `url`, shown in place of the page before.
    fn build(&mut self, html: &str, url: &str, restore: f64, started: Instant) {
        if let Some(old) = self.shown.take() {
            old.stop.abort();
            old.provider.stop();
        }
        let provider = self.net.provider(!url.starts_with("file:"));
        let stop = AbortController::default();
        let config = DocumentConfig {
            viewport: Some(Viewport::new(self.size.0, self.size.1, 1.0, ColorScheme::Light)),
            base_url: Some(url.to_string()),
            net_provider: Some(provider.clone()),
            navigation_provider: Some(self.navigations.clone()),
            shell_provider: Some(self.shell.clone()),
            html_parser_provider: Some(Arc::new(HtmlProvider)),
            font_ctx: Some(self.fonts.clone()),
            abort_signal: Some(stop.signal.clone()),
            ..Default::default()
        };
        let mut doc = HtmlDocument::from_html(html, config);
        doc.rebase_clock(self.now());
        self.shown =
            Some(Shown { doc, provider, stop, url: url.to_string(), started, settled: false, restore, reported: None });
    }

    /// Resolve and paint the page shown, its RGBA pixels if it has one. It settles once none of its
    /// fetches was running before the resolve or after it, Blitz holds nothing for it, and its
    /// scroll is put back; `--report` says so, and every picture after.
    pub fn frame(&mut self) -> Option<&[u8]> {
        let now = self.now();
        self.drawn = now;
        let (width, height) = self.size;
        let shown = self.shown.as_mut()?;
        let quiet = shown.provider.running() == 0;
        shown.doc.poll(None);
        shown.doc.resolve_and_settle(now, None);
        let settling = !shown.settled
            && quiet
            && shown.provider.running() == 0
            && !shown.doc.has_pending_critical_resources()
            && !shown.doc.has_pending_events();
        if settling {
            let fragment = Url::parse(&shown.url).ok().and_then(|u| u.fragment().map(String::from));
            if !fragment.is_some_and(|f| shown.doc.scroll_to_fragment(&f)) {
                shown.doc.scroll_viewport_by(0.0, -shown.restore);
            }
            shown.doc.resolve_and_settle(now, None);
            shown.settled = true;
        }
        self.pixels.clear();
        self.pixels.extend_from_slice(self.painter.paint(&mut shown.doc, width, height));
        let started = shown.started;
        let scroll = shown.doc.viewport_scroll().y;
        let hash = fnv1a(&self.pixels);
        let fresh = shown.settled && shown.reported != Some(hash);
        shown.reported = if shown.settled { Some(hash) } else { None };
        let url = shown.url.clone();
        if self.report && settling {
            self.say(&format!("nxweb: shown {url} in {} ms", started.elapsed().as_millis()));
        }
        if self.report && fresh {
            let bands: Vec<String> = bands(&self.pixels, width).iter().map(|b| format!("{b:04x}")).collect();
            self.say(&format!("nxweb: pixels {hash:016x}; scroll {scroll}"));
            self.say(&format!("nxweb: bands {}", bands.join(" ")));
        }
        Some(&self.pixels)
    }

    /// When the page next needs a frame though nothing comes: Blitz's next time, or an animation's
    /// next frame, 16 ms after the last.
    pub fn wake_at(&self) -> Option<Timestamp> {
        let shown = self.shown.as_ref()?;
        let next = shown.doc.is_animating().then(|| self.drawn + std::time::Duration::from_millis(16));
        match (next, shown.doc.needs_wakeup_at()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn say(&mut self, line: &str) {
        self.said.push(line.to_string());
    }
}

/// The page an answer makes: HTML as it came, text and images in pages of ours, an error with no
/// body said, and anything else said not shown.
fn page_of(status: u16, kept: &Kept) -> String {
    let media = kept.kind.as_deref().and_then(|k| k.split(';').next()).map(|k| k.trim().to_ascii_lowercase());
    let body = String::from_utf8_lossy(&kept.body);
    if status >= 400 && kept.body.is_empty() {
        return pages::failed(&kept.url, &format!("the server answered {status}"));
    }
    match media.as_deref() {
        None | Some("text/html" | "application/xhtml+xml") => body.into_owned(),
        Some("text/plain") => pages::text(&body),
        Some(image) if image.starts_with("image/") => pages::image(&kept.url),
        Some(other) => pages::unshown(&kept.url, other),
    }
}

#[cfg(test)]
mod tests;
