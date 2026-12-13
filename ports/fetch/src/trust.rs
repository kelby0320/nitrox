//! What `fetch` trusts: Mozilla's roots, and the authorities a machine's packages add.

use std::path::Path;

use rustls::RootCertStore;
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::{self, SectionKind};
use ureq::tls::Certificate;

/// The certificates trusted, and what they came from, to say on a refusal.
pub struct Trust {
    pub certificates: Vec<Certificate<'static>>,
    pub mozilla: usize,
    /// The authorities the directory added, or `None` where this namespace has no such directory.
    pub added: Option<usize>,
    /// Each file refused, and why.
    pub refused: Vec<String>,
}

impl Trust {
    /// What was trusted, said.
    pub fn said(&self, dir: &Path) -> String {
        match self.added {
            Some(n) => format!("Mozilla's {} roots and {n} authorities from {}", self.mozilla, dir.display()),
            None => format!("Mozilla's {} roots; this namespace has no {}", self.mozilla, dir.display()),
        }
    }
}

/// Mozilla's roots, and every `.pem` file in `dir`, in name order: a file not read whole is
/// refused, and none of it trusted.
pub fn read(dir: &Path) -> Trust {
    let mozilla = webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter();
    let mut certificates: Vec<_> = mozilla.map(|c| Certificate::from_der(c.as_ref()).to_owned()).collect();
    let mut trust = Trust { mozilla: certificates.len(), certificates: Vec::new(), added: None, refused: Vec::new() };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                trust.refused.push(format!("{}: {e}", dir.display()));
            }
            trust.certificates = certificates;
            return trust;
        }
    };
    let mut files: Vec<_> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    files.retain(|p| p.extension().is_some_and(|x| x == "pem"));
    files.sort();
    let mut added = 0;
    for file in files {
        match authorities(&file) {
            Ok(found) => {
                added += found.len();
                certificates.extend(found.into_iter().map(|c| Certificate::from_der(c.as_ref()).to_owned()));
            }
            Err(why) => trust.refused.push(format!("{}: {why}, so none of it is trusted", file.display())),
        }
    }
    trust.certificates = certificates;
    trust.added = Some(added);
    trust
}

/// The authorities in `file`, each block a certificate that is one; else why not. The PEM parse
/// alone skips a block of another kind, and ureq drops a certificate it cannot read.
fn authorities(file: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let blocks = bytes.split(|&b| b == b'\n').filter(|line| line.starts_with(b"-----BEGIN ")).count();
    let mut reader = &bytes[..];
    let mut found = Vec::new();
    loop {
        match pem::from_buf(&mut reader) {
            Ok(None) => break,
            Ok(Some((SectionKind::Certificate, der))) => {
                let certificate = CertificateDer::from(der);
                let mut store = RootCertStore::empty();
                store.add(certificate.clone()).map_err(|e| format!("a certificate that is no authority: {e}"))?;
                found.push(certificate);
            }
            Ok(Some((kind, _))) => return Err(format!("a {kind:?} block, not a certificate")),
            Err(e) => return Err(format!("not PEM: {e:?}")),
        }
    }
    if found.len() != blocks {
        return Err(String::from("a block of a kind PEM does not name"));
    }
    if found.is_empty() {
        return Err(String::from("no certificate"));
    }
    Ok(found)
}
