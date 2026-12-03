use super::*;

/// A program header: its kind, flags, file offset, address, and sizes in the file and in memory.
type Header = (u32, u32, u64, u64, u64, u64);

const HEADERS_END: u64 = 64 + 4 * 56;

/// An ELF of `kind` with `entry` and `headers`, the program headers right after the ELF header.
fn elf(kind: u16, entry: u64, headers: &[Header]) -> Vec<u8> {
    let mut b = vec![0u8; 0x3000];
    b[..6].copy_from_slice(b"\x7fELF\x02\x01");
    b[16..18].copy_from_slice(&kind.to_le_bytes());
    b[18..20].copy_from_slice(&EM_X86_64.to_le_bytes());
    b[24..32].copy_from_slice(&entry.to_le_bytes());
    b[32..40].copy_from_slice(&64u64.to_le_bytes());
    b[54..56].copy_from_slice(&56u16.to_le_bytes());
    b[56..58].copy_from_slice(&(headers.len() as u16).to_le_bytes());
    for (i, &(kind, flags, offset, vaddr, filesz, memsz)) in headers.iter().enumerate() {
        let at = 64 + i * 56;
        b[at..at + 4].copy_from_slice(&kind.to_le_bytes());
        b[at + 4..at + 8].copy_from_slice(&flags.to_le_bytes());
        b[at + 8..at + 16].copy_from_slice(&offset.to_le_bytes());
        b[at + 16..at + 24].copy_from_slice(&vaddr.to_le_bytes());
        b[at + 32..at + 40].copy_from_slice(&filesz.to_le_bytes());
        b[at + 40..at + 48].copy_from_slice(&memsz.to_le_bytes());
    }
    b
}

const TEXT: Header = (PT_LOAD, 5, 0, 0x400000, 0x1000, 0x1000);
const DATA: Header = (PT_LOAD, 6, 0x2000, 0x402000, 0x100, 0x200);
const TLS: Header = (PT_TLS, 4, 0x2000, 0x402000, 0x30, 0x50);
const NOTE: Header = (4, 4, 0, 0, 0, 0);
const ENTRY: u64 = 0x400160;

fn refused(kind: u16, entry: u64, headers: &[Header]) -> String {
    check_linked(&elf(kind, entry, headers)).unwrap_err()
}

#[test]
fn a_static_program_with_its_headers_and_tls_loaded_links() {
    let linked = check_linked(&elf(ET_EXEC, ENTRY, &[TEXT, DATA, TLS, NOTE])).unwrap();
    assert_eq!(linked, Linked { entry: ENTRY, tls_file: 0x30, tls_mem: 0x50 });
}

#[test]
fn a_position_independent_or_dynamic_program_is_refused() {
    assert!(refused(3, ENTRY, &[TEXT, DATA, TLS]).contains("not ET_EXEC"));
    let interp = (PT_INTERP, 4, 0x200, 0x400200, 0x10, 0x10);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, TLS, interp]).contains("dynamically linked"));
    let dynamic = (PT_DYNAMIC, 6, 0x2000, 0x402000, 0x10, 0x10);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, TLS, dynamic]).contains("dynamically linked"));
}

#[test]
fn the_headers_must_be_in_the_first_loaded_segment() {
    let ends_at_them = (PT_LOAD, 5, 0, 0x400000, HEADERS_END, 0x1000);
    assert!(check_linked(&elf(ET_EXEC, 0x400100, &[ends_at_them, DATA, TLS, NOTE])).is_ok(), "just holds them");
    let one_short = (PT_LOAD, 5, 0, 0x400000, HEADERS_END - 1, 0x1000);
    assert!(refused(ET_EXEC, 0x400100, &[one_short, DATA, TLS, NOTE]).contains("headers are not loaded"));
    let past_them = (PT_LOAD, 5, 0x1000, 0x401000, 0x1000, 0x1000);
    assert!(refused(ET_EXEC, 0x401100, &[past_them, DATA, TLS]).contains("headers are not loaded"));
    assert!(refused(ET_EXEC, ENTRY, &[DATA, TEXT, TLS]).contains("headers are not loaded"), "not the first");
}

#[test]
fn the_entry_must_be_in_an_executable_segment() {
    assert!(refused(ET_EXEC, 0, &[TEXT, DATA, TLS]).contains("in no executable segment"), "no `_start`");
    assert!(refused(ET_EXEC, 0x402010, &[TEXT, DATA, TLS]).contains("in no executable segment"), "in data");
    assert!(check_linked(&elf(ET_EXEC, 0x400fff, &[TEXT, DATA, TLS])).is_ok(), "its last byte");
    assert!(refused(ET_EXEC, 0x401000, &[TEXT, DATA, TLS]).contains("in no executable segment"), "one past");
}

#[test]
fn a_program_needs_its_tls_template_loaded() {
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA]).contains("no `PT_TLS`"));
    let empty = (PT_TLS, 4, 0, 0, 0, 0);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, empty]).contains("an empty `PT_TLS`"));
    let past_data = (PT_TLS, 4, 0x2100, 0x402100, 0x101, 0x110);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, past_data]).contains("in no loaded segment"));
    let to_its_end = (PT_TLS, 4, 0x2100, 0x402100, 0x100, 0x110);
    assert!(check_linked(&elf(ET_EXEC, ENTRY, &[TEXT, DATA, to_its_end])).is_ok(), "the template's last byte");
}

#[test]
fn what_is_not_an_x86_64_elf_is_refused() {
    assert!(check_linked(b"\x7fELF\x01\x01").unwrap_err().contains("not a 64-bit"));
    let mut arm = elf(ET_EXEC, ENTRY, &[TEXT, DATA, TLS]);
    arm[18] = 183;
    assert!(check_linked(&arm).unwrap_err().contains("not x86_64"));
    assert_eq!(check_linked(&elf(ET_EXEC, ENTRY, &[TEXT, DATA, TLS])[..100]).unwrap_err(), "truncated");
}

#[test]
fn the_ports_are_the_directories_holding_a_manifest() {
    let names = programs(&repo_root().join("ports")).unwrap();
    assert!(names.contains(&"hello".to_string()) && !names.contains(&"target".to_string()), "{names:?}");
}
