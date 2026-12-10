//! **The netstack server's library**: smoltcp, vendored in `third_party/smoltcp/` with our fixes,
//! and the host tests that hold each fix (`carried`). The server itself is built on it.

#![cfg_attr(not(test), no_std)]
#![deny(missing_docs)]

#[cfg(test)]
mod carried;
