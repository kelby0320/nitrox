use super::*;
use crate::sys::mock;

/// Program headers of 56 bytes: each `(kind, vaddr, filesz, memsz, align)`.
fn headers(each: &[(u32, u64, u64, u64, u64)]) -> Vec<u8> {
    let mut b = vec![0u8; each.len() * 56];
    for (i, &(kind, vaddr, filesz, memsz, align)) in each.iter().enumerate() {
        let at = i * 56;
        b[at..at + 4].copy_from_slice(&kind.to_le_bytes());
        for (field, value) in [(16, vaddr), (32, filesz), (40, memsz), (48, align)] {
            b[at + field..at + field + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    b
}

const LOAD: (u32, u64, u64, u64, u64) = (1, 0x400000, 0x1000, 0x1000, 0x1000);

#[test]
fn the_template_is_the_non_empty_pt_tls() {
    let tls = (PT_TLS, 0x407000, 0x30, 0x50, 8);
    let found = Template::from_headers(&headers(&[LOAD, tls]), 2, 56);
    assert_eq!(found, Some(Template { image: 0x407000, image_len: 0x30, size: 0x50, align: 8 }));
    assert_eq!(Template::from_headers(&headers(&[LOAD]), 1, 56), None, "no PT_TLS");
    assert_eq!(Template::from_headers(&headers(&[LOAD, (PT_TLS, 0, 0, 0, 0)]), 2, 56), None, "an empty one");
    let all_bytes = (PT_TLS, 0x407000, 0x50, 0x50, 8);
    assert!(Template::from_headers(&headers(&[all_bytes]), 1, 56).is_some(), "its bytes fill it");
    let more_bytes = (PT_TLS, 0x407000, 0x51, 0x50, 8);
    assert_eq!(Template::from_headers(&headers(&[more_bytes]), 1, 56), None, "more bytes than room");
    assert_eq!(Template::from_headers(&headers(&[LOAD, tls])[..100], 2, 56), None, "headers cut short");
}

#[test]
fn a_blocks_copy_ends_where_the_linker_reaches_it_below_the_pointer() {
    let of = |size, align| Template { image: 0, image_len: 0, size, align }.layout();
    assert_eq!(of(0x50, 8), Some((0, 0x50, 0x58)));
    assert_eq!(of(0x51, 8), Some((0, 0x58, 0x60)), "rounded up to the alignment");
    assert_eq!(of(13, 1), Some((3, 16, 24)), "the copy 13 below a pointer its word aligns");
    assert_eq!(of(13, 4), Some((0, 16, 24)), "16 below, as rounded to 4");
    assert_eq!(of(0x51, 0), Some((7, 0x58, 0x60)), "no alignment, as 1");
    assert_eq!(of(0x51, 64), Some((0, 0x80, 0x88)));
    assert_eq!(of(0x10, PAGE), Some((0, PAGE, PAGE + 8)), "a page below, which a mapping's start meets");
    assert_eq!(of(0x10, 2 * PAGE), None, "past a page");
    assert_eq!(of(0x10, 24), None, "not a power of two");
}

/// **A thread-local is read where the linker put it**: byte `k` of a template of `size` at the
/// pointer less `size` rounded to the template's alignment, which for 13 bytes aligned to 1 is 13.
#[test]
fn a_block_holds_a_small_aligned_template_where_the_linker_reads_it() {
    let image: Vec<u8> = (1..=13).collect();
    let template = Template { image: image.as_ptr() as u64, image_len: 13, size: 13, align: 1 };
    // SAFETY: `image` is this test's and nothing writes it.
    let block = unsafe { Block::new(&template) }.unwrap();
    let mut read = [0u8; 13];
    block._mapping.read_into((block.pointer() - 13 - block._mapping.as_ptr() as u64) as usize, &mut read).unwrap();
    assert_eq!(read[..], image[..], "at %fs:-13, as rust-lld compiles a[0]");
}

#[test]
fn a_block_holds_the_template_then_zeros_then_its_own_pointer() {
    let image = [7u8; 0x30];
    let template = Template { image: image.as_ptr() as u64, image_len: 0x30, size: 0x50, align: 16 };
    // SAFETY: `image` is this test's and nothing writes it.
    let block = unsafe { Block::new(&template) }.unwrap();
    let mut bytes = [0xffu8; 0x58];
    block._mapping.read_into(0, &mut bytes).unwrap();
    assert_eq!(bytes[..0x30], image, "its initial bytes");
    assert!(bytes[0x30..0x50].iter().all(|&b| b == 0), "the rest zero");
    assert_eq!(block.pointer(), block._mapping.as_ptr() as u64 + 0x50);
    assert_eq!(u64::from_le_bytes(bytes[0x50..].try_into().unwrap()), block.pointer(), "the word holds its address");
    let pointer = block.pointer();
    // SAFETY: the model only records the base.
    unsafe { block.install_for_good() }.unwrap();
    assert_eq!(mock::tls_base(), pointer);
}

#[test]
fn a_template_longer_than_its_block_is_refused() {
    let image = [7u8; 64];
    let template = Template { image: image.as_ptr() as u64, image_len: 64, size: 8, align: 8 };
    assert_eq!(template.layout(), None);
    // SAFETY: `image` is this test's and nothing writes it.
    assert_eq!(unsafe { Block::new(&template) }.err().map(|e| e.code()), Some(KError::InvalidArgument));
}

#[test]
fn a_template_no_block_can_align_is_refused() {
    let template = Template { image: 0, image_len: 0, size: 0x10, align: 2 * PAGE };
    // SAFETY: no bytes are read.
    assert_eq!(unsafe { Block::new(&template) }.err().map(|e| e.code()), Some(KError::InvalidArgument));
}

#[test]
fn a_programs_template_is_read_through_its_elf_header() {
    let tls = (PT_TLS, 0x407000, 0x30, 0x50, 8);
    let mut image = vec![0u8; 64];
    image[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
    image[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    image[0x38..0x3a].copy_from_slice(&2u16.to_le_bytes());
    image.extend(headers(&[LOAD, tls]));
    // SAFETY: `image` holds the header and both program headers after it.
    let found = unsafe { Template::of_program(image.as_ptr()) };
    assert_eq!(found, Some(Template { image: 0x407000, image_len: 0x30, size: 0x50, align: 8 }));
}
