//! In-kernel ELF64 loader for static binaries.
//!
//! Populates a fresh [`AddressSpace`] from an [`Image`], a slice or a memory object: parses the
//! header, reserves a lazy VMA for each `PT_LOAD` segment with the segment's protection, makes the
//! pages that hold file bytes and reads those bytes into them, and adds a lazily-backed stack VMA
//! at a fixed top-of-user-space address. A segment's pages past its file bytes (its `.bss`) are
//! zeroed on first touch. The caller gets an [`EntryInfo`] with the entry point and stack top.
//!
//! Architecture-neutral: the arch-specific values (`e_machine`, the user-half bound, the default
//! stack placement) come from [`crate::arch::abi`].
//!
//! ## Scope
//!
//! - **Static ELF64 little-endian only**, machine matching the host. `ET_DYN` is rejected (PIE
//!   needs base randomization). `PT_INTERP` is rejected: dynamic linking is a userspace concern.
//!   Little-endian only is a project-wide convention.
//! - **No argv / envp / auxv on the stack.** Nitrox passes argv/env as typed structural values,
//!   not C strings.
//! - **No partial-load rollback.** A segment failing to map midway leaves the address space
//!   partially populated; the caller drops it, and [`AddressSpace::Drop`] tears down the
//!   installed VMAs and reclaims their frames.
//!
//! `load_elf` reads its image through [`Image`]: the kernel's start of init hands it a slice of the
//! initramfs, a spawn the memory object it was given. Every field a bound depends on is read once
//! into a local, so a spawner writing its image during the load changes only what its child runs.

use crate::arch::abi::{
    DEFAULT_USER_STACK_SIZE as STACK_SIZE, DEFAULT_USER_STACK_TOP as STACK_TOP, E_MACHINE, USER_VIRT_END,
};
use crate::libkern::{KBox, KVec};
use crate::mm::addr_space::{AddressSpace, MapError};
use crate::mm::frame::Frame;
use crate::mm::vmm::{Protection, VAddrRange, Vma};
use crate::mm::{PAGE_SIZE, VirtAddr};
use crate::object::MemoryObject;

// ----- ELF64 constants (arch-neutral; spec values) -----

const ELF_MAGIC: [u8; 4] = [0x7F, b'E', b'L', b'F'];
const EI_CLASS_64: u8 = 2;
const EI_DATA_LSB: u8 = 1;
const EI_VERSION_CURRENT: u8 = 1;

const E_TYPE_EXEC: u16 = 2;

const PT_LOAD: u32 = 1;
const PT_INTERP: u32 = 3;

const PF_X: u32 = 1 << 0;
const PF_W: u32 = 1 << 1;
// PF_R is implicit: every supported architecture makes a present mapping readable.

const ELF64_EHDR_SIZE: usize = 64;
const ELF64_PHDR_SIZE: usize = 56;

/// The largest image a spawn takes: a memory object's largest, which the loader reads through.
pub const MAX_IMAGE_BYTES: usize = MemoryObject::MAX_SIZE;

/// The most an image's `PT_LOAD`s may claim in all: each is a lazy anonymous mapping, whose
/// teardown walks its pages with interrupts masked, so a lazy mapping's bound.
const MAX_LOAD_BYTES: u64 = crate::mm::addr_space::ANONYMOUS_MAX;

/// The most `PT_LOAD`s an image may have: a program has four or five. Each may make one page more
/// than its file bytes fill, so this bounds the pages made at load past the image's own.
const MAX_LOADS: u64 = 64;

/// **An image the loader reads**: its length, and a read at an offset, cut short at the end.
pub trait Image {
    /// The image's length in bytes.
    fn len(&self) -> usize;
    /// Copy from `offset` into `dst`, cut short at the end; how many bytes were copied.
    fn read(&self, offset: usize, dst: &mut [u8]) -> usize;
}

/// Bytes in memory: the initramfs's, or a host test's.
impl<T: AsRef<[u8]> + ?Sized> Image for T {
    fn len(&self) -> usize {
        self.as_ref().len()
    }

    fn read(&self, offset: usize, dst: &mut [u8]) -> usize {
        let Some(src) = self.as_ref().get(offset..) else { return 0 };
        let n = src.len().min(dst.len());
        dst[..n].copy_from_slice(&src[..n]);
        n
    }
}

/// An owned memory object: its frames read a word at a time, as a spawner may write them during
/// the load. Spawn refuses a borrowed one before the loader sees it.
impl Image for MemoryObject {
    fn len(&self) -> usize {
        self.size()
    }

    fn read(&self, offset: usize, dst: &mut [u8]) -> usize {
        self.copy_out(offset, dst)
    }
}

/// Why [`load_elf`] could not populate the address space.
#[derive(Debug, PartialEq, Eq)]
pub enum ElfLoadError {
    /// The slice ends before a required field, segment, or referenced file offset.
    Truncated,
    BadMagic,
    Not64Bit,
    NotLittleEndian,
    NotCurrentVersion,
    /// `e_machine` did not match the host architecture's
    /// [`crate::arch::abi::E_MACHINE`].
    WrongMachine,
    /// `e_type` was not `ET_EXEC`; `ET_DYN` (PIE) is rejected.
    NotExecutable,
    /// `PT_INTERP` is present. Dynamic linking is a userspace concern.
    HasInterpreter,
    /// A `PT_LOAD` segment violated `p_vaddr % PAGE == p_offset % PAGE`.
    BadSegmentAlignment,
    /// A `PT_LOAD` segment falls outside `[0, USER_MAP_END)`, has a
    /// non-canonical endpoint, or `p_filesz > p_memsz`.
    BadSegmentRange,
    /// `e_entry` is not in the user half: entering it would fault in the kernel.
    BadEntry,
    /// The `PT_LOAD`s claim more than [`MAX_LOAD_BYTES`] in all, are more than [`MAX_LOADS`], or
    /// their file bytes fill more pages than the image holds and one more each.
    TooLarge,
    /// Two `PT_LOAD` segments overlap (or one overlaps the initial
    /// stack region).
    SegmentOverlap,
    /// Any heap or page-table allocation failed.
    OutOfMemory,
}

