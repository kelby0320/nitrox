//! Answers crafted byte by byte, as a server might send them: a correct writer would never produce
//! most.

use super::*;
use std::vec;

const ID: u16 = 0x1234;

/// A name in wire labels.
fn labels(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for l in name.split('.') {
        out.push(l.len() as u8);
        out.extend_from_slice(l.as_bytes());
    }
    out.push(0);
    out
}

/// A record: its owner's wire bytes, its type, its TTL and its data.
fn record(owner: &[u8], kind: u16, ttl: u32, data: &[u8]) -> Vec<u8> {
    let mut r = owner.to_vec();
    r.extend_from_slice(&kind.to_be_bytes());
    r.extend_from_slice(&[0, 1]);
    r.extend_from_slice(&ttl.to_be_bytes());
    r.extend_from_slice(&(data.len() as u16).to_be_bytes());
    r.extend_from_slice(data);
    r
}

/// A response to `ID` asking `name`, with `flags` beside `RESPONSE`, an rcode, and `records`.
fn response(name: &str, flags: u16, rcode: u8, records: &[Vec<u8>]) -> Vec<u8> {
    let mut m = ID.to_be_bytes().to_vec();
    m.extend_from_slice(&(RESPONSE | flags | u16::from(rcode)).to_be_bytes());
    m.extend_from_slice(&[0, 1, 0, records.len() as u8, 0, 0, 0, 0]);
    m.extend_from_slice(&labels(name));
    m.extend_from_slice(&[0, 1, 0, 1]);
    for r in records {
        m.extend_from_slice(r);
    }
    m
}

/// A pointer to the question's name, which starts after the header.
const AT_QUESTION: [u8; 2] = [0xC0, 12];

#[test]
fn a_query_asks_for_an_a_record_with_recursion() {
    let q = query(ID, "Gate.nitrox.test").unwrap();
    assert_eq!(&q[..4], &[0x12, 0x34, 0x01, 0x00]);
    assert_eq!(&q[12..], [&labels("Gate.nitrox.test")[..], &[0, 1, 0, 1]].concat());
    assert_eq!(query(ID, "a..b"), None);
    assert_eq!(query(ID, &"a".repeat(64)), None, "a label past 63");
    assert!(query(ID, &["a"; 127].join(".")).is_some(), "253 bytes");
    assert_eq!(query(ID, &[&["a"; 126].join("."), "bc"].join(".")), None, "254 bytes");
    assert_eq!(query(ID, "a b"), None);
}

#[test]
fn addresses_are_read_through_a_compressed_owner() {
    let a = record(&AT_QUESTION, 1, 300, &[10, 0, 2, 99]);
    let b = record(&AT_QUESTION, 1, 60, &[10, 0, 2, 98]);
    let m = response("gate.nitrox.test", 0, 0, &[a, b]);
    let want = Said::Addresses(vec![Ipv4Addr::new(10, 0, 2, 99), Ipv4Addr::new(10, 0, 2, 98)], 60);
    assert_eq!(answer(&m, ID, "GATE.nitrox.test"), Some(want), "case is not a name's");
}

#[test]
fn an_alias_is_followed_within_the_answer_and_its_ttl_bounds_the_answers() {
    let cname = record(&AT_QUESTION, 5, 30, &labels("real.nitrox.test"));
    let a = record(&labels("real.nitrox.test"), 1, 300, &[10, 0, 2, 7]);
    let m = response("alias.nitrox.test", 0, 0, &[cname.clone(), a]);
    assert_eq!(answer(&m, ID, "alias.nitrox.test"), Some(Said::Addresses(vec![Ipv4Addr::new(10, 0, 2, 7)], 30)));
    let m = response("alias.nitrox.test", 0, 0, &[cname]);
    assert_eq!(answer(&m, ID, "alias.nitrox.test"), Some(Said::Alias("real.nitrox.test".into(), 30)));
}

#[test]
fn a_loop_of_aliases_or_a_chain_past_eight_names_nothing() {
    let ab = record(&labels("a.test"), 5, 9, &labels("b.test"));
    let ba = record(&labels("b.test"), 5, 9, &labels("a.test"));
    assert_eq!(answer(&response("a.test", 0, 0, &[ab, ba]), ID, "a.test"), Some(Said::NoSuchName));
    let chain = |n: usize| {
        let mut rs: Vec<Vec<u8>> = (0..n)
            .map(|i| record(&labels(&format!("n{i}.test")), 5, 9, &labels(&format!("n{}.test", i + 1))))
            .collect();
        rs.push(record(&labels(&format!("n{n}.test")), 1, 9, &[1, 2, 3, 4]));
        answer(&response("n0.test", 0, 0, &rs), ID, "n0.test")
    };
    assert_eq!(chain(ALIASES_MAX), Some(Said::Addresses(vec![Ipv4Addr::new(1, 2, 3, 4)], 9)), "eight followed");
    assert_eq!(chain(ALIASES_MAX + 1), Some(Said::NoSuchName), "the ninth not");
}

#[test]
fn a_failure_a_cut_and_no_such_name_are_told_apart() {
    assert_eq!(answer(&response("x.test", 0, 3, &[]), ID, "x.test"), Some(Said::NoSuchName));
    assert_eq!(answer(&response("x.test", 0, 2, &[]), ID, "x.test"), Some(Said::Failed));
    assert_eq!(answer(&response("x.test", 0, 5, &[]), ID, "x.test"), Some(Said::Failed));
    assert_eq!(answer(&response("x.test", TRUNCATED, 0, &[]), ID, "x.test"), Some(Said::Truncated));
    assert_eq!(answer(&response("x.test", 0, 0, &[]), ID, "x.test"), Some(Said::NoSuchName), "no address");
    let mx = record(&AT_QUESTION, 15, 9, &[0, 10, 0]);
    assert_eq!(answer(&response("x.test", 0, 0, &[mx]), ID, "x.test"), Some(Said::NoSuchName));
}

#[test]
fn an_answer_to_another_query_is_not_this_ones() {
    let m = response("x.test", 0, 0, &[]);
    assert_eq!(answer(&m, ID + 1, "x.test"), None, "another id");
    assert_eq!(answer(&m, ID, "y.test"), None, "another name");
    let mut asked = m.clone();
    asked[2] &= 0x7F;
    assert_eq!(answer(&asked, ID, "x.test"), None, "a query, not a response");
}

#[test]
fn a_record_cut_short_or_a_wrong_length_address_fails() {
    let a = record(&AT_QUESTION, 1, 9, &[10, 0, 2]);
    assert_eq!(answer(&response("x.test", 0, 0, &[a]), ID, "x.test"), Some(Said::Failed));
    let good = response("x.test", 0, 0, &[record(&AT_QUESTION, 1, 9, &[10, 0, 2, 1])]);
    assert_eq!(answer(&good[..good.len() - 1], ID, "x.test"), Some(Said::Failed));
    for n in 0..HEADER {
        assert_eq!(answer(&good[..n], ID, "x.test"), None);
    }
}

#[test]
fn a_pointer_forward_or_to_itself_fails_and_does_not_spin() {
    let mut m = response("x.test", 0, 0, &[]);
    m[7] = 1;
    let at = m.len() as u8;
    m.extend_from_slice(&record(&[0xC0, at], 1, 9, &[1, 2, 3, 4]));
    assert_eq!(answer(&m, ID, "x.test"), Some(Said::Failed));
}
