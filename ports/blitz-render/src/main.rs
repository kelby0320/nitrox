//! **A page rendered by Blitz to a picture**, as `nxweb` draws one, with no window and no network:
//! parsed, styled, laid out and painted on the CPU, at a SIMD level `--simd` may pin. It prints the
//! pixels' hash, a hash for each band of rows, and its times and peak; `test-qemu` compares the
//! guest's lines with the same program's on the host.
//!
//! `blitz-render [--simd avx2|sse4.2] FONTS PAGE OUT`: `PAGE` `-` is its own page, `OUT` `-` none.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyrender::{AntiAliasing, ImageRenderer, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use blitz_traits::time::Timestamp;
use fearless_simd::Level;
use parley::FontContext;
use parley::fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};
use peniko::kurbo::Rect;
use peniko::{Color, Fill};

const PAGE: &str = include_str!("page.html");
const WIDTH: u32 = 1024;
const HEIGHT: u32 = 768;
const BAND_ROWS: usize = 64;
/// Fewer distinct colours than this is a page drawn blank: text and gradients make thousands. A page
/// drawn without its faces still has its gradients, so [`fonts`] refuses that.
const COLOURS_MIN: usize = 256;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("blitz-render: {why}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let simd = match args.first().map(String::as_str) {
        Some("--simd") if args.len() > 1 => Some(args.drain(..2).nth(1).unwrap_or_default()),
        _ => None,
    };
    let [fonts_dir, page, out] = <[String; 3]>::try_from(args)
        .map_err(|_| "usage: blitz-render [--simd avx2|sse4.2] FONTS PAGE OUT".to_string())?;
    let level = level(simd.as_deref())?;
    let html = match page.as_str() {
        "-" => PAGE.to_string(),
        path => fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?,
    };
    let picture = render(&html, &fonts_dir, level)?;
    let bands: Vec<String> = picture
        .pixels
        .chunks(WIDTH as usize * 4 * BAND_ROWS)
        .map(|band| format!("{:04x}", fnv1a(band) as u16))
        .collect();
    println!("blitz-render: pixels {:016x}; {} colours", fnv1a(&picture.pixels), picture.colours);
    println!("blitz-render: bands {}", bands.join(" "));
    let [parse, resolve, paint] = picture.took.map(|t| t.as_millis());
    println!("blitz-render: took parse {parse} ms, style and layout {resolve} ms, paint {paint} ms");
    let simd_name = format!("{level:?}");
    println!("blitz-render: peak {}; simd {}", peak(), simd_name.split('(').next().unwrap_or("?"));
    if out != "-" {
        let mut ppm = format!("P6 {WIDTH} {HEIGHT} 255\n").into_bytes();
        ppm.extend(picture.pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
        fs::write(&out, ppm).map_err(|e| format!("write {out}: {e}"))?;
    }
    Ok(())
}

/// What a render made: its RGBA pixels, how many colours they hold, and what parsing, styling and
/// layout, and painting took.
struct Picture {
    pixels: Vec<u8>,
    colours: usize,
    took: [Duration; 3],
}

/// `html` rendered from the faces in `fonts_dir` at `level`, refused if it holds too few colours.
fn render(html: &str, fonts_dir: &str, level: Level) -> Result<Picture, String> {
    let start = Instant::now();
    let config = DocumentConfig {
        viewport: Some(Viewport::new(WIDTH, HEIGHT, 1.0, ColorScheme::Light)),
        font_ctx: Some(fonts(&fonts_dir)?),
        ..Default::default()
    };
    let mut doc = HtmlDocument::from_html(&html, config);
    let parsed = Instant::now();
    let base = doc.as_mut();
    base.resolve_frame(Timestamp::ZERO);
    let resolved = Instant::now();
    let settings = vello_cpu::RenderSettings { level, num_threads: 0 };
    let mut renderer = VelloCpuImageRenderer::with_settings(WIDTH, HEIGHT, settings);
    let mut pixels = vec![0u8; WIDTH as usize * HEIGHT as usize * 4];
    let whole = Rect::new(0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT));
    renderer.render(
        |scene| {
            scene.fill(Fill::NonZero, Default::default(), Color::WHITE, None, &whole, AntiAliasing::Enabled);
            blitz_paint::paint_scene(scene, base, 1.0, WIDTH, HEIGHT, 0, 0);
        },
        &mut pixels,
    );
    let painted = Instant::now();

    let colours = pixels.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])).collect::<HashSet<_>>();
    if colours.len() < COLOURS_MIN {
        return Err(format!("{} colours, fewer than {COLOURS_MIN}: a page drawn blank", colours.len()));
    }
    Ok(Picture { pixels, colours: colours.len(), took: [parsed - start, resolved - parsed, painted - resolved] })
}

