//! A page rendered whole to a picture, with no window: its resources read from files.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use blitz_dom::{DocumentConfig, Point};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;

use crate::{Files, Level, Painter, fonts};

/// A picture's width, unless a page says another.
pub const WIDTH: u32 = 1024;
/// A picture's height, unless a page says another.
pub const HEIGHT: u32 = 768;
/// Fewer distinct colours than this is a page drawn blank: text and gradients make thousands. A page
/// drawn without its faces still has its gradients, so [`fonts`] refuses that.
const COLOURS_MIN: usize = 256;
/// How many times a page is resolved for what its resources lead it to ask, before it is refused.
const PASSES_MAX: usize = 16;

/// A page to render: its HTML, the `file:` URL its resources are read beside, its size, and how far
/// it is scrolled down.
pub struct Page<'a> {
    /// Its HTML.
    pub html: &'a str,
    /// Where it is, if it names resources: they are read through [`Files`].
    pub url: Option<&'a str>,
    /// Its width and height in pixels.
    pub size: (u32, u32),
    /// How far down it is scrolled, in pixels.
    pub scroll: f64,
}

impl<'a> Page<'a> {
    /// `html` at [`WIDTH`] by [`HEIGHT`], at its top, naming no resource.
    pub fn new(html: &'a str) -> Page<'a> {
        Page { html, url: None, size: (WIDTH, HEIGHT), scroll: 0.0 }
    }
}

/// What a render made: its RGBA pixels, how many colours they hold, and what parsing, styling and
/// layout, and painting took.
pub struct Picture {
    /// Its pixels, RGBA.
    pub pixels: Vec<u8>,
    /// How many distinct colours they hold.
    pub colours: usize,
    /// What parsing, styling and layout, and painting took.
    pub took: [Duration; 3],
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
    let mut doc = HtmlDocument::from_html(page.html, config);
    let parsed = Instant::now();
    let base = doc.as_mut();
    base.set_viewport_scroll(Point { x: 0.0, y: page.scroll });
    for pass in 0.. {
        let asked = files.answered();
        base.resolve_frame(Timestamp::ZERO);
        if files.answered() == asked && !base.has_pending_critical_resources() {
            break;
        }
        if pass == PASSES_MAX {
            return Err(format!("still reading resources after {PASSES_MAX} passes"));
        }
    }
    let resolved = Instant::now();
    let pixels = Painter::new(level).paint(base, width, height).to_vec();
    let painted = Instant::now();

    let colours = pixels.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect::<HashSet<_>>();
    if colours.len() < COLOURS_MIN {
        return Err(format!("{} colours, fewer than {COLOURS_MIN}: a page drawn blank", colours.len()));
    }
    Ok(Picture { pixels, colours: colours.len(), took: [parsed - start, resolved - parsed, painted - resolved] })
}
