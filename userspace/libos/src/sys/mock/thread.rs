//! The model's threads: one suspended on a fault is read and settled as the kernel does.

use super::*;
use core::sync::atomic::{AtomicU32, Ordering};

/// The model runs no thread to end, so a test that reaches this has gone wrong.
pub fn thread_exit(status: i32) -> ! {
    panic!("thread_exit({status})")
}

pub fn thread_get_registers(thread: u64, out: &mut RegisterValues) -> i64 {
    with(|m| match m.typed(thread, Rights::SIGNAL, KObjectType::Thread) {
        Ok((o, _)) => match m.objects[o] {
            Object::Thread(Some(regs)) => {
                *out = regs;
                0
            }
            _ => e(KError::InvalidArgument),
        },
        Err(r) => r,
    })
}

/// The disposition is checked before the handle, as the kernel checks it.
pub fn exception_resume(thread: u64, disposition: u64, code: u64) -> i64 {
    if !matches!(disposition, 0 | 2) {
        return e(KError::Unsupported);
    }
    with(|m| match m.typed(thread, Rights::SIGNAL, KObjectType::Thread) {
        Ok((o, _)) if matches!(m.objects[o], Object::Thread(Some(_))) => {
            m.objects[o] = Object::Thread(None);
            m.settled.push((disposition, code));
            0
        }
        Ok(_) => e(KError::InvalidArgument),
        Err(r) => r,
    })
}

/// Suspend thread `h` on a fault with `regs`, as a fault in it would.
pub fn fault_thread(h: u64, regs: RegisterValues) {
    with(|m| {
        let (o, _) = m.typed(h, Rights::empty(), KObjectType::Thread).expect("a thread handle");
        m.objects[o] = Object::Thread(Some(regs));
    })
}

/// Each `exception_resume` the model took, as `(disposition, code)`: 0 resumes, 2 terminates.
pub fn settled() -> Vec<(u64, u64)> {
    with(|m| m.settled.clone())
}

/// # Safety
/// None in the model, which only records it; as the kernel's otherwise.
pub unsafe fn thread_set_tls(base: u64) -> i64 {
    if base >= libkern::abi::USER_VIRT_END {
        return e(KError::InvalidArgument);
    }
    with(|m| m.tls_base = base);
    0
}

/// The TLS base last set.
pub fn tls_base() -> u64 {
    with(|m| m.tls_base)
}

/// A wait on a word, as [`wait`](super::super::wait)'s: it ends by a wake [`wake_next_wait_on`] left
/// for it, and else the model's clock goes to the deadline.
pub fn wait_word(word: &AtomicU32, expected: u32, deadline: u64) -> i64 {
    with(|m| {
        if let Some(r) = m.fail_wait.take() {
            return r;
        }
        let ended = word.load(Ordering::Relaxed) != expected || m.wake_next.take() == Some(word.as_ptr() as u64);
        match deadline {
            _ if ended => libkern::abi::WAIT_WORD as i64,
            0 => e(KError::WouldBlock),
            u64::MAX => panic!("a wait for ever on a word no thread wakes"),
            at => {
                m.clock = m.clock.max(at);
                e(KError::TimedOut)
            }
        }
    })
}

/// A wake, kept to be read back.
pub fn wake(word: &AtomicU32, count: u64) -> i64 {
    with(|m| m.woken.push((word.as_ptr() as u64, count)));
    0
}

/// Wake the next wait on a word, if it is on `word`.
pub fn wake_next_wait_on(word: &AtomicU32) {
    with(|m| m.wake_next = Some(word.as_ptr() as u64));
}

/// Each wake asked for, as `(word, count)`.
pub fn woken() -> Vec<(u64, u64)> {
    with(|m| m.woken.clone())
}
