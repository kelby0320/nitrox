//! Architecture abstraction. Only x86_64 is implemented.
//!
//! ## The arch boundary (read before adding to this module)
//!
//! This module is the kernel's **only** architecture-neutral interface to
//! CPU- and platform-specific machinery. The architecture implementation
//! lives under a **private** submodule (`x86_64`, and eventually
//! `aarch64`); the rest of the kernel — everything outside
//! `kernel/src/arch/` — must reach it solely through the neutral names
//! re-exported here. Because the arch submodule is private,
//! `crate::arch::x86_64::…` does not compile outside `arch/`; the
//! `cargo xtask check-arch` lint additionally rejects any such reference
//! in comments or new code. See `docs/conventions/arch-boundary.md`.
//!
//! To expose a new arch operation: add a neutral function (or re-export a
//! neutral-named item) here, backed by an implementation in the active
//! architecture's private submodule. Do not surface x86 jargon
//! (`gdt`, `idt`, `cr3`, `rsp`, MSR names, …) in the names re-exported
//! here — wrap it in a neutral name (e.g. `set_kernel_stack`,
//! `init_syscalls`).
//!
//! [`paging`] is the one architecture-neutral *trait* module — it holds
//! the [`ArchPaging`](paging::ArchPaging) trait and its supporting types;
//! the active architecture's implementation is re-exported here as
//! [`Paging`].

pub mod cpu;
pub mod entropy;
pub mod irq;
pub mod irq_install;
pub mod irq_router;
pub mod memory_types;
pub mod paging;
pub mod percpu;
pub mod platform;
pub mod smp;
pub mod timer;
pub mod tls;
pub mod user_access;

#[cfg(target_arch = "x86_64")]
mod x86_64;

// Neutral data/singleton modules defined at the x86_64 root.
#[cfg(target_arch = "x86_64")]
pub use x86_64::{abi, ps2, serial};

/// Terminate the emulator with a harness verdict (QEMU `isa-debug-exit`). Only
/// under the `test-harness` feature — the integration-test build (`cargo xtask
/// test-qemu`); absent from production kernels. The neutral concept is "end the
/// test run with this verdict"; aarch64 would map it to semihosting/PSCI.
#[cfg(all(target_arch = "x86_64", feature = "test-harness"))]
pub use x86_64::qemu::debug_exit;

/// `true` once some CPU has begun taking the machine down — see
/// [`Cpu::stop_the_machine`](cpu::ArchCpu::stop_the_machine). For code that must not commit
/// itself to a machine that is stopping, such as a core still in bring-up.
#[cfg(target_arch = "x86_64")]
pub use x86_64::idt::{dump_stack_candidates, stopping};

// Architecture-trait implementations, re-exported under neutral names (see
// `docs/conventions/arch-boundary.md`): one trait per divergent behavioural
// subsystem, mirroring `paging::ArchPaging` → `Paging`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::apic::XApic as Irq;
// The system interrupt router (the IOAPIC on x86; GIC distributor on aarch64) —
// distinct from `Irq`, the per-CPU local controller. See `arch/irq_router.rs`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::ioapic::X86IoApic as IrqRouter;
// Device-interrupt **installation** — acquiring an interrupt for a driver, by
// either of the two ways a PCI function can deliver one (a routed INTx line, or
// an MSI the device raises itself). A composite over the handler registry, the
// local controller and the router, so it is its own trait rather than a method
// on any of them. See `arch/irq_install.rs`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::irq_install::X86IrqInstall as IrqInstall;
#[cfg(target_arch = "x86_64")]
pub use x86_64::vectors::DeviceVector;
// Legacy *ISA* interrupt installation is **not** re-exported neutrally: "ISA" is an
// x86-only concept (ARM has no ISA IRQs), so surfacing it here would leak arch
// jargon (`docs/conventions/arch-boundary.md`). A fixed legacy platform device wires
// its own interrupt inside the arch layer — the PIT does (via `resolve_isa_irq`), and
// the serial console does via `arch::serial::console_arm_rx`. The neutral concept is
// "arm the console's RX interrupt", not "install ISA IRQ 4".
#[cfg(target_arch = "x86_64")]
pub use x86_64::cpu::X86Cpu as Cpu;
// Platform/firmware discovery (the x86 impl parses ACPI tables; aarch64 would
// parse a DTB). Exposes neutral facts only — the PCIe ECAM regions; the
// arch-specific interrupt-routing facts stay inside the arch layer. See
// `arch/platform.rs`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::acpi::X86Platform as Platform;
#[cfg(target_arch = "x86_64")]
pub use x86_64::smp::X86Smp as Smp;
// The raw read of this CPU's index, for `percpu` alone, which reads it under a pin.
/// Per-CPU architecture bring-up for an application processor (run on the AP).
#[cfg(target_arch = "x86_64")]
pub use x86_64::smp::ap_cpu_init;
#[cfg(target_arch = "x86_64")]
use x86_64::smp::current_cpu as raw_current_cpu;
/// APIC-id-based dense-index assignment: the BSP binds each dense index to a
/// hardware APIC id ([`bind_cpu_identity`]); each core adopts its own index by
/// matching its APIC id ([`adopt_dense_index`]), so indices are unique by
/// construction (no reliance on a handed-off value that could be stale/colliding).
#[cfg(target_arch = "x86_64")]
pub use x86_64::smp::{adopt_dense_index, bind_cpu_identity};
// TLB-shootdown transport: send the shootdown IPI to a dense CPU index, and the
// vector it uses. The architecture-neutral coordinator lives in `crate::tlb`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::resched::{RESCHEDULE_VECTOR, send_reschedule_ipi};
pub use x86_64::tlb::{TLB_SHOOTDOWN_VECTOR, send_shootdown_ipi};
// `MAX_CPUS` (neutral) sizes the per-CPU arrays; re-exported as `crate::arch::MAX_CPUS`.
pub use smp::MAX_CPUS;
// `Timer` here is the *hardware* timer (monotonic time + the per-CPU countdown
// timer); distinct from the future `crate::object::Timer` waitable kernel
// object. See `arch/timer.rs`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::timer::X86Timer as Timer;
// What the firmware set the caching of physical memory to — see `arch/memory_types.rs`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::memory_types::X86MemoryTypes as MemoryTypes;
// The machine's battery-backed wall clock, read **once** at boot to anchor
// `crate::clock`, and written when the clock is set. A neutral name because the concept is
// portable and the hardware is not: x86 has the CMOS RTC behind ports 0x70/0x71, aarch64
// boards a memory-mapped `PL031`. See `arch/x86_64/rtc.rs`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::rtc::Rtc;
#[cfg(target_arch = "x86_64")]
pub use x86_64::user_access::X86UserAccess as UserAccess;
// Hardware-entropy source (the x86 impl uses RDSEED/RDRAND; aarch64 would use
// RNDR / SMCCC TRNG). See `arch/entropy.rs`.
#[cfg(target_arch = "x86_64")]
pub use x86_64::entropy::X86Entropy as Entropy;

