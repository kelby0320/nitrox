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
use std::time::Instant;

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
/// Fewer distinct colours than this is a page drawn blank, or without its faces: text and gradients
/// make thousands.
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
    let bands: Vec<String> =
        pixels.chunks(WIDTH as usize * 4 * BAND_ROWS).map(|band| format!("{:04x}", fnv1a(band) as u16)).collect();
    let ms = |from: Instant, to: Instant| (to - from).as_millis();
    println!("blitz-render: pixels {:016x}; {} colours", fnv1a(&pixels), colours.len());
    println!("blitz-render: bands {}", bands.join(" "));
    println!(
        "blitz-render: took parse {} ms, style and layout {} ms, paint {} ms",
        ms(start, parsed),
        ms(parsed, resolved),
        ms(resolved, painted)
    );
    let simd_name = format!("{level:?}");
    println!("blitz-render: peak {}; simd {}", peak(), simd_name.split('(').next().unwrap_or("?"));
    if out != "-" {
        let mut ppm = format!("P6 {WIDTH} {HEIGHT} 255\n").into_bytes();
        ppm.extend(pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
        fs::write(&out, ppm).map_err(|e| format!("write {out}: {e}"))?;
    }
    Ok(())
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
    for face in &faces {
        let bytes = fs::read(face).map_err(|e| format!("read {}: {e}", face.display()))?;
        ctx.collection.register_fonts(Blob::new(Arc::new(bytes)), None);
    }
    for &generic in GenericFamily::all() {
        let name = match generic {
            GenericFamily::Serif | GenericFamily::UiSerif => "DejaVu Serif",
            GenericFamily::Monospace | GenericFamily::UiMonospace => "DejaVu Sans Mono",
            _ => "DejaVu Sans",
        };
        if let Some(family) = ctx.collection.family_id(name) {
            ctx.collection.set_generic_families(generic, [family].into_iter());
        }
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
