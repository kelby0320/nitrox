//! Blocking on objects, and waking.

use super::*;
use crate::syscall::error::{KError, SysResult};

/// Move a `Blocked` thread from `blocked` to `ready` (state `Ready`). Caller holds
/// `SCHED`. Returns `false` (no-op) if `thread` is not in `blocked` — the backstop for a
/// second waker after the wake-CAS already claimed it. The reference moves `blocked`→`ready`
/// with no refcount change. `thread` is only compared, never followed.
pub(super) fn make_runnable(g: &mut SchedState, thread: *const Thread) -> bool {
    let Some(r) = take_blocked(g, thread) else {
        return false;
    };
    ready_woken(g, r);
    true
}

/// Take `thread` out of `blocked`, or `None` if it is not there. Only compared, never followed.
pub(super) fn take_blocked(g: &mut SchedState, thread: *const Thread) -> Option<Ref<Thread>> {
    take_blocked_at(g, thread.addr())
}

/// [`take_blocked`] of the thread at address `thread`.
pub(super) fn take_blocked_at(g: &mut SchedState, thread: usize) -> Option<Ref<Thread>> {
    let i = g.blocked.iter().position(|r| core::ptr::from_ref::<Thread>(r).addr() == thread)?;
    Some(g.blocked.remove(i))
}

/// Make runnable a thread just taken from `blocked`.
pub(super) fn ready_woken(g: &mut SchedState, r: Ref<Thread>) {
    r.set_state(&mut g.tok, ThreadState::Ready);
    // Re-home onto its CPU (a full home falls back to the least-loaded permitted queue with
    // room).
    place_woken(g, r, "wake placement (every queue the woken thread may go to)");
}

/// What ended a wait: the objects signaled, by slot, and whether its word did, by a wake or by not
/// holding what was expected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fired {
    /// The objects signaled, by slot.
    pub objs: [bool; MAX_WAIT_HANDLES],
    /// Whether the word did.
    pub word: bool,
}

impl Fired {
    fn any(&self) -> bool {
        self.word || self.objs.contains(&true)
    }
}

/// Outcome of [`wait_on`].
pub enum WaitResult {
    /// At least one object signaled, or the word's wait ended.
    Signaled(Fired),
    /// Nothing signaled before the deadline (or a poll found nothing ready).
    TimedOut,
    /// Registration exceeded a per-object or heap reserve, or named a kind no thread waits on.
    OutOfMemory,
    /// The thread's process is exiting, so it does not block: its caller unwinds to the return to
    /// ring 3, where it ends. A wait the exit found blocked is woken, and answers as a timeout.
    /// Never from [`wait_on_io`].
    Ended,
    /// The word's page is not present, so nothing was looked at and nothing waited: page it in, and
    /// wait again. Only from [`wait_on_word`].
    WordAbsent,
}

/// Register the current thread as a waiter on every object in `objs`, of any kind, with an
/// optional `deadline_ns` (absolute monotonic; `0` = poll, `u64::MAX` = no timeout), block until
/// one fires, then unregister and report which signaled. `now` is the current monotonic time.
/// Registration and block happen under a single `SCHED` hold, so a waker cannot slip between them —
/// no lost wakeup. Each object's borrow pins it until this returns. A kind no thread waits on is
/// never ready: a poll finds it so, and a wait that would block on it is refused as over a reserve.
pub fn wait_on(objs: &[&ObjectRef], deadline_ns: u64, now: u64) -> WaitResult {
    wait(objs, None, deadline_ns, now, true)
}

/// [`wait_on`], which also ends once [`wake_word`] wakes `word`, or at once if the word does not
/// hold what is expected. It is read under the hold that blocks, so no wake slips between.
pub fn wait_on_word(objs: &[&ObjectRef], word: &Word, deadline_ns: u64, now: u64) -> WaitResult {
    wait(objs, Some(word), deadline_ns, now, true)
}

/// `sys_wait` on no handles: sleep until `deadline_ns`, on the deadline slot every thread holds,
/// so it is never refused, and answer `TimedOut`. A poll or a wait for ever on nothing is
/// `InvalidArgument`.
pub fn sleep_until(deadline_ns: u64, now: u64) -> SysResult {
    if deadline_ns == 0 || deadline_ns == u64::MAX {
        return Err(KError::InvalidArgument);
    }
    match wait_on(&[], deadline_ns, now) {
        WaitResult::OutOfMemory => Err(KError::OutOfMemory),
        _ => Err(KError::TimedOut),
    }
}

/// [`wait_on`] for a wait that I/O in flight depends on: it never answers [`WaitResult::Ended`],
/// and one the process's exit woke answers as a timeout, for the caller to wait again.
pub fn wait_on_io(objs: &[&ObjectRef], deadline_ns: u64, now: u64) -> WaitResult {
    wait(objs, None, deadline_ns, now, false)
}

