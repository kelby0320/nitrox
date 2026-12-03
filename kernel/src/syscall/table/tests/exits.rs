//! `sys_process_exit`: the kinds a process may end itself as, and those it may not.

use super::*;
use crate::libkern::SysCaps;
use crate::mm::addr_space::AddressSpace;
use crate::object::thread::test_support::user_thread_no_stack;
use crate::object::{MemoryObject, Process};

/// **A process ends itself `Normal` or `Crashed`**: `Killed`, a supervisor's to say, and every other
/// kind are refused, returning, before anything of the process ends: a handle it holds is still open.
#[test]
fn an_exit_of_another_kind_is_refused_and_ends_nothing() {
    const PID: u32 = 4497;
    init_global_heap();
    global::init_for_tests();
    install(PID, ObjectRef::new(MemoryObject::try_new(PAGE_SIZE).unwrap()), Rights::MAP_READ).unwrap();
    let process = Ref::new(Process::try_new_user(PID, AddressSpace::new().unwrap(), SysCaps::empty()).unwrap());
    let me = Ref::new(user_thread_no_stack(1, process, 0x40_0000, 0x7fff_f000));
    for refused in [ExitKind::Killed as u64, 3, 1 << 32, u64::MAX] {
        let answer = crate::sched::with_current(me.clone(), || dispatch(SYS_PROCESS_EXIT, 7, refused, 0, 0, 0, 0));
        assert_eq!(answer, KError::InvalidArgument.as_isize(), "{refused:#x}");
    }
    assert_eq!(global::close_all_owned_by(PID), 1, "its handle still open");
}
