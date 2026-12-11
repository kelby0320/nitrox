//! A socket against a server played on the other end of a mock channel.

use super::*;
use libos::mock;
use librsproto::error::error_body;
use librsproto::{RS_FLAG_ERROR, RS_FLAG_REPLY};
use std::vec;

/// The requests waiting at the server's end: `(op, request_id, body)`.
fn requests(ours: &Handle<Channel, Only>) -> Vec<(u16, u64, Vec<u8>)> {
    let mut got = Vec::new();
    let mut msg = Msg::new();
    while ours.recv(&mut msg).is_ok() {
        let m = decode(msg.payload()).unwrap();
        got.push((m.op, m.request_id, m.body.to_vec()));
    }
    got
}

fn reply(ours: &Handle<Channel, Only>, op: u16, id: u64, flags: u32, body: &[u8]) {
    let mut msg = Msg::new();
    let n = encode(msg.payload_mut(), op, id, RS_FLAG_REPLY | flags, body, 0).unwrap();
    msg.set_len(n).unwrap();
    ours.send(&msg, &mut Carried::new()).unwrap();
}

fn socket() -> (Socket, Handle<Channel, Only>) {
    mock::reset();
    let (client, ours) = Handle::pair(8).unwrap();
    (Socket::from_channel(client), ours)
}

fn soon() -> Deadline {
    Deadline::after(1_000_000).unwrap()
}

#[test]
fn a_read_cut_short_is_waited_for_again_and_not_asked_anew() {
    let (mut s, ours) = socket();
    let mut buf = [0u8; 8];
    assert_eq!(s.read(&mut buf, soon()), Err(Error::kernel(KError::TimedOut)));
    let asked = requests(&ours);
    assert_eq!(asked.len(), 1);
    let (op, id, _) = asked[0];
    assert_eq!(op, OP_NET_READ);
    assert_eq!(s.read(&mut buf, soon()), Err(Error::kernel(KError::TimedOut)));
    assert!(requests(&ours).is_empty(), "the held read waited for, not a second asked");
    reply(&ours, OP_NET_READ, id, 0, b"late but whole");
    assert_eq!(s.read(&mut buf, soon()), Ok(8));
    assert_eq!(&buf, b"late but");
    assert_eq!(s.read(&mut buf, soon()), Ok(6), "the rest of that reply, kept");
    assert_eq!(&buf[..6], b" whole");
    assert!(requests(&ours).is_empty());
}

#[test]
fn a_held_reads_reply_that_comes_during_a_write_is_kept_for_the_next_read() {
    let (mut s, ours) = socket();
    let mut buf = [0u8; 8];
    assert!(s.read(&mut buf, soon()).is_err());
    let read_id = requests(&ours)[0].1;
    reply(&ours, OP_NET_READ, read_id, 0, b"abc");
    let mut count = [0u8; 4];
    build_count(&mut count, 2).unwrap();
    reply(&ours, OP_NET_WRITE, read_id + 1, 0, &count);
    assert_eq!(s.write(b"hi"), Ok(2));
    assert_eq!(s.read(&mut buf, soon()), Ok(3));
    assert_eq!(&buf[..3], b"abc");
    let asked: Vec<u16> = requests(&ours).iter().map(|r| r.0).collect();
    assert_eq!(asked, vec![OP_NET_WRITE], "no second read asked");
}

#[test]
fn a_refusal_carries_its_server_code() {
    let (mut s, ours) = socket();
    let mut body = [0u8; 16];
    let n = error_body(&mut body, KError::PeerClosed.as_i32(), NET_ERR_RESET, b"").unwrap();
    reply(&ours, OP_NET_WRITE, 1, RS_FLAG_ERROR, &body[..n]);
    let e = s.write(b"x").unwrap_err();
    assert_eq!(e, Error { kerror: KError::PeerClosed, code: NET_ERR_RESET });
    assert_eq!(e.words(), "connection reset");
}

#[test]
fn a_closed_server_end_is_peer_closed() {
    let (mut s, ours) = socket();
    drop(ours);
    assert_eq!(s.read(&mut [0u8; 4], soon()), Err(Error::kernel(KError::PeerClosed)));
}

#[test]
fn a_name_past_what_the_kernel_passes_is_refused_too_large_here() {
    let a = |n: usize| "a".repeat(n);
    assert!(name_suffix(&a(248), None).is_ok(), "dns/ and .tsm about 248: 256");
    assert_eq!(name_suffix(&a(249), None), Err(Error::kernel(KError::TooLarge)));
    let far = NetEndpoint { addr: [255; 4], port: 65_535 };
    assert!(name_suffix(&a(222), Some(far)).is_ok());
    assert_eq!(name_suffix(&a(223), Some(far)).map(|_| ()), Err(Error::kernel(KError::TooLarge)));
    assert_eq!(Error::kernel(KError::TooLarge).words(), "too long");
}
