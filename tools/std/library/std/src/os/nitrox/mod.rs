//! Nitrox's own: what `std` gives a program here beyond what every platform has.

#![stable(feature = "nitrox_ext", since = "1.0.0")]
#![doc(cfg(target_os = "nitrox"))]

#[stable(feature = "nitrox_ext", since = "1.0.0")]
pub mod namespace;
#[stable(feature = "nitrox_ext", since = "1.0.0")]
pub mod random;
