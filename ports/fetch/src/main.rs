//! `fetch [-o <file>] <url>`: a `GET` over HTTPS or HTTP, the body to stdout or to the file.

mod args;
mod authority;
mod cpu;
mod get;
mod said;
mod trust;

#[cfg(test)]
mod tests;

use std::process::ExitCode;
use std::time::Duration;

/// Where a machine's added authorities are, projected from its packages.
const AUTHORITIES: &str = "/system/tls";

/// How long a whole fetch may take.
const DEADLINE: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asked = match args::parse(&args) {
        Ok(asked) => asked,
        Err(why) => return failed(&why),
    };
    let missing = cpu::missing(cpu::detected);
    if !missing.is_empty() {
        return failed(&format!("this CPU lacks {}, which TLS here needs", missing.join(", ")));
    }
    let trust = trust::read(std::path::Path::new(AUTHORITIES));
    for refused in &trust.refused {
        eprintln!("fetch: {refused}");
    }
    match get::fetch(&asked, &trust, DEADLINE) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => failed(&format!("{}: {}", asked.url, said::failure(&failure, &trust))),
    }
}

fn failed(why: &str) -> ExitCode {
    eprintln!("fetch: {why}");
    ExitCode::FAILURE
}