/// Entry information returned by a successful [`load_elf`].
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct EntryInfo {
    pub entry_point: VirtAddr,
    pub stack_top: VirtAddr,
    /// The file bytes read into the segments' pages.
    pub file_bytes: u64,
}

/// Parse `image` as an ELF64 binary and populate `asp`, a space no CPU has loaded, with its
/// `PT_LOAD` segments and an initial stack VMA.
///
/// On success, returns the entry point, the page-aligned, exclusive stack top and the file bytes
/// read. On failure `asp` may be partially populated; the caller should drop it, which frees
/// every page made, as each segment's VMA is in the tree before its first page.
pub fn load_elf<I: Image + ?Sized>(asp: &mut AddressSpace, image: &I) -> Result<EntryInfo, ElfLoadError> {
    let mut header = [0u8; ELF64_EHDR_SIZE];
    if image.read(0, &mut header) < ELF64_EHDR_SIZE {
        return Err(ElfLoadError::Truncated);
    }
    let ehdr = parse_ehdr(&header)?;
    if ehdr.e_entry >= USER_VIRT_END {
        return Err(ElfLoadError::BadEntry);
    }

    // One page's bounce for the file bytes, taken before any page, so its refusal leaves nothing.
    let mut bounce = KVec::try_filled(0u8, PAGE_SIZE).map_err(|_| ElfLoadError::OutOfMemory)?;
    let mut load = Load { claimed: 0, file_pages: 0, segments: 0, file_bytes: 0 };
    // PT_INTERP rejects, PT_LOAD loads, the rest is ignored.
    for i in 0..ehdr.e_phnum {
        let off =
            ehdr.e_phoff.checked_add((i as u64).wrapping_mul(ELF64_PHDR_SIZE as u64)).ok_or(ElfLoadError::Truncated)?;
        let mut entry = [0u8; ELF64_PHDR_SIZE];
        let off = usize::try_from(off).map_err(|_| ElfLoadError::Truncated)?;
        if image.read(off, &mut entry) < ELF64_PHDR_SIZE {
            return Err(ElfLoadError::Truncated);
        }
        let phdr = parse_phdr(&entry, 0)?;
        match phdr.p_type {
            PT_INTERP => return Err(ElfLoadError::HasInterpreter),
            PT_LOAD => map_load_segment(asp, image, &phdr, &mut load, &mut bounce)?,
            _ => continue,
        }
    }

    // The stack VMA is reserved **lazily**: no frames now, each page is faulted in zeroed by
    // `AddressSpace::fault_in` on first touch. It is pure zero-fill with no loader-written
    // content (entry is register-based). PT_LOAD segments stay eager because the loader copies
    // file bytes into their frames.
    let stack_range = VAddrRange::new(VirtAddr::new(STACK_TOP - STACK_SIZE), VirtAddr::new(STACK_TOP))
        .expect("stack range constants are valid by construction");
    let stack_vma = KBox::try_new(Vma::new(stack_range, Protection::WRITE | Protection::USER))
        .map_err(|_| ElfLoadError::OutOfMemory)?;
    match asp.map_vma_lazy(stack_vma) {
        Ok(()) => {}
        // `map_vma_lazy` allocates nothing; the arm is for exhaustiveness over `MapError`.
        Err((_, MapError::OutOfMemory | MapError::NoRoom)) => return Err(ElfLoadError::OutOfMemory),
        Err((_, MapError::Overlap)) => return Err(ElfLoadError::SegmentOverlap),
        Err((_, MapError::NotCanonical | MapError::NotUserHalf)) => {
            unreachable!("stack range is fixed and validated at compile time")
        }
    }

    Ok(EntryInfo {
        entry_point: VirtAddr::new(ehdr.e_entry),
        stack_top: VirtAddr::new(STACK_TOP),
        file_bytes: load.file_bytes,
    })
}

/// What a load has taken so far, across its segments.
struct Load {
    /// Bytes the `PT_LOAD`s claim, page-rounded.
    claimed: u64,
    /// Pages holding file bytes, made at load.
    file_pages: u64,
    /// `PT_LOAD`s seen.
    segments: u64,
    /// File bytes read into pages.
    file_bytes: u64,
}

struct Ehdr {
    e_entry: u64,
    e_phoff: u64,
    e_phnum: u16,
}

struct Phdr {
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_filesz: u64,
    p_memsz: u64,
}

