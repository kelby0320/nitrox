//! **NICs as `Net` nodes** (`io-operation.md` § *Net nodes*): each one queried, and on `test-qemu`'s
//! own two, frames exchanged with QEMU's user network and a read no one can collect taken over.

use super::*;
use libkern::net::{NET_HEADER_LEN, NET_KIND_FRAME, NET_KIND_STATE, NET_STATE_LEN, NET_STATE_RECORD_LEN};
use libkern::{IO_OPCODE_QUERY, IO_OPCODE_READ, IO_OPCODE_WRITE, IoOp, KError};
use libos::Op;

/// The addresses `test-qemu` gives its NICs: frames are exchanged on these alone, as that gate's is
/// the only network known to answer. Every other NIC, a gate's default, is queried only.
const GATE_MACS: [[u8; 6]; 2] = [[0x52, 0x54, 0, 0x4e, 0x58, 1], [0x52, 0x54, 0, 0x4e, 0x58, 2]];
const GATEWAY: [u8; 4] = [10, 0, 2, 2];
const OFFERED: [u8; 4] = [10, 0, 2, 15];
const BUF: usize = 4096;
const WAIT_MS: u64 = 5_000;

/// **Every NIC answers a query with its state, and `test-qemu`'s two reach QEMU's network.**
pub(super) fn net_test(root: Root<'_>) -> bool {
    let fail = |what: &[u8]| {
        Line::new().s(b"boot-probe: net: ").s(what).s(b" FAIL").end();
        false
    };
    let Some(all) = registry_records(root) else { return fail(b"no registry to find a NIC in") };
    let mut ok = true;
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
        let mut line = Line::new();
        line.s(b"boot-probe: net: ").s(&hex_mac(&mac)).s(b" answers its state");
        if !GATE_MACS.contains(&mac) {
            line.s(b" ok").end();
            continue;
        }
        let arp = exchange(&node, &arp_request(&mac), |f| arp_reply(f, &mac));
        let dhcp = exchange(&node, &dhcp_discover(&mac), |f| dhcp_offer(f, &mac));
        let taken = a_read_takes_the_place_of_an_abandoned_one(&node);
        match (arp, dhcp, taken) {
            (true, true, true) => {
                line.s(b", 10.0.2.2 answers its ARP, 10.0.2.15 is offered, a dead read is taken over ok").end()
            }
            _ => {
                line.s(b": arp ")
                    .u(arp as u64)
                    .s(b" dhcp ")
                    .u(dhcp as u64)
                    .s(b" take-over ")
                    .u(taken as u64)
                    .s(b" FAIL")
                    .end();
                ok = false;
            }
        }
    }
    ok
}

/// A buffer of [`BUF`] bytes to read into or write from.
fn buffer() -> Option<Handle<Memory, MapReadWrite>> {
    Handle::<Memory, MapReadWrite>::create(BUF).ok()
}

fn io(opcode: u32, buffer: &Handle<Memory, MapReadWrite>, length: usize) -> IoOp {
    IoOp { opcode, flags: 0, buffer: buffer.raw().0, buf_offset: 0, offset: 0, length: length as u64 }
}

/// Wait out `op` to [`WAIT_MS`]: its bytes, or `None`, the operation abandoned with its buffer.
fn finish(mut op: Op, buffer: Handle<Memory, MapReadWrite>) -> Option<(usize, Handle<Memory, MapReadWrite>)> {
    let signalled = {
        let mut set = WaitSet::<1>::new();
        set.add_op(&op).ok()?;
        set.wait(Deadline::at(clock_ns() + WAIT_MS * MS))
    };
    match signalled.map(|s| op.completion_in(&s)) {
        Ok(Some(Ok(done))) => Some((done.result as usize, buffer)),
        Ok(Some(Err(_))) => None,
        _ => {
            op.abandon(buffer);
            None
        }
    }
}

/// The bytes of `buffer`'s first `len`.
fn bytes(buffer: &Handle<Memory, MapReadWrite>, len: usize) -> Option<Vec<u8>> {
    let map = buffer.map(BUF).ok()?;
    let mut out = alloc::vec![0u8; len.min(BUF)];
    map.read_into(0, &mut out).ok()?;
    Some(out)
}

