//! How a failure is said: by its kind, a refused certificate with rustls's reason.

use std::io;
use std::path::Path;

use crate::Failure;
use crate::trust::Trust;

/// `failure` as a person reads it; a certificate refused for its issuer says what was trusted.
pub fn failure(failure: &Failure, trust: &Trust) -> String {
    match failure {
        Failure::Asked(e) => asked(e, trust),
        Failure::Body(e) => io_error(e, trust),
        Failure::Written(to, e) => format!("could not write {to}: {e}"),
        Failure::Redirects(n) => format!("more than {} redirects", counted(*n)),
        Failure::Location(to) if to.is_empty() => String::from("a redirect named nowhere to go"),
        Failure::Location(to) => format!("a redirect to {to:?}, which is no URL"),
        Failure::TooLarge(limit) => format!("a body of more than {limit} bytes"),
        Failure::Stopped => String::from("stopped"),
        Failure::Origin(to) => format!("{to}, of another origin than the page's"),
    }
}

/// `n` in words where a person would write it so.
fn counted(n: u32) -> String {
    match n {
        10 => String::from("ten"),
        20 => String::from("twenty"),
        n => n.to_string(),
    }
}

fn asked(e: &ureq::Error, trust: &Trust) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("the server answered {code}"),
        ureq::Error::HostNotFound => String::from("no address for its name"),
        ureq::Error::Timeout(_) => String::from("timed out"),
        ureq::Error::ConnectionFailed => String::from("the connection was refused"),
        ureq::Error::Rustls(e) => tls(e, trust),
        ureq::Error::Io(e) => io_error(e, trust),
        e => e.to_string(),
    }
}

fn io_error(e: &io::Error, trust: &Trust) -> String {
    if let Some(inner) = e.get_ref() {
        if let Some(e) = inner.downcast_ref::<rustls::Error>() {
            return tls(e, trust);
        }
        if let Some(e) = inner.downcast_ref::<ureq::Error>() {
            return asked(e, trust);
        }
    }
    match e.kind() {
        io::ErrorKind::ConnectionRefused => String::from("the connection was refused"),
        io::ErrorKind::TimedOut => String::from("timed out"),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted => {
            String::from("the connection ended before the body did")
        }
        _ => e.to_string(),
    }
}

fn tls(e: &rustls::Error, trust: &Trust) -> String {
    match e {
        rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer) => {
            format!("the certificate is refused: {e} (trusting {})", trust.said(Path::new(crate::AUTHORITIES)))
        }
        rustls::Error::InvalidCertificate(_) => format!("the certificate is refused: {e}"),
        _ => format!("TLS failed: {e}"),
    }
}
