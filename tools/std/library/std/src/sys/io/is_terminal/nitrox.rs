//! Which of a program's streams is a terminal, as its setup message says: stdin when it reads one,
//! stdout when the shell shows it on one; stderr and a file never.

use crate::io::{Stderr, StderrLock, Stdin, StdinLock, Stdout, StdoutLock};

pub trait Stream {
    fn is_terminal(&self) -> bool {
        false
    }
}

impl Stream for Stdin {
    fn is_terminal(&self) -> bool {
        crate::sys::stdio::is_terminal(true)
    }
}

impl Stream for StdinLock<'_> {
    fn is_terminal(&self) -> bool {
        crate::sys::stdio::is_terminal(true)
    }
}

impl Stream for Stdout {
    fn is_terminal(&self) -> bool {
        crate::sys::stdio::is_terminal(false)
    }
}

impl Stream for StdoutLock<'_> {
    fn is_terminal(&self) -> bool {
        crate::sys::stdio::is_terminal(false)
    }
}

impl Stream for Stderr {}
impl Stream for StderrLock<'_> {}
impl Stream for crate::fs::File {}

pub fn is_terminal(stream: &impl Stream) -> bool {
    stream.is_terminal()
}
