use std::fs;
use std::path::{Path, PathBuf};

use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_traits::net::Url;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;

use super::*;

const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");

/// Text and a gradient, so a picture holds the colours [`render`] asks of one.
const INKED: &str =
    "<p>Text in DejaVu Sans.</p><div style='height:40px;background:conic-gradient(red,lime,blue,red)'></div>";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("libpage-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn level() -> Level {
    crate::level(None).unwrap()
}

/// The RGB of the pixel at `x`, `y` of RGBA `pixels` `width` wide.
fn at(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 3] {
    let i = (y * width + x) as usize * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn png(path: &Path, rgb: [u8; 3]) {
    let mut encoder = png::Encoder::new(fs::File::create(path).unwrap(), 16, 16);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header().unwrap().write_image_data(&rgb.repeat(256)).unwrap();
}

/// **`file:` and `data:` are read here, and any other scheme is left to the caller.**
#[test]
fn file_and_data_urls_are_read_and_others_left() {
    let dir = scratch("local");
    fs::write(dir.join("a b.txt"), "beside").unwrap();
    let url = |s: &str| Url::parse(s).unwrap();
    let file = url(&format!("file://{}/a%20b.txt", dir.display()));
    assert_eq!(local(&file), Some(Ok(b"beside".to_vec())));
    let missing = local(&url(&format!("file://{}/gone", dir.display()))).unwrap();
    assert!(missing.is_err_and(|why| why.contains("gone")));
    assert_eq!(local(&url("data:text/plain,hi%20there")), Some(Ok(b"hi there".to_vec())));
    assert_eq!(local(&url("data:;base64,aGk=")), Some(Ok(b"hi".to_vec())));
    assert_eq!(local(&url("https://example.com/")), None);
}

/// **A local URL's type is a `data:` URL's own, or a file's by its extension**, text by default.
#[test]
fn a_local_urls_type_is_its_own_or_its_extensions() {
    let kind = |s: &str| kind(&Url::parse(s).unwrap());
    assert_eq!(kind("data:image/png;base64,AA==").as_deref(), Some("image/png"));
    assert_eq!(kind("data:,x").as_deref(), Some("text/plain;charset=US-ASCII"));
    assert_eq!(kind("file:///a/b.HTML").as_deref(), Some("text/html"));
    assert_eq!(kind("file:///a/b.jpeg").as_deref(), Some("image/jpeg"));
    assert_eq!(kind("file:///a/b.webp").as_deref(), Some("image/webp"));
    assert_eq!(kind("file:///a/notes").as_deref(), Some("text/plain"));
    assert_eq!(kind("https://example.com/a.png"), None);
}

/// **A page reads its stylesheet and its image from beside it**, each drawn where it says.
#[test]
fn a_page_reads_its_stylesheet_and_image_beside_it() {
    let dir = scratch("beside");
    let css = "body { background: rgb(200, 30, 40); margin: 0 }\n\
               .late { position: absolute; left: 150px; top: 100px; width: 16px; height: 16px; \
               background-image: url(late.png) }";
    fs::write(dir.join("style.css"), css).unwrap();
    png(&dir.join("dot.png"), [10, 200, 30]);
    png(&dir.join("late.png"), [40, 50, 220]);
    let html = format!(
        "<html><head><link rel=stylesheet href=style.css></head><body>{INKED}\
         <img src=dot.png style='position:absolute;left:100px;top:100px'><div class=late></div></body></html>"
    );
    let url = format!("file://{}/page.html", dir.display());
    let page = Page { url: Some(&url), size: (300, 200), ..Page::new(&html) };
    let picture = render(&page, ASSETS, level()).unwrap();
    assert_eq!(at(&picture.pixels, 300, 5, 190), [200, 30, 40], "the stylesheet's background");
    assert_eq!(at(&picture.pixels, 300, 108, 108), [10, 200, 30], "the image");
    assert_eq!(at(&picture.pixels, 300, 158, 108), [40, 50, 220], "the image only the stylesheet names");
    let unread = render(&Page { url: None, ..page }, ASSETS, level()).unwrap();
    assert_eq!(at(&unread.pixels, 300, 5, 190), [255, 255, 255], "no URL, nothing read");
}

/// **A page scrolled down is the same page, shifted up**, row for row.
#[test]
fn a_page_scrolled_is_the_page_shifted_up() {
    let block = |i: u8| format!("<div style='height:50px;background:rgb({},90,{})'></div>", i * 20, 240 - i * 20);
    let (above, below): (String, String) = ((0..2).map(block).collect(), (2..12).map(block).collect());
    let html = format!("<body style='margin:0'>{above}{INKED}{below}</body>");
    let tall = render(&Page { size: (300, 300), ..Page::new(&html) }, ASSETS, level()).unwrap();
    let scrolled = render(&Page { size: (300, 200), scroll: 100.0, ..Page::new(&html) }, ASSETS, level()).unwrap();
    let row = 300 * 4;
    assert_eq!(scrolled.pixels, tall.pixels[100 * row..300 * row], "rows 100 to 300, at the top");
    let top = render(&Page { size: (300, 200), ..Page::new(&html) }, ASSETS, level()).unwrap();
    assert_ne!(scrolled.pixels, top.pixels);
}

/// **A painter kept between frames paints as a fresh one does**, at each size it is given.
#[test]
fn a_painter_kept_between_frames_paints_as_a_fresh_one() {
    let html = format!("<body>{INKED}</body>");
    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            viewport: Some(Viewport::new(300, 200, 1.0, ColorScheme::Light)),
            font_ctx: Some(fonts(ASSETS).unwrap()),
            ..Default::default()
        },
    );
    let base = doc.as_mut();
    base.resolve_frame(Timestamp::ZERO);
    let mut kept = Painter::new(level());
    let first = kept.paint(base, 300, 200).to_vec();
    assert_eq!(kept.paint(base, 200, 100), Painter::new(level()).paint(base, 200, 100));
    let again = kept.paint(base, 300, 200).to_vec();
    assert_eq!(again, Painter::new(level()).paint(base, 300, 200));
    assert_eq!(first, again);
    assert!(extent(base).1 >= 40.0, "{:?}", extent(base));
}
