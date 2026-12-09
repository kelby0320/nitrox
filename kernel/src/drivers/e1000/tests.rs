use super::ring::*;
use super::*;
use crate::drivers::net::{Rx, Tx};
use crate::mm::test_support::init_global_heap;

/// A register file over plain memory, as large as the rings' registers reach.
fn regs() -> Mmio<'static> {
    Mmio::over(std::boxed::Box::leak(std::vec![0u32; 0x4000 / 4].into_boxed_slice()))
}

/// The device writing a frame of `len` bytes into the receive ring's descriptor `i`.
fn arrive(ring: &RxRing, i: usize, len: u16, status: u8, errors: u8, fill: u8) {
    let (descs, bufs) = ring.memory();
    bufs.copy_in(i * BUF_LEN, &std::vec![fill; len as usize]);
    descs.write::<u16>(i * 16 + 8, len);
    descs.write::<u8>(i * 16 + 13, errors);
    descs.write::<u8>(i * 16 + 12, status);
}

#[test]
fn a_mac_address_is_read_from_ral0_and_rah0_only_when_valid() {
    assert_eq!(mac(0x1200_5452, 0x8000_5634), Some([0x52, 0x54, 0x00, 0x12, 0x34, 0x56]));
    assert_eq!(mac(0x1200_5452, 0x0000_5634), None, "no address valid");
}

#[test]
fn the_link_is_read_from_status() {
    assert_eq!(link(0b1000_0011), (true, true, 1000));
    assert_eq!(link(0b0100_0010), (true, false, 100));
    assert_eq!(link(0b0000_0011), (true, true, 10));
    assert_eq!(link(0b1000_0001), (false, true, 0), "a link down has no speed");
}

#[test]
fn a_receive_ring_is_given_to_the_device_but_one_descriptor() {
    init_global_heap();
    let regs = regs();
    let mem = Memory::alloc().unwrap();
    let ring = RxRing::program(regs, mem);
    let (descs, bufs) = ring.memory();
    assert_eq!(regs.read32(RDBAL) as u64 | (regs.read32(RDBAH) as u64) << 32, descs.phys().as_u64());
    assert_eq!(regs.read32(RDLEN) as usize, RING_LEN * 16);
    assert_eq!((regs.read32(RDH), regs.read32(RDT)), (0, RING_LEN as u32 - 1));
    for i in [0, 1, RING_LEN - 1] {
        assert_eq!(descs.read::<u64>(i * 16), bufs.phys().as_u64() + (i * BUF_LEN) as u64);
    }
    assert!(!ring.waiting(), "nothing written yet");
}

#[test]
fn a_received_frame_is_taken_and_its_descriptor_given_back() {
    init_global_heap();
    let regs = regs();
    let mem = Memory::alloc().unwrap();
    let mut ring = RxRing::program(regs, mem);
    arrive(&ring, 0, 60, 0b11, 0, 7);
    assert!(ring.waiting());
    assert_eq!(ring.next_len(), Some(60));
    let mut out = [0u8; 60];
    ring.take(&mut out);
    assert_eq!(out, [7; 60]);
    assert_eq!(ring.memory().0.read::<u8>(12), 0, "its status cleared");
    assert_eq!(regs.read32(RDT), 0, "and the device may fill it again");
    assert!(!ring.waiting(), "the next is not yet written");
}

#[test]
fn a_bad_frame_is_given_back_unread() {
    init_global_heap();
    let regs = regs();
    let mem = Memory::alloc().unwrap();
    let mut ring = RxRing::program(regs, mem);
    arrive(&ring, 0, 60, 0b11, 1, 1);
    arrive(&ring, 1, 60, 0b01, 0, 2);
    arrive(&ring, 2, 1519, 0b11, 0, 3);
    arrive(&ring, 3, 13, 0b11, 0, 4);
    arrive(&ring, 4, 14, 0b11, 0, 5);
    assert_eq!(ring.next_len(), Some(14), "an error, a frame in pieces, one too long and one too short passed");
    assert_eq!(regs.read32(RDT), 3, "each given back");
    let mut out = [0u8; 14];
    ring.take(&mut out);
    assert_eq!(out, [5; 14]);
}

#[test]
fn a_receive_ring_wraps() {
    init_global_heap();
    let regs = regs();
    let mem = Memory::alloc().unwrap();
    let mut ring = RxRing::program(regs, mem);
    let mut out = [0u8; 20];
    for n in 0..RING_LEN + 3 {
        arrive(&ring, n % RING_LEN, 20, 0b11, 0, n as u8);
        assert_eq!(ring.next_len(), Some(20));
        ring.take(&mut out);
        assert_eq!(out[0], n as u8);
        assert_eq!(regs.read32(RDT) as usize, n % RING_LEN);
    }
}

#[test]
fn a_transmit_ring_takes_all_but_one_and_gives_back_what_was_sent() {
    init_global_heap();
    let regs = regs();
    let mem = Memory::alloc().unwrap();
    let mut ring = TxRing::program(regs, mem);
    assert_eq!((regs.read32(TDH), regs.read32(TDT)), (0, 0));
    for n in 0..RING_LEN - 1 {
        assert!(ring.place(&[n as u8; 60]));
    }
    assert!(!ring.place(&[0; 60]), "one descriptor stays empty");
    assert_eq!(regs.read32(TDT) as usize, RING_LEN - 1);
    let (descs, bufs) = ring.memory();
    assert_eq!((descs.read::<u16>(8), descs.read::<u8>(11)), (60, 0b1011), "a frame, its FCS, a report");
    let mut sent = [0u8; 60];
    bufs.copy_out(5 * BUF_LEN, &mut sent);
    assert_eq!(sent, [5; 60]);
    // The device sends the first two; the third is not reported yet.
    descs.write::<u8>(12, 1);
    descs.write::<u8>(16 + 12, 1);
    ring.reclaim();
    assert!(ring.place(&[9; 60]) && ring.place(&[9; 60]), "two given back");
    assert!(!ring.place(&[9; 60]), "and no more");
    assert_eq!(regs.read32(TDT), 1, "the tail wrapped");
}
