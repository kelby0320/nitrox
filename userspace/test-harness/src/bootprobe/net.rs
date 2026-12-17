//! **NICs as the network stack's interfaces** (`io-operation.md` § *Net nodes*): every NIC's node
//! answers a query with its state, and `test-qemu`'s own two are leased by `netstack` from QEMU's
//! network, leased again soon after the server is restarted, and then, their links taken down and
//! brought back by QEMU when this asks on the serial line, read as they change through a read the
//! new server parked.

use super::services::{Admin, service_row};
use super::*;
use alloc::string::String;
use libkern::net::{NET_HEADER_LEN, NET_KIND_STATE, NET_STATE_LEN, NET_STATE_RECORD_LEN};
use libkern::{IO_OPCODE_QUERY, IoOp};
use libos::{Notify, Op};
use libstream::wire::{Table, Value};

/// The addresses `test-qemu` gives its NICs: their leases are checked, as that gate's network is
/// the only one known to answer. Every other NIC, a gate's default, is queried only.
const GATE_MACS: [[u8; 6]; 2] = [[0x52, 0x54, 0, 0x4e, 0x58, 1], [0x52, 0x54, 0, 0x4e, 0x58, 2]];
/// The address `check-web` gives its NIC: leased, and the browser run against the site it serves.
const WEB_MAC: [u8; 6] = [0x52, 0x54, 0, 0x4e, 0x58, 3];
/// What QEMU's user network leases each.
const LEASED: &str = "10.0.2.15/24";
const ROUTER: &str = "10.0.2.2";
const DNS: &str = "10.0.2.3";
/// How long a lease at boot, and a link's change, are waited for.
const LEASE_MS: u64 = 20_000;
/// The bound on a lease after a restart, under DHCP's 10 s discover.
const RESTART_MS: u64 = 5_000;
/// **Past the second in which a refused read is asked again** (`libos::refused`): within it, a
/// server whose reads the dead one's blocked would still drain each frame it was asked again for.
const PAST_RETRIES_MS: u64 = 1_500;
/// **How long a link down is left before the table is read**, with nothing else waking the server:
/// only a read it parked, completed by the NIC's interrupt, tells it.
const QUIET_MS: u64 = 500;
/// What a line asking `test-qemu` to set a NIC's link says after its MAC, then `down` or `up`.
const LINK_ASK: &[u8] = b" asks for its link ";

/// **Every NIC answers a query; `test-qemu`'s two are leased, leased again after a restart of the
/// server, and, past its retries, have their links read down and back up.** On that machine alone,
/// whose host serves what they reach, the sockets' checks, `std::net`'s and HTTPS's follow.
pub(super) fn net_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>, handed: &super::https::Handed) -> bool {
    let fail = |what: &[u8]| {
        Line::new().s(b"boot-probe: net: ").s(what).s(b" FAIL").end();
        false
    };
    let Some(all) = registry_records(root) else { return fail(b"no registry to find a NIC in") };
    let mut ok = true;
    let mut gate = Vec::new();
    for r in all.iter().filter(|r| r.kind() == libkern::device::DeviceKind::Network && !r.is_departed()) {
        let path = alloc::format!("/dev/registry/{}", r.id);
        let Ok(node) = lookup::<Resource, ReadWrite, _>(root, &path, Rights::READ | Rights::WRITE) else {
            ok &= fail(b"a NIC's node does not open");
            continue;
        };
        let Some(mac) = state(&node) else {
            ok &= fail(b"a NIC answered no state record to a query");
            continue;
        };
        let mac = hex_mac(&mac);
        let mut line = Line::new();
        line.s(b"boot-probe: net: ").s(mac.as_bytes()).s(b" answers its state");
        if !GATE_MACS.iter().any(|m| hex_mac(m) == mac) {
            line.s(b" ok").end();
            continue;
        }
        if until(root, &mac, LEASE_MS, Interface::leased).is_none() {
            line.s(b": not leased FAIL").end();
            ok = false;
            continue;
        }
        line.s(b", and is leased ").s(LEASED.as_bytes()).s(b" through ").s(ROUTER.as_bytes());
        line.s(b" with DNS ").s(DNS.as_bytes()).s(b" ok").end();
        gate.push(mac);
    }
    if gate.len() != GATE_MACS.len() {
        return ok && gate.is_empty();
    }
    ok &= a_restart_takes_the_nics_over(root, &gate);
    for mac in &gate {
        // Before each: a read drained late opens another second of asking again.
        registry::nap(PAST_RETRIES_MS * MS);
        let flap = interface(root, mac).is_some_and(|i| the_link_goes_down_and_comes_back(root, mac, i.changes));
        let mut line = Line::new();
        line.s(b"boot-probe: net: ").s(mac.as_bytes());
        if flap {
            line.s(b"'s link goes down, read with nothing else waking the server, and comes back leased ok").end();
        } else {
            line.s(b"'s link was not read down and back up FAIL").end();
            ok = false;
        }
    }
    ok & super::sockets::sockets_test(root)
        & super::std_io::std_net_test(root, notify)
        & super::https::https_test(root, notify, handed)
}

