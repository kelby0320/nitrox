//! What the capture and the reap watch beside a pipeline's output: the notification queue, what
//! stages say on both stderrs, the head stage's feed, and the terminal.

use crate::notices::Notices;
use crate::plain;
use crate::stages::Stages;
use crate::tty::Tty;
use libkern::KError;
use libos::log;
use libos::{Channel, Msg, Only, Ref, Signalled, WaitSet};
use libstream::channel::Feed;
use nxsh::adapt::PlainLines;
use nxsh::pipeline::{Ends, Pipeline, Sys};

pub(crate) type Running<'h> = Pipeline<Stages<'h>>;

/// See the module. A channel is watched only while it has a writer: one with none is signalled for
/// good, so a wait on it would never block.
pub(crate) struct Watch<'t> {
    tty: Option<&'t Tty>,
    notices: &'t Notices,
    tty_open: bool,
    diagnostics: Option<u64>,
    plain: Option<u64>,
    lines: PlainLines,
    feed: Option<Feed>,
    asked: bool,
}

impl<'t> Watch<'t> {
    pub(crate) fn new(tty: Option<&'t Tty>, notices: &'t Notices, ends: &Ends, feed: Option<Feed>) -> Self {
        let (diagnostics, plain, lines) = (Some(ends.diagnostics), ends.plain, PlainLines::default());
        Watch { tty, notices, tty_open: tty.is_some(), diagnostics, plain, lines, feed, asked: false }
    }

    /// **Read what has come, without blocking**: exits kept, the feed sent on, what stages said
    /// shown, and a stop or a `Ctrl-C` passed on to every stage, once. A `Ctrl-C` is also the flag
    /// an exchange with the terminal, such as showing what a stage said, sets as it steps over one.
    pub(crate) fn read(&mut self, p: &mut Running<'_>) {
        if self.notices.drain(p.exits()) {
            self.stop(p);
        }
        if let Some(feed) = &mut self.feed
            && (feed.send().is_err() || feed.done())
        {
            self.feed = None;
        }
        self.drain(p);
        let (hit, gone) = self.tty.filter(|_| self.tty_open).map_or((false, false), Tty::poll);
        self.tty_open &= !gone;
        if hit || self.notices.interrupted() {
            self.stop(p);
        }
    }

    /// Add to `set` what a wait watches.
    pub(crate) fn add<'a, const N: usize>(&'a self, p: &'a Running<'_>, set: &mut WaitSet<'a, N>) {
        for ch in [self.diagnostics, self.plain].into_iter().flatten().filter_map(|h| p.sys.channel(h)) {
            let _ = set.add(ch);
        }
        if let Some(op) = self.feed.as_ref().and_then(Feed::held) {
            let _ = set.add_op(op);
        }
        if let Some(notify) = self.notices.notify() {
            let _ = set.add(notify);
        }
        if let Some(tty) = self.tty.filter(|_| self.tty_open) {
            let _ = set.add(tty.channel());
        }
    }

    /// After a wait on what [`add`](Self::add) added found `found`: the feed sent on as far as its
    /// reader has taken it.
    pub(crate) fn waited<const N: usize>(&mut self, found: &Signalled<N>) {
        if let Some(feed) = &mut self.feed
            && (feed.taken(found).is_err() || feed.done())
        {
            self.feed = None;
        }
    }

    /// Once every stage is gone: what is left said, each sender's unfinished line, and the ends
    /// closed. A final word can come after the wait that noticed its writer's exit.
    pub(crate) fn finish(mut self, p: &mut Running<'_>) {
        self.drain(p);
        plain::finish(&mut self.lines, self.tty);
        for h in [self.diagnostics, self.plain].into_iter().flatten() {
            p.close(h);
        }
    }

    fn stop(&mut self, p: &mut Running<'_>) {
        if !self.asked {
            self.asked = true;
            terminate_all(p);
        }
    }

    fn drain(&mut self, p: &mut Running<'_>) {
        if let Some(h) = self.diagnostics
            && drain_diagnostics(p.sys.channel(h), self.tty)
        {
            p.close(h);
            self.diagnostics = None;
        }
        if let Some(h) = self.plain
            && plain::drain(p.sys.channel(h), &mut self.lines, self.tty)
        {
            p.close(h);
            self.plain = None;
        }
    }
}

/// Ask every stage to stop: a request, which a stage may take its time over.
pub(crate) fn terminate_all(p: &mut Running<'_>) {
    for c in p.children() {
        p.sys.terminate(c);
    }
}

/// Write every diagnostic waiting on `err` to the terminal, and do not block: whether every writer
/// has gone.
///
/// Each is one whole message: `stderr` is shared between stages, and a partial line would
/// interleave.
fn drain_diagnostics(err: Option<Ref<'_, Channel, Only>>, tty: Option<&Tty>) -> bool {
    let Some(err) = err else { return false };
    let mut msg = Msg::new();
    loop {
        // Every spawned program holds a `SEND` duplicate of this endpoint, so a stage can send
        // handles: they close as `_sent` drops, or the shell's spawns would fail in the end.
        let _sent = match err.recv(&mut msg) {
            Ok(sent) => sent,
            Err(e) => return e.code() == KError::PeerClosed,
        };
        let (level, text) = libstream::diag::parse(msg.payload());
        let Ok(text) = core::str::from_utf8(text) else {
            continue; // a diagnostic is text; anything else is not ours to render
        };
        // Strip the newline: `write_crlf` ends every line.
        let text = text.strip_suffix('\n').unwrap_or(text);
        if let Some(tty) = tty {
            // Drawn like the shell's own errors, a warning in its own colour, a notice plain
            // (see `repl::diagnostic`).
            let painted = match nxsh::style::for_level(level) {
                Some(sgr) => nxsh::style::paint(true, sgr, text),
                None => alloc::string::String::from(text),
            };
            tty.write_crlf(&painted);
        } else {
            log::write(text.as_bytes());
            log::write(b"\n");
        }
    }
}
