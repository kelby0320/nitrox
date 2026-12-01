//! A wait on a word, and a wake, by an address that is not a word's.

use libkern::{SYS_WAIT, SYS_WAKE, syscall2, syscall6};

/// Wait on `handles`, each with 24 bytes of `results`, and the word at `at`: what the kernel answers.
pub(crate) fn wait_raw(handles: &[u64], results: &mut [u8], deadline: u64, at: u64, expected: u64) -> i64 {
    let count = handles.len().min(results.len() / 24) as u64;
    // SAFETY: `count` handles are read and as many results fit; `at` is only read, and checked.
    unsafe { syscall6(SYS_WAIT, handles.as_ptr() as u64, count, results.as_mut_ptr() as u64, deadline, at, expected) }
}

/// Wake up to `count` waiting on the word at `at`: what the kernel answers.
pub(crate) fn wake_raw(at: u64, count: u64) -> i64 {
    // SAFETY: the kernel reads nothing at `at`.
    unsafe { syscall2(SYS_WAKE, at, count) }
}
