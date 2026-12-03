//! `std::thread` on Nitrox: each thread a `libos::thread::Detachable`, its stack and TLS block in one
//! mapping of its own, taken as it is touched. A joined thread's mapping is given back by its join, a
//! detached one's by the thread itself as it ends.

use crate::ffi::CStr;
use crate::io;
use crate::num::NonZero;
use crate::sys::pal::start::{ROOT, tls_template};
use crate::thread::ThreadInit;
use crate::time::Duration;

/// Linux's, which ported programs were written against: only what a thread touches is taken.
pub const DEFAULT_MIN_STACK_SIZE: usize = 2 * 1024 * 1024;

pub struct Thread(libos::thread::Detachable);

impl Thread {
    // unsafe: see thread::Builder::spawn_unchecked for safety requirements
    pub unsafe fn new(stack: usize, init: Box<ThreadInit>) -> io::Result<Thread> {
        let init = Box::into_raw(init);
        let template = tls_template();
        // SAFETY: `run` takes the box back, once, on the new thread; the template is the program's.
        let spawned =
            unsafe { libos::thread::Detachable::spawn(run, init.expose_provenance() as u64, stack, template.as_ref()) };
        match spawned {
            Ok(thread) => Ok(Thread(thread)),
            Err(e) => {
                // SAFETY: no thread started, so the box is still this one's.
                drop(unsafe { Box::from_raw(init) });
                Err(io::Error::from_raw_os_error(e.code() as i32))
            }
        }
    }

    pub fn join(self) {
        if let Err(e) = self.0.join() {
            rtabort!("a join could not wait for its thread: {e:?}");
        }
    }
}

/// The thread's run: `std`'s start of it, then its thread-locals' destructors, then the runtime's
/// cleanup, as Hermit's does; then `Detachable` ends it.
///
/// # Safety
/// `init` is the box `Thread::new` gave this thread.
unsafe fn run(init: u64) {
    // SAFETY: as this fn's contract says.
    let init = unsafe { Box::from_raw(crate::ptr::with_exposed_provenance_mut::<ThreadInit>(init as usize)) };
    let rust_start = init.init();
    rust_start();
    // SAFETY: nothing on this thread reads its thread-locals after.
    unsafe { crate::sys::thread_local::destructors::run() };
    crate::rt::thread_cleanup();
}

/// How many CPUs are online, from `/proc/cpus` in the program's namespace: an error where its
/// namespace has none.
pub fn available_parallelism() -> io::Result<NonZero<usize>> {
    let root = ROOT.get().ok_or(io::Error::UNKNOWN_THREAD_COUNT)?;
    libos::system::cpus(root).map_err(|e| io::Error::from_raw_os_error(e.code() as i32))
}

/// The kernel numbers no thread.
pub fn current_os_id() -> Option<u64> {
    None
}

pub fn yield_now() {
    libos::thread::yield_now();
}

/// The kernel names no thread: `std` keeps the name, and `Thread::name` answers it.
pub fn set_name(_name: &CStr) {}

/// Sleep at least `dur`, to the kernel's tick; one past what the clock counts to is for ever.
pub fn sleep(dur: Duration) {
    let Ok(now) = libos::time::now() else { return };
    let Some(end) = u64::try_from(dur.as_nanos()).ok().and_then(|ns| now.checked_add(ns)) else {
        return libos::time::sleep_until(libos::Deadline::NEVER);
    };
    while libos::time::now().is_ok_and(|now| now < end) {
        libos::time::sleep_until(libos::Deadline::at(end));
    }
}
