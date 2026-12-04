//! A thread's TLS block from the program's `PT_TLS`, as x86-64 lays one out (variant II): the template's
//! copy just below the thread pointer, and at the pointer a word holding itself, which `fs:0` reads.

use libkern::KError;

use crate::error::{Error, Result};
use crate::handle::MapReadWrite;
use crate::memory::Mapping;
use crate::thread::set_tls_base;

const PT_TLS: u32 = 7;
const PAGE: usize = 4096;
/// The thread pointer's word, the block's last.
const POINTER: usize = 8;

/// A program's TLS template: `image_len` initial bytes at `image`, in a block of `size` bytes
/// aligned to `align`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Template {
    /// Where the initial bytes are, in this program's memory.
    pub image: u64,
    /// How many there are; the rest of `size` starts zero.
    pub image_len: usize,
    /// The bytes a thread's copy takes.
    pub size: usize,
    /// What its start is aligned to.
    pub align: usize,
}

impl Template {
    /// The non-empty `PT_TLS` among the `count` program headers of `entry` bytes each in `headers`.
    pub fn from_headers(headers: &[u8], count: usize, entry: usize) -> Option<Template> {
        let field = |at: usize, len: usize| headers.get(at..at + len);
        let word = |at: usize| field(at, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()) as usize);
        (0..count).map(|i| i * entry).find_map(|at| {
            let kind = field(at, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))?;
            let template = Template {
                image: word(at + 16)? as u64,
                image_len: word(at + 32)?,
                size: word(at + 40)?,
                align: word(at + 48)?,
            };
            (kind == PT_TLS && template.size > 0 && template.image_len <= template.size).then_some(template)
        })
    }

    /// This program's template, from its ELF header.
    /// # Safety
    /// `ehdr` is this program's ELF header as loaded, its program headers with it (`__ehdr_start`).
    pub unsafe fn of_program(ehdr: *const u8) -> Option<Template> {
        // SAFETY: the ELF header's fields, at their offsets in the 64-byte header `ehdr` names.
        let (phoff, entry, count) = unsafe {
            let at = |offset: usize| ehdr.add(offset);
            let phoff = core::ptr::read_unaligned(at(0x20) as *const u64) as usize;
            (
                phoff,
                core::ptr::read_unaligned(at(0x36) as *const u16),
                core::ptr::read_unaligned(at(0x38) as *const u16),
            )
        };
        let (entry, count) = (entry as usize, count as usize);
        // SAFETY: the program headers, loaded after the ELF header, `count` of `entry` bytes.
        let headers = unsafe { core::slice::from_raw_parts(ehdr.add(phoff), count * entry) };
        Template::from_headers(headers, count, entry)
    }

    /// Where a block's copy starts, its thread pointer, and its bytes: the linker reaches the copy at
    /// the pointer less `size` rounded up to the template's alignment, which with the pointer's word
    /// aligns the pointer. `None` for an alignment past a page, which a mapping's start may miss, or
    /// an image longer than the block.
    pub fn layout(&self) -> Option<(usize, usize, usize)> {
        if self.image_len > self.size {
            return None;
        }
        let align = self.align.max(1);
        if !align.is_power_of_two() || align > PAGE {
            return None;
        }
        let below = self.size.checked_add(align - 1)? & !(align - 1);
        let word = align.max(POINTER);
        let pointer = below.checked_add(word - 1)? & !(word - 1);
        Some((pointer - below, pointer, pointer.checked_add(POINTER)?))
    }

    /// **Write a block of this template at `at`**, where [`layout`](Self::layout)'s bytes start: its
    /// initial bytes copied and the pointer's word its own. The thread pointer; `None`, writing
    /// nothing, for a template with no layout.
    /// # Safety
    /// `at` starts that many writable bytes, zero, aligned to the template's alignment and to 8, that
    /// nothing else uses meanwhile; and `self.image` names `self.image_len` readable bytes nothing
    /// writes meanwhile: the program's own template.
    pub unsafe fn write_block(&self, at: *mut u8) -> Option<u64> {
        let (image_at, pointer, _) = self.layout()?;
        // SAFETY: both writes lie in the block, as this fn's contract says, and the word's offset is
        // a multiple of 8 from a start aligned to 8.
        unsafe {
            core::ptr::copy_nonoverlapping(self.image as *const u8, at.add(image_at), self.image_len);
            let word = at.add(pointer).cast::<u64>();
            word.write(word as u64);
            Some(word as u64)
        }
    }
}

/// A thread's TLS block, in anonymous memory mapped for as long as it lives.
pub struct Block {
    _mapping: Mapping<MapReadWrite>,
    pointer: u64,
}

impl Block {
    /// A block of `template`: its initial bytes copied, the rest zero, the pointer's word its own.
    /// # Safety
    /// `template.image` names `template.image_len` readable bytes nothing writes meanwhile: the
    /// program's own template.
    pub unsafe fn new(template: &Template) -> Result<Block> {
        let refused = || Error::from(KError::InvalidArgument);
        let (_, _, len) = template.layout().ok_or_else(refused)?;
        let mut mapping = Mapping::anonymous(len)?;
        // SAFETY: a fresh mapping of `len` zero bytes, its start a page, past any alignment the
        // layout takes; the image as this fn's contract says.
        let pointer = unsafe { template.write_block(mapping.as_mut_ptr()) }.ok_or_else(refused)?;
        Ok(Block { _mapping: mapping, pointer })
    }

    /// The thread pointer: the address the pointer's word holds, which the thread's TLS base is to be.
    pub fn pointer(&self) -> u64 {
        self.pointer
    }

    /// Make this the calling thread's TLS, for as long as the process lives: the main thread's,
    /// which nothing joins, and which ends only as the process does.
    /// # Safety
    /// Nothing on this thread holds a reference into the block its base named before.
    pub unsafe fn install_for_good(self) -> Result<()> {
        // SAFETY: the block is this thread's and stays mapped, forgotten below; as this fn says.
        unsafe { set_tls_base(self.pointer())? };
        core::mem::forget(self);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
