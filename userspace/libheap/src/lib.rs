//! `libheap` — the freeing userspace heap, the `#[global_allocator]` backing `extern crate alloc`
//! for `no_std` userspace. Design contract: `docs/architecture/libheap.md`.
//!
//! Small allocations round up to a size class carved from **arenas**, a freed slot going back to its
//! class's LIFO freelist; a large one gets a mapping of its own, unmapped on free. **Two sources**:
//! [`Heap`]'s committed `MemoryObject`s, native programs', and [`LazyHeap`]'s lazy memory, `std`'s.
//!
//! [`HeapEngine`] is the reusable allocator, generic over an [`ArenaSource`] so it is
//! host-testable with no kernel; [`Heap`] is the thin `GlobalAlloc` newtype forwarding to a
//! process-global engine. A future `std` port forwards to the same engine instead of taking
//! the single `#[global_allocator]` slot.
//!
//! ## Invariants
//!
//! - **No self-reentrancy.** Growing the heap (mapping an arena) uses only stack locals and
//!   syscalls; [`ArenaSource`] impls must not allocate through libheap.
//! - OOM surfaces as a null return (→ `alloc`'s `handle_alloc_error`), never a panic; for the lazy
//!   source, as a fault at first touch.

#![cfg_attr(not(test), no_std)]

use core::cell::UnsafeCell;
use core::marker::PhantomData;
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, Ordering};

/// Page size (bytes). Arenas and large mappings are page multiples.
pub const PAGE_SIZE: usize = 4096;

/// Size classes (bytes), powers of two to the largest any source carves.
const SIZE_CLASSES: [usize; 13] = [16, 32, 64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536];
/// The committed source's small/large boundary, a native program's.
pub const SMALL_MAX: usize = 2048;

/// Mirror of the kernel's `MemoryObject::MAX_SIZE`: a larger object is rejected at create.
const MEMOBJ_MAX_SIZE: usize = 16 * 1024 * 1024;

/// Marker in a large header, checked on free.
const LARGE_MAGIC: u32 = 0x4C48_4248; // "LHBH"

/// Round `x` up to a multiple of the power of two `align`; callers rule out overflow.
#[inline]
fn round_up(x: usize, align: usize) -> usize {
    (x + (align - 1)) & !(align - 1)
}

/// The smallest size-class index whose slot is `>= needed` (`needed <= SMALL_MAX`).
#[inline]
fn class_index(needed: usize) -> usize {
    let mut i = 0;
    while i < SIZE_CLASSES.len() {
        if SIZE_CLASSES[i] >= needed {
            return i;
        }
        i += 1;
    }
    SIZE_CLASSES.len() - 1
}

/// A backing mapping from an [`ArenaSource`], with the token needed to release it.
#[derive(Clone, Copy)]
pub struct Mapping {
    /// Base of the mapped region (page-aligned).
    pub ptr: *mut u8,
    /// Source-private release token (target: the `MemoryObject` handle).
    pub token: u64,
}

/// The heap's backing-memory provider, and the sizes its engine works in.
///
/// # Safety
/// `map` must return a region that is readable/writable for `size` bytes, **reads zero**, and
/// stays valid until the exact `(Mapping, size)` pair is passed to `unmap`. Impls must not
/// allocate through libheap (the no-self-reentrancy invariant).
pub unsafe trait ArenaSource {
    /// Bytes per arena, a page multiple at least twice [`CLASS_MAX`](Self::CLASS_MAX).
    const ARENA_SIZE: usize;
    /// The largest size class, one of `SIZE_CLASSES`: a request past it takes a mapping of its own.
    const CLASS_MAX: usize;
    /// The largest mapping `map` makes: a larger allocation is refused, a null.
    const MAP_MAX: usize;
    /// Whether a large allocation's mapping is twice its size, for a `realloc` to grow into.
    const HEADROOM: bool;
    /// Map `size` bytes (a page multiple), page-aligned. `None` on failure.
    fn map(size: usize) -> Option<Mapping>;
    /// Release a mapping previously returned by [`map`](ArenaSource::map).
    ///
    /// # Safety
    /// `m`/`size` must be an exact, still-live pair from `map`, with no outstanding
    /// references into the region.
    unsafe fn unmap(m: Mapping, size: usize);
}

/// Intrusive per-arena header at the base of each arena, listing them for release.
#[repr(C)]
struct ArenaHeader {
    next: *mut ArenaHeader,
    token: u64,
    size: usize,
}

/// Large-allocation header, just below the returned pointer; holds the `unmap` arguments.
#[repr(C)]
struct LargeHeader {
    base: *mut u8,
    token: u64,
    map_len: usize,
    magic: u32,
}

/// The allocator state; reached only through [`HeapEngine`]'s lock.
struct Inner {
    /// Per-size-class freelist heads (a free slot stores the next pointer in its
    /// first 8 bytes; every class is `>= 16` bytes, so there is room).
    class_heads: [*mut u8; SIZE_CLASSES.len()],
    /// The current arena's mapping, which every slot carved from it is derived from, so a slot's
    /// pointer carries the arena's provenance; null before the first arena maps.
    arena_base: *mut u8,
    /// Next carve address in the current arena (`0` before the first arena maps).
    arena_cur: usize,
    arena_end: usize,
    arena_list: *mut ArenaHeader,
}

impl Inner {
    const fn new() -> Self {
        Inner {
            class_heads: [core::ptr::null_mut(); SIZE_CLASSES.len()],
            arena_base: core::ptr::null_mut(),
            arena_cur: 0,
            arena_end: 0,
            arena_list: core::ptr::null_mut(),
        }
    }
}

