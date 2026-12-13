//! What `fetch` trusts: Mozilla's roots, and the authorities a machine's packages add.

use std::io;
use std::path::{Path, PathBuf};

use rustls::RootCertStore;
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::{self, SectionKind};
use ureq::tls::Certificate;

/// The certificates trusted, and what they came from, to say on a refusal.
pub struct Trust {
    /// Mozilla's roots, then the authorities added, as ureq takes them.
    pub certificates: Vec<Certificate<'static>>,
    /// How many of them are Mozilla's.
    pub mozilla: usize,
    /// What the directory of added authorities gave.
    pub added: Added,
    /// Each file refused, and why.
    pub refused: Vec<String>,
}

/// What the directory of added authorities gave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Added {
    /// This namespace has no such directory.
    Absent,
    /// It is there, but could not be listed.
    Unlisted,
    /// This many authorities, from the files read whole.
    Authorities(usize),
}

impl Trust {
    /// What was trusted, said.
    pub fn said(&self, dir: &Path) -> String {
        let (mozilla, dir) = (self.mozilla, dir.display());
        match self.added {
            Added::Authorities(n) => format!("Mozilla's {mozilla} roots and {n} authorities from {dir}"),
            Added::Absent => format!("Mozilla's {mozilla} roots; this namespace has no {dir}"),
            Added::Unlisted => format!("Mozilla's {mozilla} roots; {dir} could not be listed"),
        }
    }
}

/// Mozilla's roots, and every `.pem` file in `dir`, in name order: a file not read whole is
/// refused, and none of it trusted.
pub fn read(dir: &Path) -> Trust {
    let listed = std::fs::read_dir(dir).map(|entries| entries.map(|e| e.map(|e| e.path())).collect());
    from_listing(dir, listed)
}

/// [`read`], given `dir`'s listing: an entry that could not be read is said, as a file is.
pub fn from_listing(dir: &Path, listed: io::Result<Vec<io::Result<PathBuf>>>) -> Trust {
    let mozilla = webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter();
    let mut certificates: Vec<_> = mozilla.map(|c| Certificate::from_der(c.as_ref()).to_owned()).collect();
    let mut trust =
        Trust { mozilla: certificates.len(), certificates: Vec::new(), added: Added::Absent, refused: Vec::new() };
    let entries = match listed {
        Ok(entries) => entries,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                trust.refused.push(format!("{}: {e}", dir.display()));
                trust.added = Added::Unlisted;
            }
            trust.certificates = certificates;
            return trust;
        }
    };
    let mut files = Vec::new();
    for entry in entries {
        match entry {
            Ok(path) => files.push(path),
            Err(e) => trust.refused.push(format!("{}: an entry that could not be read: {e}", dir.display())),
        }
    }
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
    trust.added = Added::Authorities(added);
    trust
}

/// The authorities in `file`, each block a certificate that is one; else why not. The PEM parse
/// alone skips a block of another kind, and ureq drops a certificate it cannot read. A block is
/// counted where the parse finds one: on a line, which a carriage return ends as a newline does.
fn authorities(file: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let lines = bytes.split(|&b| b == b'\n' || b == b'\r');
    let blocks = lines.filter(|line| line.starts_with(b"-----BEGIN ")).count();
    let mut reader = &bytes[..];
    let mut found = Vec::new();
    loop {
        match pem::from_buf(&mut reader) {
            Ok(None) => break,
            Ok(Some((SectionKind::Certificate, der))) => {
                let certificate = CertificateDer::from(der);
                let mut store = RootCertStore::empty();
                store.add(certificate.clone()).map_err(|e| format!("a certificate that is no authority: {e}"))?;
                crate::authority::check(&certificate)
                    .map_err(|why| format!("a certificate that is no authority: {why}"))?;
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
