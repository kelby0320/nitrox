//! Kernel heap facade: the single owner of the buddy allocator.
//!
//! The buddy allocator (`mm/buddy.rs`) is `!Sync`; this wraps it in a
//! `SpinLock<Option<BuddyAllocator>>`. The slab reaches it through [`BuddyPager`]. Order:
//! [`init_buddy`] once from `kernel_main`, then [`super::slab::slab_init`]; the buddy functions
//! panic before [`init_buddy`].

use core::sync::atomic::{AtomicU64, Ordering};

use crate::libkern::SpinLock;
use crate::libkern::lockrank::LockRank;
use crate::limine::MemoryMapResponse;
use crate::mm::PhysAddr;
use crate::mm::buddy::BuddyAllocator;

/// The single global buddy allocator. `None` until [`init_buddy`].
static BUDDY: SpinLock<Option<BuddyAllocator>> = SpinLock::new(LockRank::Buddy, None);

/// HHDM offset captured at init, read-only after; separate from `BUDDY` so it needs no lock.
static HHDM_OFFSET: AtomicU64 = AtomicU64::new(0);

/// Initialise the buddy allocator. Must be called exactly once, early in `kernel_main`.
///
/// # Safety
///
/// All the requirements of [`BuddyAllocator::new`] apply: `memory_map`
/// must be a valid Limine response and `hhdm_offset` must be the
/// bootloader's HHDM base.
pub unsafe fn init_buddy(memory_map: &MemoryMapResponse, hhdm_offset: u64) {
    let mut slot = BUDDY.lock();
    assert!(slot.is_none(), "heap::init_buddy called twice; the buddy allocator must be initialised exactly once");
    // SAFETY: forwarded from the caller per the function-level contract.
    let allocator = unsafe { BuddyAllocator::new(memory_map, hhdm_offset) };
    *slot = Some(allocator);
    HHDM_OFFSET.store(hhdm_offset, Ordering::Release);
}

/// Allocate `2^order` contiguous physical frames; `None` on OOM. Panics before [`init_buddy`].
pub(super) fn buddy_alloc(order: usize) -> Option<PhysAddr> {
    #[cfg(test)]
    if cfg!(miri) {
        return miri_frames::alloc(order);
    }
    let mut slot = BUDDY.lock();
    slot.as_mut().expect("heap::buddy_alloc called before init_buddy").alloc(order)
}

/// Return frames from [`buddy_alloc`]; `order` must match. Panics before [`init_buddy`].
///
/// # Safety
/// Given back once, the block is reached by nothing after: the buddy hands it out again.
pub(super) unsafe fn buddy_free(addr: PhysAddr, order: usize) {
    #[cfg(test)]
    FREED.with(|f| f.set(f.get() + (1 << order)));
    #[cfg(test)]
    if cfg!(miri) {
        return miri_frames::free(addr, order);
    }
    let mut slot = BUDDY.lock();
    let buddy = slot.as_mut().expect("heap::buddy_free called before init_buddy");
    // SAFETY: as this function's own contract.
    unsafe { buddy.free(addr, order) };
}

/// **Under Miri, each block is a host allocation of its own**, as each `kmalloc` is, so Miri sees a
/// frame used after its free: the buddy's leaked buffer stays live throughout.
#[cfg(test)]
mod miri_frames {
    use std::alloc::{Layout, alloc_zeroed, dealloc};

    use crate::mm::{PAGE_SIZE, PhysAddr};

    fn layout(order: usize) -> Layout {
        let size = PAGE_SIZE << order;
        Layout::from_size_align(size, size).expect("a block's layout")
    }

    pub(super) fn alloc(order: usize) -> Option<PhysAddr> {
        // SAFETY: a layout of at least a page.
        let block = unsafe { alloc_zeroed(layout(order)) };
        // Exposed, as an address the HHDM's casts turn back into a pointer.
        (!block.is_null()).then(|| PhysAddr::new(block.expose_provenance() as u64))
    }

    /// Give back `block`, which [`alloc`] made at `order`.
    pub(super) fn free(block: PhysAddr, order: usize) {
        // SAFETY: what `buddy_free`'s callers promise: a block `alloc` made at `order`, so with
        // this layout, given back once; a caller breaking that is what Miri reports here.
        unsafe { dealloc(core::ptr::with_exposed_provenance_mut(block.as_u64() as usize), layout(order)) }
    }
}

#[cfg(test)]
std::thread_local! {
    static FREED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Frames this thread has given back, for a test counting a leak or a double free: libtest gives
/// each test a thread of its own.
#[cfg(test)]
pub fn frames_freed_by_this_thread() -> usize {
    FREED.with(core::cell::Cell::get)
}

/// **The frames the buddy manages, and those free now**: `(0, 0)` before [`init_buddy`]. Frames
/// a host test under Miri takes are its host allocations, which the buddy never sees.
pub fn frames() -> (usize, usize) {
    BUDDY.lock().as_ref().map_or((0, 0), BuddyAllocator::frames)
}

/// HHDM offset captured at [`init_buddy`] time; `0` before init (no panic: the slab allocator
/// panics on its own `SLAB_INITIALISED`).
pub fn hhdm_offset() -> u64 {
    HHDM_OFFSET.load(Ordering::Acquire)
}

/// The buddy allocator as the slab sees it: [`HeapBuddy`] in production, a `LocalBuddy` over a
/// per-test `BuddyAllocator` in tests.
pub(super) trait BuddyPager {
    fn alloc(&self, order: usize) -> Option<PhysAddr>;
    /// # Safety
    /// As [`buddy_free`]'s, for a block this pager's `alloc` gave.
    unsafe fn free(&self, addr: PhysAddr, order: usize);
    fn hhdm_offset(&self) -> u64;
}

/// Production [`BuddyPager`] that routes through the static buddy.
pub(super) struct HeapBuddy;

impl BuddyPager for HeapBuddy {
    fn alloc(&self, order: usize) -> Option<PhysAddr> {
        buddy_alloc(order)
    }
    unsafe fn free(&self, addr: PhysAddr, order: usize) {
        // SAFETY: as this method's own contract.
        unsafe { buddy_free(addr, order) };
    }
    fn hhdm_offset(&self) -> u64 {
        hhdm_offset()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mm::PAGE_SIZE;

    #[test]
    fn hhdm_offset_is_zero_before_init() {
        // `HHDM_OFFSET` is process-global and `init_global_heap` sets it, to 0: this holds only
        // while every host caller of `init_buddy` passes 0.
        let _ = PAGE_SIZE;
        assert_eq!(hhdm_offset(), 0);
    }
}
