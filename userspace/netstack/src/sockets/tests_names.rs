//! Names resolved through the sockets' server against a peer playing DNS servers at two addresses.

use super::wire::{PEER, PEER_TOO, Wire};
use super::*;
use libstream::wire::{Table, Value};
use smoltcp::socket::udp;
use std::string::String;
use std::vec::Vec;

const ASKED: Asked<'static> = Asked::Dns("gate.nitrox.test");

fn server(w: &mut Wire) -> SocketHandle {
    let buffer = || udp::PacketBuffer::new(std::vec![udp::PacketMetadata::EMPTY; 8], std::vec![0; 8192]);
    let mut s = udp::Socket::new(buffer(), buffer());
    s.bind(53).unwrap();
    w.peer_sockets.add(s)
}

/// The queries the peer has read: each, who sent it, and the address it was sent to.
fn queries(w: &mut Wire, h: SocketHandle) -> Vec<(Vec<u8>, IpEndpoint, Option<IpAddress>)> {
    let s = w.peer_sockets.get_mut::<udp::Socket>(h);
    let mut out = Vec::new();
    while let Ok((q, meta)) = s.recv() {
        out.push((q.to_vec(), meta.endpoint, meta.local_address));
    }
    out
}

fn labels(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for l in name.split('.') {
        out.push(l.len() as u8);
        out.extend_from_slice(l.as_bytes());
    }
    out.push(0);
    out
}

/// `query`'s response: `flags` beside a response's, and an A record of each of `addresses` at the
/// name asked, or a CNAME to `alias`.
fn respond(query: &[u8], flags: u16, addresses: &[[u8; 4]], alias: Option<&str>) -> Vec<u8> {
    let mut m = query[..2].to_vec();
    m.extend_from_slice(&(0x8180 | flags).to_be_bytes());
    let n = addresses.len() + usize::from(alias.is_some());
    m.extend_from_slice(&[0, 1, 0, n as u8, 0, 0, 0, 0]);
    m.extend_from_slice(&query[12..]);
    let mut record = |kind: u16, data: &[u8]| {
        m.extend_from_slice(&[0xC0, 12]);
        m.extend_from_slice(&kind.to_be_bytes());
        m.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
        m.extend_from_slice(&(data.len() as u16).to_be_bytes());
        m.extend_from_slice(data);
    };
    if let Some(to) = alias {
        record(5, &labels(to));
    }
    for a in addresses {
        record(1, a);
    }
    m
}

/// The table's rows: name, address and TTL.
fn rows(table: &[u8]) -> Vec<(String, String, i64)> {
    let t = Table::decode(table).unwrap();
    let names: Vec<&str> = t.schema.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["name", "address", "ttl"]);
    t.rows
        .iter()
        .map(|r| match &r[..] {
            [Value::Str(n), Value::Str(a), Value::Int(t)] => (n.clone(), a.clone(), *t),
            other => panic!("{other:?}"),
        })
        .collect()
}

/// Step until a lookup ends.
fn ended(w: &mut Wire, steps: usize, ms: u64) -> Option<(u64, crate::dns::Answered)> {
    for _ in 0..steps {
        w.step(ms);
        if let Some(e) = w.resolved().pop() {
            return Some(e);
        }
    }
    None
}

/// The server answers each query it has read with `addresses`.
fn answer_all(w: &mut Wire, h: SocketHandle, addresses: &[[u8; 4]]) {
    for (q, from, _) in queries(w, h) {
        let r = respond(&q, 0, addresses, None);
        w.peer_sockets.get_mut::<udp::Socket>(h).send_slice(&r, from).unwrap();
    }
}

#[test]
fn a_name_is_asked_of_the_leases_server_and_answered_with_its_table() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    assert_eq!(w.resolve(7, ASKED), Ok(None), "held");
    let mut end = None;
    for _ in 0..10 {
        w.step(10);
        end = end.or(w.resolved().pop());
        answer_all(&mut w, dns, &[[10, 0, 2, 99]]);
    }
    let (key, table) = end.expect("answered");
    assert_eq!(key, 7);
    assert_eq!(rows(&table.unwrap()), [(String::from("gate.nitrox.test"), String::from("10.0.2.99"), 60)]);
}

#[test]
fn a_cached_name_is_answered_at_once_until_its_ttl_and_dns_via_passes_the_cache_by() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.resolve(1, ASKED).unwrap();
    for _ in 0..10 {
        w.step(10);
        answer_all(&mut w, dns, &[[10, 0, 2, 99]]);
        w.resolved();
    }
    let cached = w.resolve(2, ASKED).unwrap().expect("from the cache");
    assert_eq!(rows(&cached)[0].1, "10.0.2.99");
    assert_eq!(w.resolve(3, Asked::DnsVia(PEER, 53, "gate.nitrox.test")), Ok(None), "dns-via asks");
    w.now += Duration::from_secs(61);
    assert_eq!(w.resolve(4, ASKED), Ok(None), "past its TTL, asked again");
}

#[test]
fn an_unanswered_name_is_asked_of_each_server_in_turn_and_times_out_at_6_s_not_before() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    let lease = smoltcp::wire::Ipv4Cidr::new(super::wire::OURS, 24);
    w.nic.lease_for_test(lease, Some(PEER), &[PEER, PEER_TOO]);
    let asked = w.now;
    w.resolve(1, ASKED).unwrap();
    let mut to = Vec::new();
    while w.now < asked + Duration::from_millis(5_900) {
        w.step(100);
        assert!(w.resolved().is_empty(), "nothing before 6 s");
        to.extend(queries(&mut w, dns).into_iter().map(|q| q.2));
    }
    let to: Vec<IpAddress> = to.into_iter().flatten().collect();
    assert_eq!(to, [PEER, PEER_TOO, PEER].map(IpAddress::Ipv4), "each server in turn, a try each 2 s");
    let (_, answer) = ended(&mut w, 3, 100).expect("ended at 6 s");
    assert_eq!(answer, Err(KError::TimedOut));
}

