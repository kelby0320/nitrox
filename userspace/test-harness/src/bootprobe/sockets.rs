//! **Sockets on the root's endpoint** (`rsproto-net-ops.md`), against what `test-qemu` serves on the
//! host through QEMU's first network: a connection carrying 256 KiB to an echo server and back, a
//! listener the host connects to when asked on the serial line, a port nothing listens on, and the
//! cap; and the loopback, and a name through the server `/system/network.toml` names.

use super::words::within;
use super::*;
use alloc::string::String;
use alloc::vec::Vec;
use libkern::KError;
use libnet::{Error, NetEndpoint, ROOT, Socket};
use librsproto::net::{NET_ERR_REFUSED, NET_ERR_TOO_MANY};

/// `test-qemu`'s echo server, at the host's loopback, which QEMU's network calls `10.0.2.2`.
const ECHO: &str = "tcp/10.0.2.2:47007";
/// A port `test-qemu` checks nothing listens on.
const CLOSED: &str = "tcp/10.0.2.2:47009";
/// The port the listener takes: `test-qemu` forwards the host's 47080 to it.
const LISTEN: &str = "tcp-listen/8080";
/// What a line asking `test-qemu` to connect says; the host sends [`FROM_HOST`] and reads
/// [`FROM_GUEST`] back.
const CONNECT_ASK: &[u8] = b"boot-probe: net: listening on 8080; connect";
const FROM_HOST: &[u8] = b"from the host\n";
const FROM_GUEST: &[u8] = b"from the guest\n";
const BYTES: usize = 256 * 1024;
/// `test-qemu`'s DNS server, asked through `dns-via`: QEMU's own forwards to the host's resolver.
const DNS: NetEndpoint = NetEndpoint { addr: [10, 0, 2, 2], port: 47_053 };
/// The sockets the server holds at most.
const CAP: usize = 128;

fn path(p: &str) -> String {
    alloc::format!("{ROOT}/{p}")
}

fn say(what: &[u8], ok: bool) -> bool {
    Line::new().s(b"boot-probe: net: ").s(what).s(if ok { b" ok" } else { b" FAIL" }).end();
    ok
}

/// **Every check, each said.**
pub(super) fn sockets_test(root: Root<'_>) -> bool {
    let echoed = echoes(root);
    let echoed = say(b"a connection to the host's echo server carries 256 KiB there and back", echoed);
    let listened = match listens(root) {
        Ok(()) => say(b"a listener takes the host's connection, and bytes cross both ways", true),
        Err(step) => say(&[b"a listener: ".as_slice(), step].concat(), false),
    };
    let refused = Socket::open(root, &path(CLOSED), within(10_000)).err();
    let refused = say(
        b"a connection to a port nothing listens on is refused, REFUSED",
        refused == Some(Error { kerror: KError::PeerClosed, code: NET_ERR_REFUSED }),
    );
    let capped = say(b"the 129th socket is refused, TOO_MANY", capped(root));
    let named = say(
        b"names through dns-via: an address, an alias followed, three over TCP after an answer cut short, and none NotFound",
        names(root),
    );
    let derived = say(
        b"a second session endpoint is refused WouldBlock: service-mgr derived the one there is again after the restart",
        derived_again(root),
    );
    let looped = say(
        b"over loopback: a listener on 127.0.0.1 at a port it picks, a line each way, and a ping answered",
        loopback(root),
    );
    let found = libnet::lookup(root, ROOT, "gate.nitrox.test", None).map(|a| a.into_iter().map(|a| a.0).collect());
    let found = say(
        b"a name through the server /system/network.toml names, not dns-via",
        found == Ok(alloc::vec![[10, 0, 2, 99]]),
    );
    echoed & listened & refused & capped & named & derived & looped & found
}

