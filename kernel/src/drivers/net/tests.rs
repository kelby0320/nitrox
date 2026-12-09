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
        out.copy_from_slice(&frame[..out.len()]);
    }
}

/// A frame placed holds a descriptor until the device has sent it (`done`) and `reclaim` runs.
#[derive(Default)]
struct FakeTx {
    free: usize,
    done: usize,
    in_flight: VecDeque<Vec<u8>>,
    sent: Vec<Vec<u8>>,
}

impl Tx for FakeTx {
    fn reclaim(&mut self) {
        while self.done > 0
            && let Some(frame) = self.in_flight.pop_front()
        {
            self.done -= 1;
            self.free += 1;
            self.sent.push(frame);
        }
    }
    fn place(&mut self, frame: &[u8]) -> bool {
        if self.free == 0 {
            return false;
        }
        self.free -= 1;
        self.in_flight.push_back(frame.to_vec());
        true
    }
}

impl FakeTx {
    fn placed(&self) -> Vec<Vec<u8>> {
        self.sent.iter().chain(&self.in_flight).cloned().collect()
    }
}

const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];

fn nic(free: usize) -> IrqSpinLock<Nic<FakeRx, FakeTx>> {
    init_global_heap();
    let tx = FakeTx { free, ..FakeTx::default() };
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

/// **The link is read under the lock**, so of two DPC instances the later read is applied last.
#[test]
fn the_link_is_read_under_the_lock() {
    let nic = nic(0);
    link(&nic, || {
        assert!(nic.try_lock().is_none(), "read with the lock held");
        (false, false, 0)
    });
    assert!(!nic.lock().reader.ring.state().link_up, "and applied");
}

#[test]
fn link_changes_coalesce_into_the_latest_state_and_count() {
    let nic = nic(0);
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()), "the state at bring-up");
    link(&nic, || (false, false, 0));
    link(&nic, || (true, true, 100));
    link(&nic, || (true, true, 100));
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()));
    let got = delivered(&buf, &op);
    assert_eq!(got.len(), 1, "one record for the bounce");
    let state = &got[0].1;
    assert_eq!((state[6], state[7], u16::from_le_bytes([state[8], state[9]])), (1, 1, 100), "the latest");
    assert_eq!(u16::from_le_bytes([state[10], state[11]]), 2, "two changes; the third was none");
}

fn quiet_nic(free: usize) -> IrqSpinLock<Nic<FakeRx, FakeTx>> {
    let nic = nic(free);
    assert_eq!(read(&nic, &buffer(), &po(), 0, 2048), Ok(()));
    nic
}

#[test]
fn a_read_given_only_bad_frames_stays_parked_and_a_link_change_serves_it() {
    let nic = quiet_nic(0);
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()), "parked");
    nic.lock().reader.ring.rx().0.push_back(Err(()));
    on_rx(&nic);
    assert!(!pending_op_is_signaled(&op), "a bad frame alone gives the read nothing");
    assert!(nic.lock().reader.read.parked().is_some(), "and it stays parked, never lent");
    link(&nic, || (false, false, 0));
    let got = delivered(&buf, &op);
    assert_eq!((got.len(), got[0].0, got[0].1[6]), (1, NET_KIND_STATE, 0), "the link down, at once");
    reclaim(&nic);
    assert!(nic.lock().reader.take_owed().is_none(), "the served read dropped by reclaim");
}

#[test]
fn a_parked_read_is_served_by_the_dpc_past_bad_frames() {
    let nic = quiet_nic(0);
    let (buf, op) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &op, 0, 2048), Ok(()));
    nic.lock().reader.ring.rx().0.extend([Err(()), Ok(frame(NET_FRAME_MIN, 7))]);
    on_rx(&nic);
    assert_eq!(delivered(&buf, &op), std::vec![(NET_KIND_FRAME, frame(NET_FRAME_MIN, 7))]);
}