/// [`wait_on`] and the others, answering [`WaitResult::Ended`] only if `heed_exit`.
fn wait(refs: &[&ObjectRef], word: Option<&Word>, deadline_ns: u64, now: u64, heed_exit: bool) -> WaitResult {
    if refs.len() > MAX_WAIT_HANDLES {
        return WaitResult::OutOfMemory;
    }
    let me_ptr;
    {
        let mut g = SCHED.lock();
        let (me, tok) = g.running();
        me_ptr = addr(me);
        // Under the hold `end_siblings` marks in: a thread marked before this blocks nowhere,
        // and one marked after is in `blocked`, where the marking wakes it.
        if heed_exit && me.is_ending(tok) {
            return WaitResult::Ended;
        }
        if let Some(answered) = begin(&mut g, refs, word, deadline_ns, now) {
            return answered;
        }
        // Block. Registration above + this block are one uninterrupted hold, so no waker slips
        // between; this resumes, lock-free, once a waker's `make_runnable` and a pick run it.
        let me = take_current(&mut g);
        switch_away(g, me, Park::Blocked);
    }

    // Resumed (woken by a signal, a wake or the deadline).
    let mut g = SCHED.lock();
    // This CPU's `current` is the thread that blocked: it runs on its own stack.
    debug_assert_eq!(addr(g.running().0), me_ptr);
    resumed(&mut g, refs, word)
}

/// Answer the running thread's wait if it need not block, else register all of it. Caller holds
/// `SCHED`, and blocks under the same hold.
pub(super) fn begin(
    g: &mut SchedState,
    refs: &[&ObjectRef],
    word: Option<&Word>,
    deadline_ns: u64,
    now: u64,
) -> Option<WaitResult> {
    let mut fired = Fired { objs: [false; MAX_WAIT_HANDLES], word: false };
    // First, so that one nothing can be read of is found whatever is signaled.
    if let Some(w) = word {
        match w.holds() {
            Some(true) => w.widen_window(),
            Some(false) => fired.word = true,
            None => return Some(WaitResult::WordAbsent),
        }
    }
    for (slot, o) in fired.objs.iter_mut().zip(refs) {
        *slot = obj_already_signaled(&g.tok, o, now);
    }
    if fired.any() {
        return Some(WaitResult::Signaled(fired));
    }
    if deadline_ns == 0 {
        // Poll with nothing ready.
        return Some(WaitResult::TimedOut);
    }

    let mut addrs = [0usize; MAX_WAIT_HANDLES];
    for (a, o) in addrs.iter_mut().zip(refs) {
        *a = o.as_ptr() as usize;
    }
    let has_deadline = deadline_ns != u64::MAX;
    let (me, tok) = g.running();
    let (me_ptr, pid) = (addr(me), me.owner_pid());
    me.wait_register(tok, &addrs[..refs.len()], has_deadline);
    let mut registered = 0usize;
    let mut failed = false;
    for o in refs {
        if obj_add_waiter(&mut g.tok, o, me_ptr).is_err() {
            failed = true;
            break;
        }
        registered += 1;
    }
    if !failed && has_deadline {
        failed = deadline::push_promised(
            g,
            deadline::Entry { deadline_ns, target: deadline::Target::Thread(me_ptr as usize) },
        )
        .is_err();
    }
    if failed {
        // Unwind the partial registration and bail without blocking.
        let (me, tok) = g.running();
        for o in &refs[..registered] {
            obj_remove_waiter(tok, o, me_ptr);
        }
        me.wait_clear(tok);
        return Some(WaitResult::OutOfMemory);
    }
    // Last, as it cannot fail.
    if let Some(w) = word {
        g.words.add(pid, w.addr(), me_ptr.cast_const().cast());
    }
    None
}

/// The running thread has been woken from a wait [`begin`] registered: unregister all of it, and
/// answer with what fired. Caller holds `SCHED`.
pub(super) fn resumed(g: &mut SchedState, refs: &[&ObjectRef], word: Option<&Word>) -> WaitResult {
    let (me, tok) = g.running();
    let me_ptr = addr(me);
    let fired = Fired { objs: me.wait_signaled(tok), word: me.wait_word(tok) };
    for o in refs {
        obj_remove_waiter(tok, o, me_ptr);
    }
    let has_deadline = me.wait_has_deadline(tok);
    me.wait_clear(tok);
    if has_deadline {
        deadline::remove(&mut g.deadlines, deadline::Target::Thread(me_ptr as usize));
    }
    // A wake took its own out.
    if word.is_some() && !fired.word {
        g.words.remove(me_ptr.cast_const().cast());
    }
    if fired.any() { WaitResult::Signaled(fired) } else { WaitResult::TimedOut }
}
