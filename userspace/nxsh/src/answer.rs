//! `ask`'s line, read off a terminal through a [`Keyboard`]: the prompt shown, then an answering
//! [`Editor`] fed a byte at a time, so what is typed after Enter stays queued for the next reader.

use crate::complete::Completion;
use crate::editor::{Editor, Out};
use crate::history::History;
use crate::host::Unasked;
use alloc::string::String;

/// What one read of a terminal brought.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Typed {
    /// A key's byte.
    Byte(u8),
    /// An empty read, the server's answer to the read a `Ctrl-C` cut short.
    Nothing,
    /// The terminal is gone, or the shell was asked to stop while it waited.
    Gone,
}

/// The terminal [`answer`] reads.
pub trait Keyboard {
    /// The next byte typed, waited for.
    fn read(&mut self) -> Typed;
    /// Show `bytes`.
    fn write(&mut self, bytes: &[u8]);
    /// The width as the terminal last said, `None` where it cannot say.
    fn cols(&mut self) -> Option<usize>;
    /// Whether a `Ctrl-C` was recorded, which is forgotten.
    fn take_interrupt(&mut self) -> bool;
    /// Whether the shell was asked to stop.
    fn stop_asked(&mut self) -> bool;
}

/// **The line typed after `prompt`**, each `\n` in the prompt shown as CRLF: Enter ends it;
/// `Ctrl-C` or a stop is [`Unasked::Interrupted`], `Ctrl-D` on an empty line [`Unasked::Ended`].
pub fn answer(k: &mut dyn Keyboard, prompt: &str) -> Result<String, Unasked> {
    k.write(prompt.replace('\n', "\r\n").as_bytes());
    let mut editor = Editor::answer();
    editor.set_prompt(prompt.rsplit('\n').next().unwrap_or("").chars().count());
    let mut history = History::new();
    loop {
        if k.stop_asked() {
            return Err(Unasked::Interrupted);
        }
        let typed = k.read();
        // Before the width's exchange, which records an interrupt queued behind this read: that
        // one is for the statement after the answer.
        if k.take_interrupt() {
            let cols = k.cols();
            k.write(&editor.interrupt(cols));
            return Err(Unasked::Interrupted);
        }
        let b = match typed {
            Typed::Byte(b) => b,
            Typed::Nothing => continue,
            Typed::Gone if k.stop_asked() => return Err(Unasked::Interrupted),
            Typed::Gone => return Err(Unasked::Closed),
        };
        let cols = k.cols();
        editor.set_width(cols);
        for out in editor.feed(b, None, &mut history, &mut |w: &str| Completion::none(w.len())) {
            match out {
                Out::Write(bytes) => k.write(&bytes),
                Out::Run(line) => return Ok(line),
                Out::Eof => {
                    k.write(b"\r\n");
                    return Err(Unasked::Ended);
                }
                Out::Prompt | Out::Continuation => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::VecDeque;
    use alloc::vec::Vec;

    /// `interrupt_at_cols`: a `Ctrl-C` recorded at that width exchange, as a real one steps over.
    #[derive(Default)]
    struct Fake {
        reads: VecDeque<Typed>,
        wrote: Vec<u8>,
        interrupt: bool,
        stop: bool,
        stop_when_gone: bool,
        cols_asked: usize,
        interrupt_at_cols: Option<usize>,
    }

    impl Keyboard for Fake {
        fn read(&mut self) -> Typed {
            let t = self.reads.pop_front().unwrap_or(Typed::Gone);
            self.stop |= t == Typed::Gone && self.stop_when_gone;
            t
        }
        fn write(&mut self, bytes: &[u8]) {
            self.wrote.extend_from_slice(bytes);
        }
        fn cols(&mut self) -> Option<usize> {
            self.cols_asked += 1;
            self.interrupt |= self.interrupt_at_cols == Some(self.cols_asked);
            Some(80)
        }
        fn take_interrupt(&mut self) -> bool {
            core::mem::take(&mut self.interrupt)
        }
        fn stop_asked(&mut self) -> bool {
            self.stop
        }
    }

    fn typed(bytes: &[u8]) -> Fake {
        Fake { reads: bytes.iter().map(|&b| Typed::Byte(b)).collect(), ..Fake::default() }
    }

    #[test]
    fn an_answer_reads_nothing_past_its_enter() {
        let mut k = typed(b"Ada\rBob\r");
        assert_eq!(answer(&mut k, "Name? "), Ok("Ada".into()));
        assert_eq!(k.reads.len(), 4, "`Bob` and its Enter are the next reader's");
    }

    #[test]
    fn a_prompt_moves_to_a_new_line_at_its_column_0() {
        let mut k = typed(b"x\r");
        assert_eq!(answer(&mut k, "Pick:\nName? "), Ok("x".into()));
        assert!(k.wrote.starts_with(b"Pick:\r\nName? x"), "{:?}", String::from_utf8_lossy(&k.wrote));
    }

    #[test]
    fn ctrl_d_ends_the_answer_and_its_row() {
        let mut k = typed(b"\x04");
        assert_eq!(answer(&mut k, "More? "), Err(Unasked::Ended));
        assert_eq!(k.wrote, b"More? \r\n");
    }

    #[test]
    fn ctrl_c_shows_and_is_an_interrupt() {
        let mut k = typed(b"ab");
        k.reads.push_back(Typed::Nothing);
        k.interrupt_at_cols = Some(2);
        assert_eq!(answer(&mut k, "> "), Err(Unasked::Interrupted));
        assert!(k.wrote.ends_with(b"^C\r\n"), "{:?}", String::from_utf8_lossy(&k.wrote));
        let mut k = typed(b"");
        k.reads.push_back(Typed::Nothing);
        k.reads.push_back(Typed::Byte(b'\r'));
        assert_eq!(answer(&mut k, "> "), Ok("".into()), "an empty read with no interrupt is stepped over");
    }

    #[test]
    fn an_interrupt_behind_the_enter_is_the_next_statements() {
        let mut k = typed(b"Ada\r");
        k.interrupt_at_cols = Some(4);
        assert_eq!(answer(&mut k, "Name? "), Ok("Ada".into()));
        assert!(k.interrupt, "left recorded, for the statement after");
    }

    #[test]
    fn a_terminal_gone_is_closed_or_a_stop() {
        assert_eq!(answer(&mut typed(b"a"), "> "), Err(Unasked::Closed));
        let mut k = typed(b"a");
        k.stop_when_gone = true;
        assert_eq!(answer(&mut k, "> "), Err(Unasked::Interrupted));
        let mut k = typed(b"a\r");
        k.stop = true;
        assert_eq!(answer(&mut k, "> "), Err(Unasked::Interrupted));
        assert_eq!(k.reads.len(), 2, "nothing read once a stop was asked");
    }
}
