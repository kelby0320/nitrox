//! **A page rendered by Blitz to a picture**, as `nxweb` draws one, with no window and no network:
//! parsed, styled, laid out and painted on the CPU, at a SIMD level `--simd` may pin. It prints the
//! pixels' hash, a hash for each band of rows, and its times and peak; `test-qemu` compares the
//! guest's lines with the same program's on the host.
//!
//! `blitz-render [--simd avx2|sse4.2] [--size WxH] [--scroll Y] FONTS PAGE OUT`: `PAGE` `-` is its
//! own page, else a file whose resources are read beside it; `OUT` `-` is none.

use std::fs;
use std::process::ExitCode;

use libpage::{HEIGHT, Page, WIDTH, bands, fnv1a, level, render};

const PAGE: &str = include_str!("page.html");
const USAGE: &str = "usage: blitz-render [--simd avx2|sse4.2] [--size WxH] [--scroll Y] FONTS PAGE OUT";

/// What the command line asks.
#[derive(Debug, PartialEq)]
struct Asked {
    simd: Option<String>,
    size: (u32, u32),
    scroll: f64,
    fonts: String,
    page: String,
    out: String,
}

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
    let asked = parse(std::env::args().skip(1).collect())?;
    let level = level(asked.simd.as_deref())?;
    let (html, url) = match asked.page.as_str() {
        "-" => (PAGE.to_string(), None),
        path => {
            let whole = fs::canonicalize(path).map_err(|e| format!("{path}: {e}"))?;
            (
                fs::read_to_string(&whole).map_err(|e| format!("read {path}: {e}"))?,
                Some(format!("file://{}", whole.display())),
            )
        }
    };
    let page = Page { html: &html, url: url.as_deref(), size: asked.size, scroll: asked.scroll };
    let picture = render(&page, &asked.fonts, level)?;
    let bands: Vec<String> = bands(&picture.pixels, asked.size.0).iter().map(|b| format!("{b:04x}")).collect();
    println!("blitz-render: pixels {:016x}; {} colours", fnv1a(&picture.pixels), picture.colours);
    println!("blitz-render: bands {}", bands.join(" "));
    let [parse, resolve, paint] = picture.took.map(|t| t.as_millis());
    println!("blitz-render: took parse {parse} ms, style and layout {resolve} ms, paint {paint} ms");
    let simd_name = format!("{level:?}");
    println!("blitz-render: peak {}; simd {}", peak(), simd_name.split('(').next().unwrap_or("?"));
    if asked.out != "-" {
        let mut ppm = format!("P6 {} {} 255\n", asked.size.0, asked.size.1).into_bytes();
        ppm.extend(picture.pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
        fs::write(&asked.out, ppm).map_err(|e| format!("write {}: {e}", asked.out))?;
    }
    Ok(())
}

/// The command line `args`, its flags before the three it must end with.
fn parse(mut args: Vec<String>) -> Result<Asked, String> {
    let (mut simd, mut size, mut scroll) = (None, (WIDTH, HEIGHT), 0.0);
    while args.first().is_some_and(|a| a.starts_with("--")) {
        let flag = args.remove(0);
        let value = (!args.is_empty()).then(|| args.remove(0)).ok_or(USAGE)?;
        match flag.as_str() {
            "--simd" => simd = Some(value),
            "--size" => {
                let (w, h) = value.split_once('x').ok_or(USAGE)?;
                size = (w.parse().map_err(|_| USAGE)?, h.parse().map_err(|_| USAGE)?);
                if size.0 == 0 || size.1 == 0 {
                    return Err(USAGE.into());
                }
            }
            "--scroll" => scroll = value.parse::<u32>().map_err(|_| USAGE)?.into(),
            _ => return Err(USAGE.into()),
        }
    }
    let [fonts, page, out] = <[String; 3]>::try_from(args).map_err(|_| USAGE)?;
    Ok(Asked { simd, size, scroll, fonts, page, out })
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
        let blank = render(&Page::new("<html><body></body></html>"), ASSETS, Level::new()).err().unwrap();
        assert!(blank.contains("a page drawn blank"), "{blank}");
        assert!(render(&Page::new(PAGE), ASSETS, Level::new()).unwrap().colours > 1000);
    }

    /// **Flags come before the three arguments**, a size its width by its height.
    #[test]
    fn the_flags_come_first_and_a_size_is_its_width_by_its_height() {
        let args = |v: &[&str]| parse(v.iter().map(|s| s.to_string()).collect());
        let asked = args(&["--size", "640x480", "--scroll", "96", "--simd", "avx2", "f", "p", "-"]).unwrap();
        assert_eq!((asked.size, asked.scroll, asked.simd.as_deref()), ((640, 480), 96.0, Some("avx2")));
        assert_eq!(args(&["f", "-", "-"]).unwrap().size, (WIDTH, HEIGHT));
        for wrong in [
            &["f", "p"][..],
            &["--size", "640", "f", "p", "-"],
            &["--size", "0x9", "f", "p", "-"],
            &["--scroll", "-1", "f", "p", "-"],
            &["--zoom", "2", "f", "p", "-"],
            &["--size"],
        ] {
            assert!(args(wrong).is_err(), "{wrong:?}");
        }
    }
}
