//! `sys_wait` on a `Thread` handle: signaled once its thread has ended, with `WAIT`.

use super::*;
use crate::libkern::thread::THREAD_RIGHTS;
use crate::object::Thread;

/// **A thread's handle is waited on, with `WAIT`, which `sys_thread_create`'s carries, and signals
/// once the thread has ended.**
#[test]
fn a_thread_handle_signals_once_its_thread_has_ended() {
    init_global_heap();
    crate::handle::global::init_for_tests();
    let th = Ref::new(Thread::try_new(1, 0).unwrap());
    let h = install(0, th.clone().erase(), Rights::from_bits_truncate(THREAD_RIGHTS)).unwrap();
    let blind = install(0, th.clone().erase(), Rights::SIGNAL).unwrap();
    let mut out = IoResult::ready(0);
    let results = &raw mut out as u64;
    let wait = |h: RawHandle, deadline| dispatch(SYS_WAIT, &raw const h as u64, 1, results, deadline, 0, 0);
    crate::sched::with_current(Ref::new(Thread::try_new(0, 0).unwrap()), || {
        assert_eq!(wait(blind, 0), KError::NoAccess.as_isize(), "without WAIT");
        assert_eq!(wait(h, 0), KError::WouldBlock.as_isize(), "running");
        crate::sched::end_for_test(&th);
        assert_eq!(wait(blind, u64::MAX), KError::NoAccess.as_isize(), "without WAIT, ended");
        for deadline in [0, u64::MAX] {
            assert_eq!(wait(h, deadline), 1, "ended, deadline {deadline}");
        }
    });
    assert_eq!(out, IoResult::ready(h.bits()));
    for h in [h, blind] {
        drop(crate::handle::global::get().close(h, 0).unwrap());
    }
}
