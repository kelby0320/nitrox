use super::*;
use alloc::vec;

const BYTES: Kinds = Kinds { stdin: Kind::Bytes, stdout: Kind::Bytes, stderr: Kind::Bytes };

/// An ELF64 header naming `count` program headers of `size` bytes at offset 64.
fn elf_head(size: u16, count: u16) -> Vec<u8> {
    let mut head = vec![0u8; 64];
    head[..6].copy_from_slice(b"\x7fELF\x02\x01");
    head[32..40].copy_from_slice(&64u64.to_le_bytes());
    head[54..56].copy_from_slice(&size.to_le_bytes());
    head[56..58].copy_from_slice(&count.to_le_bytes());
    head
}

fn program_header(kind: u32, offset: u64, size: u64) -> Vec<u8> {
    let mut h = vec![0u8; HEADER_LEN];
    h[..4].copy_from_slice(&kind.to_le_bytes());
    h[8..16].copy_from_slice(&offset.to_le_bytes());
    h[32..40].copy_from_slice(&size.to_le_bytes());
    h
}

/// A note as ELF lays one out: its sizes and type, its name and description each padded to 4.
fn note(name: &[u8], kind: u32, desc: &[u8]) -> Vec<u8> {
    let mut n = Vec::new();
    for w in [name.len() as u32, desc.len() as u32, kind] {
        n.extend_from_slice(&w.to_le_bytes());
    }
    for part in [name, desc] {
        n.extend_from_slice(part);
        n.resize(n.len().next_multiple_of(4), 0);
    }
    n
}

#[test]
fn the_header_table_is_where_an_elf64_header_says() {
    assert_eq!(header_table(&elf_head(56, 5)), Some((64, 280)), "past the 256 bytes a head holds");
    assert_eq!(header_table(&elf_head(56, MAX_HEADERS as u16)), Some((64, MAX_HEADERS * 56)));
    assert_eq!(header_table(&elf_head(56, MAX_HEADERS as u16 + 1)), None, "too many to be a program's");
    assert_eq!(header_table(&elf_head(32, 5)), None, "an ELF32 table's entries");
    let mut big_endian = elf_head(56, 5);
    big_endian[5] = 2;
    assert_eq!(header_table(&big_endian), None);
    let mut elf32 = elf_head(56, 5);
    elf32[4] = 1;
    assert_eq!(header_table(&elf32), None);
    assert_eq!(header_table(b"#!/bin/nxsh\n"), None);
    assert_eq!(header_table(&elf_head(56, 5)[..57]), None, "a head cut before its count");
}

#[test]
fn only_a_note_segment_is_a_note_and_only_one_of_a_bounded_size() {
    let table = [
        program_header(1, 0, 0x16000),
        program_header(PT_NOTE, 0x1bbe0, 0x1c),
        program_header(7, 0x1c000, 0x38),
        program_header(PT_NOTE, 0x2000, MAX_NOTES as u64),
        program_header(PT_NOTE, 0x3000, MAX_NOTES as u64 + 1),
    ]
    .concat();
    assert_eq!(note_segments(&table), vec![(0x1bbe0, 0x1c), (0x2000, MAX_NOTES)]);
    let native = [program_header(1, 0, 0xf489), program_header(PT_NOTE, 0, 0)].concat();
    assert_eq!(note_segments(&native), vec![], "the empty one a native program's link leaves");
    assert_eq!(note_segments(&program_header(PT_NOTE, 0x2000, 1)), vec![(0x2000, 1)], "one byte is one");
    assert_eq!(note_segments(&table[..HEADER_LEN + 10]), vec![], "a header cut short is none");
}

#[test]
fn the_note_std_writes_says_every_stream_is_bytes() {
    // As `start.rs` lays it out: a 5-byte description, padded.
    let std_note = b"\x07\0\0\0\x05\0\0\0\x01\0\0\0Nitrox\0\0bytes\0\0\0";
    assert_eq!(kinds(std_note, Kinds::default()), BYTES);
}

#[test]
fn an_adapters_note_says_which_one_stream_is_bytes() {
    let typed = Kinds::default();
    let stdin = kinds(&note(b"Nitrox\0", 1, b"bytes-in"), typed);
    assert_eq!(stdin, Kinds { stdin: Kind::Bytes, ..typed });
    let stdout = kinds(&note(b"Nitrox\0", 1, b"bytes-out"), typed);
    assert_eq!(stdout, Kinds { stdout: Kind::Bytes, ..typed });
}

#[test]
fn a_program_without_the_note_is_typed() {
    let typed = Kinds::default();
    assert_eq!(kinds(&[], typed), typed);
    assert_eq!(kinds(&note(b"GNU\0", 1, b"bytes"), typed), typed, "another owner's");
    assert_eq!(kinds(&note(b"Nitrox\0", 2, b"bytes"), typed), typed, "another type");
    assert_eq!(kinds(&note(b"Nitrox\0", 1, b"bytes-all"), typed), typed, "a description not known");
    assert_eq!(kinds(&note(b"Nitrox", 1, b"bytes"), typed), typed, "a name without its NUL");
}

#[test]
fn a_note_not_known_is_skipped_by_its_sizes() {
    let notes = [note(b"GNU\0", 3, &[1, 2, 3, 4, 5, 6, 7]), note(b"Nitrox\0", 1, b"bytes")].concat();
    assert_eq!(kinds(&notes, Kinds::default()), BYTES);
}

#[test]
fn a_note_cut_short_ends_the_reading() {
    let whole = note(b"Nitrox\0", 1, b"bytes");
    assert_eq!(kinds(&whole[..whole.len() - 3], Kinds::default()), BYTES, "only its padding gone");
    assert_eq!(kinds(&whole[..whole.len() - 4], Kinds::default()), Kinds::default(), "its description cut");
    let sizes_lie = [&u32::MAX.to_le_bytes()[..], &whole[4..]].concat();
    assert_eq!(kinds(&sizes_lie, Kinds::default()), Kinds::default());
}
