//! The allocator: libheap's engine, the one every Nitrox program's heap is.

use crate::alloc::{GlobalAlloc, Layout};

#[inline]
pub unsafe fn alloc(layout: Layout) -> *mut u8 {
    // SAFETY: the caller keeps `GlobalAlloc::alloc`'s contract.
    unsafe { libheap::Heap.alloc(layout) }
}

#[inline]
pub unsafe fn alloc_zeroed(layout: Layout) -> *mut u8 {
    // SAFETY: the caller keeps `GlobalAlloc::alloc_zeroed`'s contract.
    unsafe { libheap::Heap.alloc_zeroed(layout) }
}

#[inline]
pub unsafe fn dealloc(ptr: *mut u8, layout: Layout) {
    // SAFETY: the caller keeps `GlobalAlloc::dealloc`'s contract: `ptr` is this allocator's, of `layout`.
    unsafe { libheap::Heap.dealloc(ptr, layout) }
}

#[inline]
pub unsafe fn realloc(ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
    // SAFETY: the caller keeps `GlobalAlloc::realloc`'s contract.
    unsafe { libheap::Heap.realloc(ptr, layout, new_size) }
}
