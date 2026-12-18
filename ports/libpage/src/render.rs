//! A page rendered whole to a picture, with no window: its resources read from files.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use blitz_dom::{BaseDocument, DocumentConfig, Point};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;

use crate::{Files, Level, Painter, fonts};

/// A picture's width, unless a page says another.
pub const WIDTH: u32 = 1024;
/// A picture's height, unless a page says another.
pub const HEIGHT: u32 = 768;
/// Fewer distinct colours than this is a page drawn blank: a blank page has one, and text and
/// gradients make hundreds, a flat page of text alone as Preact's TodoMVC is 234. A page drawn
/// without its faces still has its gradients, so [`fonts`] refuses that.
pub(crate) const COLOURS_MIN: usize = 64;
/// How many times a page is resolved for what its resources lead it to ask, before it is refused.
const PASSES_MAX: usize = 16;

/// A page to render: its HTML, the `file:` URL its resources are read beside, its size, and how far
/// it is scrolled down; whether its scripts run, and what is given to it then; and an element to
/// find.
pub struct Page<'a> {
    /// Its HTML.
    pub html: &'a str,
    /// Where it is, if it names resources: they are read through [`Files`].
    pub url: Option<&'a str>,
    /// Its width and height in pixels.
    pub size: (u32, u32),
    /// How far down it is scrolled, in pixels.
    pub scroll: f64,
    /// Whether its scripts run, with the feature `scripts`: its timers on the script layer's
    /// virtual time, each as it comes due, until none is due within [`TIMERS_WITHIN`] or
    /// [`TIMERS_MAX`] have run.
    pub scripts: bool,
    /// What is given to it, in order, once its scripts have run.
    pub input: &'a [Input<'a>],
    /// A selector whose first element's box the picture says.
    pub find: Option<&'a str>,
}

/// What is given to a page whose scripts run, as `nxweb` gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input<'a> {
    /// A click at a point of the page, in its pixels.
    Click(f32, f32),
    /// Text typed, `\n` as Enter.
    Type(&'a str),
}

