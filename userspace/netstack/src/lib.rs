//! **The netstack server's library**: smoltcp, vendored in `third_party/smoltcp/` with our fixes, as
//! the engine of an interface for each NIC; everything the server decides with but its syscalls.
//!
//! - [`devices`], what the device manager says on the subscription;
//! - [`records`], a `Net` node's records, read and staged;
//! - [`port`], a NIC's node as smoltcp's `Device`;
//! - [`nic`], an interface, its DHCP client and its lease;
//! - [`table`], the table `/svc/net/interfaces.tsm` serves;
//! - [`path`], what a lookup asks for; [`route`], the interface and port a socket takes;
//! - [`dns`], names resolved, and cached; [`settings`], the name servers the machine names;
//! - [`sockets`], every socket's channel, and what each request is answered; [`watched`], the key
//!   each channel's watch carries.
//!
//! `carried`'s tests hold each fix carried in smoltcp at its public API.

#![cfg_attr(not(test), no_std)]
#![deny(missing_docs)]

extern crate alloc;

pub mod devices;
pub mod dns;
pub mod nic;
pub mod path;
pub mod port;
pub mod records;
pub mod route;
pub mod settings;
pub mod sockets;
pub mod table;
pub mod watched;

/// The NICs driven at once.
pub const MAX_NICS: usize = 4;
/// Every interface: the NICs', and the loopback's after them.
pub const MAX_INTERFACES: usize = MAX_NICS + 1;
/// The loopback interface's place among them.
pub const LOOPBACK: usize = MAX_NICS;

#[cfg(test)]
mod carried;
