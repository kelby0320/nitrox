//! An exit of a kind a process may not end itself as.

use libkern::abi::EXIT_KILLED;
use libkern::{KError, SYS_PROCESS_EXIT, syscall2};

/// **`Killed` and an unknown kind are refused, and the process goes on**: each call returns
/// `InvalidArgument`, which a kernel that took either as an exit could not.
pub(crate) fn exits_of_another_kind_are_refused_test() -> bool {
    for kind in [EXIT_KILLED as u64, 3] {
        // SAFETY: a register-only call, which either ends this process or returns.
        let answer = unsafe { syscall2(SYS_PROCESS_EXIT, 0x4b49, kind) };
        if answer != KError::InvalidArgument as i64 {
            libos::log::write(b"boot-probe: an exit of another kind FAIL: not refused\n");
            return false;
        }
    }
    libos::log::write(b"boot-probe: an exit as killed, or of an unknown kind, is refused ok\n");
    true
}
