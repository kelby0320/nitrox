//! A watch, kept as asked: the model posts no `Ready` of its own.

use super::*;

/// A watch on a handle the caller may wait on, kept for [`watches`](super::watches).
pub fn handle_watch(h: u64, key: u64) -> i64 {
    with(|m| match m.get(h, Rights::WAIT) {
        Ok(_) => {
            m.watches.push((h, key));
            0
        }
        Err(r) => r,
    })
}
