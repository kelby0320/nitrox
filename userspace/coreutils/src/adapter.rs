//! What `lines` and `text`, the shell's adapters between bytes and the typed stream, share: the
//! note that says which of their streams is bytes (`docs/spec/program-notes.md`), and a stdin read
//! a message at a time as it comes, a stop honoured meanwhile.

use crate::stage::{EXIT_OK, Stage};
use alloc::vec::Vec;
use libos::{Deadline, WaitSet};
use libstream::diag::Level;
use libstream::notes::{Kind, Kinds};
use libstream::wire::{Result, WireError};

/// A `stdio` note whose description `N`, a multiple of 4, holds padded; laid out as ELF lays one.
#[repr(C, align(4))]
pub struct StdioNote<const N: usize> {
    namesz: u32,
    descsz: u32,
    kind: u32,
    name: [u8; 8],
    desc: [u8; N],
}

impl<const N: usize> StdioNote<N> {
    /// The note saying `desc`.
    pub const fn new(desc: &[u8]) -> Self {
        assert!(N.is_multiple_of(4) && desc.len() <= N, "a description its padding holds");
        let mut padded = [0u8; N];
        let mut i = 0;
        while i < desc.len() {
            padded[i] = desc[i];
            i += 1;
        }
        StdioNote { namesz: 7, descsz: desc.len() as u32, kind: 1, name: *b"Nitrox\0\0", desc: padded }
    }
}

/// Hand `each` every message on the stage's stdin as it comes, until the stream ends: by its last
/// message, its writer gone, or `each` answering `false`. Asked to stop meanwhile, the program ends
/// `0`, as a stage asked to stop does. A stage with no stdin has nothing to read.
pub fn each_message(stage: &Stage, mut each: impl FnMut(&[u8]) -> bool) -> Result<()> {
    let Some(stdin) = stage.streams.stdin.as_ref() else { return Ok(()) };
    let mut port = crate::stage::Port::new(stdin.as_ref());
    let mut msg = Vec::new();
    loop {
        let mut set = WaitSet::<2>::new();
        let added = set.add(stdin).and_then(|_| stage.notif.as_ref().map_or(Ok(0), |n| set.add(n)));
        if added.is_err() || set.wait(Deadline::NEVER).is_err() {
            return Err(WireError::PeerClosed);
        }
        if stage.terminate_requested() {
            libos::exit(EXIT_OK);
        }
        loop {
            msg.clear();
            let last = match port.recv_by(&mut msg, Deadline::POLL) {
                Ok(Some(last)) => last,
                Ok(None) => break,
                Err(WireError::PeerClosed) => return Ok(()),
                Err(e) => return Err(e),
            };
            if !each(&msg) || last {
                return Ok(());
            }
        }
    }
}

/// **What `text` says as it fails**, if it does, from how its read and writes went and what came:
/// each cause named before what it leads to, so a failed write is said as that, even cut short.
pub fn text_failure(read: Result<()>, bad: bool, short: bool, written: Result<()>) -> Option<&'static [u8]> {
    match (read, written) {
        (_, Err(WireError::PeerClosed)) => None,
        (Err(_), _) => Some(b"text: stdin could not be read\n"),
        _ if bad => Some(b"text: stdin is not a stream (TSM1)\n"),
        (_, Err(_)) => Some(b"text: stdout could not be written\n"),
        _ if short => Some(b"text: the stream ended before its end\n"),
        (Ok(()), Ok(())) => None,
    }
}

/// **The level `with` says a warning at** on the stderr it shares with the program it runs, which
/// says `kinds`: none where that stderr is bytes, which the shell reads as text.
pub fn relayed_warning(kinds: Option<Kinds>) -> Level {
    match kinds {
        Some(k) if k.stderr == Kind::Bytes => Level::Error,
        _ => Level::Warning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relayed_warning_has_no_level_where_the_programs_stderr_is_bytes() {
        let typed = Kinds::default();
        assert_eq!(relayed_warning(Some(Kinds { stderr: Kind::Bytes, ..typed })), Level::Error);
        assert_eq!(relayed_warning(Some(Kinds { stdin: Kind::Bytes, stdout: Kind::Bytes, ..typed })), Level::Warning);
        assert_eq!(relayed_warning(Some(typed)), Level::Warning);
        assert_eq!(relayed_warning(None), Level::Warning, "no program read: as typed");
    }

    #[test]
    fn text_names_the_cause_of_its_failure() {
        let (ok, gone, full) = (Ok(()), Err(WireError::PeerClosed), Err(WireError::SinkFull));
        let said = |read, bad, short, written| text_failure(read, bad, short, written).map(|w| w.to_vec());
        let say = |text: &str| Some(alloc::format!("text: {text}\n").into_bytes());
        assert_eq!(said(ok, false, false, ok), None);
        assert_eq!(said(ok, true, false, gone), None, "its reader gone, nothing is wanted");
        assert_eq!(said(full, false, false, ok), say("stdin could not be read"));
        assert_eq!(said(ok, true, false, full), say("stdin is not a stream (TSM1)"));
        assert_eq!(said(ok, false, true, ok), say("the stream ended before its end"));
        assert_eq!(said(ok, false, true, full), say("stdout could not be written"), "a write failed, not the stream");
    }
}
