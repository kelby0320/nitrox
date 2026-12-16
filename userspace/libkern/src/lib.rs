//! `libkern` — the raw userspace syscall surface for Nitrox.
//!
//! The bottom layer of the userspace runtime (see `userspace/CLAUDE.md`): syscall numbers and
//! wrappers ([`syscall`]), the `#[repr(C)]` boundary types ([`abi`]),
//! [`KError`](error::KError), [`Rights`](handle::Rights),
//! [`KObjectType`](handle::KObjectType), debug helpers ([`debug`]), and [`scrub`].
//!
//! `#![no_std]`, no `alloc`, `core` only — init links it before any heap exists. Under `test`
//! the crate is compiled with `std` so its pure logic can be unit-tested host-side; the
//! `syscall`-instruction wrappers compile there but are never invoked.
//!
//! This crate is the **single source** for the userspace ABI. When it changes, the kernel side
//! (`kernel/src/syscall/` + `kernel/src/libkern/`) and `docs/spec/syscall-abi.md` must change
//! identically; the compile-time `offset_of!`/`size_of` asserts in [`abi`] self-pin each layout.

#![cfg_attr(not(test), no_std)]

// The no-asm twins are for a host build alone; a missing port must fail here, not at runtime.
#[cfg(all(not(miri), target_os = "nitrox", not(target_arch = "x86_64")))]
compile_error!("libkern has no syscall assembly for this Nitrox target: port syscall.rs and debug.rs to it");

pub mod abi;
pub mod channel;
pub mod clock;
pub mod control;
pub mod debug;
pub mod device;
pub mod error;
pub mod handle;
pub mod net;
pub mod syscall;
pub mod syscaps;

// Freestanding `mem*`, which a bare program has nowhere else. A host build above this crate links
// them in libc's place, slower and as correct; its own tests leave them out, as does a port, whose
// `std` brings them.
#[cfg(not(any(test, feature = "beside-std")))]
pub mod mem;

pub use abi::*;
pub use channel::{Received, RecvFailure, channel_create, channel_recv, channel_recv_raw, pause_held};
pub use clock::clock_read;
pub use debug::{crash, exit, kprint, kprint_hex, kprint_u64, thread_exit, thread_exit_unmapping};
pub use error::{KError, from_raw};
pub use handle::*;
pub use syscall::*;
pub use syscaps::{SYSCAP_BIND_NAMESPACE, SYSCAP_REAL_TIME, SysCaps};

/// Zero `bytes` where they lie — a password, once it has been used.
///
/// **Volatile, a byte at a time**, because an ordinary fill of memory nothing reads again is a
/// dead store the optimiser may delete.
pub fn scrub(bytes: &mut [u8]) {
    for b in bytes {
        // SAFETY: `b` is a valid, exclusive reference to one byte.
        unsafe { core::ptr::write_volatile(b, 0) };
    }
}

/// **Bytes [`scrub`]bed when dropped, where they lie**: a password, or a buffer one passed through,
/// is zeroed on every way out of its scope, and `drop` is a move, which scrubs a copy. Neither
/// `Clone` nor `Debug`, and `*secret` is a slice.
pub struct Secret<const N: usize>([u8; N]);

impl<const N: usize> Secret<N> {
    /// All zeroes, to be read or written into.
    pub const fn zeroed() -> Self {
        Self([0; N])
    }

    /// The whole array, for a call that takes one.
    pub fn array_mut(&mut self) -> &mut [u8; N] {
        &mut self.0
    }
}

impl<const N: usize> Drop for Secret<N> {
    fn drop(&mut self) {
        scrub(&mut self.0);
    }
}

impl<const N: usize> core::ops::Deref for Secret<N> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl<const N: usize> core::ops::DerefMut for Secret<N> {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

#[cfg(test)]
mod scrub_tests {
    #[test]
    fn scrub_zeroes_every_byte_and_nothing_past_them() {
        let mut b = [0xA5u8; 9];
        super::scrub(&mut b[1..8]);
        assert_eq!(b, [0xA5, 0, 0, 0, 0, 0, 0, 0, 0xA5]);
    }

    #[test]
    fn a_dropped_secret_is_zeroed() {
        let mut s = core::mem::MaybeUninit::new(super::Secret::<9>::zeroed());
        // SAFETY: initialised above and dropped once, in place; the bytes stay readable as the
        // plain data they are.
        let bytes = unsafe {
            (*s.as_mut_ptr()).fill(0xA5);
            core::ptr::drop_in_place(s.as_mut_ptr());
            *(s.as_ptr() as *const [u8; 9])
        };
        assert_eq!(bytes, [0; 9]);
    }
}
