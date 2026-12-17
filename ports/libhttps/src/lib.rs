//! **HTTPS as the ports speak it**: `ureq` over rustls on graviola, trusting Mozilla's roots and the
//! authorities a machine's packages add, and a failure said as a person reads it. `fetch` and
//! `nxweb` take it.

mod address;
mod agent;
pub mod authority;
pub mod cpu;
pub mod said;
#[cfg(feature = "test-servers")]
pub mod servers;
pub mod trust;

#[cfg(test)]
mod tests;

pub use address::with_scheme;
pub use agent::{Failure, agent};
pub use ureq;

/// Where a machine's added authorities are, projected from its packages.
pub const AUTHORITIES: &str = "/system/tls";
