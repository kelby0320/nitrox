//! Names resolved through the sockets' server against a peer playing DNS servers at two addresses.

use super::wire::{PEER, PEER_TOO, Wire};
use super::*;
use libstream::wire::{Table, Value};
use smoltcp::socket::udp;
use std::string::String;
use std::vec::Vec;

const ASKED_NAME: &str = "gate.nitrox.test";
const ASKED: Asked<'static> = Asked::Dns(ASKED_NAME);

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
/// name asked, or a CNAME to `alias`, each good for 60 s.
fn respond(query: &[u8], flags: u16, addresses: &[[u8; 4]], alias: Option<&str>) -> Vec<u8> {
    respond_for(query, flags, addresses, alias, 60)
}

fn respond_for(query: &[u8], flags: u16, addresses: &[[u8; 4]], alias: Option<&str>, ttl: u32) -> Vec<u8> {
    let mut m = query[..2].to_vec();
    m.extend_from_slice(&(0x8180 | flags).to_be_bytes());
    let n = addresses.len() + usize::from(alias.is_some());
    m.extend_from_slice(&[0, 1, 0, n as u8, 0, 0, 0, 0]);
    m.extend_from_slice(&query[12..]);
    let mut record = |kind: u16, data: &[u8]| {
        m.extend_from_slice(&[0xC0, 12]);
        m.extend_from_slice(&kind.to_be_bytes());
        m.extend_from_slice(&[0, 1]);
        m.extend_from_slice(&ttl.to_be_bytes());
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

/// The name a query asks, dotted.
fn asked_name(query: &[u8]) -> String {
    let mut at = 12;
    let mut parts = Vec::new();
    while query[at] != 0 {
        let n = usize::from(query[at]);
        parts.push(String::from_utf8(query[at + 1..at + 1 + n].to_vec()).unwrap());
        at += 1 + n;
    }
    parts.join(".")
}

/// When a lookup ended, from the run's start, and how.
type Ended = (Duration, crate::dns::Answered);

/// Step every 10 ms for at most `secs`, the server answering each query with `answer`; when each
/// query came and to which address, and how and when the lookup ended.
fn run(
    w: &mut Wire,
    dns: SocketHandle,
    secs: u64,
    mut answer: impl FnMut(&[u8]) -> Option<Vec<u8>>,
) -> (Vec<(Duration, IpAddress)>, Option<Ended>) {
    let start = w.now;
    let mut asked = Vec::new();
    while w.now < start + Duration::from_secs(secs) {
        w.step(10);
        if let Some((_, end)) = w.resolved().pop() {
            return (asked, Some((w.now - start, end)));
        }
        for (q, from, to) in queries(w, dns) {
            asked.push((w.now - start, to.unwrap()));
            if let Some(r) = answer(&q) {
                w.peer_sockets.get_mut::<udp::Socket>(dns).send_slice(&r, from).unwrap();
            }
        }
    }
    (asked, None)
}

#[test]
fn a_server_that_fails_at_once_is_asked_again_only_at_the_next_try_and_the_lookup_fails() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    let lease = smoltcp::wire::Ipv4Cidr::new(super::wire::OURS, 24);
    w.nic.lease_for_test(lease, Some(PEER), &[PEER, PEER_TOO]);
    w.resolve(1, ASKED).unwrap();
    let (asked, end) = run(&mut w, dns, 7, |q| Some(respond(q, 2, &[], None)));
    let to: Vec<IpAddress> = asked.iter().map(|a| a.1).collect();
    assert_eq!(to, [PEER, PEER_TOO, PEER].map(IpAddress::Ipv4), "a try each 2 s, each server in turn");
    for pair in asked.windows(2) {
        assert!(pair[1].0 - pair[0].0 >= Duration::from_millis(1_900), "{asked:?}");
    }
    let (at, answer) = end.expect("ended");
    assert_eq!(answer, Err(KError::IoError), "the servers answered, with failures");
    assert!(at < Duration::from_millis(4_500), "ended with the third failure, at {at}");
}

#[test]
fn a_truncated_answer_from_a_server_without_tcp_is_asked_again_over_udp_at_the_next_try() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.resolve(1, ASKED).unwrap();
    let (asked, end) = run(&mut w, dns, 7, |q| Some(respond(q, 0x0200, &[], None)));
    assert_eq!(asked.len(), 3, "each try over UDP first: {asked:?}");
    let (at, answer) = end.expect("ended");
    assert_eq!(answer, Err(KError::IoError), "a refused connection is a failure, not silence");
    assert!(at < Duration::from_millis(4_500), "at {at}");
}