/// Whether this is `check-web`'s machine: a NIC of [`WEB_MAC`].
pub(super) fn on_the_web_gate(root: Root<'_>) -> bool {
    let web = hex_mac(&WEB_MAC);
    registry_records(root).is_some_and(|all| {
        all.iter().filter(|r| r.kind() == libkern::device::DeviceKind::Network && !r.is_departed()).any(|r| {
            let path = alloc::format!("/dev/registry/{}", r.id);
            lookup::<Resource, ReadWrite, _>(root, &path, Rights::READ | Rights::WRITE)
                .ok()
                .and_then(|node| state(&node))
                .is_some_and(|mac| hex_mac(&mac) == web)
        })
    })
}

/// **`check-web`'s machine alone**: its NIC leased, then the browser run against the site the gate
/// serves (`web.rs`).
pub(super) fn web_gate(root: Root<'_>, notify: Option<&Handle<Notify, Only>>, handed: &super::https::Handed) -> bool {
    let mac = hex_mac(&WEB_MAC);
    if until(root, &mac, LEASE_MS, Interface::leased).is_none() {
        Line::new().s(b"boot-probe: net: ").s(mac.as_bytes()).s(b": not leased FAIL").end();
        return false;
    }
    Line::new().s(b"boot-probe: net: ").s(mac.as_bytes()).s(b" is leased ok").end();
    super::web::web_test(root, notify, handed)
}

/// An interface's row in `/svc/net/interfaces.tsm`.
struct Interface {
    link: bool,
    changes: i64,
    state: String,
    address: Option<String>,
    router: Option<String>,
    dns: Option<String>,
}

impl Interface {
    /// Leased as QEMU's network leases.
    fn leased(&self) -> bool {
        self.state == "leased"
            && self.address.as_deref() == Some(LEASED)
            && self.router.as_deref() == Some(ROUTER)
            && self.dns.as_deref() == Some(DNS)
    }
}

/// The row of the NIC whose MAC is `mac`, as the server says it now.
fn interface(root: Root<'_>, mac: &str) -> Option<Interface> {
    let h = lookup::<File, MapRead, _>(root, "/svc/net/interfaces.tsm", Rights::MAP_READ | Rights::INSPECT).ok()?;
    let t = Table::decode(&read_all(&h)?).ok()?;
    let col = |n: &str| t.schema.fields.iter().position(|f| f.name == n);
    let at = col("mac")?;
    let row = t.rows.iter().find(|r| r[at] == Value::Str(String::from(mac)))?;
    let text = |n: &str| match &row[col(n)?] {
        Value::Str(s) => Some(s.clone()),
        _ => None,
    };
    let (Value::Bool(link), Value::Int(changes)) = (&row[col("link")?], &row[col("changes")?]) else { return None };
    Some(Interface {
        link: *link,
        changes: *changes,
        state: text("state")?,
        address: text("address"),
        router: text("router"),
        dns: text("dns"),
    })
}

/// The row of `mac` once `wanted` holds of it, read every 20 ms for up to `ms`.
fn until(root: Root<'_>, mac: &str, ms: u64, wanted: impl Fn(&Interface) -> bool) -> Option<Interface> {
    let by = clock_ns() + ms * MS;
    loop {
        if let Some(i) = interface(root, mac).filter(|i| wanted(i)) {
            return Some(i);
        }
        if clock_ns() > by {
            return None;
        }
        registry::nap(20 * MS);
    }
}

