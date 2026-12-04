//! What `lines` and `text`, the shell's adapters between bytes and the typed stream, share: the
//! note that says which of their streams is bytes (`docs/spec/program-notes.md`), and a stdin read
//! a message at a time as it comes, a stop honoured meanwhile.

use crate::stage::{EXIT_OK, Stage};
use alloc::vec::Vec;
use libos::{Deadline, WaitSet};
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
