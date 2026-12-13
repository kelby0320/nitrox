//! Implementation for Nitrox: the kernel's generator, through Nitrox's `std`, which waits while
//! the generator is unseeded and reads it as `std`'s own random bytes are read.
//!
//! Changed for Nitrox: this file is not upstream's.
extern crate std;

use crate::Error;
use core::mem::MaybeUninit;

pub use crate::util::{inner_u32, inner_u64};

#[inline]
pub fn fill_inner(dest: &mut [MaybeUninit<u8>]) -> Result<(), Error> {
    let bytes = crate::util::uninit_slice_fill_zero(dest);
    std::os::nitrox::random::fill(bytes).map_err(|e| match e.raw_os_error() {
        Some(code) => Error::from_neg_error_code(code),
        None => Error::UNEXPECTED,
    })
}
