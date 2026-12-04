use super::*;
use crate::sys::mock as sys;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::AtomicU64;

static RAN_WITH: AtomicU64 = AtomicU64::new(0);

/// # Safety
/// None: it records its argument.
unsafe fn run(arg: u64) {
    RAN_WITH.store(arg, Ordering::Relaxed);
}

fn spawned(stack: usize) -> Detachable {
    // SAFETY: `run` records its argument, and no template is read.
    unsafe { Detachable::spawn(run, 7, stack, None) }.unwrap()
}

/// The `Start` the thread was handed, as the model recorded it.
fn handed() -> *const Start {
    core::ptr::with_exposed_provenance(sys::threads().last().unwrap().arg0 as usize)
}

/// What the thread's end does in the model: the unmap if it does one, then a panic for the exit.
fn ended(start: *const Start) {
    let exit = catch_unwind(AssertUnwindSafe(|| end(start))).unwrap_err();
    assert_eq!(exit.downcast_ref::<String>().map(String::as_str), Some("thread_exit(0)"));
}

/// **The thread starts on its stack's top, handed what it starts from just above**, its TLS block
/// above that, the template copied below a pointer holding itself, all in one mapping.
#[test]
fn a_thread_starts_above_its_stack_and_below_its_tls_block() {
    sys::reset();
    let image = [9u8; 13];
    let template = Template { image: image.as_ptr() as u64, image_len: 13, size: 24, align: 16 };
    // SAFETY: `run` records its argument, and `image` is this test's.
    let t = unsafe { Detachable::spawn(run, 7, 70_000, Some(&template)) }.unwrap();
    let args = sys::threads().pop().unwrap();
    let base = t.mapping.as_ref().unwrap().as_ptr() as u64;
    let top = base + 18 * 4096;
    assert_eq!((args.user_sp, args.arg0), (top, top), "the stack rounded to a page");
    // SAFETY: the `Start` lies in the mapping `t` holds.
    let start = unsafe { &*handed() };
    assert_eq!((start.arg, start.base, start.state.load(Ordering::Relaxed)), (7, base, RUNNING));
    assert_eq!(start.tls % 16, 0, "the pointer: 24 bytes rounded to 32 below it, at a multiple of 16");
    assert!(start.tls > top + size_of::<Start>() as u64, "above what it starts from");
    let mapped = t.mapping.as_ref().unwrap().len() as u64;
    assert!(base + mapped >= start.tls + 8, "the pointer's word in the mapping, not in its rounding");
    // SAFETY: the block lies in the mapping.
    let (copy, word) = unsafe { (*((start.tls - 32) as *const [u8; 13]), *(start.tls as *const u64)) };
    assert_eq!((copy, word), (image, start.tls), "the template 32 below, as rounded to 16");
    assert_eq!(sys::mappings(), 1);
}

/// **Its entry sets its TLS base first**, runs it with its argument, and ends it.
#[test]
fn its_entry_sets_its_tls_base_runs_it_and_ends_it() {
    sys::reset();
    let image = [1u8; 8];
    let template = Template { image: image.as_ptr() as u64, image_len: 8, size: 8, align: 8 };
    // SAFETY: as above.
    let t = unsafe { Detachable::spawn(run, 11, 4096, Some(&template)) }.unwrap();
    let start = handed();
    // SAFETY: the `Start` lies in the mapping `t` holds.
    let tls = unsafe { (*start).tls };
    let exit = catch_unwind(AssertUnwindSafe(|| begun(start))).unwrap_err();
    sys::end_thread(t.thread().raw().0);
    assert_eq!(exit.downcast_ref::<String>().map(String::as_str), Some("thread_exit(0)"));
    assert_eq!((sys::tls_base(), RAN_WITH.load(Ordering::Relaxed)), (tls, 11));
    assert_eq!(sys::mappings(), 1, "not detached: its end leaves the mapping");
    t.join().unwrap();
    assert_eq!(sys::mappings(), 0, "the join gives it back");
}

