//! [`WaitQueue`]: the threads blocked on one waitable object, and the one watch on it.

use core::ops::Deref;
use core::ptr::NonNull;

use crate::libkern::ArrayVec;
use crate::libkern::handle::RawHandle;
use crate::object::NotificationChannel;
use crate::object::header::Ref;

/// At most `N` threads waiting on one object, inline, so adding one under `SCHED` never allocates.
pub(crate) struct WaitQueue<const N: usize> {
    threads: ArrayVec<*mut (), N>,
    watch: Option<Watch>,
}

// SAFETY: the threads' addresses are followed only by the scheduler's wake loop, under `SCHED`, where
// each waiter is pinned in `blocked` until it takes itself out of this queue.
unsafe impl<const N: usize> Send for WaitQueue<N> {}

/// A handle's watch. **Spent is not ended**: its post runs where no reference may be let go, so it
/// keeps `queue` until a system call takes it out.
pub(crate) struct Watch {
    queue: Ref<NotificationChannel>,
    handle: RawHandle,
    key: u64,
    spent: bool,
}

impl Watch {
    pub(crate) fn new(queue: Ref<NotificationChannel>, handle: RawHandle, key: u64) -> Self {
        Watch { queue, handle, key, spent: false }
    }
}

/// An installed watch's replaced queue reference, and its post if it was spent at once.
pub(crate) type Installed = (Option<Ref<NotificationChannel>>, Option<Ready>);

/// A watch's post, for the wake loop: the queue a watch keeps alive, and its key.
#[derive(Clone, Copy)]
pub(crate) struct Ready {
    pub(crate) queue: NonNull<NotificationChannel>,
    pub(crate) key: u64,
}

impl<const N: usize> WaitQueue<N> {
    /// No waiters and no watch.
    pub(crate) const fn new() -> Self {
        Self { threads: ArrayVec::new(), watch: None }
    }

    /// Add `thread`; `Err(())` when `N` already wait.
    pub(crate) fn add(&mut self, thread: *mut ()) -> Result<(), ()> {
        self.threads.try_push(thread).map_err(|_| ())
    }

    /// Remove `thread` if it waits (idempotent).
    pub(crate) fn remove(&mut self, thread: *mut ()) {
        if let Some(i) = self.threads.iter().position(|&w| w == thread) {
            self.threads.remove(i);
        }
    }

    /// Every waiter, in the order they were added, leaving none, and the watch's post, spending it.
    pub(crate) fn take(&mut self) -> Waiters<N> {
        let ready = self.watch.as_mut().filter(|w| !w.spent).map(|w| {
            w.spent = true;
            Ready { queue: NonNull::from(&*w.queue), key: w.key }
        });
        Waiters { threads: core::mem::take(&mut self.threads), ready }
    }

    /// Install `watch` over its handle's or a spent one, the replaced queue reference back to let go
    /// outside `SCHED`; spent at once if `signalled`. Refused, its queue back, over another's unspent.
    pub(crate) fn watch(&mut self, mut watch: Watch, signalled: bool) -> Result<Installed, Ref<NotificationChannel>> {
        if self.watch.as_ref().is_some_and(|w| !w.spent && w.handle != watch.handle) {
            return Err(watch.queue);
        }
        watch.spent = signalled;
        let ready = signalled.then(|| Ready { queue: NonNull::from(&*watch.queue), key: watch.key });
        Ok((self.watch.replace(watch).map(|old| old.queue), ready))
    }

    /// End the watch if it is `handle`'s, giving back its queue's reference.
    pub(crate) fn unwatch(&mut self, handle: RawHandle) -> Option<Ref<NotificationChannel>> {
        let ours = self.watch.as_ref().is_some_and(|w| w.handle == handle);
        if ours { self.watch.take().map(|w| w.queue) } else { None }
    }

    /// Whether no thread waits.
    pub(crate) fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }
}

impl<const N: usize> Default for WaitQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// The threads taken from a [`WaitQueue`] and its watch's post: only `take` makes one, so each is a
/// thread a wait registered there, which the scheduler's one wake loop relies on.
pub(crate) struct Waiters<const N: usize> {
    threads: ArrayVec<*mut (), N>,
    ready: Option<Ready>,
}

impl<const N: usize> Waiters<N> {
    /// The watch's post, if this take spent it.
    pub(crate) fn ready(&self) -> Option<Ready> {
        self.ready
    }
}

impl<const N: usize> Deref for Waiters<N> {
    type Target = [*mut ()];
    fn deref(&self) -> &[*mut ()] {
        &self.threads
    }
}