/// The reusable freeing allocator; its [`ArenaSource`] is a zero-sized marker, so it is
/// `const`-constructible as a `static`.
pub struct HeapEngine<S: ArenaSource> {
    /// Spinlock over [`Inner`]; uncontended while userspace is single-threaded.
    locked: AtomicBool,
    inner: UnsafeCell<Inner>,
    _src: PhantomData<S>,
}

// SAFETY: every access to `inner` goes through the spinlock (`lock`), which
// serialises concurrent callers; the raw pointers inside `Inner` are only
// dereferenced while the lock is held, all within one address space.
unsafe impl<S: ArenaSource> Sync for HeapEngine<S> {}

/// RAII lock guard: early returns can never leave the engine lock held.
struct Guard<'a, S: ArenaSource> {
    engine: &'a HeapEngine<S>,
}

impl<S: ArenaSource> Drop for Guard<'_, S> {
    fn drop(&mut self) {
        self.engine.locked.store(false, Ordering::Release);
    }
}

impl<S: ArenaSource> Guard<'_, S> {
    /// The locked state. `&mut self` so the borrow checker forbids aliasing `&mut`s.
    fn inner(&mut self) -> &mut Inner {
        // SAFETY: holding the guard means we hold the lock, so this is the unique
        // live reference to `inner`.
        unsafe { &mut *self.engine.inner.get() }
    }
}

impl<S: ArenaSource> HeapEngine<S> {
    /// A fresh engine; the first allocation maps an arena.
    pub const fn new() -> Self {
        HeapEngine { locked: AtomicBool::new(false), inner: UnsafeCell::new(Inner::new()), _src: PhantomData }
    }