/// The node's MAC address, from the state record a query answers.
fn state(node: &Handle<Resource, ReadWrite>) -> Option<[u8; 6]> {
    let buf = buffer()?;
    let op = Op::submit(node.raw(), &io(IO_OPCODE_QUERY, &buf, NET_STATE_RECORD_LEN)).ok()?;
    let (n, buf) = finish(op, buf)?;
    let record = bytes(&buf, n)?;
    let head = (record.len() == NET_STATE_RECORD_LEN).then_some(&record[..NET_HEADER_LEN])?;
    let whole = u16::from_le_bytes([head[0], head[1]]) as usize == NET_STATE_LEN && head[2] as usize == NET_KIND_STATE;
    whole.then(|| record[NET_HEADER_LEN..NET_HEADER_LEN + 6].try_into().ok())?
}

/// Write `frame` to the node as one record, waited out.
fn send(node: &Handle<Resource, ReadWrite>, frame: &[u8]) -> bool {
    let Some(buf) = buffer() else { return false };
    let mut record = Vec::with_capacity(NET_HEADER_LEN + frame.len());
    record.extend_from_slice(&(frame.len() as u16).to_le_bytes());
    record.extend_from_slice(&[NET_KIND_FRAME as u8, 0]);
    record.extend_from_slice(frame);
    if !buf.map(BUF).is_ok_and(|mut map| map.write_from(0, &record).is_ok()) {
        return false;
    }
    let Ok(op) = Op::submit(node.raw(), &io(IO_OPCODE_WRITE, &buf, record.len())) else { return false };
    finish(op, buf).is_some_and(|(n, _)| n == record.len())
}

/// **`frame` sent with a read parked first on an empty ring, then frames read until one is
/// `wanted`**: the parked read is served by the device's interrupt, as a read finding frames
/// waiting is served in its own call.
fn exchange(node: &Handle<Resource, ReadWrite>, frame: &[u8], wanted: impl Fn(&[u8]) -> bool) -> bool {
    let Some((op, buf)) = park(node) else { return false };
    if !send(node, frame) {
        op.abandon(buf);
        return false;
    }
    let Some((n, buf)) = finish(op, buf) else { return false };
    if holds(&buf, n, &wanted) {
        return true;
    }
    let by = clock_ns() + WAIT_MS * MS;
    while clock_ns() < by {
        let Some(buf) = buffer() else { return false };
        let Ok(op) = Op::submit(node.raw(), &io(IO_OPCODE_READ, &buf, BUF)) else { return false };
        let Some((n, buf)) = finish(op, buf) else { return false };
        if holds(&buf, n, &wanted) {
            return true;
        }
    }
    false
}

/// Whether the `n` bytes of records in `buf` hold a frame that is `wanted`.
fn holds(buf: &Handle<Memory, MapReadWrite>, n: usize, wanted: &impl Fn(&[u8]) -> bool) -> bool {
    let Some(read) = bytes(buf, n) else { return false };
    let mut at = 0;
    while at + NET_HEADER_LEN <= read.len() {
        let len = u16::from_le_bytes([read[at], read[at + 1]]) as usize;
        let payload = read.get(at + NET_HEADER_LEN..at + NET_HEADER_LEN + len).unwrap_or(&[]);
        if read[at + 2] as usize == NET_KIND_FRAME && wanted(payload) {
            return true;
        }
        at += NET_HEADER_LEN + len;
    }
    false
}

/// **A read parked on an empty ring**: reads are submitted until one waits, as frames may still
/// be there.
fn park(node: &Handle<Resource, ReadWrite>) -> Option<(Op, Handle<Memory, MapReadWrite>)> {
    (0..16).find_map(|_| {
        let buf = buffer()?;
        let mut op = Op::submit(node.raw(), &io(IO_OPCODE_READ, &buf, BUF)).ok()?;
        let signalled = {
            let mut set = WaitSet::<1>::new();
            set.add_op(&op).ok()?;
            set.wait(Deadline::at(clock_ns() + 50 * MS)).ok()?
        };
        match op.completion_in(&signalled) {
            Some(_) => None,
            None => Some((op, buf)),
        }
    })
}

