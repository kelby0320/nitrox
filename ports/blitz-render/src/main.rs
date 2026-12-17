//! **A page rendered by Blitz to a picture**, as `nxweb` draws one, with no window and no network:
//! parsed, styled, laid out and painted on the CPU, at a SIMD level `--simd` may pin. It prints the
//! pixels' hash, a hash for each band of rows, and its times and peak; `test-qemu` compares the
//! guest's lines with the same program's on the host.
//!
//! `blitz-render [--simd avx2|sse4.2] FONTS PAGE OUT`: `PAGE` `-` is its own page, `OUT` `-` none.

use std::fs;
use std::process::ExitCode;

use libpage::{HEIGHT, WIDTH, fnv1a, level, render};

const PAGE: &str = include_str!("page.html");
const BAND_ROWS: usize = 64;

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

/// The process's peak, in bytes, where `/proc/self/status` says it, as Nitrox's does.
fn peak() -> String {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let peak = status.split_whitespace().find_map(|word| word.strip_prefix("peak="));
    peak.map_or_else(|| "unknown".to_string(), |bytes| format!("{bytes} bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use libpage::Level;

    const ASSETS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts");

    /// **A blank page is refused, and the page itself renders**, with thousands of colours.
    #[test]
    fn a_blank_page_is_refused_and_the_page_renders() {
        let blank = render("<html><body></body></html>", ASSETS, Level::new()).err().unwrap();
        assert!(blank.contains("a page drawn blank"), "{blank}");
        assert!(render(PAGE, ASSETS, Level::new()).unwrap().colours > 1000);
    }
}