    fn lock(&self) -> Guard<'_, S> {
        while self.locked.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
        Guard { engine: self }
    }

    /// Allocate for `layout`. Returns null on OOM (→ `handle_alloc_error`).
    pub fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        // A slot of a power-of-two class `>= align` is `align`-aligned, so `max(size, align)`
        // picks a class (or the large path) satisfying both; `dealloc` recomputes it.
        let needed = layout.size().max(layout.align()).max(1);
        if needed > S::CLASS_MAX {
            return self.alloc_large(layout.size(), layout.align());
        }
        let class = class_index(needed);
        let mut g = self.lock();
        let inner = g.inner();
        let head = inner.class_heads[class];
        if !head.is_null() {
            // SAFETY: `head` is a live free slot of `>= 16` bytes we handed to the
            // freelist; its first word is the next link.
            let next = unsafe { *(head as *const *mut u8) };
            inner.class_heads[class] = next;
            return head;
        }
        self.carve(inner, SIZE_CLASSES[class])
    }

    /// Free `ptr`, which was returned by [`alloc`](Self::alloc) for `layout`.
    ///
    /// # Safety
    /// `ptr`/`layout` must be a matching pair from a prior `alloc`, not yet freed.
    pub unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        let needed = layout.size().max(layout.align()).max(1);
        if needed > S::CLASS_MAX {
            // SAFETY: forwarded matching pair; large path recovers the header.
            unsafe { self.dealloc_large(ptr) };
            return;
        }
        let class = class_index(needed);
        let mut g = self.lock();
        let inner = g.inner();
        // SAFETY: `ptr` is a live slot of this class (`>= 16` bytes); writing its
        // first word is in-bounds.
        unsafe { *(ptr as *mut *mut u8) = inner.class_heads[class] };
        inner.class_heads[class] = ptr;
    }

    /// Allocate zeroed: a large allocation is a fresh mapping, zero already, and is not written.
    pub fn alloc_zeroed(&self, layout: core::alloc::Layout) -> *mut u8 {
        let needed = layout.size().max(layout.align()).max(1);
        let p = self.alloc(layout);
        if !p.is_null() && needed <= S::CLASS_MAX {
            // SAFETY: `p` is a live slot of at least `layout.size()` bytes, just allocated.
            unsafe { core::ptr::write_bytes(p, 0, layout.size()) };
        }
        p
    }

    /// Resize: in place only for a large allocation whose old and new sizes are both past the
    /// classes' top, `dealloc` picking its path from the size, the new fitting its mapping and, a
    /// shrink, at least half of it, as a mapping is not unmapped in part. Null if a move cannot be had.
    ///
    /// # Safety
    /// `ptr`/`layout` must be a matching pair from a prior `alloc`, not yet freed; `new_size` must be
    /// non-zero and, rounded up to `layout.align()`, not overflow `isize`.
    pub unsafe fn realloc(&self, ptr: *mut u8, layout: core::alloc::Layout, new_size: usize) -> *mut u8 {
        let align = layout.align();
        let (old, new) = (layout.size().max(align).max(1), new_size.max(align).max(1));
        if old > S::CLASS_MAX && new > S::CLASS_MAX {
            // SAFETY: `ptr` is a live large allocation, which `alloc_large` wrote a header below.
            let hdr = unsafe { &*ptr.map_addr(|a| a - size_of::<LargeHeader>()).cast::<LargeHeader>() };
            let room = hdr.base.addr() + hdr.map_len - ptr.addr();
            if new_size <= room && (new_size >= layout.size() || new_size.saturating_mul(2) >= hdr.map_len) {
                return ptr;
            }
        }
        // SAFETY: the caller's `new_size` and `align` make a valid layout.
        let new_layout = unsafe { core::alloc::Layout::from_size_align_unchecked(new_size, align) };
        let moved = self.alloc(new_layout);
        if !moved.is_null() {
            // SAFETY: both are live and distinct, each at least the smaller size long.
            unsafe { core::ptr::copy_nonoverlapping(ptr, moved, layout.size().min(new_size)) };
            // SAFETY: the caller's matching pair, freed once, its contents now moved.
            unsafe { self.dealloc(ptr, layout) };
        }
        moved
    }

    /// Carve a `class_size` slot, mapping a new arena if it won't fit. Lock held. Null on OOM.
    fn carve(&self, inner: &mut Inner, class_size: usize) -> *mut u8 {
        let aligned = round_up(inner.arena_cur, class_size);
        // Past the arena's end, or no arena yet (cur == end == 0).
        if aligned.checked_add(class_size).is_none_or(|e| e > inner.arena_end) {
            if !self.grow(inner) {
                return core::ptr::null_mut();
            }
            let aligned = round_up(inner.arena_cur, class_size);
            if aligned + class_size > inner.arena_end {
                return core::ptr::null_mut();
            }
            inner.arena_cur = aligned + class_size;
            return inner.arena_base.with_addr(aligned);
        }
        inner.arena_cur = aligned + class_size;
        inner.arena_base.with_addr(aligned)
    }

    /// Map a new arena, make it current and link it into the list. Lock held.
    fn grow(&self, inner: &mut Inner) -> bool {
        let m = match S::map(S::ARENA_SIZE) {
            Some(m) => m,
            None => return false,
        };
        let base = m.ptr.addr();
        let hdr = m.ptr.cast::<ArenaHeader>();
        // SAFETY: `m.ptr` is a fresh writable mapping of `ARENA_SIZE >= size_of
        // ArenaHeader`; nothing else references it yet.
        unsafe {
            hdr.write(ArenaHeader { next: inner.arena_list, token: m.token, size: S::ARENA_SIZE });
        }
        inner.arena_list = hdr;
        inner.arena_base = m.ptr;
        inner.arena_cur = base + size_of::<ArenaHeader>();
        inner.arena_end = base + S::ARENA_SIZE;
        true
    }

    /// Serve a large allocation from its own mapping. Lock-free: no shared state is touched.
    fn alloc_large(&self, size: usize, align: usize) -> *mut u8 {
        let hdr = size_of::<LargeHeader>();
        let raw = match hdr.checked_add(align).and_then(|v| v.checked_add(size)) {
            Some(v) => v,
            None => return core::ptr::null_mut(),
        };
        let needed = round_up(raw, PAGE_SIZE);
        if needed > S::MAP_MAX {
            return core::ptr::null_mut();
        }
        let map_len = if S::HEADROOM { round_up(raw.saturating_mul(2), PAGE_SIZE).min(S::MAP_MAX) } else { needed };
        let m = match S::map(map_len) {
            Some(m) => m,
            None => return core::ptr::null_mut(),
        };
        // Aligned user pointer with at least `hdr` bytes of header room below it.
        let p = round_up(m.ptr.addr() + hdr, align);
        // SAFETY: `p - hdr >= base` and `p + size <= base + map_len` (map_len bounds
        // hdr + align + size), so the header write is inside the fresh mapping.
        unsafe {
            m.ptr.with_addr(p - hdr).cast::<LargeHeader>().write(LargeHeader {
                base: m.ptr,
                token: m.token,
                map_len,
                magic: LARGE_MAGIC,
            });
        }
        m.ptr.with_addr(p)
    }

    /// Free a large allocation: recover its header and unmap.
    ///
    /// # Safety
    /// `ptr` must be a live pointer from [`alloc_large`](Self::alloc_large).
    unsafe fn dealloc_large(&self, ptr: *mut u8) {
        let hdr_size = size_of::<LargeHeader>();
        // SAFETY: `alloc_large` wrote a `LargeHeader` at `ptr - hdr_size`.
        let hdr = unsafe { &*ptr.map_addr(|a| a - hdr_size).cast::<LargeHeader>() };
        debug_assert_eq!(hdr.magic, LARGE_MAGIC, "libheap: large free corruption");
        let m = Mapping { ptr: hdr.base, token: hdr.token };
        // SAFETY: `m`/`map_len` are the exact pair `alloc_large` mapped.
        unsafe { S::unmap(m, hdr.map_len) };
    }
}

impl<S: ArenaSource> Default for HeapEngine<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: ArenaSource> Drop for HeapEngine<S> {
    /// Release every arena. Large allocations are released by `dealloc`, not here.
    fn drop(&mut self) {
        let mut a = self.inner.get_mut().arena_list;
        while !a.is_null() {
            // SAFETY: every node was written by `grow` into live arena memory.
            let hdr = unsafe { &*a };
            let (next, token, size) = (hdr.next, hdr.token, hdr.size);
            // SAFETY: `(base, size)` is the exact pair `grow` mapped for this arena.
            unsafe {
                S::unmap(Mapping { ptr: a.cast::<u8>(), token }, size);
            }
            a = next;
        }
    }
}

// Target backing and the `#[global_allocator]` registration (bare build only).

/// The committed [`ArenaSource`]: `MemoryObject`s, every frame had at create.
#[cfg(not(test))]
pub struct SyscallSource;

