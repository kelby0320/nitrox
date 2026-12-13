//! Random bytes from the kernel's generator, for a crate that asks for them: `getrandom`'s arm.

use crate::io;

/// Fills `bytes` from the kernel's generator, as `std`'s own random bytes are, waiting while it is
/// unseeded; `NotFound` with no generator. `std::fs` cannot: the generator is a device node, whose
/// empty answer while unseeded a file's read would take for its end.
#[stable(feature = "nitrox_ext", since = "1.0.0")]
pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
    crate::sys::random::fill(bytes)
}
