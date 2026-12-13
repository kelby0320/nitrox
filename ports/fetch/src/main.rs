//! `fetch [-o FILE | -O] [-q] [--timeout SECONDS] URL`: a `GET` over HTTPS or HTTP, the body to
//! stdout or to a file.

mod args;
mod authority;
mod cpu;
mod get;
mod named;
mod said;
mod trust;

#[cfg(test)]
mod tests;

use std::process::ExitCode;

use args::{Run, To};

/// Where a machine's added authorities are, projected from its packages.
const AUTHORITIES: &str = "/system/tls";

/// A command line `fetch` cannot read, as every program here ends one.
const EXIT_USAGE: u8 = 2;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asked = match args::parse(&args) {
        Ok(Run::Help) => return answered(&args::help()),
        Ok(Run::Version) => return answered(&args::version()),
        Ok(Run::Fetch(asked)) => asked,
        Err(why) => {
            eprintln!("fetch: {why} (try --help)");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let file = match &asked.to {
        To::Stdout => None,
        To::File(file) => Some(file.clone()),
        To::Named => match named::named(&asked.url) {
            Ok(name) => Some(name),
            Err(why) => return failed(&why),
        },
    };
    let missing = cpu::missing(cpu::detected);
    if !missing.is_empty() {
        return failed(&format!("this CPU lacks {}, which TLS here needs", missing.join(", ")));
    }
    let trust = trust::read(std::path::Path::new(AUTHORITIES));
    for refused in &trust.refused {
        eprintln!("fetch: {refused}");
    }
    match get::fetch(&asked.url, file.as_deref(), &trust, asked.timeout) {
        Ok(n) => {
            if let (Some(file), false) = (&file, asked.quiet) {
                eprintln!("fetch: {n} bytes to {file}");
            }
            ExitCode::SUCCESS
        }
        Err(failure) => failed(&format!("{}: {}", asked.url, said::failure(&failure, &trust))),
    }
}

/// `text` on stdout, and success; a stdout that cannot take it is a failure.
fn answered(text: &str) -> ExitCode {
    use std::io::Write;
    match std::io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn failed(why: &str) -> ExitCode {
    eprintln!("fetch: {why}");
    ExitCode::FAILURE
}
