//! Threads in this process, each on a [`Stack`] of its own, or a [`Detachable`] in a mapping of its
//! own.

use libkern::{IoResult, RawHandle, RegisterValues, Rights, ThreadArgs};

use crate::error::{Error, Result, check};
use crate::handle::{Handle, MapReadWrite, Memory, Only, Thread, both};
use crate::memory::Mapping;
use crate::sys;
use crate::time::Deadline;
use libkern::KError;

mod detachable;
pub use detachable::{Detachable, Run};

/// Where a thread begins: `rdi`, `rsi` and `rdx` are `0`, and `rcx`, the fourth, its `arg0`.
pub type Entry = extern "C" fn(u64, u64, u64, u64) -> !;

/// A thread's stack: a mapping of its own, above a page the kernel leaves unmapped, its frames taken
/// when it is made, so a thread never faults for want of one.
pub struct Stack(Mapping<MapReadWrite>);

impl Stack {
    /// `bytes` of stack, rounded up to a page.
    pub fn new(bytes: usize) -> Result<Stack> {
        let len = bytes.checked_next_multiple_of(4096).ok_or(Error::from(KError::TooLarge))?;
        Ok(Stack(Handle::<Memory, MapReadWrite>::create(len)?.map(len)?))
    }

    /// Keep it mapped for the rest of the process's life, for a thread that may still run on it.
    fn keep(self) {
        let _kept = self.0.into_raw();
    }

    fn top(&self) -> u64 {
        self.0.as_ptr() as u64 + self.0.len() as u64
    }
}

/// What `sys_thread_create` grants on the thread it starts.
fn granted() -> Rights {
    Rights::from_bits(libkern::abi::THREAD_RIGHTS)
}

/// Start a thread at `entry` on `stack`, its fourth argument `arg0`.
///
/// **The stack is the thread's for the rest of the process's life**; [`spawn_on`] keeps it, to give
/// it back once the thread has ended.
pub fn start(entry: Entry, stack: Stack, arg0: u64) -> Result<Handle<Thread, Only>> {
    start_on(entry, stack, arg0, 0)
}

/// [`start`] on the CPUs whose bits are set in `cpus`; `0` is any.
pub fn start_on(entry: Entry, stack: Stack, arg0: u64, cpus: u8) -> Result<Handle<Thread, Only>> {
    let thread = create(entry, stack.top(), arg0, cpus)?;
    stack.keep();
    Ok(thread)
}

/// A thread [`spawn_on`] started, and the stack it runs on, which [`join`](Self::join) gives back
/// once the thread has ended. One dropped unjoined keeps its stack, as [`start`] does.
pub struct Joinable {
    thread: Handle<Thread, Only>,
    stack: Option<Stack>,
}

/// [`start_on`], keeping `stack` for [`Joinable::join`] to give back.
pub fn spawn_on(entry: Entry, stack: Stack, arg0: u64, cpus: u8) -> Result<Joinable> {
    let thread = create(entry, stack.top(), arg0, cpus)?;
    Ok(Joinable { thread, stack: Some(stack) })
}

impl Joinable {
    /// The thread, to wait on beside other handles or to settle a fault of.
    pub fn thread(&self) -> &Handle<Thread, Only> {
        &self.thread
    }

    /// Wait until the thread has ended, or `deadline` passes: its stack once it has, the caller's
    /// now to let go or start another thread on, and `None` before. `InvalidArgument` once given.
    pub fn join(&mut self, deadline: Deadline) -> Result<Option<Stack>> {
        if self.stack.is_none() {
            return Err(Error::from(KError::InvalidArgument));
        }
        Ok(if self.thread.ended(deadline)? { self.stack.take() } else { None })
    }
}

impl Drop for Joinable {
    fn drop(&mut self) {
        if let Some(stack) = self.stack.take() {
            stack.keep();
        }
    }
}

