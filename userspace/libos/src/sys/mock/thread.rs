//! The model's threads: one suspended on a fault is read and settled as the kernel does.

use super::*;
use core::sync::atomic::{AtomicU32, Ordering};

/// What the model's thread is doing: it ends only when a test says so, with [`end_thread`].
#[derive(Clone, Copy)]
pub enum ThreadIs {
    Running,
    /// Suspended on a fault, with the registers it faulted with.
    Suspended(RegisterValues),
    Ended,
}

/// The model runs no thread to end, so a test that reaches this has gone wrong.
pub fn thread_exit(status: i32) -> ! {
    panic!("thread_exit({status})")
}

/// The unmap, then the end the model cannot run, as [`thread_exit`].
/// # Safety
/// None in the model, which frees no memory.
pub unsafe fn thread_exit_unmapping(addr: u64, len: u64, status: i32) -> ! {
    // SAFETY: the model frees nothing.
    unsafe { memory_unmap(addr, len) };
    thread_exit(status)
}

pub fn thread_get_registers(thread: u64, out: &mut RegisterValues) -> i64 {
    with(|m| match m.typed(thread, Rights::SIGNAL, KObjectType::Thread) {
        Ok((o, _)) => match m.objects[o] {
            Object::Thread(ThreadIs::Suspended(regs)) => {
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
        Ok((o, _)) if matches!(m.objects[o], Object::Thread(ThreadIs::Suspended(_))) => {
            m.objects[o] = Object::Thread(ThreadIs::Running);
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
        m.objects[o] = Object::Thread(ThreadIs::Suspended(regs));
    })
}

/// End thread `h`, as its exit would: a wait on it is signaled from here.
pub fn end_thread(h: u64) {
    with(|m| {
        let (o, _) = m.typed(h, Rights::empty(), KObjectType::Thread).expect("a thread handle");
        m.objects[o] = Object::Thread(ThreadIs::Ended);
    })
}

/// Each `exception_resume` the model took, as `(disposition, code)`: 0 resumes, 2 terminates.
pub fn settled() -> Vec<(u64, u64)> {
    with(|m| m.settled.clone())
}

/// A yield, which the model counts: it runs no other thread.
pub fn thread_yield() -> i64 {
    with(|m| m.yields += 1);
    0
}

/// How many yields the model took.
pub fn yields() -> u64 {
    with(|m| m.yields)
}

/// # Safety
/// None in the model, which only records it; as the kernel's otherwise.
pub unsafe fn thread_set_tls(base: u64) -> i64 {
    if let Some(status) = with(|m| m.fail_tls.take()) {
        return status as i64;
    }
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

/// A wait on a word, in the kernel's order: a word that differs, a poll, then a wake
/// [`wake_next_wait_on`] left for this word, or the deadline.
pub fn wait_word(word: &AtomicU32, expected: u32, deadline: u64) -> i64 {
    with(|m| {
        m.waits += 1;
        assert!(m.waits < 10_000, "a loop of waits that never ends");
        if word.load(Ordering::Relaxed) != expected {
            return libkern::abi::WAIT_WORD as i64;
        }
        if deadline == 0 {
            return e(KError::WouldBlock);
        }
        if let Some(r) = m.fail_wait.take() {
            return r;
        }
        pass_time(m);
        deliver_later(m);
        if m.wake_next == Some(word.as_ptr() as u64) {
            m.wake_next = None;
            return libkern::abi::WAIT_WORD as i64;
        }
        if deadline == u64::MAX {
            panic!("a wait for ever on a word no thread wakes");
        }
        m.clock = m.clock.max(deadline);
        e(KError::TimedOut)
    })
}

/// A wake, kept to be read back, or refused as [`fail_next_wake`](super::fail_next_wake) says.
pub fn wake(word: &AtomicU32, count: u64) -> i64 {
    with(|m| match m.fail_wake.take() {
        Some(r) => r,
        None => {
            m.woken.push((word.as_ptr() as u64, count));
            0
        }
    })
}

/// Wake the next wait on a word, if it is on `word`.
pub fn wake_next_wait_on(word: &AtomicU32) {
    with(|m| m.wake_next = Some(word.as_ptr() as u64));
}

/// Each wake asked for, as `(word, count)`.
pub fn woken() -> Vec<(u64, u64)> {
    with(|m| m.woken.clone())
}
