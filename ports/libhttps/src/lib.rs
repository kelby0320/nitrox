//! **HTTPS as the ports speak it**: `ureq` over rustls on graviola, trusting Mozilla's roots and the
//! authorities a machine's packages add, and a failure said as a person reads it. `fetch` and
//! `nxweb` take it.

mod address;
pub mod authority;
mod client;
pub mod cpu;
pub mod jar;
pub mod said;
#[cfg(feature = "test-servers")]
pub mod servers;
pub mod trust;

#[cfg(test)]
mod tests;

pub use address::with_scheme;
pub use client::{Answer, Choices, Client, Failure, Origin, Request, join};
pub use jar::date;
pub use ureq;

/// Where a machine's added authorities are, projected from its packages.
pub const AUTHORITIES: &str = "/system/tls";