/// A thread at `entry` on the stack below `top`, which its callers keep mapped until it has ended.
fn create(entry: Entry, top: u64, arg0: u64, cpus: u8) -> Result<Handle<Thread, Only>> {
    let args = ThreadArgs {
        entry: entry as usize as u64,
        // The top: the kernel enters with `rsp` 8 below a 16-byte boundary, as after a `call`.
        user_sp: top,
        arg0,
        class: 0,
        rt_priority: 0,
        nice: 0,
        cpu_affinity: cpus,
        _reserved: [0; 36],
    };
    // SAFETY: `entry` never returns and takes the registers the kernel sets, and the stack is this
    // thread's alone from here on: its callers keep it mapped until the thread has ended.
    let h = check(unsafe { sys::thread_create(&args) })?;
    Ok(Handle::fresh(h, granted()))
}

/// End the calling thread with `status`. The process goes on while another of its threads does.
pub fn exit(status: i32) -> ! {
    sys::thread_exit(status)
}

/// Give this thread's CPU to another thread ready on it, and run again in its turn; at once if none
/// is ready.
pub fn yield_now() {
    sys::thread_yield();
}

/// Set the calling thread's TLS base, which is `0` until it does: what `fs:` addresses are from on
/// x86_64. `InvalidArgument` for an address outside the user half.
/// # Safety
/// `base` is the thread's TLS block as its compiler lays one out, staying mapped while anything on
/// the thread reads TLS, and nothing on it holds a reference into the block a former base named.
pub unsafe fn set_tls_base(base: u64) -> Result<()> {
    // SAFETY: forwarded from this fn's contract.
    check(unsafe { sys::thread_set_tls(base) }).map(|_| ())
}

/// How a thread suspended on a fault goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// Run the instruction that faulted again, which faults again unless its cause has gone.
    Resume,
    /// End the thread with this status.
    Terminate(i32),
}

both!([] Thread, Only {
    /// Wait until the thread has ended, or `deadline` passes: `true` once it has. Needs `WAIT`.
    pub fn ended(&self, deadline: Deadline) -> Result<bool> {
        let mut result = [IoResult { handle: 0, status: 0, reserved: 0, result: 0 }];
        match sys::wait(&[self.raw().0], &mut result, deadline.ns()) {
            1 => Ok(true),
            n if n == KError::TimedOut as i64 || n == KError::WouldBlock as i64 => Ok(false),
            n => Err(Error::from_status(n as i32)),
        }
    }

    /// The registers it faulted with: `InvalidArgument` unless it is suspended on a fault. Needs
    /// `SIGNAL`.
    pub fn fault_registers(&self) -> Result<RegisterValues> {
        let mut regs = RegisterValues { regs: [0; 18] };
        check(sys::thread_get_registers(self.raw().0, &mut regs))?;
        Ok(regs)
    }

    /// Go on with it, suspended on a fault, as `how` says: `InvalidArgument` unless it is
    /// suspended. Needs `SIGNAL`.
    pub fn settle(&self, how: Disposition) -> Result<()> {
        let (disposition, code) = match how {
            Disposition::Resume => (0, 0),
            Disposition::Terminate(status) => (2, status as u32 as u64),
        };
        check(sys::exception_resume(self.raw().0, disposition, code)).map(|_| ())
    }
});

