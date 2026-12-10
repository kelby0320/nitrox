//! The interactive prompt's editing: each byte typed, through the line discipline, reverse search
//! and completion, to what the loop writes and runs. Pure, so a key's effect is host-tested.

use crate::complete::{Action, Completion, listing};
use crate::history::History;
use crate::search::{Search, SearchStep, search_key};
use alloc::string::String;
use alloc::vec::Vec;
use libline::{Discipline, Key, Step};

/// What the loop does after a byte, in order.
#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    /// Write these bytes to the terminal.
    Write(Vec<u8>),
    /// Write the prompt, which shows the working directory the loop knows.
    Prompt,
    /// Write the continuation prompt, mid-statement.
    Continuation,
    /// Run this statement, then write the prompt.
    Run(String),
    /// The input has ended.
    Eof,
}

/// The prompt's state: the line being typed, a search in progress, and the statement so far.
pub struct Editor {
    disc: Discipline,
    search: Option<Search>,
    /// The statement's earlier lines, when one continues past a line's end.
    pending: String,
    width: usize,
    /// An answer to `ask`, not a statement: Enter ends it, and nothing is searched or completed.
    answering: bool,
}

/// The width a terminal that cannot say its size is taken to have, as the serial console cannot.
pub const WIDTH_UNKNOWN: usize = 80;

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}

impl Editor {
    /// An empty prompt.
    pub fn new() -> Editor {
        Editor { disc: Discipline::new(), search: None, pending: String::new(), width: WIDTH_UNKNOWN, answering: false }
    }

    /// **An answer to `ask`**, a line edited with the prompt's keys: Enter ends it whatever it holds,
    /// as [`Out::Run`], and it goes into no history; Tab and `Ctrl-R` do nothing.
    pub fn answer() -> Editor {
        Editor { answering: true, ..Editor::new() }
    }

    /// The terminal is `cols` wide, or cannot say (`None`).
    pub fn set_width(&mut self, cols: Option<usize>) {
        let cols = cols.filter(|&c| c > 0);
        self.width = cols.unwrap_or(WIDTH_UNKNOWN);
        self.disc.set_width(cols);
    }

    /// A prompt `columns` wide was written, and the line starts after it.
    pub fn set_prompt(&mut self, columns: usize) {
        self.disc.set_prompt(columns);
    }

    /// The line as typed so far.
    pub fn line(&self) -> &[u8] {
        self.disc.line()
    }

    /// `Ctrl-C` at the prompt (§11h), the terminal now `cols` wide: the line, a search and a
    /// statement in progress are dropped. What to write comes back, the rest of the line passed
    /// first so `^C` lands after it, which takes the width as it is: a refit has rewrapped the line.
    pub fn interrupt(&mut self, cols: Option<usize>) -> Vec<u8> {
        self.set_width(cols);
        self.search = None;
        self.pending.clear();
        let mut out = self.disc.edit(Key::End);
        out.extend_from_slice(b"^C\r\n");
        self.disc.reset();
        out
    }