fn parse_ehdr(bytes: &[u8]) -> Result<Ehdr, ElfLoadError> {
    if bytes.len() < ELF64_EHDR_SIZE {
        return Err(ElfLoadError::Truncated);
    }
    if bytes[0..4] != ELF_MAGIC {
        return Err(ElfLoadError::BadMagic);
    }
    if bytes[4] != EI_CLASS_64 {
        return Err(ElfLoadError::Not64Bit);
    }
    if bytes[5] != EI_DATA_LSB {
        return Err(ElfLoadError::NotLittleEndian);
    }
    if bytes[6] != EI_VERSION_CURRENT {
        return Err(ElfLoadError::NotCurrentVersion);
    }
    let e_type = read_u16(bytes, 16)?;
    let e_machine = read_u16(bytes, 18)?;
    let e_entry = read_u64(bytes, 24)?;
    let e_phoff = read_u64(bytes, 32)?;
    let e_phentsize = read_u16(bytes, 54)?;
    let e_phnum = read_u16(bytes, 56)?;
    if e_machine != E_MACHINE {
        return Err(ElfLoadError::WrongMachine);
    }
    if e_type != E_TYPE_EXEC {
        return Err(ElfLoadError::NotExecutable);
    }
    // The spec says `e_phentsize` is the Phdr size; a missing table (zero `phnum`) is tolerated.
    if e_phnum != 0 && (e_phentsize as usize) != ELF64_PHDR_SIZE {
        return Err(ElfLoadError::Truncated);
    }
    Ok(Ehdr { e_entry, e_phoff, e_phnum })
}

fn parse_phdr(bytes: &[u8], off: usize) -> Result<Phdr, ElfLoadError> {
    if bytes.len() < off.checked_add(ELF64_PHDR_SIZE).ok_or(ElfLoadError::Truncated)? {
        return Err(ElfLoadError::Truncated);
    }
    Ok(Phdr {
        p_type: read_u32(bytes, off)?,
        p_flags: read_u32(bytes, off + 4)?,
        p_offset: read_u64(bytes, off + 8)?,
        p_vaddr: read_u64(bytes, off + 16)?,
        p_filesz: read_u64(bytes, off + 32)?,
        p_memsz: read_u64(bytes, off + 40)?,
    })
}

fn read_u16(bytes: &[u8], off: usize) -> Result<u16, ElfLoadError> {
    let slice: [u8; 2] = bytes
        .get(off..off.checked_add(2).ok_or(ElfLoadError::Truncated)?)
        .and_then(|s| s.try_into().ok())
        .ok_or(ElfLoadError::Truncated)?;
    Ok(u16::from_le_bytes(slice))
}

fn read_u32(bytes: &[u8], off: usize) -> Result<u32, ElfLoadError> {
    let slice: [u8; 4] = bytes
        .get(off..off.checked_add(4).ok_or(ElfLoadError::Truncated)?)
        .and_then(|s| s.try_into().ok())
        .ok_or(ElfLoadError::Truncated)?;
    Ok(u32::from_le_bytes(slice))
}

fn read_u64(bytes: &[u8], off: usize) -> Result<u64, ElfLoadError> {
    let slice: [u8; 8] = bytes
        .get(off..off.checked_add(8).ok_or(ElfLoadError::Truncated)?)
        .and_then(|s| s.try_into().ok())
        .ok_or(ElfLoadError::Truncated)?;
    Ok(u64::from_le_bytes(slice))
}

fn map_load_segment<I: Image + ?Sized>(
    asp: &mut AddressSpace,
    image: &I,
    phdr: &Phdr,
    load: &mut Load,
    bounce: &mut [u8],
) -> Result<(), ElfLoadError> {
    let page = PAGE_SIZE as u64;

    // `p_vaddr % PAGE == p_offset % PAGE`, which the System V ABI asks of a loadable segment.
    if (phdr.p_vaddr % page) != (phdr.p_offset % page) {
        return Err(ElfLoadError::BadSegmentAlignment);
    }
    if phdr.p_filesz > phdr.p_memsz {
        return Err(ElfLoadError::BadSegmentRange);
    }

    // Page-aligned range covering `[p_vaddr, p_vaddr + p_memsz)`.
    let v_end = phdr.p_vaddr.checked_add(phdr.p_memsz).ok_or(ElfLoadError::BadSegmentRange)?;
    let aligned_start = phdr.p_vaddr & !(page - 1);
    let aligned_end = v_end.checked_add(page - 1).ok_or(ElfLoadError::BadSegmentRange)? & !(page - 1);
    load.claimed = load.claimed.saturating_add(aligned_end.saturating_sub(aligned_start));
    if load.claimed > MAX_LOAD_BYTES {
        return Err(ElfLoadError::TooLarge);
    }
    let range = VAddrRange::new(VirtAddr::new(aligned_start), VirtAddr::new(aligned_end))
        .ok_or(ElfLoadError::BadSegmentRange)?;
    let file_end = phdr.p_offset.checked_add(phdr.p_filesz).ok_or(ElfLoadError::Truncated)?;
    if file_end > image.len() as u64 {
        return Err(ElfLoadError::Truncated);
    }

    // **The pages made now are bounded by the image**: the loader runs as a system call does, with
    // interrupts masked, and segments may name one file range many times. A segment's file bytes
    // span at most one page more than they fill, so the image's pages and one a segment, of at
    // most `MAX_LOADS`.
    let file_vend = phdr.p_vaddr + phdr.p_filesz;
    let file_pages = if phdr.p_filesz == 0 { 0 } else { (file_vend.div_ceil(page) * page - aligned_start) / page };
    load.segments += 1;
    load.file_pages += file_pages;
    if load.segments > MAX_LOADS || load.file_pages > (image.len() as u64).div_ceil(page) + load.segments {
        return Err(ElfLoadError::TooLarge);
    }

    let mut prot = Protection::USER;
    if phdr.p_flags & PF_W != 0 {
        prot = prot | Protection::WRITE;
    }
    if phdr.p_flags & PF_X != 0 {
        prot = prot | Protection::EXEC;
    }

    // Reserved lazily, so its `.bss` is zeroed on first touch, and in the tree before its first
    // page, so a load refused part way frees every page as the space drops.
    let vma = KBox::try_new(Vma::new(range, prot)).map_err(|_| ElfLoadError::OutOfMemory)?;
    match asp.map_vma_lazy(vma) {
        Ok(()) => {}
        Err((_, MapError::OutOfMemory | MapError::NoRoom)) => return Err(ElfLoadError::OutOfMemory),
        Err((_, MapError::Overlap)) => return Err(ElfLoadError::SegmentOverlap),
        Err((_, MapError::NotCanonical | MapError::NotUserHalf)) => {
            return Err(ElfLoadError::BadSegmentRange);
        }
    }

    // Each page holding file bytes: a zeroed frame, its share of the file read in, then installed.
    for i in 0..file_pages {
        let va = aligned_start + i * page;
        let (lo, hi) = (va.max(phdr.p_vaddr), (va + page).min(file_vend));
        let n = (hi - lo) as usize;
        let from = (phdr.p_offset + (lo - phdr.p_vaddr)) as usize;
        if image.read(from, &mut bounce[..n]) < n {
            return Err(ElfLoadError::Truncated);
        }
        let frame = Frame::alloc_zeroed().ok_or(ElfLoadError::OutOfMemory)?;
        frame.view().write((lo - va) as usize, &bounce[..n]);
        asp.install_page(VirtAddr::new(va), frame, prot).map_err(|e| match e {
            MapError::Overlap => ElfLoadError::SegmentOverlap,
            MapError::OutOfMemory | MapError::NoRoom => ElfLoadError::OutOfMemory,
            MapError::NotCanonical | MapError::NotUserHalf => ElfLoadError::BadSegmentRange,
        })?;
        load.file_bytes += n as u64;
    }
    Ok(())
}

