use super::*;
use crate::libkern::lockrank::LockRank;
use crate::libkern::net::{NET_FRAME_MAX, NET_FRAME_MIN, NET_HEADER_LEN, NET_KIND_FRAME, NET_KIND_STATE};
use crate::mm::PAGE_SIZE;
use crate::mm::test_support::init_global_heap;
use crate::sched::{pending_op_completion, pending_op_is_signaled};
use std::collections::VecDeque;
use std::vec::Vec;

#[derive(Default)]
struct FakeRx(VecDeque<Result<Vec<u8>, ()>>);

impl Rx for FakeRx {
    fn waiting(&self) -> bool {
        !self.0.is_empty()
    }
    fn next_len(&mut self) -> Option<usize> {
        while let Some(Err(())) = self.0.front() {
            self.0.pop_front();
        }
        self.0.front().map(|f| f.as_ref().map_or(0, Vec::len))
    }
    fn take(&mut self, out: &mut [u8]) {
        let frame = self.0.pop_front().unwrap().unwrap();
        out.copy_from_slice(&frame);
    }
}

#[derive(Default)]
struct FakeTx {
    room: usize,
    sent: Vec<Vec<u8>>,
}

impl Tx for FakeTx {
    fn reclaim(&mut self) {}
    fn place(&mut self, frame: &[u8]) -> bool {
        if self.room == 0 {
            return false;
        }
        self.room -= 1;
        self.sent.push(frame.to_vec());
        true
    }
}

const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];

fn nic(room: usize) -> IrqSpinLock<Nic<FakeRx, FakeTx>> {
    init_global_heap();
    let tx = FakeTx { room, sent: Vec::new() };
    IrqSpinLock::new(LockRank::Leaf, Nic::new(FakeRx::default(), tx, State::new(MAC, true, true, 1000)))
}

fn po() -> Ref<PendingOperation> {
    Ref::new(PendingOperation::try_new().unwrap())
}

fn buffer() -> Ref<MemoryObject> {
    Ref::new(MemoryObject::try_new(16 * PAGE_SIZE).unwrap())
}

fn frame(n: usize, fill: u8) -> Vec<u8> {
    std::vec![fill; n]
}

fn records(bytes: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let len = u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize;
        assert_eq!(bytes[at + 3], 0, "flags kept zero");
        out.push((bytes[at + 2] as usize, bytes[at + NET_HEADER_LEN..at + NET_HEADER_LEN + len].to_vec()));
        at += NET_HEADER_LEN + len;
    }
    out
}

fn delivered(buf: &MemoryObject, po: &PendingOperation) -> Vec<(usize, Vec<u8>)> {
    let (status, n) = pending_op_completion(po);
    assert_eq!(status, 0, "completed");
    let mut bytes = std::vec![0u8; n as usize];
    buf.copy_out(0, &mut bytes);
    records(&bytes)
}

fn to_write(frames: &[Vec<u8>]) -> Vec<u8> {
    frames.iter().flat_map(|f| stream::header(f.len(), NET_KIND_FRAME).into_iter().chain(f.iter().copied())).collect()
}

fn filled(bytes: &[u8]) -> Ref<MemoryObject> {
    Ref::new(MemoryObject::try_new_filled(bytes).unwrap())
}

#[test]
fn the_state_record_is_its_header_then_twelve_bytes() {
    let mut s = State::new(MAC, true, true, 1000);
    s.changes = 0x0102;
    let r = s.record();
    assert_eq!(&r[..4], &[12, 0, NET_KIND_STATE as u8, 0]);
    assert_eq!(&r[4..10], &MAC);
    assert_eq!(&r[10..], &[1, 1, 0xe8, 0x03, 0x02, 0x01], "link, duplex, 1000 and the changes, little-endian");
}

#[test]
fn a_read_shorter_than_the_longest_record_is_refused() {
    assert_eq!(read_len(1521), Err(KError::InvalidArgument));
    assert_eq!(read_len(1522), Ok(1522));
    assert_eq!(read_len(u64::MAX), Ok(64 * 1024));
    let nic = nic(0);
    assert_eq!(read(&nic, &buffer(), &po(), 0, 1521), Err(KError::InvalidArgument), "through the node");
}

#[test]
fn a_read_takes_the_state_then_whole_frames() {
    let nic = nic(0);
    nic.lock().reader.ring.rx().0.extend([Ok(frame(1000, 1)), Ok(frame(600, 2))]);
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 1600), Ok(()));
    let got = delivered(&buf, &op);
    assert_eq!(got.len(), 2, "the state and the first frame: the second does not fit");
    assert_eq!(got[0].0, NET_KIND_STATE);
    assert_eq!((got[1].0, got[1].1.len()), (NET_KIND_FRAME, 1000));
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 1600), Ok(()));
    assert_eq!(delivered(&buf, &op), std::vec![(NET_KIND_FRAME, frame(600, 2))], "the second, no state owed");
}

#[test]
fn link_changes_coalesce_into_the_latest_state_and_count() {
    let nic = nic(0);
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()), "the state at bring-up");
    link(&nic, false, false, 0);
    link(&nic, true, true, 100);
    link(&nic, true, true, 100);
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()));
    let got = delivered(&buf, &op);
    assert_eq!(got.len(), 1, "one record for the bounce");
    let state = &got[0].1;
    assert_eq!((state[6], state[7], u16::from_le_bytes([state[8], state[9]])), (1, 1, 100), "the latest");
    assert_eq!(u16::from_le_bytes([state[10], state[11]]), 2, "two changes; the third was none");
}

