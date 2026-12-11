//! **The netstack server's library**: smoltcp, vendored in `third_party/smoltcp/` with our fixes, as
//! the engine of an interface for each NIC; everything the server decides with but its syscalls.
//!
//! - [`devices`], what the device manager says on the subscription;
//! - [`records`], a `Net` node's records, read and staged;
//! - [`port`], a NIC's node as smoltcp's `Device`;
//! - [`nic`], an interface, its DHCP client and its lease;
//! - [`table`], the table `/svc/net/interfaces.tsm` serves.
//!
//! `carried`'s tests hold each fix carried in smoltcp at its public API.

#![cfg_attr(not(test), no_std)]
#![deny(missing_docs)]

extern crate alloc;

pub mod devices;
pub mod nic;
pub mod port;
pub mod records;
pub mod table;

#[cfg(test)]
mod carried;
