//! What a program's streams carry: the `stdio` note a program may carry
//! (`docs/spec/program-notes.md`), read at the `PT_NOTE` its program headers name. The headers can
//! lie past the head the shell reads to decide what runs, and the note past them, so each is read
//! where these say it is.

use alloc::vec::Vec;
#[cfg(feature = "io")]
use libos::{File, Handle, MapRead};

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

/// The most program headers read, far more than a program has; the loader takes more.
pub const MAX_HEADERS: usize = 64;

/// The most bytes of one `PT_NOTE` read: Nitrox's notes are a few dozen.
pub const MAX_NOTES: usize = 4096;

/// The granule a file maps at.
pub const PAGE: u64 = 4096;

const PT_NOTE: u32 = 4;
const HEADER_LEN: usize = 56;

fn word<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at + N)?.try_into().ok()
}

/// **What the program whose first bytes are `head` says its streams carry**, its file read through
/// `read(offset, len)`: typed but where its `stdio` note says bytes. What is not an ELF64 program
/// the loader refuses; headers naming what cannot be read are an error, not a guess.
pub fn kinds_of(head: &[u8], mut read: impl FnMut(u64, usize) -> Option<Vec<u8>>) -> Result<Kinds, &'static str> {
    let Some((at, len)) = header_table(head)? else { return Ok(Kinds::default()) };
    let table = read(at, len).ok_or("its program headers could not be read")?;
    let mut found = Kinds::default();
    for (at, len) in note_segments(&table)? {
        found = kinds(&read(at, len).ok_or("its notes could not be read")?, found);
    }
    Ok(found)
}

/// The pages a read of `len` bytes at `offset` maps: the first's offset, the bytes' offset in it,
/// and the length.
pub fn span(offset: u64, len: usize) -> Option<(usize, usize, usize)> {
    let page = offset - offset % PAGE;
    let skip = usize::try_from(offset - page).ok()?;
    Some((usize::try_from(page).ok()?, skip, skip.checked_add(len)?))
}

/// The program-header table of the little-endian ELF64 file whose first bytes are `head`: its
/// offset and length. `None` for anything else; a table of more than [`MAX_HEADERS`] is an error.
pub fn header_table(head: &[u8]) -> Result<Option<(u64, usize)>, &'static str> {
    let table = || {
        if head.get(..6)? != b"\x7fELF\x02\x01" {
            return None;
        }
        let offset = u64::from_le_bytes(word(head, 32)?);
        let (size, count) = (u16::from_le_bytes(word(head, 54)?), u16::from_le_bytes(word(head, 56)?));
        (usize::from(size) == HEADER_LEN).then_some((offset, usize::from(count)))
    };
    match table() {
        Some((_, count)) if count > MAX_HEADERS => Err("it has more program headers than nxsh reads"),
        found => Ok(found.map(|(offset, count)| (offset, count * HEADER_LEN))),
    }
}

/// Each `PT_NOTE` that `table`, the program headers, names: its offset and size. An empty one, as a
/// program with no notes has, is none; one larger than [`MAX_NOTES`] is an error.
pub fn note_segments(table: &[u8]) -> Result<Vec<(u64, usize)>, &'static str> {
    let note = |h: &[u8]| -> Option<(u64, u64)> {
        (u32::from_le_bytes(word(h, 0)?) == PT_NOTE).then_some(())?;
        Some((u64::from_le_bytes(word(h, 8)?), u64::from_le_bytes(word(h, 32)?)))
    };
    let notes = table.as_chunks::<HEADER_LEN>().0.iter().filter_map(|h| note(h)).filter(|&(_, size)| size > 0);
    notes
        .map(|(at, size)| match usize::try_from(size) {
            Ok(size) if size <= MAX_NOTES => Ok((at, size)),
            _ => Err("it has a note larger than nxsh reads"),
        })
        .collect()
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

/// `len` bytes of the file `h` from `offset`, through a mapping of the pages that hold them, so a
/// fill that fails is a fault rather than an error here (`TODO(mapped-read-faults)`).
#[cfg(feature = "io")]
pub fn read_at(h: &Handle<File, MapRead>, offset: u64, len: usize) -> Option<Vec<u8>> {
    // A mapping of nothing is refused, and reads nothing.
    if len == 0 {
        return Some(Vec::new());
    }
    let (page, skip, mapped) = span(offset, len)?;
    let map = h.map_range(page, mapped).ok()?;
    let mut out = alloc::vec![0; len];
    map.read_into(skip, &mut out).ok()?;
    Some(out)
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
