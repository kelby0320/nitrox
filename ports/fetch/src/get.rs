//! One `GET`: its body written whole to stdout, or to a file renamed into place once whole.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::Duration;

use crate::args::Asked;
use crate::trust::Trust;

/// Why a fetch failed: before its body, while its body was read, or while it was written.
#[derive(Debug)]
pub enum Failure {
    /// Before the body: no connection, a certificate refused, a status of 400 or more.
    Asked(ureq::Error),
    /// While the body was read: cut short, or out of time.
    Body(io::Error),
    /// While it was written to the place named.
    Written(String, io::Error),
}

/// Fetch `asked.url` into what `asked.to` names, the whole of it within `deadline`.
pub fn fetch(asked: &Asked, trust: &Trust, deadline: Duration) -> Result<(), Failure> {
    match &asked.to {
        None => fetch_into(&asked.url, trust, deadline, &mut io::stdout().lock(), "stdout"),
        Some(file) => fetch_to_file(&asked.url, trust, deadline, file),
    }
}

/// A failed fetch leaves `file` as it was: the body is written beside it, in a file made new, and
/// renamed over it once written back, as a rename can reach the disk before the bytes it names.
/// A file already beside is someone's, so it is neither written nor removed.
fn fetch_to_file(url: &str, trust: &Trust, deadline: Duration, file: &str) -> Result<(), Failure> {
    let beside = format!("{file}.fetching");
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&beside)
        .map_err(|e| Failure::Written(beside.clone(), e))?;
    let written = fetch_into(url, trust, deadline, &mut out, &beside)
        .and_then(|()| out.sync_all().map_err(|e| Failure::Written(beside.clone(), e)));
    drop(out);
    let fetched = written.and_then(|()| fs::rename(&beside, file).map_err(|e| Failure::Written(file.to_string(), e)));
    if fetched.is_err() {
        let _ = fs::remove_file(&beside);
    }
    fetched
}

/// Fetch `url` into `out`, which errors name `to`.
pub fn fetch_into(url: &str, trust: &Trust, deadline: Duration, out: &mut dyn Write, to: &str) -> Result<(), Failure> {
    let mut response = agent(trust, deadline).get(url).call().map_err(Failure::Asked)?;
    let mut body = response.body_mut().as_reader();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = body.read(&mut buf).map_err(Failure::Body)?;
        if n == 0 {
            return out.flush().map_err(|e| Failure::Written(to.to_string(), e));
        }
        out.write_all(&buf[..n]).map_err(|e| Failure::Written(to.to_string(), e))?;
    }
}

fn agent(trust: &Trust, deadline: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(rustls_graviola::default_provider()))
        .root_certs(ureq::tls::RootCerts::new_with_certs(&trust.certificates))
        .build();
    // ureq's default takes a proxy from the environment.
    ureq::Agent::config_builder().tls_config(tls).proxy(None).timeout_global(Some(deadline)).build().into()
}