/// **Detached while it runs, the thread gives its mapping back as it ends**, the whole of it by its
/// length: the drop leaves it.
#[test]
fn a_thread_detached_while_running_gives_its_mapping_back_itself() {
    sys::reset();
    let t = spawned(4096);
    let mapping = t.mapping.as_ref().unwrap();
    let whole = (mapping.as_ptr() as u64, mapping.len() as u64);
    drop(t);
    assert_eq!(sys::mappings(), 1, "the thread still runs in it");
    ended(handed());
    assert_eq!(sys::mappings(), 0, "given back by the thread");
    assert_eq!(sys::unmaps().last(), Some(&whole), "by its base and its length");
}

/// **A stack asked for smaller than `MIN_STACK`, or none, is `MIN_STACK`**, as `std` asks for a
/// least, not an exact size: the thread's first push lands in its stack, not below its mapping.
#[test]
fn a_stack_too_small_is_the_least() {
    for asked in [0, 1, 4096, MIN_STACK - 1] {
        sys::reset();
        let t = spawned(asked);
        let base = t.mapping.as_ref().unwrap().as_ptr() as u64;
        assert_eq!(sys::threads().pop().unwrap().user_sp - base, MIN_STACK as u64, "asked for {asked}");
    }
}

/// **A thread whose TLS base is refused ends the program crashed** before it runs anything.
#[test]
fn a_refused_tls_base_crashes_before_the_run() {
    sys::reset();
    let image = [1u8; 8];
    let template = Template { image: image.as_ptr() as u64, image_len: 8, size: 8, align: 8 };
    // SAFETY: as above.
    let _t = unsafe { Detachable::spawn(run, 13, 4096, Some(&template)) }.unwrap();
    sys::fail_next_tls(KError::InvalidArgument as i32);
    let crash = catch_unwind(AssertUnwindSafe(|| begun(handed()))).unwrap_err();
    let said = crash.downcast_ref::<String>().cloned();
    assert_eq!(said.as_deref(), Some(format!("crash({CRASH_ABORTED})").as_str()));
    assert_ne!(RAN_WITH.load(Ordering::Relaxed), 13, "not run");
}

/// **A template whose image is longer than its block is refused**, writing nothing.
#[test]
fn a_template_longer_than_its_block_is_refused() {
    sys::reset();
    let image = [1u8; 64];
    let template = Template { image: image.as_ptr() as u64, image_len: 64, size: 8, align: 8 };
    // SAFETY: as above.
    let refused = unsafe { Detachable::spawn(run, 0, 4096, Some(&template)) };
    assert_eq!(refused.err().map(|e| e.code()), Some(KError::InvalidArgument));
    assert_eq!(sys::mappings(), 0);
}

/// **Detached once it has run, the drop waits for its end and gives the mapping back.**
#[test]
fn a_thread_detached_once_it_has_run_is_waited_for_and_given_back_by_the_drop() {
    sys::reset();
    let t = spawned(4096);
    ended(handed());
    assert_eq!(sys::mappings(), 1, "its end leaves it to the drop");
    sys::end_thread(t.thread().raw().0);
    drop(t);
    assert_eq!(sys::mappings(), 0);
}

/// **A join or a drop whose wait fails keeps the mapping**, as the thread may still run in it.
#[test]
fn a_failed_wait_keeps_the_mapping() {
    sys::reset();
    let t = spawned(4096);
    sys::fail_next_wait(KError::OutOfMemory as i64);
    assert_eq!(t.join().err().map(|e| e.code()), Some(KError::OutOfMemory));
    assert_eq!(sys::mappings(), 1);
    let t = spawned(4096);
    ended(handed());
    sys::fail_next_wait(KError::OutOfMemory as i64);
    drop(t);
    assert_eq!(sys::mappings(), 2, "the drop's failed wait keeps it too");
}

/// **A thread the kernel refuses gives its mapping back**, and a stack too large to round is refused.
#[test]
fn a_refused_thread_gives_its_mapping_back() {
    sys::reset();
    sys::fail_next_thread(KError::NoAccess as i32);
    // SAFETY: as above.
    let refused = unsafe { Detachable::spawn(run, 0, 4096, None) };
    assert_eq!(refused.err().map(|e| e.code()), Some(KError::NoAccess));
    assert_eq!(sys::mappings(), 0);
    // SAFETY: as above.
    let huge = unsafe { Detachable::spawn(run, 0, usize::MAX, None) };
    assert_eq!(huge.err().map(|e| e.code()), Some(KError::TooLarge));
}