#[cfg(not(test))]
// SAFETY: `map` returns a kernel-mapped, read/write region, zeroed at create, valid until `unmap`
// unmaps it and closes the backing object; it issues only raw syscalls (no heap use).
unsafe impl ArenaSource for SyscallSource {
    const ARENA_SIZE: usize = 64 * 1024;
    const CLASS_MAX: usize = SMALL_MAX;
    const MAP_MAX: usize = MEMOBJ_MAX_SIZE;
    const HEADROOM: bool = false;

    fn map(size: usize) -> Option<Mapping> {
        // SAFETY: `sys_memory_create(size, flags=0)` — a valid create; returns a
        // handle (>= 0) or a negative error.
        let h = unsafe { libkern::syscall2(libkern::SYS_MEMORY_CREATE, size as u64, 0) };
        if h < 0 {
            return None;
        }
        let rights = libkern::RIGHT_MAP_READ | libkern::RIGHT_MAP_WRITE;
        // SAFETY: map the just-created object read/write, kernel-chosen address
        // (hint = 0). Returns the mapped address or a negative error.
        let addr = unsafe { libkern::syscall5(libkern::SYS_MEMORY_MAP, h as u64, 0, size as u64, rights, 0) };
        if addr < 0 {
            // SAFETY: `h` is the handle we just created.
            unsafe { libkern::syscall1(libkern::SYS_HANDLE_CLOSE, h as u64) };
            return None;
        }
        // The one place an address becomes a pointer: the kernel's mapping, which no Rust
        // allocation gave.
        Some(Mapping { ptr: core::ptr::with_exposed_provenance_mut(addr as usize), token: h as u64 })
    }

    unsafe fn unmap(m: Mapping, size: usize) {
        // SAFETY: unmap the region then close the backing object — unmap-before-close
        // so no mapping outlives the object's frames.
        unsafe {
            libkern::syscall2(libkern::SYS_MEMORY_UNMAP, m.ptr.addr() as u64, size as u64);
            libkern::syscall1(libkern::SYS_HANDLE_CLOSE, m.token);
        }
    }
}

/// The lazy [`ArenaSource`]: anonymous mappings, each page made at its first touch.
#[cfg(not(test))]
pub struct AnonymousSource;

#[cfg(not(test))]
// SAFETY: `map` returns an anonymous read/write mapping, zero on first touch, valid until `unmap`
// unmaps it; it issues only raw syscalls (no heap use).
unsafe impl ArenaSource for AnonymousSource {
    const ARENA_SIZE: usize = 1024 * 1024;
    const CLASS_MAX: usize = 64 * 1024;
    const MAP_MAX: usize = libkern::ANONYMOUS_MAX as usize;
    const HEADROOM: bool = true;

    fn map(size: usize) -> Option<Mapping> {
        let rights = libkern::RIGHT_MAP_READ | libkern::RIGHT_MAP_WRITE;
        // SAFETY: an anonymous mapping (no object, handle 0), kernel-chosen address (hint 0),
        // offset 0: returns the mapped address or a negative error.
        let addr = unsafe { libkern::syscall5(libkern::SYS_MEMORY_MAP, 0, 0, size as u64, rights, 0) };
        (addr >= 0).then(|| Mapping { ptr: core::ptr::with_exposed_provenance_mut(addr as usize), token: 0 })
    }

    unsafe fn unmap(m: Mapping, size: usize) {
        // SAFETY: unmap the region `map` made, which nothing references now; the kernel frees its
        // frames in batches and never refuses it for memory.
        unsafe { libkern::syscall2(libkern::SYS_MEMORY_UNMAP, m.ptr.addr() as u64, size as u64) };
    }
}

#[cfg(not(test))]
static ENGINE: HeapEngine<SyscallSource> = HeapEngine::new();

#[cfg(not(test))]
static LAZY_ENGINE: HeapEngine<AnonymousSource> = HeapEngine::new();

/// Forward `GlobalAlloc` to an engine: a zero-sized newtype a program registers.
macro_rules! registration {
    ($name:ident, $engine:ident) => {
        #[cfg(not(test))]
        // SAFETY: forwards to a correctly-synchronised engine; returns null on OOM and never
        // unwinds, satisfying the `GlobalAlloc` contract.
        unsafe impl core::alloc::GlobalAlloc for $name {
            unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
                $engine.alloc(layout)
            }
            unsafe fn alloc_zeroed(&self, layout: core::alloc::Layout) -> *mut u8 {
                $engine.alloc_zeroed(layout)
            }
            unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
                // SAFETY: forwarded matching (ptr, layout) pair from a prior `alloc`.
                unsafe { $engine.dealloc(ptr, layout) }
            }
            unsafe fn realloc(&self, ptr: *mut u8, layout: core::alloc::Layout, new_size: usize) -> *mut u8 {
                // SAFETY: forwarded `GlobalAlloc::realloc` contract, which is the engine's.
                unsafe { $engine.realloc(ptr, layout, new_size) }
            }
        }
    };
}

/// The `#[global_allocator]` registration of the committed engine, every native program's: a
/// zero-sized newtype forwarding to [`ENGINE`]. Register it in a bare userspace crate with
/// `#[global_allocator] static A: libheap::Heap = libheap::Heap;`.
#[cfg(not(test))]
pub struct Heap;

registration!(Heap, ENGINE);

/// The lazy engine's registration, `std`'s.
#[cfg(not(test))]
pub struct LazyHeap;

registration!(LazyHeap, LAZY_ENGINE);

#[cfg(test)]
mod tests {
    use super::*;
    use core::alloc::Layout;

