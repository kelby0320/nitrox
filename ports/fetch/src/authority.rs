//! Whether a certificate is an authority, by its own extensions: rustls takes any certificate as a
//! trust anchor, and its key would then sign for every name.

/// basicConstraints, 2.5.29.19, as DER encodes the identifier.
const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];

/// keyUsage, 2.5.29.15.
const KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];

/// keyCertSign, bit 5 of keyUsage's bit string, in its first byte.
const KEY_CERT_SIGN: u8 = 0x80 >> 5;

const SEQUENCE: u8 = 0x30;
const BOOLEAN: u8 = 0x01;
const OID: u8 = 0x06;
const OCTET_STRING: u8 = 0x04;
const BIT_STRING: u8 = 0x03;

/// The tag of a certificate's extensions: context-specific 3, constructed.
const EXTENSIONS: u8 = 0xa3;

/// `Ok` if `der`'s basic constraints say it is a CA and its key usage, where it has one, includes
/// signing certificates; else why not.
pub fn check(der: &[u8]) -> Result<(), &'static str> {
    let unread = "its DER could not be read";
    let (certificate, _) = element(der, SEQUENCE).ok_or(unread)?;
    let (mut tbs, _) = element(certificate, SEQUENCE).ok_or(unread)?;
    let mut extensions = None;
    while !tbs.is_empty() {
        let (tag, contents, rest) = any(tbs).ok_or(unread)?;
        if tag == EXTENSIONS {
            extensions = Some(element(contents, SEQUENCE).ok_or(unread)?.0);
        }
        tbs = rest;
    }
    let (mut ca, mut usage) = (None, None);
    let mut list = extensions.ok_or("it has no extensions, so no basic constraints")?;
    while !list.is_empty() {
        let (extension, rest) = element(list, SEQUENCE).ok_or(unread)?;
        let (id, mut value) = element(extension, OID).ok_or(unread)?;
        if let Some((_, after)) = element(value, BOOLEAN) {
            value = after;
        }
        let (value, _) = element(value, OCTET_STRING).ok_or(unread)?;
        let seen = match id {
            BASIC_CONSTRAINTS => ca.replace(says_ca(value).ok_or(unread)?),
            KEY_USAGE => usage.replace(signs_certificates(value).ok_or(unread)?),
            _ => None,
        };
        if seen.is_some() {
            return Err("an extension given twice");
        }
        list = rest;
    }
    match (ca, usage) {
        (None, _) => Err("it has no basic constraints"),
        (Some(false), _) => Err("its basic constraints say it is no CA"),
        (Some(true), Some(false)) => Err("its key usage leaves out signing certificates"),
        (Some(true), None | Some(true)) => Ok(()),
    }
}

/// basicConstraints' `cA`, which is false unless given.
fn says_ca(value: &[u8]) -> Option<bool> {
    let (constraints, _) = element(value, SEQUENCE)?;
    match element(constraints, BOOLEAN) {
        Some(([0xff], _)) => Some(true),
        Some(([0x00], _)) => Some(false),
        Some(_) => None,
        None => Some(false),
    }
}

/// Whether keyUsage's bits include keyCertSign.
fn signs_certificates(value: &[u8]) -> Option<bool> {
    match element(value, BIT_STRING)?.0 {
        [_unused, first, ..] => Some(first & KEY_CERT_SIGN != 0),
        _ => Some(false),
    }
}

/// The contents of the element `der` starts with if it is tagged `tag`, and what follows it.
fn element(der: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    any(der).filter(|(t, _, _)| *t == tag).map(|(_, contents, rest)| (contents, rest))
}

/// The tag, contents and what follows of the element `der` starts with: one tag byte, a length
/// of at most four bytes.
fn any(der: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = der.split_first()?;
    if tag & 0x1f == 0x1f {
        return None;
    }
    let (&first, rest) = rest.split_first()?;
    let (len, rest) = match first {
        0..=0x7f => (first as usize, rest),
        0x81..=0x84 => {
            let n = (first & 0x7f) as usize;
            let (bytes, rest) = (rest.get(..n)?, &rest[n..]);
            (bytes.iter().fold(0usize, |len, &b| (len << 8) | b as usize), rest)
        }
        _ => return None,
    };
    Some((tag, rest.get(..len)?, &rest[len..]))
}
