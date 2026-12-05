//! The shell's own ends of a pipeline meeting a program that speaks bytes: its output shown on
//! the terminal as it comes, and the `stderr` such programs share, read as lines and shown as
//! errors, as it carries no level byte.

use crate::tty::Tty;
use alloc::string::String;
use alloc::vec::Vec;
use libkern::KError;
use libos::log;
use libos::{Channel, Msg, Only, Ref};
use nxsh::adapt::PlainLines;

/// Show `bytes`, a program's output, on the terminal, each newline a line's end there.
pub(crate) fn show(tty: &Tty, bytes: &[u8]) {
    let mut text = Vec::with_capacity(bytes.len() + bytes.len() / 16);
    for &b in bytes {
        if b == b'\n' {
            text.push(b'\r');
        }
        text.push(b);
    }
    tty.write(&text);
}

/// Every message waiting on `err`, the stderr the programs that write bytes share, said a line at a
/// time as each sender completes one. Does not block: whether every writer has gone.
pub(crate) fn drain(err: Option<Ref<'_, Channel, Only>>, lines: &mut PlainLines, tty: Option<&Tty>) -> bool {
    let Some(err) = err else { return false };
    let mut msg = Msg::new();
    loop {
        // A handle a message brought closes as `_sent` drops.
        let _sent = match err.recv(&mut msg) {
            Ok(sent) => sent,
            Err(e) => return e.code() == KError::PeerClosed,
        };
        lines.push(msg.sender_pid(), msg.payload(), &mut |line| say(tty, &line));
    }
}

/// Every sender's unfinished line, said, once no more can come.
pub(crate) fn finish(lines: &mut PlainLines, tty: Option<&Tty>) {
    lines.finish(&mut |line| say(tty, &line));
}

fn say(tty: Option<&Tty>, line: &str) {
    match (tty, nxsh::style::for_level(libstream::diag::Level::Error)) {
        (Some(tty), Some(sgr)) => tty.write_crlf(&nxsh::style::paint(true, sgr, line)),
        (Some(tty), None) => tty.write_crlf(line),
        (None, _) => {
            let mut text = String::from(line);
            text.push('\n');
            log::write(text.as_bytes());
        }
    }
}
