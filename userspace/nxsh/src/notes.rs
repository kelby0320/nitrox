//! What a program's streams carry: the `stdio` note a program may carry
//! (`docs/spec/program-notes.md`), read at the `PT_NOTE` its program headers name. The headers can
//! lie past the head [`what_runs`](crate::exec::what_runs) reads, and the note past them, so the
//! host reads each where these say it is.

use alloc::vec::Vec;

/// What one stream carries.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    /// The typed stream (`typed-stream-format.md`), as every native program speaks.
    #[default]
    Typed,
    /// Raw bytes, as a program `std` links reads and writes them.
    Bytes,
}

/// What each of a program's streams carries.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Kinds {
    /// What it reads.
    pub stdin: Kind,
    /// What it writes as its output.
    pub stdout: Kind,
    /// What it writes as its diagnostics.
    pub stderr: Kind,
}

/// The most program headers read: a table larger is not a program the loader takes.
pub const MAX_HEADERS: usize = 64;

/// The most bytes of one `PT_NOTE` read: Nitrox's notes are a few dozen.
pub const MAX_NOTES: usize = 4096;

const PT_NOTE: u32 = 4;
const HEADER_LEN: usize = 56;

fn word<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at + N)?.try_into().ok()
}

/// The program-header table of the little-endian ELF64 file whose first bytes are `head`: its
/// offset and length. `None` for anything else, or a table of more than [`MAX_HEADERS`].
pub fn header_table(head: &[u8]) -> Option<(u64, usize)> {
    if head.get(..6)? != b"\x7fELF\x02\x01" {
        return None;
    }
    let offset = u64::from_le_bytes(word(head, 32)?);
    let (size, count) = (u16::from_le_bytes(word(head, 54)?), u16::from_le_bytes(word(head, 56)?));
    (usize::from(size) == HEADER_LEN && usize::from(count) <= MAX_HEADERS)
        .then_some((offset, usize::from(count) * HEADER_LEN))
}

/// Each `PT_NOTE` that `table`, the program headers, names: its offset and size. One empty, as the
/// link script leaves a program with no notes, or larger than [`MAX_NOTES`], is left out.
pub fn note_segments(table: &[u8]) -> Vec<(u64, usize)> {
    let note = |h: &[u8]| -> Option<(u64, usize)> {
        (u32::from_le_bytes(word(h, 0)?) == PT_NOTE).then_some(())?;
        let size = usize::try_from(u64::from_le_bytes(word(h, 32)?)).ok().filter(|&s| s > 0 && s <= MAX_NOTES)?;
        Some((u64::from_le_bytes(word(h, 8)?), size))
    };
    table.as_chunks::<HEADER_LEN>().0.iter().filter_map(|h| note(h)).collect()
}

/// What `notes`, the bytes of a `PT_NOTE`, say each stream carries, starting from `kinds`: typed
/// unless Nitrox's `stdio` note says otherwise. A note this does not know is skipped, by its sizes.
pub fn kinds(mut notes: &[u8], mut kinds: Kinds) -> Kinds {
    while let Some(head) = notes.get(..12) {
        let size = |at| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) as usize;
        let (name_len, desc_len, kind) = (size(0), size(4), size(8));
        let desc_at = 12 + name_len.next_multiple_of(4);
        let (Some(name), Some(desc)) = (notes.get(12..12 + name_len), notes.get(desc_at..desc_at + desc_len)) else {
            break;
        };
        if (name, kind) == (b"Nitrox\0".as_slice(), 1) {
            match desc {
                b"bytes" => kinds = Kinds { stdin: Kind::Bytes, stdout: Kind::Bytes, stderr: Kind::Bytes },
                b"bytes-in" => kinds.stdin = Kind::Bytes,
                b"bytes-out" => kinds.stdout = Kind::Bytes,
                _ => {}
            }
        }
        notes = notes.get(desc_at + desc_len.next_multiple_of(4)..).unwrap_or_default();
    }
    kinds
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
