//! **A PCI function's interrupt, installed**: MSI where it offers it, else its INTx line. Every
//! Tier 1 driver of a PCI function that takes either uses this one copy.

use crate::arch::DeviceVector;
use crate::arch::irq_install::{ArchIrqInstall, InstallError};
use crate::device::Signal;

/// **A function's interrupt, `isr` its handler**: MSI, which needs no interrupt-line register (UEFI
/// often leaves it meaningless), else INTx from `gsi`; INTx's refusal, logged, if neither is had.
/// Each line is the driver `name`'s.
pub(crate) fn install(
    name: &str,
    cfg: &Option<crate::pci::Config>,
    gsi: u32,
    isr: extern "C" fn(),
) -> Result<(Signal, DeviceVector), InstallError> {
    if let Some(cfg) = cfg
        && let Some(msi) = crate::pci::read_msi(cfg)
    {
        // SAFETY: ring-0, post-Irq::init; `isr` stays valid for the kernel's
        // lifetime, and nothing can be delivered until the message is written.
        match unsafe { crate::arch::IrqInstall::install_msi(isr) } {
            // SAFETY: the handler for `msg.vector` was just registered, so
            // the device may write the message from here on.
            Ok((msg, vector)) if unsafe { crate::pci::program_msi(cfg, &msi, msg.address, msg.data) } => {
                // MSI does not suppress INTx, and a device able to do both
                // would assert a line nothing is listening on.
                crate::pci::set_intx_disabled(cfg, true);
                crate::kprintln!(
                    "{}: irq via MSI (vec {:#04x}, addr {:#x}, data {:#06x}, {}-bit cap at {:#04x})",
                    name,
                    msg.vector,
                    msg.address,
                    msg.data,
                    if msi.addr64 { 64 } else { 32 },
                    msi.off
                );
                return Ok((Signal::Msi { vector: msg.vector }, vector));
            }
            Ok((_, vector)) => {
                vector.give_back();
                crate::kprintln!(
                    "{}: MSI declined — the capability cannot hold the message address; falling back",
                    name
                )
            }
            Err(InstallError::PoolFull) => {
                crate::kprintln!("{}: MSI declined — no device vector is free; falling back", name)
            }
            Err(InstallError::Unreachable) => {
                crate::kprintln!("{}: MSI declined — this CPU cannot be named in a message; falling back", name)
            }
            Err(e) => crate::kprintln!("{}: MSI declined — {}; falling back", name, e.says()),
        }
    }
    // The GSI is the PCI interrupt-line register's (ACPI `_PRT` routing is deferred).
    // SAFETY: ring-0, post-IrqRouter::init; `isr` stays valid for the kernel's lifetime.
    let vector = match unsafe { crate::arch::IrqInstall::install_intx(gsi, isr) } {
        Ok(vector) => vector,
        Err(e) => {
            match e {
                InstallError::PoolFull => crate::kprintln!("{}: no device vector is free for GSI {}", name, gsi),
                InstallError::Unreachable => crate::kprintln!("{}: GSI {} cannot be routed to the boot CPU", name, gsi),
                InstallError::Shared => {
                    crate::kprintln!("{}: GSI {} is another device's, and is not shared", name, gsi)
                }
            }
            return Err(e);
        }
    };
    if let Some(cfg) = cfg {
        crate::pci::set_intx_disabled(cfg, false);
    }
    crate::kprintln!("{}: irq via INTx (GSI {}, vec {:#04x})", name, gsi, vector.vector());
    Ok((Signal::Intx { gsi, vector: vector.vector() }, vector))
}
