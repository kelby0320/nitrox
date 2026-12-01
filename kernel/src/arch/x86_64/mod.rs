//! x86_64-specific primitives.

pub mod abi;
pub mod acpi;
pub mod apic;
pub mod context;
pub mod cpu;
pub mod entropy;
pub mod fpu;
pub mod gdt;
pub mod idt;
pub mod ioapic;
pub mod irq_install;
pub mod memory_types;
pub mod paging;
pub mod ps2;
/// QEMU integration-test exit primitive — only under the `test-harness` feature.
#[cfg(feature = "test-harness")]
pub mod qemu;
pub mod registers;
pub mod regs;
pub mod resched;
pub mod reset;
pub mod rtc;
pub mod serial;
pub mod smp;
pub mod syscall;
pub mod timer;
pub mod tlb;
pub mod tls;
pub mod user_access;
pub mod vectors;

// CPU control (init_tables / init_protections / set_kernel_stack / halt_loop)
// lives on the `ArchCpu` trait, impl'd in `cpu.rs` and re-exported as
// `crate::arch::Cpu`.
