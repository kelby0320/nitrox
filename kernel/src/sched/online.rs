//! Which CPUs are online, and a CPU leaving them.

use super::*;

/// The set of online CPUs as a bitmask (dense index → bit), read lock-free.
/// Used by [`crate::tlb`] to pick TLB-shootdown IPI targets without taking `SCHED`.
pub fn online_mask() -> u64 {
    online_set::load()
}

/// Set the online CPUs, for a test outside the scheduler that reads them.
#[cfg(test)]
pub fn force_online_for_test(mask: u64) {
    online_set::force(mask);
}

/// Drop this CPU from the online set, because it is about to stop executing forever.
///
/// **Every permanent park must call this, and the reason is a whole-machine deadlock.**
/// `online_mask` is the target set for TLB-shootdown IPIs, and [`crate::tlb::shootdown`]
/// waits for an acknowledgement from *every* CPU in it. A CPU that halts while still
/// counted online can never send that acknowledgement, so the next shootdown — any
/// `sys_memory_unmap`, i.e. any large `free` in any process — spins forever, taking the
/// initiating thread with it and, through the shootdown lock, every later one.
///
/// **Does nothing unless this CPU's identity is its own.** A CPU that has not yet
/// established one reports index `0` (x86's `IA32_TSC_AUX` reset default), so an unchecked
/// version clears *the BSP's* bit when an AP with an unbound APIC id parks — leaving the
/// running BSP out of the shootdown set, where the slow path's self-IPI is the only thing
/// that invalidates its own TLB. The result is a freed frame still reachable through a
/// stale translation: silent memory corruption, strictly worse than the deadlock.
/// [`ArchSmp::bound_index`](crate::arch::smp::ArchSmp::bound_index) is that check;
/// the range check below is a separate, weaker guard — an unbound CPU's `0` is in range.
///
/// **The check errs toward doing nothing.** Failing to clear a bit costs a hang on
/// a machine that has already panicked; clearing the wrong one costs silent memory
/// corruption on a healthy one.
pub fn leave_online() {
    use crate::arch::smp::ArchSmp;
    clear_online_bit(crate::arch::Smp::bound_index().map(crate::arch::percpu::CpuIndex::get));
}

/// The decision half of [`leave_online`], split out so the rule is pinned by a host test.
pub(super) fn clear_online_bit(me: Option<usize>) {
    if let Some(me) = me.filter(|&me| me < MAX_CPUS) {
        online_set::remove(me);
    }
}

/// The number of CPUs whose scheduler state is online (BSP + initialized APs).
pub fn online_cpus() -> usize {
    SCHED.lock().cpu_online.iter().filter(|&&o| o).count()
}
