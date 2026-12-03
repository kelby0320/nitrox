//! An OS error's code is a kernel error's, its negative wire value, as `libkern::KError` names it,
//! and its kind is the one libos gives it.

use crate::io::ErrorKind;

/// A Nitrox call returns its error, and leaves none behind.
pub fn errno() -> i32 {
    0
}

/// No signals: nothing interrupts a call.
pub fn is_interrupted(_code: i32) -> bool {
    false
}

pub fn decode_error_kind(code: i32) -> ErrorKind {
    match libos::Error::from_status(code).kind() {
        libos::ErrorKind::NotFound => ErrorKind::NotFound,
        libos::ErrorKind::PermissionDenied => ErrorKind::PermissionDenied,
        libos::ErrorKind::WouldBlock => ErrorKind::WouldBlock,
        libos::ErrorKind::TimedOut => ErrorKind::TimedOut,
        libos::ErrorKind::BrokenPipe => ErrorKind::BrokenPipe,
        libos::ErrorKind::AlreadyExists => ErrorKind::AlreadyExists,
        libos::ErrorKind::DirectoryNotEmpty => ErrorKind::DirectoryNotEmpty,
        libos::ErrorKind::InvalidInput => ErrorKind::InvalidInput,
        libos::ErrorKind::OutOfMemory => ErrorKind::OutOfMemory,
        libos::ErrorKind::Unsupported => ErrorKind::Unsupported,
        _ => ErrorKind::Uncategorized,
    }
}

pub fn error_string(code: i32) -> String {
    format!("{:?}", libkern::KError::from_i32(code))
}
