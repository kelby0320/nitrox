//! Waits on a word of memory this process's threads share, and the wakes that end them.

use core::sync::atomic::AtomicU32;

use libkern::KError;

use crate::error::{Error, Result, check};
use crate::sys;
use crate::time::Deadline;

/// Block until `word` is woken, or at once if it does not hold `expected`: `true`, and `false` where
/// `deadline` passed first. Look at the word again: a wake says only that it may have changed.
pub fn wait(word: &AtomicU32, expected: u32, deadline: Deadline) -> Result<bool> {
    match sys::wait_word(word, expected, deadline.ns()) {
        n if n >= 0 => Ok(true),
        n if n == KError::TimedOut as i64 || n == KError::WouldBlock as i64 => Ok(false),
        n => Err(Error::from_status(n as i32)),
    }
}

/// Wake up to `count` of this process's threads waiting on `word`, the longest waiting first: how
/// many. Change the word first. **One counted reports the wake**, even if its deadline has come.
pub fn wake(word: &AtomicU32, count: usize) -> Result<usize> {
    check(sys::wake(word, count as u64)).map(|n| n as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::mock;
    use core::sync::atomic::Ordering;

    #[test]
    fn a_word_that_differs_is_not_waited_on() {
        let word = AtomicU32::new(1);
        assert_eq!(wait(&word, 0, Deadline::NEVER).ok(), Some(true));
        assert_eq!(wait(&word, 0, Deadline::POLL).ok(), Some(true));
        word.store(0, Ordering::Release);
        assert_eq!(wait(&word, 0, Deadline::POLL).ok(), Some(false));
    }

    #[test]
    fn a_wait_is_ended_by_a_wake_of_its_word_or_by_its_deadline() {
        let (word, other) = (AtomicU32::new(0), AtomicU32::new(0));
        let later = || Deadline::at(crate::time::now().unwrap() + 5);
        mock::wake_next_wait_on(&other);
        assert_eq!(wait(&word, 0, later()).ok(), Some(false), "another word's wake");
        assert_eq!(wait(&other, 0, later()).ok(), Some(true), "left for it");
        mock::wake_next_wait_on(&word);
        assert_eq!(wait(&word, 0, Deadline::POLL).ok(), Some(false), "a poll waits for no wake");
        assert_eq!(wait(&word, 0, Deadline::NEVER).ok(), Some(true));
    }

    #[test]
    fn a_wake_answers_how_many() {
        let word = AtomicU32::new(0);
        assert_eq!(wake(&word, usize::MAX).ok(), Some(0), "the model runs no thread to wait");
        assert_eq!(mock::woken(), [(word.as_ptr() as u64, u64::MAX)]);
    }

    #[test]
    fn a_refused_wait_or_wake_is_an_error() {
        let word = AtomicU32::new(0);
        mock::fail_next_wait(KError::FaultFromUser as i64);
        assert_eq!(wait(&word, 0, Deadline::NEVER).err().map(|e| e.code()), Some(KError::FaultFromUser));
        mock::fail_next_wake(KError::InvalidArgument as i64);
        assert_eq!(wake(&word, 1).err().map(|e| e.code()), Some(KError::InvalidArgument));
    }
}
