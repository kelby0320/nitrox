//! Random bytes from the kernel's generator, read through the `/dev/entropy` the program's
//! namespace binds (`libos::entropy`).

use crate::io;
use crate::sys::pal::names::{error, root};

/// The generator's bytes, waiting while it is unseeded; `NotFound` with no generator.
pub fn fill(bytes: &mut [u8]) -> io::Result<()> {
    libos::entropy::Source::open(root()?).map_err(error)?.fill(bytes).map_err(error)
}

/// A namespace with no generator has no random bytes to give, and a guess would be worse than none.
pub fn fill_bytes(bytes: &mut [u8]) {
    if let Err(e) = fill(bytes) {
        panic!("no random bytes: this program's /dev/entropy answered {e}");
    }
}

/// From the generator; in a namespace with none, weak keys from addresses, as `unsupported`'s
/// are, since a map must be made either way.
pub fn hashmap_random_keys() -> (u64, u64) {
    let mut keys = [0u8; 16];
    if fill(&mut keys).is_ok() {
        let (k0, k1) = keys.split_at(8);
        return (u64::from_ne_bytes(k0.try_into().unwrap()), u64::from_ne_bytes(k1.try_into().unwrap()));
    }
    let stack = 0u8;
    let heap = Box::new(0u8);
    (crate::ptr::from_ref(&stack).addr() as u64, crate::ptr::from_ref(&*heap).addr() as u64)
}
