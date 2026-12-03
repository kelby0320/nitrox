//! `alloc`, under the name a dependency of `std` reaches it by.
#![no_std]
extern crate alloc as real;
pub use real::*;
