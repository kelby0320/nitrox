//! The TLS base register, `IA32_FS_BASE`.

use crate::arch::percpu::CpuPin;
use crate::arch::tls::TlsBase;

#[cfg(not(test))]
const MSR_FS_BASE: u32 = 0xC000_0100;

/// Load this CPU's TLS base register. Ring 3 can change it without a syscall, as `mov fs` loads the
/// base of the segment it names, so nothing remembered stands for what the register holds.
#[cfg(not(test))]
pub fn load_tls_base(base: TlsBase, _pin: &CpuPin<'_>) {
    // SAFETY: an architectural MSR, which ring 0 uses for nothing, and a `TlsBase` is canonical.
    unsafe { super::regs::wrmsr(MSR_FS_BASE, base.get()) };
}

#[cfg(test)]
std::thread_local! {
    static LOADED: core::cell::Cell<Option<TlsBase>> = const { core::cell::Cell::new(None) };
}

/// What [`loaded_tls_base`] answers on this thread: a host test has no such register to write.
#[cfg(test)]
pub fn load_tls_base(base: TlsBase, _pin: &CpuPin<'_>) {
    LOADED.set(Some(base));
}

/// The base this thread last loaded, if any.
#[cfg(test)]
pub fn loaded_tls_base() -> Option<TlsBase> {
    LOADED.get()
}