#[cfg(target_arch = "x86_64")]
pub use x86_64::context::{ArchThreadContext, context_switch, fabricate_frame, thread_trampoline};
// A host test's way to fail a page-table allocation partway through a mapping, and to read what
// a page was mapped with.
#[cfg(all(test, target_arch = "x86_64"))]
pub use x86_64::paging::{fail_page_tables_after, mapped_with};

// Per-thread floating-point / SIMD register state: the opaque save area a
// [`Thread`](crate::object::Thread) carries, the per-CPU enable, and the swap
// the scheduler performs on every context switch. Every architecture with a
// separate FP/SIMD register file needs this shape, so the names stay neutral.
#[cfg(target_arch = "x86_64")]
pub use x86_64::fpu::{
    ArchFpuState, area_bytes as fpu_area_bytes, init_cpu as fpu_init_cpu, restore as fpu_restore, save as fpu_save,
    vector_bits as fpu_vector_bits,
};
// Vector-register self-test primitives (`selftest` builds only): load/store the whole
// vector register file through an image buffer, so a neutral test can stamp a pattern,
// let the scheduler run, and check the pattern survived. The width and register count are
// arch facts the test reads rather than assumes.
#[cfg(all(target_arch = "x86_64", feature = "selftest"))]
pub use x86_64::fpu::{
    SELFTEST_REG_STRIDE as FPU_SELFTEST_REG_STRIDE, SELFTEST_REGS as FPU_SELFTEST_REGS, VectorRegsImage,
    selftest_load_regs as fpu_selftest_load_regs, selftest_reg_bytes as fpu_selftest_reg_bytes,
    selftest_store_regs as fpu_selftest_store_regs, selftest_swap_cycles as fpu_selftest_swap_cycles,
};
/// Raw cycle counter for self-test micro-measurements (`selftest` builds only).
#[cfg(all(target_arch = "x86_64", feature = "selftest"))]
pub use x86_64::timer::read_cycles as selftest_read_cycles;

// Syscall fast-path: arm it once at boot, set the per-thread kernel stack on
// switch-in, and descend to ring 3 from a scheduled user thread.
#[cfg(target_arch = "x86_64")]
pub use x86_64::syscall::{arm_user_entry_cpu_base, enter_user, init_syscall_entry, set_syscall_kernel_stack};

// The running thread's TLS base register, loaded on every switch.
#[cfg(target_arch = "x86_64")]
pub use x86_64::tls::load_tls_base;
#[cfg(all(target_arch = "x86_64", test))]
pub use x86_64::tls::loaded_tls_base;

#[cfg(target_arch = "x86_64")]
pub use x86_64::paging::X86Paging as Paging;

// The user-register snapshot a ring-3 fault hands `sched::suspend_with_fault`, behind
// `sys_thread_get_registers`: a `#[repr(C)]` ABI type, decoded where the private exception
// frame is (`idt.rs`).
#[cfg(target_arch = "x86_64")]
pub use x86_64::registers::RegisterValues;
