//! What `fetch` trusts: which files, which certificates in them, and what is said of the rest.

use std::io;

use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;

use crate::authority;
use crate::servers::scratch;
use crate::trust::{self, Added};

const AUTHORITY: &str = include_str!("data/authority.pem");

#[test]
fn trust_is_mozillas_and_every_authority_file_beside_them() {
    let none = trust::read(&scratch("none").join("absent"));
    assert_eq!((none.added, none.certificates.len(), none.refused.len()), (Added::Absent, none.mozilla, 0));
    assert!(none.mozilla > 100, "{}", none.mozilla);
    let dir = scratch("two");
    std::fs::write(dir.join("a.pem"), AUTHORITY).unwrap();
    std::fs::write(dir.join("b.pem"), include_bytes!("data/ca-no-key-usage.pem")).unwrap();
    std::fs::write(dir.join("ignored.txt"), b"not a .pem file").unwrap();
    let two = trust::read(&dir);
    assert_eq!((two.added, two.certificates.len()), (Added::Authorities(2), two.mozilla + 2));
    assert!(two.refused.is_empty(), "{:?}", two.refused);
}

#[test]
fn an_authority_file_not_read_whole_is_refused_whole_and_named() {
    let key = include_str!("data/leaf.key");
    let junk = "-----BEGIN CERTIFICATE-----\nAAECAwQFBgcICQ==\n-----END CERTIFICATE-----\n";
    let unnamed = "-----BEGIN NOTHING WE KNOW-----\nAAECAwQFBgcICQ==\n-----END NOTHING WE KNOW-----\n";
    let cut = &AUTHORITY[..AUTHORITY.len() / 2];
    for (name, text) in [
        ("key", format!("{key}{AUTHORITY}")),
        ("junk", format!("{AUTHORITY}{junk}")),
        ("unnamed", format!("{AUTHORITY}{unnamed}")),
        ("unnamed after a carriage return", format!("{AUTHORITY}note\r{unnamed}")),
        ("cut", format!("{AUTHORITY}{cut}")),
        ("empty", String::new()),
        ("a leaf", format!("{AUTHORITY}{}", include_str!("data/leaf.pem"))),
        ("no extensions", format!("{AUTHORITY}{}", include_str!("data/no-extensions.pem"))),
        ("no constraints", format!("{AUTHORITY}{}", include_str!("data/no-constraints.pem"))),
        ("a CA that may not sign certificates", format!("{AUTHORITY}{}", include_str!("data/ca-no-cert-sign.pem"))),
    ] {
        let dir = scratch(&name.replace(' ', "-"));
        std::fs::write(dir.join("bad.pem"), text).unwrap();
        let read = trust::read(&dir);
        assert_eq!((read.added, read.certificates.len()), (Added::Authorities(0), read.mozilla), "{name}");
        assert_eq!(read.refused.len(), 1, "{name}");
        assert!(read.refused[0].contains("bad.pem") && read.refused[0].ends_with("none of it is trusted"), "{name}");
    }
}

#[test]
fn a_certificate_is_an_authority_by_its_basic_constraints_and_key_usage() {
    let der = |pem: &str| CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
    for (pem, said) in [
        (AUTHORITY, Ok(())),
        (include_str!("data/ca-no-key-usage.pem"), Ok(())),
        (include_str!("data/leaf.pem"), Err("its basic constraints say it is no CA")),
        (include_str!("data/no-extensions.pem"), Err("it has no extensions, so no basic constraints")),
        (include_str!("data/no-constraints.pem"), Err("it has no basic constraints")),
        (include_str!("data/ca-no-cert-sign.pem"), Err("its key usage leaves out signing certificates")),
    ] {
        assert_eq!(authority::check(&der(pem)), said, "{said:?}");
    }
    let whole = der(AUTHORITY);
    for cut in 0..whole.len() {
        assert!(authority::check(&whole[..cut]).is_err(), "cut at {cut}");
    }
}

#[test]
fn a_directory_that_cannot_be_listed_and_an_entry_that_cannot_be_read_are_said() {
    let file = scratch("unlisted").join("tls");
    std::fs::write(&file, b"not a directory").unwrap();
    let read = trust::read(&file);
    assert_eq!((read.added, read.certificates.len()), (Added::Unlisted, read.mozilla));
    assert!(read.refused.len() == 1 && read.refused[0].starts_with(&file.display().to_string()), "{:?}", read.refused);
    assert!(read.said(&file).ends_with(&format!("{} could not be listed", file.display())), "{}", read.said(&file));
    let dir = scratch("an-entry");
    std::fs::write(dir.join("a.pem"), AUTHORITY).unwrap();
    let listed = Ok(vec![Ok(dir.join("a.pem")), Err(io::Error::other("a name too long"))]);
    let read = trust::from_listing(&dir, listed);
    assert_eq!(read.added, Added::Authorities(1));
    assert_eq!(read.refused, [format!("{}: an entry that could not be read: a name too long", dir.display())]);
}
