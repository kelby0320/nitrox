//! Nitrox's platform layer: what `std` asks of the system, through `libkern` and `libos`.

#![forbid(unsafe_op_in_unsafe_fn)]

pub mod children;
pub mod futex;
pub mod names;
pub mod start;

use crate::io;

// SAFETY: must be called only once during runtime initialization. `start` has done all of it.
pub unsafe fn init(_argc: isize, _argv: *const *const u8, _sigpipe: u8) {}

// SAFETY: must be called only once during runtime cleanup.
pub unsafe fn cleanup() {}

pub fn unsupported<T>() -> io::Result<T> {
    Err(unsupported_err())
}

pub fn unsupported_err() -> io::Error {
    io::Error::UNSUPPORTED_PLATFORM
}

/// An abort ends the process, read by its parent as crashed: a trap would suspend the thread for
/// good, and the process would never end. Its children are asked to stop, as they are when it
/// faults.
pub fn abort_internal() -> ! {
    children::stop_all(false);
    libos::crash(libkern::abi::CRASH_ABORTED)
}
