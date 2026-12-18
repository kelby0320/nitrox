//! Nitrox: a deadline its host sets, past which a match gives up, as Boa's own deadline stops a
//! script. Backtracking is exponential in its input at worst, in one call no script can interrupt.

use core::cell::Cell;
use std::time::Instant;

/// How many backtracks pass between two reads of the clock while a deadline is set.
const STRIDE: u32 = 4096;

std::thread_local! {
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
    static STEPS: Cell<u32> = const { Cell::new(0) };
    static GAVE_UP: Cell<bool> = const { Cell::new(false) };
}

/// Set the time past which a match on this thread gives up, or `None` for none, and forget
/// whether one gave up.
pub fn set_deadline(deadline: Option<Instant>) {
    DEADLINE.set(deadline);
    GAVE_UP.set(false);
}

/// Whether a match on this thread gave up at its deadline since it was set. What a match that
/// gave up reports, a match or none, means nothing.
pub fn gave_up() -> bool {
    GAVE_UP.get()
}

/// Whether a match must give up: once its deadline has passed, as read every [`STRIDE`] calls.
pub(crate) fn out_of_time() -> bool {
    if GAVE_UP.get() {
        return true;
    }
    let Some(deadline) = DEADLINE.get() else {
        return false;
    };
    let steps = STEPS.get().wrapping_add(1);
    STEPS.set(steps);
    if steps % STRIDE == 0 && Instant::now() >= deadline {
        GAVE_UP.set(true);
        return true;
    }
    false
}