    std::thread_local! {
        /// Mappings this thread's sources have made, to tell a slot from a mapping of its own.
        static MAPS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
        static UNMAPS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    }

    fn maps() -> usize {
        MAPS.with(core::cell::Cell::get)
    }

    fn unmaps() -> usize {
        UNMAPS.with(core::cell::Cell::get)
    }

    /// Page-aligned, zeroed `std::alloc` regions, as both target sources' read zero, refused past
    /// `most`, as theirs are.
    fn host_map(size: usize, most: usize) -> Option<Mapping> {
        if size > most {
            return None;
        }
        let layout = std::alloc::Layout::from_size_align(size, PAGE_SIZE).ok()?;
        // SAFETY: non-zero `size` (arenas/large maps are always > 0).
        let p = unsafe { std::alloc::alloc_zeroed(layout) };
        MAPS.with(|m| m.set(m.get() + 1));
        if p.is_null() { None } else { Some(Mapping { ptr: p, token: 0 }) }
    }

    fn host_unmap(m: Mapping, size: usize) {
        let layout = std::alloc::Layout::from_size_align(size, PAGE_SIZE).unwrap();
        // SAFETY: `m.ptr`/`layout` match the `map` allocation.
        unsafe { std::alloc::dealloc(m.ptr, layout) };
        UNMAPS.with(|u| u.set(u.get() + 1));
    }

    /// Host [`ArenaSource`] with the committed source's sizes.
    struct TestSource;
    // SAFETY: `std::alloc` returns a valid, zeroed region for `size` bytes, page-aligned,
    // valid until `dealloc` with the same layout.
    unsafe impl ArenaSource for TestSource {
        const ARENA_SIZE: usize = 64 * 1024;
        const CLASS_MAX: usize = SMALL_MAX;
        const MAP_MAX: usize = MEMOBJ_MAX_SIZE;
        const HEADROOM: bool = false;
        fn map(size: usize) -> Option<Mapping> {
            host_map(size, Self::MAP_MAX)
        }
        unsafe fn unmap(m: Mapping, size: usize) {
            host_unmap(m, size)
        }
    }

    /// Host [`ArenaSource`] with the lazy source's sizes, its largest mapping cut to 4 MiB.
    struct LazyTestSource;
    // SAFETY: as `TestSource`'s.
    unsafe impl ArenaSource for LazyTestSource {
        const ARENA_SIZE: usize = 1024 * 1024;
        const CLASS_MAX: usize = 64 * 1024;
        const MAP_MAX: usize = 4 * 1024 * 1024;
        const HEADROOM: bool = true;
        fn map(size: usize) -> Option<Mapping> {
            host_map(size, Self::MAP_MAX)
        }
        unsafe fn unmap(m: Mapping, size: usize) {
            host_unmap(m, size)
        }
    }

    fn lazy() -> HeapEngine<LazyTestSource> {
        HeapEngine::new()
    }

    /// Whether `layout` takes a mapping of its own, after a warm-up slot maps the first arena.
    fn is_large<S: ArenaSource>(e: &HeapEngine<S>, layout: Layout) -> bool {
        let tiny = Layout::from_size_align(16, 8).unwrap();
        let warm = e.alloc(tiny);
        let before = maps();
        let p = e.alloc(layout);
        assert!(!p.is_null());
        let large = maps() > before;
        // SAFETY: `p` and `warm` came from `e.alloc` just above with these layouts, each freed once.
        unsafe {
            e.dealloc(p, layout);
            e.dealloc(warm, tiny);
        }
        large
    }

    #[test]
    fn each_sources_classes_end_at_its_own_top() {
        let byte = |n| Layout::from_size_align(n, 8).unwrap();
        let (c, l) = (engine(), lazy());
        assert!(!is_large(&c, byte(2048)) && is_large(&c, byte(2049)));
        assert!(!is_large(&l, byte(64 * 1024)) && is_large(&l, byte(64 * 1024 + 1)));
        assert!(!is_large(&l, byte(5000)), "a 5000-byte request is a slot in the lazy engine");
        assert_eq!(class_index(65536), SIZE_CLASSES.len() - 1);
        assert_eq!(class_index(4097), 9, "8 KiB");
    }

    #[test]
    fn a_large_allocation_past_the_largest_mapping_is_a_null() {
        let l = lazy();
        let most = LazyTestSource::MAP_MAX - PAGE_SIZE;
        let p = l.alloc(Layout::from_size_align(most, 8).unwrap());
        assert!(!p.is_null(), "inside the largest mapping, its headroom cut to it");
        // SAFETY: `p` came from `l.alloc` with this layout, freed once.
        unsafe { l.dealloc(p, Layout::from_size_align(most, 8).unwrap()) };
        assert!(l.alloc(Layout::from_size_align(LazyTestSource::MAP_MAX, 8).unwrap()).is_null());
    }

    #[test]
    fn a_zeroed_allocation_is_zero_large_or_reused() {
        for_both(|alloc, alloc_zeroed, dealloc| {
            let small = Layout::from_size_align(100, 8).unwrap();
            let p = alloc(small);
            // SAFETY: `p` is a live 100-byte slot.
            unsafe { core::ptr::write_bytes(p, 0xFF, 100) };
            dealloc(p, small);
            let q = alloc_zeroed(small);
            assert_eq!(p, q, "the slot reused");
            // SAFETY: `q` is a live 100-byte slot.
            assert!(unsafe { core::slice::from_raw_parts(q, 100) }.iter().all(|&b| b == 0));
            dealloc(q, small);
            let large = Layout::from_size_align(300 * 1024, 8).unwrap();
            let r = alloc_zeroed(large);
            // SAFETY: `r` is a live allocation of `large`'s size.
            assert!(unsafe { core::slice::from_raw_parts(r, large.size()) }.iter().all(|&b| b == 0));
            dealloc(r, large);
        });
    }

