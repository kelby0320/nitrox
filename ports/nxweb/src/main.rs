//! **`nxweb`, the browser**: a `libui` window around Blitz's document, with our network, input,
//! clipboard and navigation (`docs/architecture/browser.md`).
//!
//! `nxweb [--simd avx2|sse4.2] [--report] [--no-scripts] [URL]`.

#![cfg_attr(not(target_os = "nitrox"), allow(dead_code, reason = "the window, which uses it all, is Nitrox's alone"))]

mod browser;
mod cache;
mod forms;
mod history;
mod input;
mod keys;
mod net;
mod page;
mod pages;
mod pool;
#[cfg(target_os = "nitrox")]
mod window;

use std::process::ExitCode;

/// What the command line asks.
#[derive(Debug, Default, PartialEq)]
pub struct Args {
    /// The SIMD level to pin, by name.
    pub simd: Option<String>,
    /// Whether to say where the page and the toolbar are, and each page's pixels.
    pub report: bool,
    /// What to open first.
    pub url: Option<String>,
    /// Whether pages' scripts start off, which the toolbar's switch turns on.
    pub no_scripts: bool,
}

const USAGE: &str = "usage: nxweb [--simd avx2|sse4.2] [--report] [--no-scripts] [URL]";

/// The command line `args`, or what is wrong with it.
pub fn parse(mut args: Vec<String>) -> Result<Args, String> {
    let mut asked = Args::default();
    while let Some(flag) = args.first().filter(|a| a.starts_with("--")).cloned() {
        args.remove(0);
        match flag.as_str() {
            "--report" => asked.report = true,
            "--no-scripts" => asked.no_scripts = true,
            "--simd" if !args.is_empty() => asked.simd = Some(args.remove(0)),
            _ => return Err(USAGE.to_string()),
        }
    }
    match args.len() {
        0 => {}
        1 => asked.url = args.pop(),
        _ => return Err(USAGE.to_string()),
    }
    Ok(asked)
}

fn main() -> ExitCode {
    if log::set_logger(&page::ConsoleLog).is_ok() {
        log::set_max_level(log::LevelFilter::Debug);
    }
    let asked = match parse(std::env::args().skip(1).collect()) {
        Ok(asked) => asked,
        Err(why) => {
            eprintln!("nxweb: {why}");
            return ExitCode::from(2);
        }
    };
    run(asked)
}

#[cfg(target_os = "nitrox")]
fn run(asked: Args) -> ExitCode {
    match window::run(asked) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("nxweb: {why}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "nitrox"))]
fn run(_: Args) -> ExitCode {
    eprintln!("nxweb: a window on Nitrox's desktop is all it opens");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests;