    /// One byte typed: what to write and run, in order. `next` is the byte after it in the same
    /// read, if any; `complete` is the interpreter's completion of a statement (§11c).
    pub fn feed(
        &mut self,
        b: u8,
        next: Option<u8>,
        history: &mut History,
        complete: &mut dyn FnMut(&str) -> Completion,
    ) -> Vec<Out> {
        if let Some(st) = self.search.as_mut() {
            return match search_key(st, b, history) {
                SearchStep::Redraw => alloc::vec![Out::Write(self.disc.replace_line(st.display().as_bytes()))],
                SearchStep::Cancel => {
                    let out = self.disc.replace_line(st.original.as_bytes());
                    self.search = None;
                    alloc::vec![Out::Write(out)]
                }
                SearchStep::Keep => {
                    let out = self.disc.replace_line(st.kept().as_bytes());
                    self.search = None;
                    // As readline decides: the `ESC` begins a cursor key only if the key's next
                    // byte arrived with it. A person's next key comes in a later read, so a bare
                    // Esc takes nothing with it.
                    if matches!(next, Some(b'[' | b'O')) {
                        self.disc.feed(b);
                    }
                    alloc::vec![Out::Write(out)]
                }
                SearchStep::Accept => {
                    let mut out = self.disc.replace_line(st.matched.as_bytes());
                    self.search = None;
                    // Submitted as a typed line is, its echo with it.
                    match self.disc.feed(b'\n') {
                        Step::Line { bytes, echo } => {
                            out.extend_from_slice(&echo);
                            self.pending.push_str(&String::from_utf8_lossy(&bytes));
                            let line = core::mem::take(&mut self.pending);
                            history.push(&line);
                            alloc::vec![Out::Write(out), Out::Run(line)]
                        }
                        _ => alloc::vec![Out::Write(out), Out::Prompt],
                    }
                }
                SearchStep::None => Vec::new(),
            };
        }
        // A byte after a bare `ESC` belongs to it, as everywhere in the discipline, so neither
        // Ctrl-R nor Tab starts anything there.
        let escaping = self.disc.in_escape();
        if self.answering && (b == 0x12 || b == b'\t') && !escaping {
            return Vec::new();
        }
        if b == 0x12 && !escaping {
            let original = String::from_utf8_lossy(self.disc.line()).into_owned();
            let st = Search::new(original);
            let out = self.disc.replace_line(st.display().as_bytes());
            self.search = Some(st);
            return alloc::vec![Out::Write(out)];
        }
        // Tab completes (§11c) what is before the cursor and keeps what follows, intercepted
        // before the discipline as `Ctrl-R` is.
        if b == b'\t' && !escaping {
            return self.tab(complete);
        }
        match self.disc.feed(b) {
            Step::None => Vec::new(),
            Step::Echo(e) => alloc::vec![Out::Write(e)],
            Step::Eof => alloc::vec![Out::Eof],
            Step::Key(k) => {
                let recalled = match k {
                    Key::Up => history.older(self.disc.line()),
                    Key::Down => history.newer(),
                    _ => return alloc::vec![Out::Write(self.disc.edit(k))],
                };
                match recalled {
                    Some(text) => alloc::vec![Out::Write(self.disc.replace_line(text.as_bytes()))],
                    None => Vec::new(),
                }
            }
            Step::Line { bytes, echo } if self.answering => {
                alloc::vec![Out::Write(echo), Out::Run(String::from_utf8_lossy(&bytes).into_owned())]
            }
            Step::Line { bytes, echo } => {
                let mut outs = alloc::vec![Out::Write(echo)];
                self.pending.push_str(&String::from_utf8_lossy(&bytes));
                if matches!(
                    crate::needs_continuation(&self.pending),
                    crate::Continue::Unclosed | crate::Continue::TrailingPipe
                ) {
                    self.pending.push('\n');
                    outs.push(Out::Continuation);
                    return outs;
                }
                let src = core::mem::take(&mut self.pending);
                if src.trim().is_empty() {
                    outs.push(Out::Prompt);
                } else {
                    history.push(&src);
                    outs.push(Out::Run(src));
                }
                outs
            }
        }
    }