#[test]
fn a_truncated_answer_is_asked_again_over_tcp() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    let mut listener =
        tcp::Socket::new(tcp::SocketBuffer::new(std::vec![0; 4096]), tcp::SocketBuffer::new(std::vec![0; 4096]));
    listener.listen(53).unwrap();
    let tcp53 = w.peer_sockets.add(listener);
    w.resolve(1, ASKED).unwrap();
    let mut got = Vec::new();
    for _ in 0..30 {
        w.step(10);
        if let Some(e) = w.resolved().pop() {
            got.push(e);
            break;
        }
        for (q, from, _) in queries(&mut w, dns) {
            let r = respond(&q, 0x0200, &[], None);
            w.peer_sockets.get_mut::<udp::Socket>(dns).send_slice(&r, from).unwrap();
        }
        let s = w.peer_sockets.get_mut::<tcp::Socket>(tcp53);
        let mut framed = [0u8; 512];
        if let Ok(n) = s.peek_slice(&mut framed)
            && n >= 2
            && n >= 2 + usize::from(u16::from_be_bytes([framed[0], framed[1]]))
        {
            s.recv_slice(&mut framed[..n]).unwrap();
            let r = respond(&framed[2..n], 0, &[[10, 0, 2, 7], [10, 0, 2, 8], [10, 0, 2, 9]], None);
            s.send_slice(&[&(r.len() as u16).to_be_bytes()[..], &r].concat()).unwrap();
        }
    }
    let (_, table) = got.pop().expect("answered over TCP");
    let addresses: Vec<String> = rows(&table.unwrap()).into_iter().map(|r| r.1).collect();
    assert_eq!(addresses, ["10.0.2.7", "10.0.2.8", "10.0.2.9"]);
}

#[test]
fn an_alias_without_its_address_is_asked_for_and_no_such_name_is_refused_at_once() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.resolve(1, ASKED).unwrap();
    let mut asked_for = Vec::new();
    let mut end = None;
    for _ in 0..30 {
        w.step(10);
        if let Some(e) = w.resolved().pop() {
            end = Some(e);
            break;
        }
        for (q, from, _) in queries(&mut w, dns) {
            let name = q[12..].to_vec();
            asked_for.push(name.clone());
            let r = if name.starts_with(&labels("gate.nitrox.test")[..5]) {
                respond(&q, 0, &[], Some("real.nitrox.test"))
            } else {
                respond(&q, 0, &[[10, 0, 2, 5]], None)
            };
            w.peer_sockets.get_mut::<udp::Socket>(dns).send_slice(&r, from).unwrap();
        }
    }
    assert_eq!(asked_for.len(), 2, "the alias, then its target");
    let (_, table) = end.expect("answered");
    assert_eq!(rows(&table.unwrap()), [(String::from("gate.nitrox.test"), String::from("10.0.2.5"), 60)]);
    w.resolve(2, Asked::Dns("none.nitrox.test")).unwrap();
    let start = w.now;
    for _ in 0..5 {
        w.step(10);
        for (q, from, _) in queries(&mut w, dns) {
            let r = respond(&q, 3, &[], None);
            w.peer_sockets.get_mut::<udp::Socket>(dns).send_slice(&r, from).unwrap();
        }
        if let Some((_, answer)) = w.resolved().pop() {
            assert_eq!(answer, Err(KError::NotFound));
            assert!(w.now - start < Duration::from_secs(1), "at once, not at the time's end");
            return;
        }
    }
    panic!("no answer to a name that does not exist");
}

#[test]
fn a_seventh_held_name_is_refused_would_block() {
    let mut w = Wire::new(2);
    for k in 0..crate::dns::HELD_MAX as u64 {
        assert_eq!(w.resolve(k, ASKED), Ok(None));
    }
    assert_eq!(w.resolve(99, ASKED), Err(KError::WouldBlock));
    assert_eq!(w.resolve(98, Asked::Dns("a..b")), Err(KError::InvalidArgument));
}

#[test]
fn an_answer_from_another_address_is_not_the_servers() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.resolve(1, ASKED).unwrap();
    let mut end = None;
    let mut spoofed = false;
    for _ in 0..20 {
        w.step(10);
        end = end.or(w.resolved().pop());
        for (q, from, _) in queries(&mut w, dns) {
            let (addresses, local) = if spoofed { ([10, 0, 2, 99], PEER) } else { ([6, 6, 6, 6], PEER_TOO) };
            let mut meta = udp::UdpMetadata::from(from);
            meta.local_address = Some(IpAddress::Ipv4(local));
            let r = respond(&q, 0, &[addresses], None);
            w.peer_sockets.get_mut::<udp::Socket>(dns).send_slice(&r, meta).unwrap();
            if !spoofed {
                w.peer_sockets
                    .get_mut::<udp::Socket>(dns)
                    .send_slice(&respond(&q, 0, &[[10, 0, 2, 99]], None), from)
                    .unwrap();
            }
            spoofed = true;
        }
    }
    let (_, table) = end.expect("answered");
    assert_eq!(rows(&table.unwrap())[0].1, "10.0.2.99", "the other address's answer passed over");
}
