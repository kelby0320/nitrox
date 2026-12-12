//! **A query, and what an answer says**: built here, parsed by smoltcp's DNS wire types, whose names
//! follow compression pointers only backward, so a loop of pointers cannot spin them.

use alloc::string::String;
use alloc::vec::Vec;
use core::net::Ipv4Addr;
use smoltcp::wire::{DnsPacket, DnsQueryType, DnsQuestion, DnsRcode, DnsRecord, DnsRecordData};

/// A name's longest, in the text the wire's 255 bytes hold.
pub const NAME_MAX: usize = 253;
/// Aliases followed for one name.
pub const ALIASES_MAX: usize = 8;

const HEADER: usize = 12;
const RESPONSE: u16 = 0x8000;
const TRUNCATED: u16 = 0x0200;
const RECURSION_DESIRED: u16 = 0x0100;

/// What an answer to a query says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// The name's addresses, kept for the least TTL of the records that led to them.
    Addresses(Vec<Ipv4Addr>, u32),
    /// The name is an alias of this one, which has no address in the answer.
    Alias(String, u32),
    /// No such name, or none with an address.
    NoSuchName,
    /// Cut short: asked again over TCP.
    Truncated,
    /// A failure or a refusal, or an answer that does not parse: another server is asked.
    Failed,
}

/// Whether `name` is one to ask: labels of letters, digits, `-` and `_`, each 1 to 63 bytes, at
/// most [`NAME_MAX`] in all.
pub fn valid(name: &str) -> bool {
    let label =
        |l: &str| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    !name.is_empty() && name.len() <= NAME_MAX && name.split('.').all(label)
}

/// An A query for `name`, numbered `id`, recursion desired. `None` for a name not [`valid`].
pub fn query(id: u16, name: &str) -> Option<Vec<u8>> {
    if !valid(name) {
        return None;
    }
    let mut q = Vec::with_capacity(HEADER + name.len() + 6);
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&RECURSION_DESIRED.to_be_bytes());
    q.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]);
    Some(q)
}

/// A name's labels, expanded, in lower case and dotted.
fn expand<T: AsRef<[u8]>>(packet: &DnsPacket<T>, name: &[u8]) -> Option<String> {
    let mut out = String::new();
    for label in packet.parse_name(name) {
        let label = core::str::from_utf8(label.ok()?).ok()?;
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(label);
        if out.len() > NAME_MAX {
            return None;
        }
    }
    Some(out.to_ascii_lowercase())
}

/// **What `msg` says of `name`**, if it answers query `id` for it; `None` for a message that
/// answers another, which is not this query's to act on.
pub fn answer(msg: &[u8], id: u16, name: &str) -> Option<Said> {
    let packet = DnsPacket::new_checked(msg).ok()?;
    let flags = u16::from_be_bytes([msg[2], msg[3]]);
    if packet.transaction_id() != id || flags & RESPONSE == 0 || packet.question_count() != 1 {
        return None;
    }
    let (mut rest, question) = DnsQuestion::parse(packet.payload()).ok()?;
    let name = name.to_ascii_lowercase();
    if question.type_ != DnsQueryType::A || expand(&packet, question.name)? != name {
        return None;
    }
    if flags & TRUNCATED != 0 {
        return Some(Said::Truncated);
    }
    match packet.rcode() {
        DnsRcode::NoError => {}
        DnsRcode::NXDomain => return Some(Said::NoSuchName),
        _ => return Some(Said::Failed),
    }
    let mut records = Vec::new();
    for _ in 0..packet.answer_record_count() {
        let Ok((next, record)) = DnsRecord::parse(rest) else { return Some(Said::Failed) };
        rest = next;
        let Some(owner) = expand(&packet, record.name) else { return Some(Said::Failed) };
        let data = match record.data {
            DnsRecordData::A(a) => Some(Ok(a)),
            DnsRecordData::Cname(to) => expand(&packet, to).map(Err),
            _ => continue,
        };
        let Some(data) = data else { return Some(Said::Failed) };
        records.push((owner, record.ttl, data));
    }
    Some(follow(&records, name))
}

/// Follow `name` through the answer's aliases to its addresses; a chain past [`ALIASES_MAX`], a
/// loop among them, names nothing.
fn follow(records: &[(String, u32, Result<Ipv4Addr, String>)], mut name: String) -> Said {
    let mut ttl = u32::MAX;
    for _ in 0..=ALIASES_MAX {
        let mine = || records.iter().filter(|r| r.0 == name);
        let addresses: Vec<Ipv4Addr> = mine().filter_map(|r| r.2.as_ref().ok().copied()).collect();
        if !addresses.is_empty() {
            let least = mine().filter(|r| r.2.is_ok()).map(|r| r.1).min().unwrap_or(0);
            return Said::Addresses(addresses, ttl.min(least));
        }
        let Some((_, alias_ttl, Err(to))) = mine().find(|r| r.2.is_err()) else {
            return if ttl == u32::MAX { Said::NoSuchName } else { Said::Alias(name, ttl) };
        };
        ttl = ttl.min(*alias_ttl);
        name = to.clone();
    }
    Said::NoSuchName
}

#[cfg(test)]
#[path = "codec_tests.rs"]
mod tests;
