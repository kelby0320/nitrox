//! How each failure is said, by its kind: those a host's network cannot be made to give, too.

use std::io::{self, ErrorKind};
use std::path::Path;

use crate::get::Failure;
use crate::{said, trust};

#[test]
fn each_failure_is_said_by_its_kind() {
    let none = trust::read(Path::new("/nowhere"));
    let said = |f: Failure| said::failure(&f, &none);
    let io = |kind: ErrorKind| ureq::Error::Io(io::Error::from(kind));
    assert_eq!(said(Failure::Asked(ureq::Error::HostNotFound)), "no address for its name");
    assert_eq!(said(Failure::Asked(ureq::Error::ConnectionFailed)), "the connection was refused");
    assert_eq!(said(Failure::Asked(io(ErrorKind::ConnectionRefused))), "the connection was refused");
    assert_eq!(said(Failure::Body(io::Error::from(ErrorKind::TimedOut))), "timed out");
    for cut in [ErrorKind::UnexpectedEof, ErrorKind::ConnectionReset, ErrorKind::ConnectionAborted] {
        assert_eq!(said(Failure::Body(io::Error::from(cut))), "the connection ended before the body did", "{cut:?}");
    }
    let wrong_name = rustls::Error::InvalidCertificate(rustls::CertificateError::NotValidForName);
    let refused = format!("the certificate is refused: {wrong_name}");
    assert_eq!(said(Failure::Asked(ureq::Error::Rustls(wrong_name.clone()))), refused);
    assert_eq!(said(Failure::Body(io::Error::other(wrong_name))), refused, "a body's read hands rustls's error on");
    let handshake = rustls::Error::HandshakeNotComplete;
    assert_eq!(said(Failure::Asked(ureq::Error::Rustls(handshake.clone()))), format!("TLS failed: {handshake}"));
    let refused = io::Error::other(ureq::Error::ConnectionFailed);
    assert_eq!(said(Failure::Body(refused)), "the connection was refused", "a body's read hands ureq's error on");
}

/// `std` says `NotFound` of a name with no address and of a namespace with no network stack: each
/// is said in its own words.
#[test]
fn a_namespace_with_no_network_stack_is_said_so() {
    let none = trust::read(Path::new("/nowhere"));
    for why in ["no network stack in this program's namespace", "no such name, or none with an address"] {
        let failure = Failure::Asked(ureq::Error::Io(io::Error::new(ErrorKind::NotFound, why)));
        assert_eq!(said::failure(&failure, &none), why);
    }
}
