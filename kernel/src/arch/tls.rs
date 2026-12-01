//! A thread's TLS base, the architecture-neutral half.

use crate::arch::abi::USER_VIRT_END;

/// A TLS base any CPU's register takes: an address in the user half, or 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TlsBase(u64);

impl TlsBase {
    /// A thread's until it sets one.
    pub const NONE: Self = Self(0);

    /// `base`, or `None` at or past the end of the user half: loading a non-canonical address
    /// faults in the kernel.
    pub fn new(base: u64) -> Option<Self> {
        (base < USER_VIRT_END).then_some(Self(base))
    }

    /// The address.
    pub fn get(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_base_ends_one_below_the_user_half() {
        assert_eq!(TlsBase::new(USER_VIRT_END - 1).map(TlsBase::get), Some(USER_VIRT_END - 1));
        assert_eq!(TlsBase::new(USER_VIRT_END), None);
        assert_eq!(TlsBase::new(u64::MAX), None, "canonical, and the kernel's");
        assert_eq!(TlsBase::new(0), Some(TlsBase::NONE));
    }
}
