use super::*;
use alloc::vec;

const BYTES: Kinds = Kinds { stdin: Kind::Bytes, stdout: Kind::Bytes, stderr: Kind::Bytes, as_program: false };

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
    assert_eq!(header_table(&elf_head(56, 5)), Ok(Some((64, 280))), "past the 256 bytes a head holds");
    assert_eq!(header_table(&elf_head(56, MAX_HEADERS as u16)), Ok(Some((64, MAX_HEADERS * 56))));
    assert_eq!(header_table(&elf_head(32, 5)), Ok(None), "an ELF32 table's entries");
    let mut big_endian = elf_head(56, 5);
    big_endian[5] = 2;
    assert_eq!(header_table(&big_endian), Ok(None));
    let mut elf32 = elf_head(56, 5);
    elf32[4] = 1;
    assert_eq!(header_table(&elf32), Ok(None));
    assert_eq!(header_table(b"#!/bin/nxsh\n"), Ok(None));
    assert_eq!(header_table(&elf_head(56, 5)[..57]), Ok(None), "a head cut before its count");
}

#[test]
fn a_header_table_larger_than_is_read_is_refused() {
    assert!(header_table(&elf_head(56, MAX_HEADERS as u16 + 1)).is_err());
    assert!(header_table(&elf_head(56, u16::MAX)).is_err());
}

#[test]
fn only_a_note_segment_is_a_note() {
    let table = [
        program_header(1, 0, 0x16000),
        program_header(PT_NOTE, 0x1bbe0, 0x1c),
        program_header(7, 0x1c000, 0x38),
        program_header(PT_NOTE, 0x2000, MAX_NOTES as u64),
    ]
    .concat();
    assert_eq!(note_segments(&table), Ok(vec![(0x1bbe0, 0x1c), (0x2000, MAX_NOTES)]));
    let native = [program_header(1, 0, 0xf489), program_header(PT_NOTE, 0, 0)].concat();
    assert_eq!(note_segments(&native), Ok(vec![]), "the empty one a native program's link leaves");
    assert_eq!(note_segments(&program_header(PT_NOTE, 0x2000, 1)), Ok(vec![(0x2000, 1)]), "one byte is one");
    assert_eq!(note_segments(&table[..HEADER_LEN + 10]), Ok(vec![]), "a header cut short is none");
}

#[test]
fn a_note_larger_than_is_read_is_refused() {
    let table = [program_header(PT_NOTE, 0x1bbe0, 0x1c), program_header(PT_NOTE, 0x3000, MAX_NOTES as u64 + 1)];
    assert!(note_segments(&table.concat()).is_err());
    assert!(note_segments(&program_header(PT_NOTE, 0x3000, u64::MAX)).is_err());
}

/// A program file: its header, its table at 64, and each note at the offset given.
fn program(notes: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let mut file = elf_head(56, notes.len() as u16 + 1);
    file.extend(program_header(1, 0, 0x1000));
    for (at, note) in notes {
        file.extend(program_header(PT_NOTE, *at, note.len() as u64));
    }
    for (at, note) in notes {
        let at = *at as usize;
        file.resize(file.len().max(at + note.len()), 0);
        file[at..at + note.len()].copy_from_slice(note);
    }
    file
}

/// `len` bytes of `file` from `offset`, read as the host reads them: the pages [`span`] names
/// mapped, past the end refused.
fn mapped(file: &[u8], offset: u64, len: usize) -> Option<Vec<u8>> {
    let (page, skip, mapped) = span(offset, len)?;
    let pages = file.get(page..)?.get(..mapped)?;
    Some(pages[skip..skip + len].to_vec())
}