    /// Complete what is before the cursor, keeping what follows: a replacement, or a listing of
    /// the choices with the line redrawn under it.
    fn tab(&mut self, complete: &mut dyn FnMut(&str) -> Completion) -> Vec<Out> {
        let (before, after) = self.disc.line().split_at(self.disc.cursor());
        let (line, after) = (String::from_utf8_lossy(before).into_owned(), after.to_vec());
        // The whole statement, not the physical line: the line is reset per line while `pending`
        // accumulates, so completing the line alone would offer command names inside an argument
        // list.
        let mut whole = self.pending.clone();
        whole.push_str(&line);
        let c = complete(&whole);
        // `Nothing` covers both no match and nothing to add; applying the empty common prefix
        // blindly deleted the word being typed.
        match c.action(&whole) {
            Action::Nothing => Vec::new(),
            // `strip_prefix` rather than an index: doing nothing beats a corrupted line.
            Action::Replace(full) => match full.strip_prefix(self.pending.as_str()) {
                Some(new_line) => alloc::vec![Out::Write(self.disc.replace_around(new_line.as_bytes(), &after))],
                None => Vec::new(),
            },
            // The list goes on its own lines below the line's end, which the line stays above.
            Action::List => alloc::vec![
                Out::Write([self.disc.leave(), listing(&c.candidates, self.width)].concat()),
                if self.pending.is_empty() { Out::Prompt } else { Out::Continuation },
                Out::Write(self.disc.redraw()),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Type `reads` at a prompt over `past` history, completing nothing: the statements run, and
    /// the line left being typed.
    fn typed(past: &[&str], reads: &[&[u8]]) -> (Vec<String>, String) {
        let mut h = History::new();
        for p in past {
            h.push(p);
        }
        let mut e = Editor::new();
        let ran = feed_reads(&mut e, &mut h, reads);
        (ran, String::from_utf8_lossy(e.line()).into_owned())
    }

    fn feed_reads(e: &mut Editor, h: &mut History, reads: &[&[u8]]) -> Vec<String> {
        let mut ran = Vec::new();
        for read in reads {
            for (i, &b) in read.iter().enumerate() {
                for out in e.feed(b, read.get(i + 1).copied(), h, &mut |w| Completion::none(w.len())) {
                    if let Out::Run(src) = out {
                        ran.push(src);
                    }
                }
            }
        }
        ran
    }

    /// **An answer ends at Enter whatever it holds**, an empty one too, and goes into no history,
    /// where a statement holding `(` continues; Tab and `Ctrl-R` neither complete nor search.
    #[test]
    fn an_answer_ends_at_enter_and_is_kept_nowhere() {
        let (mut h, mut asked) = (History::new(), 0);
        let mut e = Editor::answer();
        let mut ran = Vec::new();
        for &b in b"f(x\t\x12\r\r" {
            for out in e.feed(b, None, &mut h, &mut |w| {
                asked += 1;
                Completion::none(w.len())
            }) {
                if let Out::Run(src) = out {
                    ran.push(src);
                }
            }
        }
        assert_eq!(ran, ["f(x", ""]);
        assert_eq!((asked, h.older(b"")), (0, None), "nothing completed, nothing kept");
        assert_eq!(typed(&[], &[b"f(x\r"]).0, Vec::<String>::new(), "a statement continues");
    }

    /// Tab's listing is drawn to the width the terminal last said, and to 80 when it cannot say.
    #[test]
    fn a_listing_is_drawn_to_the_terminals_width() {
        let names: Vec<String> = (b'a'..=b'm').map(|c| alloc::format!("x{}", c as char)).collect();
        let rows = |width: Option<usize>| {
            let mut e = Editor::new();
            e.set_width(width);
            let mut h = History::new();
            let mut complete = |_: &str| Completion { start: 0, candidates: names.clone() };
            let _ = e.feed(b'x', None, &mut h, &mut complete);
            e.feed(b'\t', None, &mut h, &mut complete).into_iter().find_map(|out| match out {
                Out::Write(w) if w.starts_with(b"\r\n") => Some(w.windows(2).filter(|p| p == b"\r\n").count() - 1),
                _ => None,
            })
        };
        assert_eq!(rows(Some(40)), Some(2), "ten four-wide names to a row");
        assert_eq!(rows(Some(80)), Some(1));
        assert_eq!((rows(None), rows(Some(0))), (Some(1), Some(1)), "a size it cannot say is 80");
    }

    #[test]
    fn a_bare_escape_ending_a_search_leaves_the_next_key_alone() {
        let ran = |next: &[u8]| typed(&["whoami"], &[b"\x12whoa", b"\x1b", next]).0;
        assert_eq!(ran(b"\r"), ["whoami"], "the Enter after Esc runs");
        assert_eq!(ran(b" -x\r"), ["whoami -x"], "the space after Esc is typed");
        assert_eq!(ran(b"O\r"), ["whoamiO"]);
        assert_eq!(ran(b"[x]\r"), ["whoami[x]"], "a `[` typed after Esc is a bracket");
        assert_eq!(typed(&["whoami"], &[b"\x12whoa\x1b", b"\r"]).0, ["whoami"], "Esc last in its read");
    }

    #[test]
    fn a_cursor_key_ends_a_search_and_moves_the_cursor() {
        let ran = |key: &[u8]| typed(&["whoami"], &[b"\x12whoa", key]).0;
        assert_eq!(ran(b"\x1b[Dx\r"), ["whoamxi"]);
        assert_eq!(ran(b"\x1b[H\x1b[3~\r"), ["hoami"]);
        assert_eq!(ran(b"\x1bOH_\r"), ["_whoami"], "a terminal in application mode");
        assert_eq!(typed(&["whoami"], &[b"\x12whoa\x1b[Dx\r"]).0, ["whoamxi"], "the search and the key in one read");
    }

    fn written(past: &[&str], reads: &[&[u8]]) -> (Vec<u8>, Vec<String>) {
        let (mut e, mut h) = (Editor::new(), History::new());
        for p in past {
            h.push(p);
        }
        let (mut out, mut ran) = (Vec::new(), Vec::new());
        for read in reads {
            for (i, &b) in read.iter().enumerate() {
                for o in e.feed(b, read.get(i + 1).copied(), &mut h, &mut |w| Completion::none(w.len())) {
                    match o {
                        Out::Write(w) => out.extend(w),
                        Out::Run(src) => ran.push(src),
                        _ => {}
                    }
                }
            }
        }
        (out, ran)
    }

    /// Of unknown width, a search is drawn and erased by Backspace, as it always was.
    #[test]
    fn a_search_is_drawn_and_erased_with_the_line() {
        let (out, _) = written(&["whoami"], &[b"typed", b"\x12"]);
        assert_eq!(out, [&b"typed"[..], &b"\x08 \x08".repeat(5), b"search '' -> "].concat());
        let (out, _) = written(&["whoami"], &[b"typed\x12", b"\x07"]);
        let shown = b"search '' -> ".len();
        assert!(out.ends_with(&[b"\x08 \x08".repeat(shown), b"typed".to_vec()].concat()), "{out:?}");
    }

    /// An accepted match ends its line as Enter would, then runs.
    #[test]
    fn an_accepted_search_ends_its_line_and_runs() {
        let (out, ran) = written(&["whoami"], &[b"\x12who", b"\r"]);
        assert!(out.ends_with(b"whoami\r\n"), "{out:?}");
        assert_eq!(ran, ["whoami"]);
    }

    #[test]
    fn a_search_after_one_ended_by_escape_runs_its_own_match() {
        assert_eq!(typed(&["whoami", "date"], &[b"\x12who", b"\x1b", b"\x12dat", b"\r"]).0, ["date"]);
        assert_eq!(typed(&["whoami", "date"], &[b"\x12who\x1b\x12dat\r"]).0, ["date"]);
    }

    #[test]
    fn an_escape_typed_at_the_prompt_does_not_strand_a_search_or_a_completion() {
        // A bare Esc takes the byte after it, as it always has; Ctrl-R or Tab there starts nothing
        // the line discipline cannot finish.
        assert_eq!(typed(&[], &[b"\x1b", b"\x12", b"abc\r"]).0, ["abc"]);
        assert_eq!(typed(&[], &[b"\x1b", b"\t", b"abc\r"]).0, ["abc"]);
    }

    #[test]
    fn ctrl_c_drops_a_search_and_a_statement_in_progress() {
        let mut h = History::new();
        h.push("whoami");
        let mut e = Editor::new();
        feed_reads(&mut e, &mut h, &[b"if true {\r", b"\x12who"]);
        e.interrupt(None);
        assert_eq!(feed_reads(&mut e, &mut h, &[b"1\r"]), ["1"]);
    }

    /// `Ctrl-C` passes the rest of the line at the width the terminal has now, not the one it was
    /// typed at: a refit has rewrapped it.
    #[test]
    fn an_interrupt_passes_the_line_at_the_width_it_is_given() {
        let ended = |typed_at: usize| {
            let (mut e, mut h) = (Editor::new(), History::new());
            e.set_prompt(2);
            e.set_width(Some(typed_at));
            feed_reads(&mut e, &mut h, &[b"abcdefghijklmnopqrstuvwxyz\x1b[H"]);
            e.interrupt(Some(10))
        };
        assert!(ended(10).len() > b"^C\r\n".len(), "a move to the line's end, then the ^C");
        assert_eq!(ended(20), ended(10));
    }

    /// Tab's listing starts on a row below the line's end, not on the row the cursor is on, which
    /// would write over a wrapped line's later rows.
    #[test]
    fn a_listing_starts_below_the_lines_end() {
        let typed = b"l aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\x1b[H\x1b[C";
        let mut d = Discipline::new();
        d.set_width(Some(20));
        d.set_prompt(3);
        for &b in typed {
            if let Step::Key(k) = d.feed(b) {
                let _ = d.edit(k);
            }
        }
        let (mut e, mut h) = (Editor::new(), History::new());
        e.set_width(Some(20));
        e.set_prompt(3);
        let names = ["list", "ls", "log"].map(String::from).to_vec();
        let mut complete = |_: &str| Completion { start: 0, candidates: names.clone() };
        for (i, &b) in typed.iter().enumerate() {
            let _ = e.feed(b, typed.get(i + 1).copied(), &mut h, &mut complete);
        }
        let out = e.feed(b'\t', None, &mut h, &mut complete);
        assert_ne!(d.leave(), b"\r\n", "the line's end is not where the cursor is");
        assert_eq!(out.first(), Some(&Out::Write([d.leave(), listing(&names, 20)].concat())));
    }
}