#[test]
fn an_alias_to_a_name_that_cannot_be_asked_names_nothing_at_once() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.resolve(1, ASKED).unwrap();
    let (asked, end) = run(&mut w, dns, 7, |q| Some(respond(q, 0, &[], Some("bad*name.test"))));
    assert_eq!(asked.len(), 1);
    let (at, answer) = end.expect("ended");
    assert_eq!(answer, Err(KError::NotFound));
    assert!(at < Duration::from_secs(1), "at once, not at the time's end: {at}");
}

#[test]
fn aliases_past_eight_name_nothing() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.resolve(1, Asked::Dns("a0.nitrox.test")).unwrap();
    let (asked, end) = run(&mut w, dns, 7, |q| {
        let k: u32 = asked_name(q)[1..].split('.').next().unwrap().parse().unwrap();
        Some(respond(q, 0, &[], Some(&std::format!("a{}.nitrox.test", k + 1))))
    });
    assert_eq!(asked.len(), 1 + crate::dns::codec::ALIASES_MAX, "the name, then eight aliases asked for");
    assert_eq!(end.expect("ended").1, Err(KError::NotFound));
}

/// `name` asked and answered, good for `ttl` seconds.
fn keep(w: &mut Wire, dns: SocketHandle, name: &str, ttl: u32) {
    w.resolve(1, Asked::Dns(name)).unwrap();
    let (_, end) = run(w, dns, 1, |q| Some(respond_for(q, 0, &[[10, 0, 2, 99]], None, ttl)));
    assert!(end.expect("answered").1.is_ok());
}

/// The cache filled with `n0.nitrox.test` onward, `n0` the soonest to end.
fn filled(w: &mut Wire, dns: SocketHandle) {
    for i in 0..crate::dns::CACHE_MAX {
        keep(w, dns, &std::format!("n{i}.nitrox.test"), 600);
    }
    assert!(w.resolve(2, Asked::Dns("n0.nitrox.test")).unwrap().is_some(), "64 kept");
}

#[test]
fn past_64_names_the_soonest_to_end_is_given_up() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    filled(&mut w, dns);
    keep(&mut w, dns, ASKED_NAME, 600);
    assert_eq!(w.resolve(3, Asked::Dns("n0.nitrox.test")), Ok(None), "the soonest to end, given up");
    assert!(w.resolve(4, Asked::Dns("n1.nitrox.test")).unwrap().is_some(), "the next kept");
}

#[test]
fn a_ttl_of_0_is_not_kept_and_gives_up_no_other() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    filled(&mut w, dns);
    keep(&mut w, dns, ASKED_NAME, 0);
    assert_eq!(w.resolve(3, ASKED), Ok(None), "asked again");
    assert!(w.resolve(4, Asked::Dns("n0.nitrox.test")).unwrap().is_some(), "nothing given up for it");
}

#[test]
fn a_name_kept_again_keeps_the_later_answer() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.resolve(1, ASKED).unwrap();
    w.resolve(2, ASKED).unwrap();
    let mut last = 5;
    let mut ended = 0;
    for _ in 0..20 {
        w.step(10);
        ended += w.resolved().len();
        for (q, from, _) in queries(&mut w, dns) {
            last += 1;
            let r = respond(&q, 0, &[[10, 0, 2, last]], None);
            w.peer_sockets.get_mut::<udp::Socket>(dns).send_slice(&r, from).unwrap();
        }
    }
    assert_eq!((ended, last), (2, 7), "both asked and answered");
    let cached = w.resolve(3, ASKED).unwrap().expect("from the cache");
    assert_eq!(rows(&cached)[0].1, "10.0.2.7");
}

#[test]
fn no_server_to_ask_is_not_found_at_once() {
    let mut w = Wire::new(2);
    w.nic.lease_for_test(smoltcp::wire::Ipv4Cidr::new(super::wire::OURS, 24), Some(PEER), &[]);
    assert_eq!(w.resolve(1, ASKED), Err(KError::NotFound));
}

#[test]
fn a_nic_gone_asks_its_try_again_at_once_of_the_same_server() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    let lease = smoltcp::wire::Ipv4Cidr::new(super::wire::OURS, 24);
    w.nic.lease_for_test(lease, Some(PEER), &[PEER, PEER_TOO]);
    w.resolve(1, ASKED).unwrap();
    let (first, _) = run(&mut w, dns, 1, |_| None);
    let port = w.sockets.names.ports().next();
    w.sockets.nic_gone(0);
    let (again, _) = run(&mut w, dns, 1, |_| None);
    let to: Vec<IpAddress> = first.iter().chain(&again).map(|a| a.1).collect();
    assert_eq!(to, [IpAddress::Ipv4(PEER); 2], "asked again within the second, not counted a failure");
    assert_ne!(w.sockets.names.ports().next(), port, "on a socket of its own");
}

