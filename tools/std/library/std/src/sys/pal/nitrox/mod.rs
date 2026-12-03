//! Nitrox's platform layer: what `std` asks of the system, through `libkern` and `libos`.

#![forbid(unsafe_op_in_unsafe_fn)]

pub mod futex;

use crate::io;

// TODO(std-start): the program's start: its thread's TLS block, the setup message, and `main`.
// SAFETY: must be called only once during runtime initialization.
pub unsafe fn init(_argc: isize, _argv: *const *const u8, _sigpipe: u8) {}

// SAFETY: must be called only once during runtime cleanup.
pub unsafe fn cleanup() {}

pub fn unsupported<T>() -> io::Result<T> {
    Err(unsupported_err())
}

pub fn unsupported_err() -> io::Error {
    io::Error::UNSUPPORTED_PLATFORM
}

// TODO(std-start): a trap suspends a Nitrox thread for good, so the process would never end; an
// abort is to end it, read by its parent as crashed.
pub fn abort_internal() -> ! {
    core::intrinsics::abort();
}
