//! **A read refused `WouldBlock` is asked again**, for a while: at a restart it may meet a dead
//! holder's read, which the kernel takes over once that holder's handles close. **One refused for
//! memory is asked again for as long as it lasts**: memory comes back. `input-server`'s and
//! `netstack`'s reads both meet them.

use libkern::KError;

/// How long a refused read waits before it is asked again.
pub const RETRY_NS: u64 = 10_000_000;
/// How long it is asked again, however often the loop runs, before it is given up.
pub const WINDOW_NS: u64 = 1_000_000_000;

/// How a read's submission went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Submit {
    /// It was taken.
    Taken,
    /// Its device has gone.
    PeerClosed,
    /// Another read waits on the node.
    WouldBlock,
    /// The kernel had no memory for it.
    Short,
    /// Any other refusal.
    Failed,
}

impl Submit {
    /// A submission refused with `code`.
    pub fn refused(code: KError) -> Submit {
        match code {
            KError::PeerClosed => Submit::PeerClosed,
            KError::WouldBlock => Submit::WouldBlock,
            KError::OutOfMemory => Submit::Short,
            _ => Submit::Failed,
        }
    }
}

/// What to do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Wait for the read.
    Wait,
    /// The node is not read again.
    Closed,
    /// Ask again in [`RETRY_NS`].
    Retry,
    /// Stop asking, and say so, once.
    GiveUp,
    /// Given up before: ask only when the loop wakes for something else, and say nothing.
    Quiet,
    /// Say it failed.
    Failed,
}

/// A device's refusals: since when, whether they were given up, and whether the last was for memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Refusals {
    since: Option<u64>,
    given_up: bool,
    short: bool,
}

impl Refusals {
    /// What to do after a submission that went `submit`, at `now_ns`. Any outcome but a
    /// refusal ends the refusals.
    pub fn after(&mut self, submit: Submit, now_ns: u64) -> Next {
        match submit {
            Submit::WouldBlock if self.given_up => Next::Quiet,
            Submit::WouldBlock => {
                let since = *self.since.get_or_insert(now_ns);
                if now_ns.saturating_sub(since) < WINDOW_NS {
                    return Next::Retry;
                }
                self.given_up = true;
                Next::GiveUp
            }
            Submit::Short => {
                *self = Refusals { short: true, ..Refusals::default() };
                Next::Retry
            }
            other => {
                *self = Refusals::default();
                match other {
                    Submit::Taken => Next::Wait,
                    Submit::PeerClosed => Next::Closed,
                    _ => Next::Failed,
                }
            }
        }
    }

    /// Whether a read is to be asked again: the loop's wait is bounded meanwhile.
    pub fn due(self) -> bool {
        self.short || (self.since.is_some() && !self.given_up)
    }
}

#[cfg(test)]
mod tests {
    use super::{KError, Next, Refusals, Submit, WINDOW_NS};

    #[test]
    fn a_refused_read_is_asked_again_for_a_window_however_often_it_is_asked() {
        let mut r = Refusals::default();
        assert!(!r.due(), "nothing refused, nothing to ask again");
        for _ in 0..1000 {
            assert_eq!(r.after(Submit::WouldBlock, 5), Next::Retry, "a busy loop's asks count for nothing");
        }
        assert!(r.due());
        assert_eq!(r.after(Submit::WouldBlock, 5 + WINDOW_NS - 1), Next::Retry, "within the window");
        assert_eq!(r.after(Submit::WouldBlock, 5 + WINDOW_NS), Next::GiveUp, "past it, said once");
        assert!(!r.due(), "given up: the wait is unbounded again");
        assert_eq!(r.after(Submit::WouldBlock, 6 + WINDOW_NS), Next::Quiet, "and not said again");
        assert_eq!(r.after(Submit::Taken, 7 + WINDOW_NS), Next::Wait);
        assert_eq!(r.after(Submit::WouldBlock, 8 + WINDOW_NS), Next::Retry, "a read taken starts over");
    }

    #[test]
    fn a_device_gone_or_failing_ends_its_refusals() {
        let mut r = Refusals::default();
        assert_eq!(r.after(Submit::WouldBlock, 0), Next::Retry);
        assert_eq!(r.after(Submit::PeerClosed, 1), Next::Closed);
        assert!(!r.due(), "a node not read again bounds no wait");
        assert_eq!(r.after(Submit::WouldBlock, 2), Next::Retry);
        assert_eq!(r.after(Submit::Failed, 3), Next::Failed);
        assert!(!r.due());
    }

    #[test]
    fn a_read_refused_for_memory_is_asked_again_for_as_long_as_it_lasts() {
        assert_eq!(Submit::refused(KError::OutOfMemory), Submit::Short);
        assert_eq!(Submit::refused(KError::WouldBlock), Submit::WouldBlock);
        assert_eq!(Submit::refused(KError::PeerClosed), Submit::PeerClosed);
        assert_eq!(Submit::refused(KError::InvalidArgument), Submit::Failed);
        let mut r = Refusals::default();
        for at in [0, WINDOW_NS, 10 * WINDOW_NS] {
            assert_eq!(r.after(Submit::Short, at), Next::Retry);
            assert!(r.due(), "past any window, as memory comes back");
        }
        assert_eq!(r.after(Submit::Taken, 11 * WINDOW_NS), Next::Wait);
        assert!(!r.due());
    }
}