/// **Its link taken down and brought back**, each asked of `test-qemu` on the serial line: down, the
/// lease and its address go, as the table says once, after [`QUIET_MS`]; up, the NIC is leased
/// again, its count of changes moved by two.
fn the_link_goes_down_and_comes_back(root: Root<'_>, mac: &str, changes: i64) -> bool {
    let ask = |up: bool| {
        Line::new().s(b"boot-probe: net: ").s(mac.as_bytes()).s(LINK_ASK).s(if up { b"up" } else { b"down" }).end();
    };
    ask(false);
    registry::nap(QUIET_MS * MS);
    let down = interface(root, mac).is_some_and(|i| !i.link && i.state == "down" && i.address.is_none());
    // Asked whatever was read, so a check that failed leaves no link down.
    ask(true);
    down && until(root, mac, LEASE_MS, |i| i.link && i.leased() && i.changes == changes + 2).is_some()
}

/// **A restart of `netstack` takes the NICs over**: answered once the new server is up, it is
/// counted once, and each of `macs` is leased again within [`RESTART_MS`] of the answer.
fn a_restart_takes_the_nics_over(root: Root<'_>, macs: &[String]) -> bool {
    use librsproto::services::OP_SERVICES_RESTART;
    let fail = |what: &[u8]| {
        Line::new().s(b"boot-probe: net: restart: ").s(what).s(b" FAIL").end();
        false
    };
    let Some((_, before)) = service_row(root, "netstack") else {
        return fail(b"all.tsm does not list netstack");
    };
    let Some(mut admin) = Admin::open(root) else { return fail(b"no admin session to restart netstack on") };
    if !admin.ask(OP_SERVICES_RESTART, b"netstack").is_some_and(|m| !m.error) {
        return fail(b"a restart of netstack was not answered");
    }
    let answered = clock_ns();
    if service_row(root, "netstack") != Some((String::from("running"), before + 1)) {
        return fail(b"netstack restarted, and is not running, counted once");
    }
    if !macs.iter().all(|mac| until(root, mac, RESTART_MS, Interface::leased).is_some()) {
        return fail(b"a NIC was not leased again within 5 s of netstack's restart");
    }
    let ms = (clock_ns() - answered) / MS;
    Line::new()
        .s(b"boot-probe: net: a restart of netstack is counted once, and both NICs are leased again within 5 s, in ")
        .u(ms)
        .s(b" ms ok")
        .end();
    true
}

/// The node's MAC address, from the state record a query answers.
fn state(node: &Handle<Resource, ReadWrite>) -> Option<[u8; 6]> {
    let buf = Handle::<Memory, MapReadWrite>::create(NET_STATE_RECORD_LEN).ok()?;
    let io = IoOp {
        opcode: IO_OPCODE_QUERY,
        flags: 0,
        buffer: buf.raw().0,
        buf_offset: 0,
        offset: 0,
        length: NET_STATE_RECORD_LEN as u64,
    };
    let mut op = Op::submit(node.raw(), &io).ok()?;
    let mut set = WaitSet::<1>::new();
    set.add_op(&op).ok()?;
    let done = set.wait(super::words::within(5_000)).ok().and_then(|s| op.completion_in(&s));
    let Some(Ok(done)) = done else {
        op.abandon(buf);
        return None;
    };
    drop(op);
    let mut record = [0u8; NET_STATE_RECORD_LEN];
    buf.map(NET_STATE_RECORD_LEN).ok()?.read_into(0, &mut record).ok()?;
    let head = (done.result as usize == NET_STATE_RECORD_LEN).then_some(&record[..NET_HEADER_LEN])?;
    let whole = u16::from_le_bytes([head[0], head[1]]) as usize == NET_STATE_LEN && head[2] as usize == NET_KIND_STATE;
    whole.then(|| record[NET_HEADER_LEN..NET_HEADER_LEN + 6].try_into().ok())?
}

fn hex_mac(mac: &[u8; 6]) -> String {
    let digit = |n: u8| char::from(b"0123456789abcdef"[n as usize]);
    let mut out = String::with_capacity(17);
    for (i, b) in mac.iter().enumerate() {
        if i > 0 {
            out.push(':');
        }
        out.push(digit(b >> 4));
        out.push(digit(b & 15));
    }
    out
}
