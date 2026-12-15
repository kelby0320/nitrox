//! **A `std` program past the limits a spawn and a heap had**: an image past 4 MiB, segments past
//! 16 MiB, an allocation past 16 MiB that grows in place, and a zeroed one that costs what it
//! touches. Each check of contents is its own; its memory, from `/proc/self/status`, is said on its
//! last line for boot-probe to judge.

use std::hint::black_box;
use std::sync::atomic::{AtomicU8, Ordering};

/// The table's bytes, built by `build.rs`, in the image's read-only data.
static TABLE: [u8; 6 << 20] = *include_bytes!(concat!(env!("OUT_DIR"), "/table.bin"));

/// A 32 MiB `.bss`: zeros, so no file bytes, and lazy.
static BSS: [AtomicU8; 32 << 20] = [const { AtomicU8::new(0) }; 32 << 20];

const MIB: usize = 1 << 20;

fn word(i: usize) -> u64 {
    (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5_A5A5
}

/// A field of `/proc/self/status`, in bytes.
fn status(key: &str) -> usize {
    let text = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    let line = text.lines().find_map(|l| l.strip_prefix(key)).expect("its key");
    line.parse().expect("a number")
}

fn fail(why: &str) -> ! {
    println!("FAIL: {why}");
    std::process::exit(1)
}

fn main() {
    let start = status("resident=");

    let table = black_box(&TABLE);
    if !table.chunks_exact(8).enumerate().all(|(i, w)| u64::from_le_bytes(w.try_into().unwrap()) == word(i)) {
        fail("a word of the table is not where it belongs");
    }
    println!("a 6 MiB table in its image, every word where it belongs");

    let at = [0, BSS.len() / 2, BSS.len() - 1];
    if at.iter().any(|&i| black_box(&BSS)[i].load(Ordering::Relaxed) != 0) {
        fail("the .bss is not zero");
    }
    for (n, &i) in at.iter().enumerate() {
        BSS[i].store(n as u8 + 1, Ordering::Relaxed);
    }
    if at.iter().enumerate().any(|(n, &i)| BSS[i].load(Ordering::Relaxed) != n as u8 + 1) {
        fail("the .bss did not keep what was written");
    }
    println!("a 32 MiB .bss, zero where read and kept where written");

    let mut big = vec![0u8; 40 * MIB];
    for (i, b) in big.iter_mut().enumerate() {
        *b = (i / 4096) as u8;
    }
    if !big.iter().enumerate().all(|(i, &b)| b == (i / 4096) as u8) {
        fail("the 40 MiB vector did not keep its bytes");
    }
    let place = big.as_ptr();
    big.reserve_exact(20 * MIB);
    if big.as_ptr() != place {
        fail("the vector moved to grow by half");
    }
    println!("a 40 MiB vector, filled, read back, and grown by half in place");
    let held = status("resident=");
    drop(big);
    let fell = held.saturating_sub(status("resident="));

    let before = status("peak=");
    let zeroed = vec![0u8; 64 * MIB];
    if [0, zeroed.len() / 2, zeroed.len() - 1].iter().any(|&i| black_box(&zeroed)[i] != 0) {
        fail("the zeroed vector is not zero");
    }
    let rose = status("peak=") - before;
    drop(zeroed);
    println!("a 64 MiB zeroed vector, zero where read");
    println!(
        "resident {} MiB at start; fell {} MiB on the drop; the zeroed vector raised the peak {} KiB",
        start / MIB,
        fell / MIB,
        rose >> 10
    );
}