/// `want` read from `s`, whole.
fn read_back(s: &mut Socket, want: &[u8]) -> bool {
    let mut got = Vec::new();
    let mut buf = [0u8; 64];
    while got.len() < want.len() {
        match s.read(&mut buf, within(5_000)) {
            Ok(0) | Err(_) => return false,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
    got == want
}

/// **A listener on `127.0.0.1`**, port 0 so the server picks, connected to there, a line each way;
/// and `127.0.0.1` pinged, which the loopback answers itself.
fn loopback(root: Root<'_>) -> bool {
    let Ok((mut listener, at)) = Socket::open(root, &path("tcp-listen/127.0.0.1:0"), within(5_000)) else {
        return false;
    };
    let dial = path(&alloc::format!("tcp/127.0.0.1:{}", at.local.port));
    let (Ok((mut conn, _)), Ok((mut accepted, addrs))) =
        (Socket::open(root, &dial, within(5_000)), listener.accept(within(5_000)))
    else {
        return false;
    };
    let ends = at.local.addr == [127, 0, 0, 1] && addrs.peer.addr == [127, 0, 0, 1];
    let there = conn.write_all(b"over loopback\n").is_ok() && read_back(&mut accepted, b"over loopback\n");
    let back = accepted.write_all(b"and back\n").is_ok() && read_back(&mut conn, b"and back\n");
    let pinged = Socket::open(root, &path("ping/127.0.0.1"), within(5_000))
        .is_ok_and(|(mut p, _)| p.echo(1, b"lo", within(5_000)).is_ok());
    ends && there && back && pinged
}

/// **One session endpoint at a time**, and `service-mgr` holds it: so a restarted server it did not
/// ask again would mint this one.
fn derived_again(root: Root<'_>) -> bool {
    let asked = lookup::<Channel, Only, _>(root, &path("session-endpoint"), Rights::SEND | Rights::RECV | Rights::WAIT);
    asked.err().map(|e| e.code()) == Some(KError::WouldBlock)
}

/// The host's names, as `test-qemu`'s DNS server answers them.
fn names(root: Root<'_>) -> bool {
    let ask = |name: &str| libnet::lookup(root, ROOT, name, Some(DNS));
    let gate = Ok(alloc::vec![([10, 0, 2, 99], 60)]);
    let many: Result<Vec<[u8; 4]>, _> = ask("many.nitrox.test").map(|r| r.into_iter().map(|a| a.0).collect());
    ask("gate.nitrox.test") == gate
        && ask("alias.nitrox.test") == gate
        && many == Ok(alloc::vec![[10, 0, 2, 7], [10, 0, 2, 8], [10, 0, 2, 9]])
        && ask("none.nitrox.test") == Err(Error { kerror: KError::NotFound, code: 0 })
}

/// 256 KiB of a pattern written, and read back as it comes.
fn echoes(root: Root<'_>) -> bool {
    let Ok((mut s, _)) = Socket::open(root, &path(ECHO), within(10_000)) else { return false };
    let sent: Vec<u8> = (0..BYTES).map(|i| (i % 251) as u8).collect();
    let (mut written, mut got) = (0, Vec::with_capacity(BYTES));
    let mut buf = alloc::vec![0u8; 4096];
    let by = clock_ns() + 30_000 * MS;
    while got.len() < BYTES && clock_ns() < by {
        if written < BYTES {
            match s.write(&sent[written..], within(10_000)) {
                Ok(n) => written += n,
                Err(_) => return false,
            }
        }
        let wait = if written < BYTES { 10 } else { 1_000 };
        match s.read(&mut buf, within(wait)) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(e) if e.kerror == KError::TimedOut => {}
            Err(_) => return false,
        }
    }
    got == sent
}

/// A listener, the host asked to connect, its line read and one sent back; else the step that failed.
fn listens(root: Root<'_>) -> Result<(), &'static [u8]> {
    let (mut listener, _) = Socket::open(root, &path(LISTEN), within(10_000)).map_err(|_| &b"not opened"[..])?;
    Line::new().s(CONNECT_ASK).end();
    let (mut conn, addrs) = listener.accept(within(20_000)).map_err(|_| &b"no connection accepted in 20 s"[..])?;
    let mut line = Vec::new();
    let mut buf = [0u8; 64];
    while !line.ends_with(b"\n") && line.len() < 64 {
        match conn.read(&mut buf, within(10_000)) {
            Ok(0) | Err(_) => break,
            Ok(n) => line.extend_from_slice(&buf[..n]),
        }
    }
    if line != FROM_HOST || addrs.local.port != 8080 {
        return Err(b"the host's line not read");
    }
    conn.write_all(FROM_GUEST).and_then(|_| conn.shutdown()).map_err(|_| &b"a line not written"[..])?;
    let ended = conn.read(&mut buf, within(10_000)) == Ok(0);
    if ended { Ok(()) } else { Err(b"the host's end not read") }
}

/// [`CAP`] sockets held, then one more refused.
fn capped(root: Root<'_>) -> bool {
    let mut held = Vec::new();
    for _ in 0..CAP {
        match Socket::open(root, &path("ping/10.0.2.2"), within(5_000)) {
            Ok((s, _)) => held.push(s),
            Err(_) => return false,
        }
    }
    let past = Socket::open(root, &path("ping/10.0.2.2"), within(5_000)).err();
    past == Some(Error { kerror: KError::WouldBlock, code: NET_ERR_TOO_MANY })
}
