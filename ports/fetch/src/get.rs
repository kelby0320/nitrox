//! One `GET`: its body written whole to stdout, or to a file renamed into place once whole.

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::time::Duration;

use crate::args::Asked;
use crate::trust::Trust;

/// Why a fetch failed: before its body, while its body was read, or while it was written.
#[derive(Debug)]
pub enum Failure {
    Asked(ureq::Error),
    Body(io::Error),
    Written(String, io::Error),
}

pub fn fetch(asked: &Asked, trust: &Trust, deadline: Duration) -> Result<(), Failure> {
    match &asked.to {
        None => fetch_into(&asked.url, trust, deadline, &mut io::stdout().lock(), "stdout"),
        Some(file) => fetch_to_file(&asked.url, trust, deadline, file),
    }
}

/// A failed fetch leaves `file` as it was: the body is written beside it and renamed over it.
fn fetch_to_file(url: &str, trust: &Trust, deadline: Duration, file: &str) -> Result<(), Failure> {
    let beside = format!("{file}.fetching");
    let mut out = std::fs::File::create(&beside).map_err(|e| Failure::Written(beside.clone(), e))?;
    let fetched = fetch_into(url, trust, deadline, &mut out, &beside)
        .and_then(|()| std::fs::rename(&beside, file).map_err(|e| Failure::Written(file.to_string(), e)));
    if fetched.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    fetched
}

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
    ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(deadline)).build().into()
}