#[test]
fn a_programs_notes_are_read_where_its_headers_say_across_pages() {
    let typed = Kinds::default();
    let stdin = note(b"Nitrox\0", 1, b"bytes-in");
    let stdout = note(b"Nitrox\0", 1, b"bytes-out");
    let straddling = PAGE - 7;
    let file = program(&[(straddling, stdin.clone()), (2 * PAGE + 4, stdout.clone())]);
    let read = |at, len| mapped(&file, at, len);
    assert_eq!(kinds_of(&file[..256], read), Ok(Kinds { stdin: Kind::Bytes, stdout: Kind::Bytes, ..typed }));
    assert_eq!(kinds_of(&file[..256], |_, _| None), Err("its program headers could not be read"));
    let short = &file[..file.len() - 1];
    assert_eq!(kinds_of(&file[..256], |at, len| mapped(short, at, len)), Err("its notes could not be read"));
    assert_eq!(kinds_of(b"#!/bin/nxsh\n", |_, _| None), Ok(typed), "not a program: the loader's to refuse");
    let wide = elf_head(56, MAX_HEADERS as u16 + 1);
    assert_eq!(kinds_of(&wide, |_, _| panic!("nothing read")), Err("it has more program headers than nxsh reads"));
}

#[test]
fn a_read_maps_the_pages_that_hold_it() {
    assert_eq!(span(0, 10), Some((0, 0, 10)));
    assert_eq!(span(PAGE - 1, 2), Some((0, PAGE as usize - 1, PAGE as usize + 1)), "across a page");
    assert_eq!(span(PAGE, 3), Some((PAGE as usize, 0, 3)), "at a page");
    assert_eq!(span(2 * PAGE + 5, 3), Some((2 * PAGE as usize, 5, 8)));
    assert_eq!(span(PAGE - 1, usize::MAX), None, "past what memory holds");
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

#[test]
fn a_note_may_say_the_streams_are_another_programs() {
    let typed = Kinds::default();
    let relays = note(b"Nitrox\0", 1, b"as-program");
    assert_eq!(kinds(&relays, typed), Kinds { as_program: true, ..typed });
    let both = [relays, note(b"Nitrox\0", 1, b"bytes")].concat();
    assert_eq!(kinds(&both, typed), Kinds { as_program: true, ..BYTES }, "a `bytes` after it keeps it");
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| String::from(*w)).collect()
}

#[test]
fn the_program_is_the_second_argument_where_the_first_is_no_option() {
    assert_eq!(program_operand(&argv(&["with", "admin", "rg", "-c", "x"])), Some("rg"));
    assert_eq!(program_operand(&argv(&["/bin/with", "admin", "rg"])), Some("rg"));
    // As `with` reads its arguments: only a word beginning `--` is an option.
    assert_eq!(program_operand(&argv(&["with", "-x", "rg"])), Some("rg"), "a view named `-x`");
    assert_eq!(program_operand(&argv(&["with", "admin", "-tool"])), Some("-tool"));
    assert_eq!(program_operand(&argv(&["with", "admin", "--help"])), Some("--help"));
    let none: [&[&str]; 7] = [
        &["with", "--list"],
        &["with", "admin"],
        &["with", "admin", ""],
        &["with", "--show", "f"],
        &["with", "--check", "f"],
        &["with", "admin", "/bin/rg"],
        &["with", "", "rg"],
    ];
    for words in none {
        assert_eq!(program_operand(&argv(words)), None, "{words:?}");
    }
}

#[test]
fn a_stage_that_runs_a_program_carries_what_that_program_says() {
    let relays = Kinds { as_program: true, ..Kinds::default() };
    let with = argv(&["with", "admin", "rg", "x"]);
    let mut asked = None;
    assert_eq!(
        of_stage(relays, &with, |name| {
            asked = Some(String::from(name));
            Some(Ok(BYTES))
        }),
        Ok(BYTES)
    );
    assert_eq!(asked.as_deref(), Some("rg"));
    assert_eq!(of_stage(BYTES, &with, |_| panic!("a stage that runs no other is not read")), Ok(BYTES));
    assert_eq!(of_stage(relays, &with, |_| None), Ok(Kinds::default()), "no such program: typed");
    assert_eq!(of_stage(relays, &with, |_| Some(Err("refused"))), Err("refused"));
    let again = Kinds { as_program: true, ..BYTES };
    assert_eq!(of_stage(relays, &with, |_| Some(Ok(again))), Ok(Kinds::default()), "not followed twice");
    let listed = argv(&["with", "--list"]);
    assert_eq!(of_stage(relays, &listed, |_| panic!("no program is named")), Ok(Kinds::default()));
}
