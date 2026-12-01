//! `sys_thread_set_tls`: what it records and loads, and the bases it refuses.

use super::*;
use crate::arch::loaded_tls_base;
use crate::arch::tls::TlsBase;
use crate::object::Thread;
use crate::sched::SchedToken;

/// **A base in the user half is recorded and loaded, and one past it neither.**
#[test]
fn a_base_is_recorded_and_loaded_unless_it_is_past_the_user_half() {
    init_global_heap();
    let me = Ref::new(Thread::try_new(0, 0).unwrap());
    let set = |base| {
        let answer = crate::sched::with_current(me.clone(), || dispatch(SYS_THREAD_SET_TLS, base, 0, 0, 0, 0, 0));
        (answer, me.tls_base(&SchedToken::for_test()), loaded_tls_base())
    };
    for refused in [USER_VIRT_END, u64::MAX] {
        assert_eq!(set(refused), (KError::InvalidArgument.as_isize(), TlsBase::NONE, None), "{refused:#x}");
    }
    for taken in [USER_VIRT_END - 1, 0x1001, 0] {
        let base = TlsBase::new(taken).unwrap();
        assert_eq!(set(taken), (0, base, Some(base)), "{taken:#x}");
    }
}