#[test]
fn the_dpc_serves_a_parked_read_and_passes_over_bad_frames() {
    let nic = nic(0);
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()));
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()), "parked: nothing waits");
    nic.lock().reader.ring.rx().0.push_back(Err(()));
    on_rx(&nic);
    assert!(!pending_op_is_signaled(&op), "a bad frame alone gives the read nothing");
    assert!(nic.lock().reader.has_parked(), "and it waits as it did");
    nic.lock().reader.ring.rx().0.extend([Err(()), Ok(frame(NET_FRAME_MIN, 7))]);
    on_rx(&nic);
    assert_eq!(delivered(&buf, &op), std::vec![(NET_KIND_FRAME, frame(NET_FRAME_MIN, 7))]);
    reclaim(&nic);
}

#[test]
fn a_read_takes_the_place_of_an_abandoned_one() {
    let nic = nic(0);
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()));
    let gone = po();
    assert_eq!(read(&nic, &buf, &gone, 0, 2048), Ok(()), "parked");
    assert_eq!(read(&nic, &buf, &po(), 0, 2048), Err(KError::WouldBlock), "beside a read its reader holds");
    drop(gone);
    nic.lock().reader.ring.rx().0.push_back(Ok(frame(60, 3)));
    on_rx(&nic);
    assert!(nic.lock().reader.ring.rx().waiting(), "the dead read is given nothing");
    let (buf, next) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &next, 0, 2048), Ok(()));
    assert_eq!(delivered(&buf, &next), std::vec![(NET_KIND_FRAME, frame(60, 3))], "the frame is the next reader's");
}

#[test]
fn a_write_is_read_once_and_checked() {
    let nic = nic(1);
    let bytes = to_write(&[frame(60, 1), frame(NET_FRAME_MAX, 2)]);
    let (buf, op) = (filled(&bytes), po());
    assert_eq!(write(&nic, &buf, &op, 0, bytes.len() as u64), Ok(()), "the first frame placed, the second parked");
    // The writer rewrites the second record while it waits: its length past a frame's, its bytes.
    let second = NET_HEADER_LEN + 60;
    buf.copy_in(second, &4000u16.to_le_bytes());
    buf.copy_in(second + NET_HEADER_LEN, &[9; 64]);
    nic.lock().tx.room = 8;
    on_tx(&nic);
    assert_eq!(pending_op_completion(&op), (0, bytes.len() as u64), "completed with all its bytes");
    assert_eq!(nic.lock().tx.sent, std::vec![frame(60, 1), frame(NET_FRAME_MAX, 2)], "as it was submitted");
    reclaim(&nic);

    let refused = |bytes: &[u8]| write(&nic, &filled(bytes), &po(), 0, bytes.len() as u64);
    let mut kind = to_write(&[frame(60, 1)]);
    kind[2] = NET_KIND_STATE as u8;
    let mut flags = to_write(&[frame(60, 1)]);
    flags[3] = 1;
    let whole = to_write(&[frame(60, 1)]);
    for (bad, what) in [
        (to_write(&[frame(NET_FRAME_MIN - 1, 1)]), "a frame too short"),
        (to_write(&[frame(NET_FRAME_MAX + 1, 1)]), "a frame too long"),
        (kind, "a record not a frame"),
        (flags, "a flag set"),
        (whole[..whole.len() - 1].to_vec(), "a record cut short"),
        ([whole.as_slice(), &[0, 0]].concat(), "a record's header cut short"),
    ] {
        assert_eq!(refused(&bad), Err(KError::InvalidArgument), "{what}");
    }
    assert_eq!(nic.lock().tx.sent.len(), 2, "nothing refused was sent");
}

#[test]
fn a_write_waits_for_room_and_an_abandoned_one_is_taken_over() {
    let nic = nic(1);
    let bytes = to_write(&[frame(60, 1), frame(60, 2), frame(60, 3)]);
    let (buf, op) = (filled(&bytes), po());
    assert_eq!(write(&nic, &buf, &op, 0, bytes.len() as u64), Ok(()));
    assert!(!pending_op_is_signaled(&op), "one frame placed, two wait");
    assert_eq!(write(&nic, &buf, &po(), 0, bytes.len() as u64), Err(KError::WouldBlock));
    nic.lock().tx.room = 1;
    on_tx(&nic);
    assert!(!pending_op_is_signaled(&op), "one more placed");
    nic.lock().tx.room = 4;
    on_tx(&nic);
    assert_eq!(pending_op_completion(&op), (0, bytes.len() as u64), "all three placed");
    reclaim(&nic);

    nic.lock().tx.room = 0;
    let gone = po();
    assert_eq!(write(&nic, &buf, &gone, 0, bytes.len() as u64), Ok(()), "parked");
    drop(gone);
    nic.lock().tx.room = 4;
    on_tx(&nic);
    assert_eq!(nic.lock().tx.sent.len(), 3, "the DPC passes over a write no one can collect");
    let next = po();
    assert_eq!(write(&nic, &buf, &next, 0, bytes.len() as u64), Ok(()), "and the next takes its place");
    assert_eq!(pending_op_completion(&next), (0, bytes.len() as u64));
}

#[test]
fn a_query_answers_the_state_now() {
    let nic = nic(0);
    let buf = buffer();
    assert_eq!(query(&nic, &buf, 0, 15), Err(KError::InvalidArgument));
    link(&nic, false, true, 0);
    assert_eq!(query(&nic, &buf, 0, 16), Ok(16));
    let mut bytes = [0u8; 16];
    buf.copy_out(0, &mut bytes);
    let got = records(&bytes);
    assert_eq!(got[0].0, NET_KIND_STATE);
    assert_eq!((&got[0].1[..6], got[0].1[6], u16::from_le_bytes([got[0].1[10], got[0].1[11]])), (&MAC[..], 0, 1));
}
