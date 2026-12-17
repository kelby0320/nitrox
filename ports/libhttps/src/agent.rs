//! The agent a fetch is made with, and why a fetch failed.

use std::io;
use std::sync::Arc;
use std::time::Duration;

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

/// An agent that gives up on any step making no progress for `timeout`: a name, a connection, a
/// read or a write. No limit holds the whole fetch, which a large body on a slow link outlasts.
pub fn agent(trust: &Trust, timeout: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(rustls_graviola::default_provider()))
        .root_certs(ureq::tls::RootCerts::new_with_certs(&trust.certificates))
        .build();
    // ureq's default takes a proxy from the environment.
    let config = ureq::Agent::config_builder().tls_config(tls).proxy(None);
    let stall = Some(timeout);
    config.timeout_resolve(stall).timeout_connect(stall).timeout_per_read(stall).timeout_per_write(stall).build().into()
}