/// The detected level, narrowed to the one `simd` names, which the CPU must have.
fn level(simd: Option<&str>) -> Result<Level, String> {
    let detected = Level::new();
    match simd {
        None => Ok(detected),
        Some("avx2") => detected.as_avx2().map(Level::Avx2).ok_or_else(|| "this CPU has no AVX2".into()),
        Some("sse4.2") => detected.as_sse4_2().map(Level::Sse4_2).ok_or_else(|| "this CPU has no SSE4.2".into()),
        Some(other) => Err(format!("no SIMD level {other:?}: avx2 or sse4.2")),
    }
}

/// Every `.ttf` in `dir`, registered in name order, with the generic families named for DejaVu's.
/// Refused if no face parses or a family the page's generics need is missing: either would draw
/// its text in nothing, with every box and gradient still there.
fn fonts(dir: &str) -> Result<FontContext, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read {dir}: {e}"))?;
    let mut faces: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|x| x == "ttf"))
        .collect();
    faces.sort();
    if faces.is_empty() {
        return Err(format!("no face in {dir}"));
    }
    let mut ctx = FontContext {
        collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }),
        source_cache: SourceCache::new_shared(),
    };
    let mut families = 0;
    for face in &faces {
        let bytes = fs::read(face).map_err(|e| format!("read {}: {e}", face.display()))?;
        families += ctx.collection.register_fonts(Blob::new(Arc::new(bytes)), None).len();
    }
    if families == 0 {
        return Err(format!("no face in {dir} parses"));
    }
    for &generic in GenericFamily::all() {
        let name = match generic {
            GenericFamily::Serif | GenericFamily::UiSerif => "DejaVu Serif",
            GenericFamily::Monospace | GenericFamily::UiMonospace => "DejaVu Sans Mono",
            _ => "DejaVu Sans",
        };
        let family = ctx.collection.family_id(name).ok_or_else(|| format!("no {name} in {dir}"))?;
        ctx.collection.set_generic_families(generic, [family].into_iter());
    }
    Ok(ctx)
}

/// The process's peak, in bytes, where `/proc/self/status` says it, as Nitrox's does.
fn peak() -> String {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status.split_whitespace().find_map(|word| word.strip_prefix("peak="));
    peak.map_or_else(|| "unknown".to_string(), |bytes| format!("{bytes} bytes"))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, b| (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");

    /// A fresh directory holding `files`, named for its test.
    fn faces(name: &str, files: &[(&str, &[u8])]) -> String {
        let dir = std::env::temp_dir().join(format!("blitz-render-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (file, bytes) in files {
            fs::write(dir.join(file), bytes).unwrap();
        }
        dir.display().to_string()
    }

    /// **Faces that would draw the page's text in nothing are refused**: a `.ttf` that parses as no
    /// face, and faces lacking a family the generics need. The faces the image ships pass.
    #[test]
    fn faces_that_draw_no_text_are_refused() {
        let junk = faces("junk", &[("x.ttf", &[0x5a; 4096])]);
        assert_eq!(fonts(&junk).err(), Some(format!("no face in {junk} parses")));
        let sans = fs::read(format!("{ASSETS}/DejaVuSans.ttf")).unwrap();
        let alone = faces("alone", &[("DejaVuSans.ttf", &sans)]);
        assert_eq!(fonts(&alone).err(), Some(format!("no DejaVu Serif in {alone}")));
        assert!(fonts(ASSETS).is_ok());
    }

    /// **A blank page is refused, and the page itself renders**, with thousands of colours.
    #[test]
    fn a_blank_page_is_refused_and_the_page_renders() {
        let blank = render("<html><body></body></html>", ASSETS, Level::new()).err().unwrap();
        assert!(blank.contains("a page drawn blank"), "{blank}");
        assert!(render(PAGE, ASSETS, Level::new()).unwrap().colours > 1000);
    }
}