#[test]
fn each_server_is_asked_once_however_many_times_a_lease_names_it() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    let lease = smoltcp::wire::Ipv4Cidr::new(super::wire::OURS, 24);
    w.nic.lease_for_test(lease, Some(PEER), &[PEER, PEER, PEER_TOO]);
    w.resolve(1, ASKED).unwrap();
    let (asked, _) = run(&mut w, dns, 5, |_| None);
    let to: Vec<IpAddress> = asked.iter().map(|a| a.1).collect();
    assert_eq!(to, [PEER, PEER_TOO, PEER].map(IpAddress::Ipv4));
}

#[test]
fn a_name_in_capitals_is_asked_and_kept_in_lower_case() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.resolve(1, Asked::Dns("GATE.Nitrox.TEST")).unwrap();
    let mut names = Vec::new();
    let (_, end) = run(&mut w, dns, 1, |q| {
        names.push(asked_name(q));
        Some(respond(q, 0, &[[10, 0, 2, 99]], None))
    });
    assert_eq!(names, ["gate.nitrox.test"]);
    assert_eq!(rows(&end.unwrap().1.unwrap())[0].0, "gate.nitrox.test");
    assert!(w.resolve(2, ASKED).unwrap().is_some(), "kept under its lower case");
}

#[test]
fn a_port_a_lookup_holds_is_not_bound() {
    let mut w = Wire::new(4);
    let dns = server(&mut w);
    w.sockets.ports = crate::route::Ports::new(7);
    w.resolve(1, ASKED).unwrap();
    run(&mut w, dns, 1, |_| None);
    let held = w.sockets.names.ports().next().unwrap();
    assert_eq!(w.open(Asked::UdpBind(None, held)).map(|_| ()), Err(Refusal::ADDR_IN_USE));
    assert!(w.open(Asked::UdpBind(None, held ^ 1)).is_ok());
    w.sockets.ports = crate::route::Ports::new(7);
    let chan = w.open(Asked::Udp(None)).unwrap();
    let Answer::Body(b) = w.until(chan, OP_NET_OUTCOME, 1, 10).unwrap().answer else { panic!() };
    let port = librsproto::net::parse_addresses(&b).unwrap().0.port;
    assert_ne!(port, held, "an ephemeral port passes over a lookup's");
}

#[test]
fn a_server_the_machine_names_is_asked_before_the_leases() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    w.sockets.name_servers(std::vec![IpEndpoint::new(IpAddress::Ipv4(PEER_TOO), 53)]);
    w.resolve(1, ASKED).unwrap();
    let (asked, _) = run(&mut w, dns, 5, |_| None);
    let to: Vec<IpAddress> = asked.iter().map(|a| a.1).collect();
    assert_eq!(to, [PEER_TOO, PEER, PEER_TOO].map(IpAddress::Ipv4), "the named, then the lease's, in turn");
}

#[test]
fn a_server_no_interface_reaches_gives_way_to_the_next_at_once() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    let lease = smoltcp::wire::Ipv4Cidr::new(super::wire::OURS, 24);
    w.nic.lease_for_test(lease, None, &[PEER]);
    let unreached = IpEndpoint::new(IpAddress::Ipv4(core::net::Ipv4Addr::new(192, 168, 1, 1)), 53);
    w.sockets.name_servers(std::vec![unreached]);
    w.resolve(1, ASKED).unwrap();
    let (asked, end) = run(&mut w, dns, 1, |q| Some(respond(q, 0, &[[10, 0, 2, 99]], None)));
    assert_eq!(asked.iter().map(|a| a.1).collect::<Vec<_>>(), [IpAddress::Ipv4(PEER)], "the lease's, at once");
    assert!(end.expect("answered").1.is_ok());
    w.nic.lease_for_test(lease, None, &[]);
    w.resolve(2, Asked::Dns("other.nitrox.test")).unwrap();
    let (asked, end) = run(&mut w, dns, 7, |_| None);
    assert!(asked.is_empty());
    assert_eq!(end.map(|e| e.1), Some(Err(KError::NotFound)), "none reachable: no server to ask");
}

#[test]
fn localhost_is_the_loopback_at_once_and_no_server_is_asked() {
    let mut w = Wire::new(2);
    let dns = server(&mut w);
    for name in ["localhost", "LocalHost", "app.localhost"] {
        let table = w.resolve(1, Asked::Dns(name)).unwrap().unwrap_or_else(|| panic!("{name} at once"));
        assert_eq!(rows(&table)[0].1, "127.0.0.1", "{name}");
    }
    assert_eq!(w.resolve(2, Asked::Dns("localhost.example")), Ok(None), "a name that only begins so is asked");
    let (asked, _) = run(&mut w, dns, 1, |_| None);
    assert_eq!(asked.len(), 1);
}