#[test]
fn a_read_takes_the_place_of_an_abandoned_one() {
    let nic = quiet_nic(0);
    let gone = po();
    assert_eq!(read(&nic, &buffer(), &gone, 0, 2048), Ok(()), "parked");
    assert_eq!(read(&nic, &buffer(), &po(), 0, 2048), Err(KError::WouldBlock), "beside a read its reader holds");
    drop(gone);
    let (buf, next) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &next, 0, 2048), Ok(()), "parked in the dead read's place");
    nic.lock().reader.ring.rx().0.push_back(Ok(frame(60, 3)));
    on_rx(&nic);
    assert_eq!(delivered(&buf, &next), std::vec![(NET_KIND_FRAME, frame(60, 3))]);
}

#[test]
fn the_dpc_gives_an_abandoned_read_nothing() {
    let nic = quiet_nic(0);
    let gone = po();
    assert_eq!(read(&nic, &buffer(), &gone, 0, 2048), Ok(()));
    drop(gone);
    nic.lock().reader.ring.rx().0.push_back(Ok(frame(60, 3)));
    on_rx(&nic);
    assert!(nic.lock().reader.ring.rx().waiting(), "the frame kept");
    let (buf, next) = (buffer(), po());
    assert_eq!(read(&nic, &buf, &next, 0, 2048), Ok(()));
    assert_eq!(delivered(&buf, &next), std::vec![(NET_KIND_FRAME, frame(60, 3))], "for the next reader");
}

#[test]
fn a_net_read_through_the_driver_waits_out_the_delivery_before_it() {
    reader::test_support::a_read_waits_out_the_delivery_before_it(
        quiet_nic(0),
        |nic, buf, po| read(nic, buf, po, 0, 2048),
        |nic| {
            nic.lock().reader.ring.rx().0.push_back(Ok(frame(60, 1)));
            let drained = nic.lock().reader.drain_parked(|ring, read| {
                let (b, o, m) = read.target();
                ring.drain_to(b, o, m)
            });
            drained.unwrap().0
        },
        |nic, first| nic.lock().reader.owe(first),
        |nic| nic.lock().reader.has_parked(),
    );
}

#[test]
fn a_record_fits_exactly_or_waits_for_the_next_read() {
    init_global_heap();
    let mut s = Stream::new(FakeRx::default(), State::new(MAC, true, true, 1000));
    let mut out = std::vec![0u8; 2048];
    assert_eq!(s.drain_into(&mut out, 0), 16, "the state owed");
    s.rx().0.push_back(Ok(frame(100, 1)));
    assert_eq!(s.drain_into(&mut out[..NET_HEADER_LEN + 99], 0), 0, "a header's width short: it waits");
    assert_eq!(s.drain_into(&mut out[..NET_HEADER_LEN + 100], 0), NET_HEADER_LEN + 100, "exactly");
    s.rx().0.push_back(Ok(frame(2000, 2)));
    assert_eq!(s.drain_into(&mut out, 0), NET_HEADER_LEN + NET_FRAME_MAX, "a frame too long is cut to a frame");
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
    nic.lock().tx.done = 1;
    on_tx(&nic);
    assert_eq!(pending_op_completion(&op), (0, bytes.len() as u64), "completed with all its bytes");
    assert_eq!(nic.lock().tx.placed(), std::vec![frame(60, 1), frame(NET_FRAME_MAX, 2)], "as it was submitted");
    reclaim(&nic);
    assert!(nic.lock().writes.take_owed().is_none(), "the finished write dropped by reclaim");

    nic.lock().tx.free = 8;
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
    assert_eq!(nic.lock().tx.placed().len(), 2, "nothing refused was placed");
}