/// A one-page image that loads, for a host test that needs a process made from one.
#[cfg(test)]
pub(crate) fn a_test_image() -> std::vec::Vec<u8> {
    tests::ElfBuilder::new().load_segment(0x40_0000, PF_X, std::vec![0xF4], 1).build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::heap;
    use crate::mm::test_support::init_global_heap;

    pub(super) struct ElfBuilder {
        segments: Vec<TestSegment>,
        e_type: u16,
        e_machine: u16,
        e_class: u8,
        e_data: u8,
        e_version: u8,
        e_entry: u64,
    }

    struct TestSegment {
        p_type: u32,
        p_flags: u32,
        p_vaddr: u64,
        p_memsz: u64,
        data: Vec<u8>,
    }

    impl ElfBuilder {
        pub(super) fn new() -> Self {
            Self {
                segments: Vec::new(),
                e_type: E_TYPE_EXEC,
                e_machine: E_MACHINE,
                e_class: EI_CLASS_64,
                e_data: EI_DATA_LSB,
                e_version: EI_VERSION_CURRENT,
                e_entry: 0x400000,
            }
        }

        fn entry(mut self, v: u64) -> Self {
            self.e_entry = v;
            self
        }
        fn e_type(mut self, v: u16) -> Self {
            self.e_type = v;
            self
        }
        fn machine(mut self, v: u16) -> Self {
            self.e_machine = v;
            self
        }
        fn class(mut self, v: u8) -> Self {
            self.e_class = v;
            self
        }
        fn data(mut self, v: u8) -> Self {
            self.e_data = v;
            self
        }
        fn version(mut self, v: u8) -> Self {
            self.e_version = v;
            self
        }

        pub(super) fn load_segment(mut self, p_vaddr: u64, p_flags: u32, data: Vec<u8>, p_memsz: u64) -> Self {
            self.segments.push(TestSegment { p_type: PT_LOAD, p_flags, p_vaddr, p_memsz, data });
            self
        }
        fn interp_segment(mut self, p_vaddr: u64) -> Self {
            self.segments.push(TestSegment { p_type: PT_INTERP, p_flags: 0, p_vaddr, p_memsz: 0, data: Vec::new() });
            self
        }

        pub(super) fn build(self) -> Vec<u8> {
            // Layout: Ehdr | Phdrs | padding | seg0 | seg1 | ...; each segment's offset matches
            // its `p_vaddr` mod PAGE (the ELF alignment rule).
            let phdr_count = self.segments.len();
            let phdr_bytes = phdr_count * ELF64_PHDR_SIZE;
            let mut bytes = vec![0; ELF64_EHDR_SIZE + phdr_bytes];

            let mut seg_offsets = Vec::with_capacity(phdr_count);
            for seg in &self.segments {
                let target = (seg.p_vaddr as usize) & 0xFFF;
                while bytes.len() & 0xFFF != target {
                    bytes.push(0);
                }
                let offset = bytes.len();
                bytes.extend_from_slice(&seg.data);
                seg_offsets.push(offset as u64);
            }

            bytes[0..4].copy_from_slice(&ELF_MAGIC);
            bytes[4] = self.e_class;
            bytes[5] = self.e_data;
            bytes[6] = self.e_version;
            bytes[16..18].copy_from_slice(&self.e_type.to_le_bytes());
            bytes[18..20].copy_from_slice(&self.e_machine.to_le_bytes());
            bytes[20..24].copy_from_slice(&1u32.to_le_bytes()); // e_version
            bytes[24..32].copy_from_slice(&self.e_entry.to_le_bytes());
            bytes[32..40].copy_from_slice(&(ELF64_EHDR_SIZE as u64).to_le_bytes()); // e_phoff
            bytes[52..54].copy_from_slice(&(ELF64_EHDR_SIZE as u16).to_le_bytes()); // e_ehsize
            bytes[54..56].copy_from_slice(&(ELF64_PHDR_SIZE as u16).to_le_bytes()); // e_phentsize
            bytes[56..58].copy_from_slice(&(phdr_count as u16).to_le_bytes()); // e_phnum

            for (i, seg) in self.segments.iter().enumerate() {
                let base = ELF64_EHDR_SIZE + i * ELF64_PHDR_SIZE;
                bytes[base..base + 4].copy_from_slice(&seg.p_type.to_le_bytes());
                bytes[base + 4..base + 8].copy_from_slice(&seg.p_flags.to_le_bytes());
                bytes[base + 8..base + 16].copy_from_slice(&seg_offsets[i].to_le_bytes());
                bytes[base + 16..base + 24].copy_from_slice(&seg.p_vaddr.to_le_bytes());
                bytes[base + 32..base + 40].copy_from_slice(&(seg.data.len() as u64).to_le_bytes()); // p_filesz
                bytes[base + 40..base + 48].copy_from_slice(&seg.p_memsz.to_le_bytes());
                bytes[base + 48..base + 56].copy_from_slice(&(PAGE_SIZE as u64).to_le_bytes()); // p_align
            }

            bytes
        }
    }

    fn read_user_byte(asp: &AddressSpace, virt: VirtAddr) -> u8 {
        let phys = asp.translate(virt).expect("address must be mapped for the test to read it");
        // SAFETY: a page `translate` found mapped, read through the HHDM.
        unsafe { *((phys.as_u64() + heap::hhdm_offset()) as *const u8) }
    }

    #[test]
    fn truncated_input_rejected() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        assert_eq!(load_elf(&mut asp, &[]), Err(ElfLoadError::Truncated));
        assert_eq!(load_elf(&mut asp, &[0u8; 32]), Err(ElfLoadError::Truncated));
    }

    #[test]
    fn bad_magic_rejected() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bad = vec![0x42; ELF64_EHDR_SIZE];
        assert_eq!(load_elf(&mut asp, &bad), Err(ElfLoadError::BadMagic));
    }

    #[test]
    fn wrong_class_or_data_or_version_rejected() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new().class(1).build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::Not64Bit));
        let bytes = ElfBuilder::new().data(2).build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::NotLittleEndian));
        let bytes = ElfBuilder::new().version(0).build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::NotCurrentVersion));
    }

    #[test]
    fn wrong_machine_or_type_rejected() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new().machine(E_MACHINE.wrapping_add(1)).build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::WrongMachine));
        let bytes = ElfBuilder::new().e_type(3).build(); // ET_DYN
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::NotExecutable));
    }

    #[test]
    fn pt_interp_rejected() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new().interp_segment(0x500000).build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::HasInterpreter));
    }

    #[test]
    fn single_load_segment_maps_and_copies_bytes() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        // Page-aligned base, 0x80 bytes of file, 0x100 memsz so there is BSS to check.
        let mut content = Vec::with_capacity(0x80);
        for i in 0..0x80 {
            content.push((i as u8).wrapping_mul(7));
        }
        let bytes = ElfBuilder::new().entry(0x400010).load_segment(0x400000, PF_R, content.clone(), 0x100).build();

        let info = load_elf(&mut asp, &bytes).expect("load must succeed");
        assert_eq!(info.entry_point, VirtAddr::new(0x400010));
        assert_eq!(info.stack_top, VirtAddr::new(STACK_TOP));

        for i in 0..0x80u64 {
            let got = read_user_byte(&asp, VirtAddr::new(0x400000 + i));
            assert_eq!(got, content[i as usize], "mismatch at byte {i}");
        }
        for i in 0x80u64..0x100 {
            let got = read_user_byte(&asp, VirtAddr::new(0x400000 + i));
            assert_eq!(got, 0, "BSS byte {i:#x} should be zero");
        }
    }

    #[test]
    fn segment_with_non_zero_in_page_offset_copies_correctly() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        // `p_vaddr` 0x400100 with a matching file offset: bytes 0x100..0x180 of the first page
        // hold the content.
        let mut content = Vec::new();
        for i in 0..0x80 {
            content.push(0xA0 | (i as u8));
        }
        let bytes =
            ElfBuilder::new().entry(0x400100).load_segment(0x400100, PF_R | PF_W, content.clone(), 0x80).build();
        load_elf(&mut asp, &bytes).expect("load must succeed");

        // Bytes below `p_vaddr` in the first page are zero.
        for i in 0..0x100u64 {
            let got = read_user_byte(&asp, VirtAddr::new(0x400000 + i));
            assert_eq!(got, 0, "pre-segment byte {i:#x} should be zero");
        }
        for i in 0..0x80u64 {
            let got = read_user_byte(&asp, VirtAddr::new(0x400100 + i));
            assert_eq!(got, content[i as usize]);
        }
    }

    #[test]
    fn multi_page_segment_spans_correctly() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let size = (PAGE_SIZE as u64) + 0x200;
        let mut content = Vec::with_capacity(size as usize);
        for i in 0..size {
            content.push((i & 0xFF) as u8);
        }
        let bytes = ElfBuilder::new().load_segment(0x400000, PF_R | PF_W, content.clone(), size).build();
        load_elf(&mut asp, &bytes).expect("load must succeed");

        let probes: &[u64] = &[0, (PAGE_SIZE as u64) - 1, PAGE_SIZE as u64, size - 1];
        for &off in probes {
            let got = read_user_byte(&asp, VirtAddr::new(0x400000 + off));
            assert_eq!(got, content[off as usize], "mismatch at offset {off:#x}");
        }
    }

    #[test]
    fn segment_alignment_violation_rejected() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        // Mismatched `p_offset` / `p_vaddr` mod PAGE.
        let mut bytes = ElfBuilder::new().load_segment(0x400000, PF_R, vec![0u8; 4], 4).build();
        let phdr_base = ELF64_EHDR_SIZE;
        let bad_vaddr = 0x400123u64;
        bytes[phdr_base + 16..phdr_base + 24].copy_from_slice(&bad_vaddr.to_le_bytes());
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::BadSegmentAlignment));
    }

    #[test]
    fn segment_in_kernel_half_rejected() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new().load_segment(0xFFFF_8000_0000_0000, PF_R, vec![0u8; 4], 4).build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::BadSegmentRange));
    }

    #[test]
    fn overlapping_segments_rejected() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new()
            .load_segment(0x400000, PF_R, vec![0u8; 0x100], 0x100)
            .load_segment(0x400500, PF_R | PF_W, vec![0u8; 0x100], 0x100)
            .build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::SegmentOverlap));
    }

    #[test]
    fn stack_vma_is_reserved_lazily_at_fixed_top_of_user_space() {
        use crate::mm::addr_space::FaultIn;
        use crate::mm::vmm::FaultAccess;
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new().load_segment(0x400000, PF_R | PF_W, vec![0xCC; 0x40], 0x40).build();
        let info = load_elf(&mut asp, &bytes).expect("load must succeed");
        assert_eq!(info.stack_top, VirtAddr::new(STACK_TOP));

        // Lazily reserved: nothing translates until first touch.
        let last_stack_byte = VirtAddr::new(STACK_TOP - 1);
        let first_stack_byte = VirtAddr::new(STACK_TOP - STACK_SIZE);
        assert!(asp.translate(last_stack_byte).is_none(), "stack must be demand-paged, not eagerly backed");

        // Faulting a page in yields a zero-filled page; an untouched page stays unbacked.
        assert_eq!(asp.fault_in(last_stack_byte, FaultAccess::Write), FaultIn::Mapped);
        assert_eq!(read_user_byte(&asp, last_stack_byte), 0);
        assert!(asp.translate(first_stack_byte).is_none(), "an untouched stack page must remain unbacked");
    }

    #[test]
    fn a_program_header_offset_at_the_top_of_the_range_is_truncated() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let mut bytes = ElfBuilder::new().load_segment(0x400000, PF_R, vec![0u8; 4], 4).build();
        for phoff in [u64::MAX - 8, u64::MAX - 55, u64::MAX] {
            bytes[32..40].copy_from_slice(&phoff.to_le_bytes());
            assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::Truncated), "e_phoff {phoff:#x}");
        }
    }

    #[test]
    fn an_entry_outside_the_user_half_is_refused() {
        init_global_heap();
        for (entry, want) in [
            (USER_VIRT_END - 1, Ok(VirtAddr::new(USER_VIRT_END - 1))),
            (USER_VIRT_END, Err(ElfLoadError::BadEntry)),
            (0xFFFF_8000_0000_0000, Err(ElfLoadError::BadEntry)),
        ] {
            let mut asp = AddressSpace::new().unwrap();
            let bytes = ElfBuilder::new().entry(entry).load_segment(0x400000, PF_R, vec![0u8; 4], 4).build();
            assert_eq!(load_elf(&mut asp, &bytes).map(|i| i.entry_point), want, "entry {entry:#x}");
        }
    }

    #[test]
    fn a_segment_in_the_top_page_of_the_user_half_is_refused() {
        init_global_heap();
        let top = USER_VIRT_END - PAGE_SIZE as u64;
        for (at, want) in [(top - PAGE_SIZE as u64, Ok(())), (top, Err(ElfLoadError::BadSegmentRange))] {
            let mut asp = AddressSpace::new().unwrap();
            let bytes = ElfBuilder::new().load_segment(at, PF_R | PF_X, vec![0x0f, 0x05], 2).build();
            assert_eq!(load_elf(&mut asp, &bytes).map(|_| ()), want, "a segment at {at:#x}");
        }
    }

    #[test]
    fn an_image_whose_segments_claim_more_than_the_budget_is_refused() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new().load_segment(0x400000, PF_R | PF_W, vec![], 1 << 40).build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::TooLarge));
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new()
            .load_segment(0x400000, PF_R, vec![0u8; 4], 4)
            .load_segment(0x1000_0000, PF_R | PF_W, vec![], MAX_LOAD_BYTES)
            .build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::TooLarge), "a page past it, over two segments");
    }

    #[test]
    fn a_segment_with_more_file_than_memory_or_past_the_image_is_refused() {
        init_global_heap();
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new().load_segment(0x400000, PF_R, vec![1u8; 8], 4).build();
        assert_eq!(load_elf(&mut asp, &bytes), Err(ElfLoadError::BadSegmentRange));
        let mut asp = AddressSpace::new().unwrap();
        let bytes = ElfBuilder::new().load_segment(0x400000, PF_R, vec![1u8; 8], 8).build();
        assert_eq!(load_elf(&mut asp, &bytes[..bytes.len() - 1]), Err(ElfLoadError::Truncated));
    }

    #[test]
    fn a_segment_is_writable_or_executable_only_as_its_flags_say() {
        init_global_heap();
        for (flags, write, exec) in [(PF_R, false, false), (PF_R | PF_W, true, false), (PF_R | PF_X, false, true)] {
            let mut asp = AddressSpace::new().unwrap();
            let bytes = ElfBuilder::new().load_segment(0x400000, flags, vec![0u8; 4], 4).build();
            load_elf(&mut asp, &bytes).unwrap();
            let prot = asp.unmap_at(VirtAddr::new(0x400000)).unwrap().vma().unwrap().prot;
            assert_eq!(prot.contains(Protection::WRITE), write, "flags {flags:#x}");
            assert_eq!(prot.contains(Protection::EXEC), exec, "flags {flags:#x}");
        }
    }

    /// The ELF `PF_R` bit; the loader ignores it, but realistic test ELFs set it on every `PT_LOAD`.
    const PF_R: u32 = 4;

    /// Bytes each a function of their position, so a byte read from the wrong place shows.
    fn pattern(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i as u8) ^ ((i >> 8) as u8).wrapping_mul(31)).collect()
    }

    /// Program header `i`'s field at `at` (8 bytes), written as `v`.
    fn patch_phdr(bytes: &mut [u8], i: usize, at: usize, v: u64) {
        let base = ELF64_EHDR_SIZE + i * ELF64_PHDR_SIZE + at;
        bytes[base..base + 8].copy_from_slice(&v.to_le_bytes());
    }

    /// **An image in a memory object loads as the same bytes in a slice do**: a segment whose file
    /// bytes start mid-page and cross the object's frames, each byte where its offset puts it.
    #[test]
    fn an_image_in_a_memory_object_loads_every_byte_where_its_offset_puts_it() {
        init_global_heap();
        let data = pattern(3 * PAGE_SIZE + 100);
        let bytes = ElfBuilder::new().load_segment(0x40_0123, PF_R | PF_W, data.clone(), data.len() as u64).build();
        let object = MemoryObject::try_new_filled(&bytes).unwrap();
        let mut asp = AddressSpace::new().unwrap();
        let info = load_elf(&mut asp, &*object).expect("loads from its object");
        assert_eq!(info.file_bytes, data.len() as u64);
        for (i, &want) in data.iter().enumerate() {
            assert_eq!(read_user_byte(&asp, VirtAddr::new(0x40_0123 + i as u64)), want, "byte {i}");
        }
        assert_eq!(asp.held().now, 4, "the four pages the file bytes touch");
    }

    /// **A segment's `.bss` is lazy**: its pages past the file bytes are not made at load, and fault
    /// in zero; the last file page's tail is zero.
    #[test]
    fn a_segments_bss_is_not_made_at_load_and_faults_in_zero() {
        use crate::mm::addr_space::FaultIn;
        use crate::mm::vmm::FaultAccess;
        init_global_heap();
        let data = pattern(PAGE_SIZE + PAGE_SIZE / 2);
        let bytes = ElfBuilder::new().load_segment(0x40_0000, PF_R | PF_W, data.clone(), 5 * PAGE_SIZE as u64).build();
        let mut asp = AddressSpace::new().unwrap();
        load_elf(&mut asp, &bytes).unwrap();
        assert_eq!(asp.held().now, 2, "only the pages holding file bytes");
        for page in 2..5u64 {
            assert!(asp.translate(VirtAddr::new(0x40_0000 + page * PAGE_SIZE as u64)).is_none(), "page {page}");
        }
        for i in data.len()..2 * PAGE_SIZE {
            assert_eq!(read_user_byte(&asp, VirtAddr::new(0x40_0000 + i as u64)), 0, "the file page's tail, {i}");
        }
        let bss = VirtAddr::new(0x40_0000 + 3 * PAGE_SIZE as u64);
        assert_eq!(asp.fault_in(bss, FaultAccess::Write), FaultIn::Mapped);
        assert_eq!(read_user_byte(&asp, bss), 0);
    }

    /// **A 200 MiB `.bss` is taken for its one file page**, as it is lazy, inside the 256 MiB budget.
    #[test]
    fn a_large_bss_inside_the_budget_costs_only_its_file_page() {
        init_global_heap();
        let bytes = ElfBuilder::new().load_segment(0x1000_0000, PF_R | PF_W, vec![7u8; 16], 200 << 20).build();
        let mut asp = AddressSpace::new().unwrap();
        load_elf(&mut asp, &bytes).expect("lazy, so taken");
        assert_eq!(asp.held().now, 1);
    }

    /// **One file range named again and again is refused** past the image's pages and one a
    /// segment, as is a load of more than `MAX_LOADS` segments.
    #[test]
    fn the_pages_made_at_load_are_bounded_by_the_image() {
        init_global_heap();
        let data = pattern(3 * PAGE_SIZE);
        let same_range = |n: usize| {
            let mut b = ElfBuilder::new();
            for i in 0..n {
                b = b.load_segment(0x1000_0000 + (i as u64) * 0x10_0000, PF_R, data.clone(), data.len() as u64);
            }
            let mut bytes = b.build();
            let first = u64::from_le_bytes(bytes[ELF64_EHDR_SIZE + 8..ELF64_EHDR_SIZE + 16].try_into().unwrap());
            for i in 1..n {
                patch_phdr(&mut bytes, i, 8, first);
            }
            bytes.truncate(first as usize + data.len());
            bytes
        };
        let mut asp = AddressSpace::new().unwrap();
        load_elf(&mut asp, &same_range(1)).expect("its own bytes once");
        let mut asp = AddressSpace::new().unwrap();
        assert_eq!(load_elf(&mut asp, &same_range(3)), Err(ElfLoadError::TooLarge), "the same three pages thrice");
        let small = |n: u64| {
            let mut b = ElfBuilder::new();
            for i in 0..n {
                b = b.load_segment(0x1000_0000 + i * 0x2000, PF_R, vec![1u8; 8], 8);
            }
            b.build()
        };
        let mut asp = AddressSpace::new().unwrap();
        load_elf(&mut asp, &small(MAX_LOADS)).expect("as many segments as a load may have");
        let mut asp = AddressSpace::new().unwrap();
        assert_eq!(load_elf(&mut asp, &small(MAX_LOADS + 1)), Err(ElfLoadError::TooLarge));
    }

    /// **An image as the link script makes one loads**: its first segment from file offset 0, its
    /// ELF and program headers inside its text, as `__ehdr_start` needs.
    #[test]
    fn an_image_with_its_headers_inside_its_text_loads() {
        init_global_heap();
        let mut bytes = ElfBuilder::new().load_segment(0x40_0000, PF_R | PF_X, pattern(256), 256).build();
        let len = bytes.len() as u64;
        patch_phdr(&mut bytes, 0, 8, 0);
        patch_phdr(&mut bytes, 0, 32, len);
        patch_phdr(&mut bytes, 0, 40, len);
        let mut asp = AddressSpace::new().unwrap();
        load_elf(&mut asp, &bytes).expect("headers and text, one segment");
        let magic: Vec<u8> = (0..4).map(|i| read_user_byte(&asp, VirtAddr::new(0x40_0000 + i))).collect();
        assert_eq!(magic, ELF_MAGIC);
    }

    /// An image that answers a header's second read with a different table, as a spawner writing
    /// its image during the load would.
    struct Changing {
        bytes: Vec<u8>,
        reads: core::cell::RefCell<Vec<(usize, usize)>>,
    }

    impl Image for Changing {
        fn len(&self) -> usize {
            self.bytes.len()
        }

        fn read(&self, offset: usize, dst: &mut [u8]) -> usize {
            let n = self.bytes.read(offset, dst);
            let header = matches!(dst.len(), ELF64_EHDR_SIZE | ELF64_PHDR_SIZE);
            let again = self.reads.borrow().contains(&(offset, dst.len()));
            self.reads.borrow_mut().push((offset, dst.len()));
            if header && again {
                dst.fill(0xFF);
            }
            n
        }
    }

    /// **Every field a bound depends on is read once**: an image whose headers read differently a
    /// second time loads as its first reading says.
    #[test]
    fn the_headers_are_read_once() {
        init_global_heap();
        let bytes = ElfBuilder::new()
            .load_segment(0x40_0000, PF_R, pattern(64), 64)
            .load_segment(0x50_0000, PF_R | PF_W, pattern(32), 4096)
            .build();
        let image = Changing { bytes, reads: core::cell::RefCell::new(Vec::new()) };
        let mut asp = AddressSpace::new().unwrap();
        load_elf(&mut asp, &image).expect("as its first reading says");
        let reads = image.reads.borrow();
        let once = |at| reads.iter().filter(|&&r| r == at).count();
        assert_eq!(once((0, ELF64_EHDR_SIZE)), 1, "the ELF header");
        for i in 0..2 {
            assert_eq!(once((ELF64_EHDR_SIZE + i * ELF64_PHDR_SIZE, ELF64_PHDR_SIZE)), 1, "program header {i}");
        }
    }

    /// **Every frame of a load refused in turn**: each refusal is `OutOfMemory`, and the space,
    /// dropped, frees every page the load made.
    #[test]
    fn a_load_refused_at_each_frame_frees_what_it_made() {
        use crate::mm::frame::fail_frames_after;
        init_global_heap();
        let bytes = ElfBuilder::new()
            .load_segment(0x40_0000, PF_R | PF_X, pattern(2 * PAGE_SIZE), 2 * PAGE_SIZE as u64)
            .load_segment(0x60_0000, PF_R | PF_W, pattern(PAGE_SIZE + 9), 8 * PAGE_SIZE as u64)
            .build();
        let mut refusals = 0;
        for n in 0.. {
            let mut asp = AddressSpace::new().unwrap();
            fail_frames_after(Some(n));
            let loaded = load_elf(&mut asp, &bytes);
            fail_frames_after(None);
            if loaded.is_ok() {
                break;
            }
            assert_eq!(loaded, Err(ElfLoadError::OutOfMemory), "refused at frame {n}");
            refusals += 1;
            let made = asp.held().now;
            let freed = heap::frames_freed_by_this_thread();
            drop(asp);
            assert!(heap::frames_freed_by_this_thread() - freed > made, "refused at frame {n}: its {made} pages freed");
        }
        assert!(refusals >= 4, "each data page and the tables were refused in turn: {refusals}");
    }
}