impl<'a> Page<'a> {
    /// `html` at [`WIDTH`] by [`HEIGHT`], at its top, naming no resource, its scripts not run.
    pub fn new(html: &'a str) -> Page<'a> {
        Page { html, url: None, size: (WIDTH, HEIGHT), scroll: 0.0, scripts: false, input: &[], find: None }
    }
}

/// How far ahead a scripted page's timers are run.
pub const TIMERS_WITHIN: Duration = Duration::from_secs(1);
/// How many of a scripted page's timers are run at most.
pub const TIMERS_MAX: usize = 100;

/// What a render made: its RGBA pixels, how many colours they hold, and what parsing, styling and
/// layout, and painting took.
pub struct Picture {
    /// Its pixels, RGBA.
    pub pixels: Vec<u8>,
    /// How many distinct colours they hold.
    pub colours: usize,
    /// What parsing, styling and layout, and painting took.
    pub took: [Duration; 3],
    /// The box of the element [`Page::find`] names, if one matches: its left, top, width and
    /// height in the page's pixels.
    pub found: Option<[f64; 4]>,
}

/// `page` rendered from the faces in `fonts_dir` at `level`, once every resource it leads to is
/// read; refused if it holds too few colours.
pub fn render(page: &Page, fonts_dir: &str, level: Level) -> Result<Picture, String> {
    let start = Instant::now();
    let (width, height) = page.size;
    let files = Arc::new(Files::default());
    let config = DocumentConfig {
        viewport: Some(Viewport::new(width, height, 1.0, ColorScheme::Light)),
        font_ctx: Some(fonts(fonts_dir)?),
        base_url: page.url.map(String::from),
        net_provider: page.url.map(|_| files.clone() as _),
        ..Default::default()
    };
    if page.scripts {
        #[cfg(feature = "scripts")]
        return scripted(page, config, &files, level, start);
        #[cfg(not(feature = "scripts"))]
        return Err(String::from("built without scripts"));
    }
    let mut doc = HtmlDocument::from_html(page.html, config);
    let parsed = Instant::now();
    let base = doc.as_mut();
    base.set_viewport_scroll(Point { x: 0.0, y: page.scroll });
    read_all(base, &files, Timestamp::ZERO)?;
    picture(base, page, level, [start, parsed])
}

/// Resolve `base` at `now` until none of its resources is left to read.
fn read_all(base: &mut BaseDocument, files: &Files, now: Timestamp) -> Result<(), String> {
    for pass in 0.. {
        let asked = files.answered();
        base.resolve_frame(now);
        if files.answered() == asked && !base.has_pending_critical_resources() {
            return Ok(());
        }
        if pass == PASSES_MAX {
            return Err(format!("still reading resources after {PASSES_MAX} passes"));
        }
    }
    unreachable!("the passes end or fail")
}

/// `base` painted, refused if it holds too few colours, with what `page` asks found.
fn picture(
    base: &mut BaseDocument,
    page: &Page,
    level: Level,
    [start, parsed]: [Instant; 2],
) -> Result<Picture, String> {
    let (width, height) = page.size;
    let resolved = Instant::now();
    let pixels = Painter::new(level).paint(base, width, height).to_vec();
    let painted = Instant::now();
    let colours = pixels.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect::<HashSet<_>>();
    if colours.len() < COLOURS_MIN {
        return Err(format!("{} colours, fewer than {COLOURS_MIN}: a page drawn blank", colours.len()));
    }
    let found = match page.find {
        Some(selector) => {
            let id = base.query_selector(selector).map_err(|_| format!("{selector:?} is no selector"))?;
            id.and_then(|id| base.get_client_bounding_rect(id)).map(|r| [r.x, r.y, r.width, r.height])
        }
        None => None,
    };
    let took = [parsed - start, resolved - parsed, painted - resolved];
    Ok(Picture { pixels, colours: colours.len(), took, found })
}

/// `page` rendered with its scripts run: each poll and each input a turn of [`crate::LIMIT`], its
/// timers on virtual time, its scripts and `fetch()`es read beside it. A page of an origin, a file
/// or a site, has storage of its own, empty, as `nxweb` gives it; one of none is denied it.
#[cfg(feature = "scripts")]
fn scripted(
    page: &Page,
    config: DocumentConfig,
    files: &Files,
    level: Level,
    start: Instant,
) -> Result<Picture, String> {
    use crate::scripts::{FilesFetcher, click, in_turn, scripted, typed};

    let doc = scripted(page.html, config).with_fetcher(FilesFetcher).with_virtual_time();
    let origin = page.url.and_then(|url| blitz_traits::net::Url::parse(url).ok());
    let mut doc = match origin.is_some_and(|url| matches!(url.scheme(), "file" | "http" | "https")) {
        true => doc.with_storage(Default::default(), Default::default()),
        false => doc,
    };
    let parsed = Instant::now();
    let settle = |doc: &mut blitz_vibey_script::ScriptDocument| -> Result<(), String> {
        use blitz_dom::Document;
        let origin = doc.clock_now();
        let mut timers = 0;
        for _ in 0..PASSES_MAX + TIMERS_MAX {
            in_turn(doc, |doc| doc.poll(None));
            let now = doc.clock_now();
            read_all(&mut doc.inner_mut(), files, now)?;
            if doc.fetches_waiting() > 0 {
                continue;
            }
            match doc.next_timer_deadline() {
                Some(next) if next <= origin + TIMERS_WITHIN && timers < TIMERS_MAX => {
                    doc.advance_clock_to(next);
                    timers += 1;
                }
                _ => return Ok(()),
            }
        }
        Err(String::from("its scripts still fetching after every pass"))
    };
    settle(&mut doc)?;
    for input in page.input {
        let now = doc.clock_now();
        match *input {
            Input::Click(x, y) => click(&mut doc, (x, y), now),
            Input::Type(text) => typed(&mut doc, text, now),
        }
        settle(&mut doc)?;
    }
    let now = doc.clock_now();
    let mut base = blitz_dom::Document::inner_mut(&mut doc);
    base.set_viewport_scroll(Point { x: 0.0, y: page.scroll });
    base.resolve_frame(now);
    picture(&mut base, page, level, [start, parsed])
}
