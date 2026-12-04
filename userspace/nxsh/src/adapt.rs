//! Where the shell meets programs that speak bytes (`docs/spec/program-notes.md`): which adapter
//! goes between two stages whose kinds differ, and the stderr such programs share, read as lines.

use crate::notes::{Kind, Kinds};
use alloc::string::String;
use alloc::vec::Vec;
use libstream::adapt::Lines;

/// A stage of a chain as the shell starts it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    /// The stage the person asked for at this place in the chain they typed.
    Asked(usize),
    /// `lines`, after a stage that writes bytes and before one that reads a stream.
    Lines,
    /// `text`, after a stage that writes a stream and before one that reads bytes.
    Text,
}

impl Step {
    /// The adapter's name in `/bin`, and the kinds its note must say.
    pub fn adapter(self) -> Option<(&'static str, Kinds)> {
        let typed = Kinds::default();
        match self {
            Step::Asked(_) => None,
            Step::Lines => Some(("lines", Kinds { stdin: Kind::Bytes, ..typed })),
            Step::Text => Some(("text", Kinds { stdout: Kind::Bytes, ..typed })),
        }
    }
}

/// The steps of a chain whose stages' streams carry `kinds`: each stage, and an adapter wherever
/// one writes the kind the next does not read.
pub fn place(kinds: &[Kinds]) -> Vec<Step> {
    let mut steps = Vec::with_capacity(kinds.len() * 2);
    for (i, k) in kinds.iter().enumerate() {
        if let Some(before) = i.checked_sub(1).map(|j| kinds[j].stdout) {
            match (before, k.stdin) {
                (Kind::Bytes, Kind::Typed) => steps.push(Step::Lines),
                (Kind::Typed, Kind::Bytes) => steps.push(Step::Text),
                _ => {}
            }
        }
        steps.push(Step::Asked(i));
    }
    steps
}

/// The stderr the stages that write bytes share, read as lines: each sender's bytes kept to its
/// newline, so two programs writing at once do not cut into each other's lines.
#[derive(Default)]
pub struct PlainLines {
    senders: Vec<(u32, Lines)>,
}

impl PlainLines {
    /// Take `bytes` that the process `sender` wrote, handing `line` each line they complete.
    pub fn push(&mut self, sender: u32, bytes: &[u8], line: &mut impl FnMut(String)) {
        let at = match self.senders.iter().position(|(pid, _)| *pid == sender) {
            Some(at) => at,
            None => {
                self.senders.push((sender, Lines::default()));
                self.senders.len() - 1
            }
        };
        self.senders[at].1.push(bytes, line);
    }

    /// Every sender's unfinished line, as a line, once nothing more will come.
    pub fn finish(&mut self, line: &mut impl FnMut(String)) {
        for (_, lines) in self.senders.drain(..) {
            lines.finish().into_iter().for_each(&mut *line);
        }
    }
}

#[cfg(test)]
#[path = "adapt_tests.rs"]
mod tests;