#[test]
fn a_write_is_staged_only_within_its_bounds() {
    init_global_heap();
    // 43 records of 1,518 bytes and one more: 65,536 bytes in all, or 4 past it.
    let of = |last: usize| to_write(&[std::vec![frame(1514, 1); 43], std::vec![frame(last, 2)]].concat());
    let (most, past) = (of(258), of(262));
    assert_eq!((most.len(), past.len()), (64 * 1024, 64 * 1024 + 4));
    let stage = |bytes: &[u8], off, len| StagedWrite::stage(&filled(bytes), off, len, &po()).map(|_| ());
    assert_eq!(stage(&most, 0, most.len() as u64), Ok(()), "the most a write moves");
    assert_eq!(stage(&past, 0, past.len() as u64), Err(KError::InvalidArgument), "past it");
    assert_eq!(stage(&most, 0, 0), Err(KError::InvalidArgument), "nothing to send");
    // A whole record's header at the page's end, its frame running off it: the zeros past the end
    // would read as the rest of a frame.
    let buf = Ref::new(MemoryObject::try_new(PAGE_SIZE).unwrap());
    let one = to_write(&[frame(60, 1)]);
    buf.copy_in(PAGE_SIZE - 30, &one[..30]);
    let short = StagedWrite::stage(&buf, (PAGE_SIZE - 30) as u64, one.len() as u64, &po()).map(|_| ());
    assert_eq!(short, Err(KError::InvalidArgument), "a buffer short of it");
}

#[test]
fn a_write_waits_for_room_and_an_abandoned_one_is_taken_over() {
    let nic = nic(1);
    let bytes = to_write(&[frame(60, 1), frame(60, 2), frame(60, 3)]);
    let (buf, op) = (filled(&bytes), po());
    assert_eq!(write(&nic, &buf, &op, 0, bytes.len() as u64), Ok(()));
    assert!(!pending_op_is_signaled(&op), "one frame placed, two wait");
    assert_eq!(write(&nic, &buf, &po(), 0, bytes.len() as u64), Err(KError::WouldBlock));
    for _ in 0..2 {
        nic.lock().tx.done = 1;
        on_tx(&nic);
    }
    assert_eq!(pending_op_completion(&op), (0, bytes.len() as u64), "placed as descriptors freed");
    reclaim(&nic);
    assert!(nic.lock().writes.take_owed().is_none(), "dropped by reclaim, or the next write waits for good");

    // The device has sent the last frame, its interrupt not yet served: a write reclaims first.
    nic.lock().tx.done = 1;
    let soon = po();
    assert_eq!(write(&nic, &filled(&to_write(&[frame(60, 4)])), &soon, 0, 64), Ok(()));
    assert!(pending_op_is_signaled(&soon), "placed at once, in the descriptor the device gave back");

    let gone = po();
    assert_eq!(write(&nic, &buf, &gone, 0, bytes.len() as u64), Ok(()), "parked: the ring is full");
    drop(gone);
    nic.lock().tx.done = 1;
    on_tx(&nic);
    assert_eq!(nic.lock().tx.placed().len(), 4, "the DPC places nothing of a write no one can collect");
    nic.lock().tx.free = 4;
    let next = po();
    assert_eq!(write(&nic, &buf, &next, 0, bytes.len() as u64), Ok(()), "the next takes its place");
    assert_eq!(pending_op_completion(&next), (0, bytes.len() as u64));
}

#[test]
fn a_query_answers_the_state_now() {
    let nic = nic(0);
    let buf = buffer();
    assert_eq!(query(&nic, &buf, 0, 15), Err(KError::InvalidArgument));
    link(&nic, || (false, true, 0));
    assert_eq!(query(&nic, &buf, 0, 16), Ok(16));
    let mut bytes = [0u8; 16];
    buf.copy_out(0, &mut bytes);
    let got = records(&bytes);
    assert_eq!(got[0].0, NET_KIND_STATE);
    assert_eq!((&got[0].1[..6], got[0].1[6], u16::from_le_bytes([got[0].1[10], got[0].1[11]])), (&MAC[..], 0, 1));
}