    type Alloc<'a> = &'a dyn Fn(Layout) -> *mut u8;
    type Dealloc<'a> = &'a dyn Fn(*mut u8, Layout);

    /// Run `f` over the committed engine and the lazy one.
    fn for_both(f: impl Fn(Alloc<'_>, Alloc<'_>, Dealloc<'_>)) {
        let (c, l) = (engine(), lazy());
        // SAFETY: each `dealloc` below is handed a pair `f` had from the matching `alloc`.
        f(&|x| c.alloc(x), &|x| c.alloc_zeroed(x), &|p, x| unsafe { c.dealloc(p, x) });
        // SAFETY: as above.
        f(&|x| l.alloc(x), &|x| l.alloc_zeroed(x), &|p, x| unsafe { l.dealloc(p, x) });
    }

    #[test]
    fn a_large_allocation_grows_in_place_then_moves() {
        let l = lazy();
        let at = |n| Layout::from_size_align(n, 8).unwrap();
        let p = l.alloc(at(100 * 1024));
        // SAFETY: `p` is a live 100 KiB allocation.
        unsafe { core::ptr::write_bytes(p, 0x5A, 100 * 1024) };
        // SAFETY: `p`/`at(100 KiB)` a matching pair; a non-zero size.
        let grown = unsafe { l.realloc(p, at(100 * 1024), 150 * 1024) };
        assert_eq!(grown, p, "within its mapping, twice its size");
        // SAFETY: `grown`/`at(150 KiB)` a matching pair; a non-zero size.
        let moved = unsafe { l.realloc(grown, at(150 * 1024), 500 * 1024) };
        assert_ne!(moved, p, "past its mapping");
        // SAFETY: `moved` is a live 500 KiB allocation, its first 100 KiB copied.
        assert!(unsafe { core::slice::from_raw_parts(moved, 100 * 1024) }.iter().all(|&b| b == 0x5A));
        // SAFETY: `moved`/`at(500 KiB)` a matching pair, freed once.
        unsafe { l.dealloc(moved, at(500 * 1024)) };
    }

    /// The mapping `alloc_large` made for `p`: its base and length, from the header below `p`.
    fn mapping_of(p: *mut u8) -> (usize, usize) {
        // SAFETY: `p` is a live large allocation, its header just below it in its mapping.
        let hdr = unsafe { &*p.cast::<LargeHeader>().sub(1) };
        (hdr.base.addr(), hdr.map_len)
    }

    #[test]
    fn a_large_allocation_grows_in_place_to_its_mappings_end_and_no_further() {
        let l = lazy();
        let at = |n| Layout::from_size_align(n, 8).unwrap();
        let p = l.alloc(at(100 * 1024));
        let (base, len) = mapping_of(p);
        let room = base + len - p.addr();
        // SAFETY: `p`/`at(100 KiB)` a matching pair; a non-zero size.
        let grown = unsafe { l.realloc(p, at(100 * 1024), room) };
        assert_eq!(grown, p, "to its mapping's last byte");
        // SAFETY: `grown`/`at(room)` a matching pair; a non-zero size.
        let moved = unsafe { l.realloc(grown, at(room), room + 1) };
        assert_ne!(moved, p, "a byte past it");
        // SAFETY: `moved`/`at(room + 1)` a matching pair, freed once.
        unsafe { l.dealloc(moved, at(room + 1)) };
    }

    /// The rule is half its mapping, kept or given back: a mapping is never unmapped in part.
    #[test]
    fn a_shrink_to_half_its_mapping_stays_in_place_and_below_it_moves() {
        let c = engine();
        let at = |n| Layout::from_size_align(n, 8).unwrap();
        let p = c.alloc(at(5000));
        let half = mapping_of(p).1 / 2;
        assert!(half > SMALL_MAX, "both sizes past the classes' top");
        // SAFETY: `p`/`at(5000)` a matching pair; a non-zero size.
        let kept = unsafe { c.realloc(p, at(5000), half) };
        assert_eq!(kept, p, "half its mapping");
        // SAFETY: `kept`/`at(half)` a matching pair; a non-zero size.
        let moved = unsafe { c.realloc(kept, at(half), half - 1) };
        assert_ne!(moved, p, "less than half");
        // SAFETY: `moved`/`at(half - 1)` a matching pair, freed once.
        unsafe { c.dealloc(moved, at(half - 1)) };
    }

    /// A slot grown past the classes' top moves with its bytes and is freed; so is a mapping.
    #[test]
    fn a_moving_resize_copies_its_bytes_and_frees_what_it_left() {
        fn from_the_top_slot<S: ArenaSource>(e: &HeapEngine<S>) {
            let at = |n| Layout::from_size_align(n, 8).unwrap();
            let (from, to) = (S::CLASS_MAX, S::CLASS_MAX * 3);
            let p = e.alloc(at(from));
            // SAFETY: `p` is a live slot of `from` bytes.
            unsafe { core::ptr::write_bytes(p, 0x3C, from) };
            // SAFETY: `p`/`at(from)` a matching pair; a non-zero size.
            let moved = unsafe { e.realloc(p, at(from), to) };
            assert_ne!(moved, p, "a mapping of its own");
            // SAFETY: `moved` is a live allocation of `to` bytes, its first `from` copied.
            assert!(unsafe { core::slice::from_raw_parts(moved, from) }.iter().all(|&b| b == 0x3C));
            let again = e.alloc(at(from));
            assert_eq!(again, p, "the slot freed, and handed out again");
            // SAFETY: each a matching pair from just above, freed once.
            unsafe {
                e.dealloc(again, at(from));
                e.dealloc(moved, at(to));
            }
        }
        from_the_top_slot(&engine());
        let l = lazy();
        from_the_top_slot(&l);

        let at = |n| Layout::from_size_align(n, 8).unwrap();
        let p = l.alloc(at(100 * 1024));
        let before = unmaps();
        // SAFETY: `p`/`at(100 KiB)` a matching pair; a non-zero size.
        let moved = unsafe { l.realloc(p, at(100 * 1024), 500 * 1024) };
        assert_eq!(unmaps() - before, 1, "the mapping it left");
        // SAFETY: `moved`/`at(500 KiB)` a matching pair, freed once.
        unsafe { l.dealloc(moved, at(500 * 1024)) };
    }

    /// In place, a shrink across the top would be freed as a slot and hand out a misaligned one.
    #[test]
    fn a_shrink_across_the_classes_top_or_below_half_moves() {
        let at = |n, a| Layout::from_size_align(n, a).unwrap();
        let c = engine();
        let p = c.alloc(at(5000, 8));
        // SAFETY: `p`/`at(5000, 8)` a matching pair; a non-zero size.
        let small = unsafe { c.realloc(p, at(5000, 8), 1000) };
        assert_ne!(small, p, "a slot, not the mapping");
        // SAFETY: `small` is now a 1000-byte allocation of this layout, freed once.
        unsafe { c.dealloc(small, at(1000, 8)) };
        let aligned = c.alloc(at(1024, 1024));
        assert_eq!(aligned as usize % 1024, 0, "the class's slot is aligned");
        // SAFETY: `aligned`/`at(1024, 1024)` a matching pair, freed once.
        unsafe { c.dealloc(aligned, at(1024, 1024)) };
        // 2,100 bytes map one page, and 2,048 is its half: only the class top moves this shrink.
        let edge = c.alloc(at(2100, 8));
        // SAFETY: `edge`/`at(2100, 8)` a matching pair; a non-zero size.
        let top = unsafe { c.realloc(edge, at(2100, 8), 2048) };
        assert_ne!(top, edge, "into the top class, a slot");
        // SAFETY: `top` is a 2048-byte allocation of this layout, freed once.
        unsafe { c.dealloc(top, at(2048, 8)) };
        let aligned = c.alloc(at(2048, 2048));
        assert_eq!(aligned as usize % 2048, 0, "the top class's slot is aligned");
        // SAFETY: `aligned`/`at(2048, 2048)` a matching pair, freed once.
        unsafe { c.dealloc(aligned, at(2048, 2048)) };

        let l = lazy();
        let q = l.alloc(at(100 * 1024, 8));
        // SAFETY: `q`/`at(100 KiB)` a matching pair; a non-zero size.
        let slot = unsafe { l.realloc(q, at(100 * 1024, 8), 10 * 1024) };
        assert_ne!(slot, q);
        // SAFETY: `slot` is a 10 KiB allocation of this layout, freed once.
        unsafe { l.dealloc(slot, at(10 * 1024, 8)) };
        let aligned = l.alloc(at(16 * 1024, 4096));
        assert_eq!(aligned as usize % 4096, 0);
        // SAFETY: `aligned`/`at(16 KiB, 4096)` a matching pair, freed once.
        unsafe { l.dealloc(aligned, at(16 * 1024, 4096)) };

        let r = l.alloc(at(200 * 1024, 8));
        // SAFETY: `r`/`at(200 KiB)` a matching pair; a non-zero size.
        let less = unsafe { l.realloc(r, at(200 * 1024, 8), 90 * 1024) };
        assert_ne!(less, r, "under half its mapping, its pages given back");
        // SAFETY: `less`/`at(90 KiB)` a matching pair, freed once.
        unsafe { l.dealloc(less, at(90 * 1024, 8)) };
    }

    #[test]
    fn the_lazy_engines_arenas_grow_and_its_slots_are_reused() {
        let l = lazy();
        let layout = Layout::from_size_align(60 * 1024, 8).unwrap();
        let ptrs: std::vec::Vec<_> = (0..40).map(|_| l.alloc(layout)).collect();
        for (i, &p) in ptrs.iter().enumerate() {
            assert!(!p.is_null(), "{i}");
            // SAFETY: a live 60 KiB slot.
            unsafe { core::ptr::write_bytes(p, i as u8, 60 * 1024) };
        }
        for (i, &p) in ptrs.iter().enumerate() {
            // SAFETY: a live 60 KiB slot, written above.
            assert!(unsafe { core::slice::from_raw_parts(p, 60 * 1024) }.iter().all(|&b| b == i as u8));
        }
        let last = *ptrs.last().unwrap();
        for &p in &ptrs {
            // SAFETY: each a matching pair from the allocations above, freed once.
            unsafe { l.dealloc(p, layout) };
        }
        assert_eq!(l.alloc(layout), last, "the last freed, first reused");
    }

    fn engine() -> HeapEngine<TestSource> {
        HeapEngine::new()
    }

    #[test]
    fn basic_alloc_is_nonnull_aligned_writable() {
        let e = engine();
        let l = Layout::from_size_align(24, 8).unwrap();
        let p = e.alloc(l);
        assert!(!p.is_null());
        assert_eq!(p as usize % 8, 0);
        // SAFETY: `p` is a live 24-byte allocation from `alloc` above, referenced by nothing else.
        unsafe { core::ptr::write_bytes(p, 0xAB, 24) };
        // SAFETY: `p` is live and its first byte was just written.
        assert_eq!(unsafe { *p }, 0xAB);
        // SAFETY: `p` came from `e.alloc(l)` with this `l` and is freed only here.
        unsafe { e.dealloc(p, l) };
    }

    #[test]
    fn small_requests_round_to_size_classes() {
        let e = engine();
        for &sz in &[1usize, 8, 16] {
            let l = Layout::from_size_align(sz, 1).unwrap();
            let p = e.alloc(l);
            assert!(!p.is_null());
            // SAFETY: `p` came from `e.alloc(l)` in this loop, with this `l`, and is freed only here.
            unsafe { e.dealloc(p, l) };
        }
    }

    #[test]
    fn free_then_alloc_same_class_reuses_slot() {
        let e = engine();
        let l = Layout::from_size_align(40, 8).unwrap(); // 64-byte class
        let a = e.alloc(l);
        // SAFETY: `a` came from `e.alloc(l)` with this `l` and is freed only here.
        unsafe { e.dealloc(a, l) };
        let b = e.alloc(l);
        assert_eq!(a, b, "LIFO freelist should hand back the just-freed slot");
        // SAFETY: `b` came from `e.alloc(l)` with this `l` and is freed only here.
        unsafe { e.dealloc(b, l) };
    }

    #[test]
    fn honors_large_alignment_via_class_promotion() {
        let e = engine();
        let l = Layout::from_size_align(16, 64).unwrap();
        let p = e.alloc(l);
        assert!(!p.is_null());
        assert_eq!(p as usize % 64, 0);
        // SAFETY: `p` came from `e.alloc(l)` with this `l` and is freed only here.
        unsafe { e.dealloc(p, l) };
    }

    #[test]
    fn many_allocations_grow_arenas_without_overlap() {
        let e = engine();
        let l = Layout::from_size_align(2048, 8).unwrap();
        // About 31 such slots fit a 64 KiB arena, so 200 forces several.
        let n = 200usize;
        let mut ptrs = std::vec::Vec::with_capacity(n);
        for i in 0..n {
            let p = e.alloc(l);
            assert!(!p.is_null(), "alloc {i} failed");
            // SAFETY: `p` is non-null (asserted above) and points at the start of a live 2048-byte slot.
            unsafe { *p = (i & 0xFF) as u8 };
            ptrs.push(p);
        }
        for (i, &p) in ptrs.iter().enumerate() {
            // SAFETY: `p` is a slot from the allocations above, live until the free loop below.
            assert_eq!(unsafe { *p }, (i & 0xFF) as u8, "slot {i} overlapped/corrupted");
        }
        for &p in &ptrs {
            // SAFETY: `p` came from `e.alloc(l)` above, with this `l`, and is freed only here.
            unsafe { e.dealloc(p, l) };
        }
    }

    #[test]
    fn large_allocation_roundtrips_and_frees() {
        let e = engine();
        let l = Layout::from_size_align(5000, 8).unwrap(); // > SMALL_MAX -> large path
        let p = e.alloc(l);
        assert!(!p.is_null());
        assert_eq!(p as usize % 8, 0);
        // SAFETY: `p` is a live 5000-byte allocation, and the write stays within it.
        unsafe { core::ptr::write_bytes(p, 0xCD, 5000) };
        // SAFETY: byte 4999 is the last byte of the live 5000-byte allocation.
        assert_eq!(unsafe { *p.add(4999) }, 0xCD);
        // SAFETY: `p` came from `e.alloc(l)` with this `l` and is freed only here.
        unsafe { e.dealloc(p, l) }; // must unmap without crashing
    }

    #[test]
    fn large_allocation_honors_page_alignment() {
        let e = engine();
        let l = Layout::from_size_align(9000, PAGE_SIZE).unwrap();
        let p = e.alloc(l);
        assert!(!p.is_null());
        assert_eq!(p as usize % PAGE_SIZE, 0);
        // SAFETY: `p` came from `e.alloc(l)` with this `l` and is freed only here.
        unsafe { e.dealloc(p, l) };
    }

    #[test]
    fn distinct_large_allocations_do_not_overlap() {
        let e = engine();
        let l = Layout::from_size_align(3000, 8).unwrap();
        let a = e.alloc(l);
        let b = e.alloc(l);
        assert!(!a.is_null() && !b.is_null());
        // SAFETY: `a` and `b` are distinct live 3000-byte allocations, written and read within their extents, and each is freed once.
        unsafe {
            core::ptr::write_bytes(a, 0x11, 3000);
            core::ptr::write_bytes(b, 0x22, 3000);
            assert_eq!(*a, 0x11);
            assert_eq!(*b, 0x22);
            e.dealloc(a, l);
            e.dealloc(b, l);
        }
    }

    #[test]
    fn class_index_picks_smallest_fitting_class() {
        assert_eq!(class_index(1), 0); // 16
        assert_eq!(class_index(16), 0); // 16
        assert_eq!(class_index(17), 1); // 32
        assert_eq!(class_index(2048), 7); // 2048
    }
}
