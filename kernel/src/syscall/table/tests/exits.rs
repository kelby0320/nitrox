//! `sys_process_exit`: the kinds a process may end itself as, and those it may not.

use super::*;
use crate::object::Thread;

/// **A process ends itself `Normal` or `Crashed`**: `Killed`, a supervisor's to say, and every other
/// kind are refused, returning, before anything of the process ends.
#[test]
fn an_exit_of_another_kind_is_refused_and_ends_nothing() {
    init_global_heap();
    let me = Ref::new(Thread::try_new(0, 0).unwrap());
    for refused in [ExitKind::Killed as u64, 3, 1 << 32, u64::MAX] {
        let answer = crate::sched::with_current(me.clone(), || dispatch(SYS_PROCESS_EXIT, 7, refused, 0, 0, 0, 0));
        assert_eq!(answer, KError::InvalidArgument.as_isize(), "{refused:#x}");
    }
}
