//! The static checks: no guest, each failing with what to fix.

mod abi;
mod arch;
mod comment_budget;
pub(crate) mod comments;
mod deferrals;
pub(crate) mod docs;
mod images;
mod irq_scope;
pub(crate) mod moves;
mod nightly;
mod recv;
pub(crate) mod size;
pub(crate) mod syscalls;
pub(crate) mod unsafe_counts;
pub(crate) mod unsafe_inventory;

/// **Code vendored as its upstream published it**, in `third_party/`, which the checks of our own
/// code pass over: a pathspec that leaves it out of a `git` listing. Our changes there are read in
/// review, and held by their tests.
pub(crate) const NOT_VENDORED: &str = ":(exclude)third_party";

pub(crate) use abi::*;
pub(crate) use arch::*;
pub(crate) use deferrals::*;
pub(crate) use images::*;
pub(crate) use irq_scope::*;
pub(crate) use nightly::*;
pub(crate) use recv::*;