/// Start a thread in this process from `args` (a libkern [`ThreadArgs`]), returning an
/// owning handle. The `RealTime` class in `args` requires the `REAL_TIME` syscap
/// (else `Err`). The kernel grants `SIGNAL | TERMINATE | INSPECT | DUPLICATE | WAIT`.
/// # Safety
/// `args.entry` is an `extern "C"` function that never returns, and `args.user_sp` tops a stack
/// that nothing else uses, mapped for as long as the thread runs.
pub unsafe fn thread_create(args: &ThreadArgs) -> Result<Handle<Thread, Only>> {
    // SAFETY: forwarded from this fn's contract.
    let h = check(unsafe { sys::thread_create(args) })?;
    // SAFETY: `sys_thread_create` returned a fresh thread handle we own.
    Ok(unsafe { Handle::from_raw(RawHandle(h), granted()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use libkern::abi::USER_VIRT_END;

    extern "C" fn worker(_: u64, _: u64, _: u64, _arg0: u64) -> ! {
        unreachable!("the mock starts no thread")
    }

    #[test]
    fn a_thread_keeps_its_stack_and_is_handed_its_top() {
        sys::reset();
        let stack = Stack::new(5000).unwrap();
        let (base, len) = (stack.0.as_ptr() as u64, stack.0.len() as u64);
        assert_eq!(len, 8192);
        let t = start(worker, stack, 42).unwrap();
        let args = sys::threads().pop().unwrap();
        assert_eq!((args.user_sp, args.arg0, args.cpu_affinity), (base + len, 42, 0));
        drop(t);
        assert_eq!(sys::mappings(), 1, "the stack outlives the handle");
    }

    #[test]
    fn a_pinned_thread_asks_for_its_cpus() {
        sys::reset();
        start_on(worker, Stack::new(4096).unwrap(), 0, 1 << 3).unwrap();
        assert_eq!(sys::threads().pop().unwrap().cpu_affinity, 1 << 3);
    }

    #[test]
    fn a_joined_thread_gives_its_stack_back_once_it_has_ended_and_only_once() {
        sys::reset();
        let mut j = spawn_on(worker, Stack::new(4096).unwrap(), 0, 1 << 2).unwrap();
        assert_eq!(sys::threads().pop().unwrap().cpu_affinity, 1 << 2);
        assert!(j.join(Deadline::POLL).unwrap().is_none(), "running");
        assert!(j.join(Deadline::at(5)).unwrap().is_none(), "running, to a deadline");
        sys::end_thread(j.thread().raw().0);
        let stack = j.join(Deadline::NEVER).unwrap().expect("ended");
        assert_eq!(sys::mappings(), 1, "given back mapped");
        drop(stack);
        assert_eq!(sys::mappings(), 0, "and let go by its caller");
        assert_eq!(j.join(Deadline::POLL).err().map(|e| e.code()), Some(KError::InvalidArgument));
    }

    #[test]
    fn a_join_whose_wait_fails_keeps_the_stack() {
        sys::reset();
        let mut j = spawn_on(worker, Stack::new(4096).unwrap(), 0, 0).unwrap();
        sys::fail_next_wait(KError::OutOfMemory as i64);
        assert_eq!(j.join(Deadline::NEVER).err().map(|e| e.code()), Some(KError::OutOfMemory));
        assert_eq!(sys::mappings(), 1, "kept, as the thread may still run on it");
        sys::end_thread(j.thread().raw().0);
        assert!(j.join(Deadline::POLL).unwrap().is_some(), "and given back once it has ended");
    }

    #[test]
    fn a_joinable_dropped_unjoined_keeps_its_stack() {
        sys::reset();
        drop(spawn_on(worker, Stack::new(4096).unwrap(), 0, 0).unwrap());
        assert_eq!(sys::mappings(), 1, "the thread may still run on it");
    }

    #[test]
    fn a_thread_is_waited_on_with_wait_alone() {
        sys::reset();
        let t = start(worker, Stack::new(4096).unwrap(), 0).unwrap();
        let blind = t.duplicate(Rights::SIGNAL).unwrap();
        assert_eq!(blind.ended(Deadline::POLL).err().map(|e| e.code()), Some(KError::NoAccess));
        assert_eq!(t.ended(Deadline::POLL).ok(), Some(false));
        sys::end_thread(t.raw().0);
        assert_eq!(t.ended(Deadline::POLL).ok(), Some(true));
        assert_eq!(blind.ended(Deadline::NEVER).err().map(|e| e.code()), Some(KError::NoAccess), "ended");
    }

    /// **A stack's frames are taken when it is made**, so one the machine cannot back is refused
    /// there, not met by a thread that faults on its first touch.
    #[test]
    fn a_stack_is_backed_when_it_is_made() {
        sys::reset();
        sys::fail_next_create(KError::OutOfMemory as i32);
        assert_eq!(Stack::new(4096).err().map(|e| e.code()), Some(KError::OutOfMemory));
    }

    #[test]
    fn a_stack_too_large_to_round_is_refused() {
        sys::reset();
        assert_eq!(Stack::new(usize::MAX).err().unwrap().code(), KError::TooLarge);
    }

    /// Its registers are there only while it is suspended on a fault, and settling it once ends
    /// that.
    #[test]
    fn a_faulted_thread_is_read_and_settled_once() {
        sys::reset();
        let t = start(worker, Stack::new(4096).unwrap(), 0).unwrap();
        let invalid = Err(KError::InvalidArgument);
        assert_eq!(t.fault_registers().map(|r| r.regs).map_err(|e| e.code()), invalid, "running");
        let mut regs = RegisterValues { regs: [0; 18] };
        regs.regs[16] = 0x40_1000;
        sys::fault_thread(t.raw().0, regs);
        assert_eq!(t.fault_registers().unwrap().regs, regs.regs);
        assert!(t.settle(Disposition::Terminate(7)).is_ok());
        assert_eq!(sys::settled(), [(2, 7)], "terminated with its status");
        assert_eq!(t.fault_registers().map(|r| r.regs).map_err(|e| e.code()), invalid, "settled");
        assert_eq!(t.settle(Disposition::Resume).map_err(|e| e.code()), Err(KError::InvalidArgument), "settled once");
    }

    /// Each disposition reaches the kernel as its own number, a negative status whole.
    #[test]
    fn a_resume_and_a_terminate_say_which_they_are() {
        sys::reset();
        let t = start(worker, Stack::new(4096).unwrap(), 0).unwrap();
        sys::fault_thread(t.raw().0, RegisterValues { regs: [0; 18] });
        t.settle(Disposition::Resume).unwrap();
        sys::fault_thread(t.raw().0, RegisterValues { regs: [0; 18] });
        t.settle(Disposition::Terminate(-3)).unwrap();
        let settled = sys::settled();
        assert_eq!(settled[0], (0, 0));
        assert_eq!((settled[1].0, settled[1].1 as i32), (2, -3), "as the kernel reads it, an `i32`");
    }

    #[test]
    fn a_thread_handle_without_signal_can_neither_read_nor_settle() {
        sys::reset();
        let t = start(worker, Stack::new(4096).unwrap(), 0).unwrap();
        sys::fault_thread(t.raw().0, RegisterValues { regs: [0; 18] });
        let blind = t.duplicate(Rights::INSPECT).unwrap();
        assert_eq!(blind.fault_registers().map(|r| r.regs).map_err(|e| e.code()), Err(KError::NoAccess));
        assert_eq!(blind.settle(Disposition::Resume).map_err(|e| e.code()), Err(KError::NoAccess));
        assert!(t.fault_registers().is_ok(), "still suspended: the refusals settled nothing");
    }

    #[test]
    fn a_tls_base_outside_the_user_half_is_refused_and_not_set() {
        sys::reset();
        // SAFETY: the model only records a base, and nothing here reads TLS through one.
        let set = |base| unsafe { set_tls_base(base) }.map_err(|e| e.code());
        assert_eq!((set(USER_VIRT_END - 1), sys::tls_base()), (Ok(()), USER_VIRT_END - 1));
        assert_eq!(set(USER_VIRT_END), Err(KError::InvalidArgument));
        assert_eq!(sys::tls_base(), USER_VIRT_END - 1, "the refused one is not set");
        assert_eq!((set(0), sys::tls_base()), (Ok(()), 0));
    }

    #[test]
    fn a_refused_thread_gives_its_stack_back() {
        sys::reset();
        sys::fail_next_thread(libkern::KError::NoAccess as i32);
        assert!(start(worker, Stack::new(4096).unwrap(), 0).is_err());
        assert_eq!(sys::mappings(), 0, "no thread runs on it");
        sys::fail_next_thread(libkern::KError::NoAccess as i32);
        assert!(spawn_on(worker, Stack::new(4096).unwrap(), 0, 0).is_err());
        assert_eq!(sys::mappings(), 0, "nor on one spawned");
    }

    #[test]
    fn a_yield_is_the_kernels() {
        let before = sys::yields();
        yield_now();
        assert_eq!(sys::yields(), before + 1);
    }
}