/// **A read parked beside a live one is refused; beside one whose reader let it go, it takes its
/// place.**
fn a_read_takes_the_place_of_an_abandoned_one(node: &Handle<Resource, ReadWrite>) -> bool {
    let read = |buf: &Handle<Memory, MapReadWrite>| Op::submit(node.raw(), &io(IO_OPCODE_READ, buf, BUF));
    let Some((first, first_buf)) = park(node) else { return false };
    let Some(beside) = buffer() else { return false };
    let refused = matches!(read(&beside), Err(e) if e.code() == KError::WouldBlock);
    first.abandon(first_buf);
    let next = read(&beside);
    let taken = next.is_ok();
    if let Ok(op) = next {
        op.abandon(beside);
    }
    refused && taken
}

fn hex_mac(mac: &[u8; 6]) -> Vec<u8> {
    let digit = |n: u8| b"0123456789abcdef"[n as usize];
    let mut out = Vec::with_capacity(17);
    for (i, b) in mac.iter().enumerate() {
        if i > 0 {
            out.push(b':');
        }
        out.extend_from_slice(&[digit(b >> 4), digit(b & 15)]);
    }
    out
}

/// An ARP request from 10.0.2.15 for the gateway, 10.0.2.2.
fn arp_request(mac: &[u8; 6]) -> Vec<u8> {
    let mut f = Vec::with_capacity(42);
    f.extend_from_slice(&[0xff; 6]);
    f.extend_from_slice(mac);
    f.extend_from_slice(&[0x08, 0x06, 0, 1, 0x08, 0, 6, 4, 0, 1]);
    f.extend_from_slice(mac);
    f.extend_from_slice(&OFFERED);
    f.extend_from_slice(&[0; 6]);
    f.extend_from_slice(&GATEWAY);
    f
}

/// The gateway's ARP reply to `mac`.
fn arp_reply(f: &[u8], mac: &[u8; 6]) -> bool {
    f.len() >= 42 && f[12..14] == [0x08, 0x06] && f[20..22] == [0, 2] && f[28..32] == GATEWAY && f[32..38] == *mac
}

const XID: [u8; 4] = *b"NXA2";

/// A DHCP discover from `mac`, broadcast, asking for the answer broadcast too.
fn dhcp_discover(mac: &[u8; 6]) -> Vec<u8> {
    let mut bootp = alloc::vec![0u8; 236];
    bootp[..4].copy_from_slice(&[1, 1, 6, 0]);
    bootp[4..8].copy_from_slice(&XID);
    bootp[10] = 0x80;
    bootp[28..34].copy_from_slice(mac);
    bootp.extend_from_slice(&[99, 130, 83, 99, 53, 1, 1, 255]);
    let udp_len = 8 + bootp.len();
    let ip_len = 20 + udp_len;
    let mut f = Vec::with_capacity(14 + ip_len);
    f.extend_from_slice(&[0xff; 6]);
    f.extend_from_slice(mac);
    f.extend_from_slice(&[0x08, 0x00]);
    let mut ip = [0x45, 0, 0, 0, 0, 0, 0, 0, 64, 17, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255];
    ip[2..4].copy_from_slice(&(ip_len as u16).to_be_bytes());
    let sum = ip.chunks(2).fold(0u32, |s, w| s + u32::from(u16::from_be_bytes([w[0], w[1]])));
    let folded = (sum & 0xffff) + (sum >> 16);
    ip[10..12].copy_from_slice(&(!(folded as u16)).to_be_bytes());
    f.extend_from_slice(&ip);
    f.extend_from_slice(&[0, 68, 0, 67]);
    f.extend_from_slice(&(udp_len as u16).to_be_bytes());
    f.extend_from_slice(&[0, 0]);
    f.extend_from_slice(&bootp);
    f
}

/// A DHCP offer of 10.0.2.15 to `mac`, answering [`XID`].
fn dhcp_offer(f: &[u8], mac: &[u8; 6]) -> bool {
    let ip = 14;
    if f.len() < ip + 20 || f[12..14] != [0x08, 0x00] || f[ip + 9] != 17 {
        return false;
    }
    let bootp = ip + usize::from(f[ip] & 15) * 4 + 8;
    let Some(b) = f.get(bootp..bootp + 240) else { return false };
    let offered = b[0] == 2 && b[4..8] == XID && b[16..20] == OFFERED && b[28..34] == *mac;
    let mut at = bootp + 240;
    while let (true, Some(&code)) = (offered, f.get(at)) {
        match code {
            0 => at += 1,
            255 => return false,
            53 => return f.get(at + 2) == Some(&2),
            _ => at += 2 + usize::from(*f.get(at + 1).unwrap_or(&255)),
        }
    }
    false
}
