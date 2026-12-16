//! The namespace a program resolves names in, for a crate that reaches the system through our own
//! `libos` beside `std`: a port's window, for one.

/// The raw handle of the namespace this program resolves names in, or `None` if it was handed none.
/// `std` holds it open for the program's life, and its one right is `LOOKUP`: a crate borrows it,
/// and never closes it.
#[stable(feature = "nitrox_ext", since = "1.0.0")]
pub fn root() -> Option<u64> {
    crate::sys::start::ROOT.get().map(|ns| ns.raw().0)
}
