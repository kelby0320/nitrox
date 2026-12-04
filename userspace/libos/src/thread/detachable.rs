//! A thread in a mapping of its own, which its joiner, or once detached the thread, gives back.

use core::ptr::NonNull;
use core::sync::atomic::{AtomicU32, Ordering};

use libkern::KError;
use libkern::abi::CRASH_ABORTED;

use crate::error::{Error, Result};
use crate::handle::{Handle, MapReadWrite, Only, Thread};
use crate::memory::Mapping;
use crate::sys;
use crate::time::Deadline;
use crate::tls::Template;

/// What a [`Detachable`] thread runs, handed the `arg` it was spawned with.
pub type Run = unsafe fn(u64);

const PAGE: usize = 4096;
/// The least stack a thread gets, whatever it asks for.
const MIN_STACK: usize = 64 * 1024;
/// The thread runs, and nothing has let go of it.
const RUNNING: u32 = 0;
/// The thread has run: its mapping is whoever joins or detaches it's to give back.
const DONE: u32 = 1;
/// Its [`Detachable`] was dropped while it ran: it gives its mapping back as it ends.
const DETACHED: u32 = 2;

/// What the thread starts from, just above its stack, in its mapping.
#[repr(C)]
struct Start {
    state: AtomicU32,
    run: Run,
    arg: u64,
    /// The thread pointer of its TLS block, `0` for none.
    tls: u64,
    /// Where its mapping starts, and how long it is.
    base: u64,
    len: u64,
}

/// **A thread in an anonymous mapping of its own**: its stack, what it starts from, its TLS block.
/// [`join`](Self::join) gives the mapping back once the thread has ended. **Dropped, it detaches the
/// thread**, which gives the mapping back itself as it ends; one that already ran, the drop does.
pub struct Detachable {
    thread: Handle<Thread, Only>,
    mapping: Option<Mapping<MapReadWrite>>,
    start: NonNull<Start>,
}

// SAFETY: the `Start` it points to is reached only through its atomic word.
unsafe impl Send for Detachable {}
// SAFETY: as for `Send`, and `&Detachable` reaches only the handle.
unsafe impl Sync for Detachable {}

impl Detachable {
    /// **Start a thread running `run(arg)`** on `stack` bytes, rounded up to a page and at least
    /// `MIN_STACK`, with a TLS block of `template` if there is one. It ends once `run` returns.
    /// # Safety
    /// `run(arg)` may be called on the new thread; `template` is the program's own, as
    /// [`Template::write_block`] says.
    pub unsafe fn spawn(run: Run, arg: u64, stack: usize, template: Option<&Template>) -> Result<Detachable> {
        let too_large = || Error::from(KError::TooLarge);
        let top = stack.max(MIN_STACK).checked_next_multiple_of(PAGE).ok_or_else(too_large)?;
        let above = top.checked_add(size_of::<Start>()).ok_or_else(too_large)?;
        let (tls_at, end) = match template {
            None => (above, above),
            Some(t) => {
                let (_, _, len) = t.layout().ok_or(Error::from(KError::InvalidArgument))?;
                let at = above.checked_next_multiple_of(t.align.max(8)).ok_or_else(too_large)?;
                (at, at.checked_add(len).ok_or_else(too_large)?)
            }
        };
        let mut mapping = Mapping::anonymous(end)?;
        let base = mapping.as_mut_ptr();
        let tls = match template {
            // SAFETY: the block's bytes lie in the fresh mapping, zero, at a multiple of the
            // template's alignment and 8 from its page-aligned start; the image as this fn says.
            Some(t) => unsafe { t.write_block(base.add(tls_at)) }.ok_or(Error::from(KError::InvalidArgument))?,
            None => 0,
        };
        // SAFETY: `top` is a page into the mapping, aligned for a `Start`, which fits below `tls_at`.
        let start = unsafe { base.add(top) }.cast::<Start>();
        let len = mapping.len() as u64;
        let begun = Start { state: AtomicU32::new(RUNNING), run, arg, tls, base: base as u64, len };
        // SAFETY: as above, and no thread has the mapping yet.
        unsafe { start.write(begun) };
        let (stack_top, handed) = (base as u64 + top as u64, start.expose_provenance() as u64);
        let start = NonNull::new(start).ok_or(Error::from(KError::KernelError))?;
        let thread = super::create(begin, stack_top, handed, 0)?;
        Ok(Detachable { thread, mapping: Some(mapping), start })
    }

    /// The thread, to wait on beside other handles.
    pub fn thread(&self) -> &Handle<Thread, Only> {
        &self.thread
    }

    /// **Wait until the thread has ended**, then give its mapping back. A wait that fails leaves the
    /// mapping, as the thread may still run in it.
    pub fn join(mut self) -> Result<()> {
        let mapping = self.mapping.take();
        match self.thread.ended(Deadline::NEVER) {
            Ok(true) => {
                drop(mapping);
                Ok(())
            }
            ended => {
                let _kept = mapping.map(Mapping::into_raw);
                ended.and(Err(Error::from(KError::KernelError)))
            }
        }
    }
}

impl Drop for Detachable {
    fn drop(&mut self) {
        let Some(mapping) = self.mapping.take() else { return };
        // SAFETY: the `Start` lies in the mapping, which this value holds until the swap: after it,
        // a thread still running owns it.
        let state = unsafe { &(*self.start.as_ptr()).state };
        if state.swap(DETACHED, Ordering::AcqRel) == RUNNING {
            let _theirs = mapping.into_raw();
        } else if self.thread.ended(Deadline::NEVER) == Ok(true) {
            drop(mapping);
        } else {
            let _kept = mapping.into_raw();
        }
    }
}

/// Where a [`Detachable`] thread begins, handed its `Start`.
extern "C" fn begin(_: u64, _: u64, _: u64, start: u64) -> ! {
    begun(core::ptr::with_exposed_provenance::<Start>(start as usize))
}

/// The thread's TLS base set before anything reads TLS, then its `run`, then its end.
fn begun(start: *const Start) -> ! {
    // SAFETY: `spawn` wrote the `Start`, which lives as long as the thread runs, and nothing writes
    // these fields.
    let (run, arg, tls) = unsafe { ((*start).run, (*start).arg, (*start).tls) };
    // SAFETY: `tls` is the block `spawn` wrote in this thread's mapping, which outlives every read of
    // TLS on this thread; nothing on it has read TLS before.
    if tls != 0 && unsafe { super::set_tls_base(tls) }.is_err() {
        crate::crash(CRASH_ABORTED);
    }
    // SAFETY: as `spawn`'s caller promised.
    unsafe { run(arg) };
    end(start)
}

/// End the thread. Detached, it gives back its mapping, `start`'s, as it goes; otherwise whoever joins
/// it or detaches it does, once it has ended.
fn end(start: *const Start) -> ! {
    // SAFETY: the `Start` lives until the swap, the thread's last touch of it.
    let (base, len) = unsafe { ((*start).base, (*start).len) };
    // SAFETY: as above.
    if unsafe { &(*start).state }.swap(DONE, Ordering::AcqRel) == DETACHED {
        // SAFETY: detached, nothing else holds the mapping, and nothing here touches it again.
        unsafe { sys::thread_exit_unmapping(base, len, 0) }
    }
    sys::thread_exit(0)
}

#[cfg(test)]
mod tests;
