//! **The interrupt's register work**, masked while handled as both drivers take it
//! (`docs/reference/rtl8411b.md` § 6.1). This chip raises no MSI for a status bit already set when
//! it is unmasked, so the DPC reads the status again after unmasking, and the watch reads it once a
//! second.

use super::chip::{Chip, IMR, ISR};

pub const RX_OK: u16 = 1 << 0;
pub const RX_ERROR: u16 = 1 << 1;
pub const TX_OK: u16 = 1 << 2;
pub const TX_ERROR: u16 = 1 << 3;
pub const RX_OVERFLOW: u16 = 1 << 4;
pub const LINK: u16 = 1 << 5;
pub const RX_FIFO_OVERFLOW: u16 = 1 << 6;
pub const SYSTEM_ERROR: u16 = 1 << 15;
/// What a receive is told by, and a transmit.
pub const RX: u16 = RX_OK | RX_ERROR | RX_OVERFLOW | RX_FIFO_OVERFLOW;
pub const TX: u16 = TX_OK | TX_ERROR;
/// **The mask**: receive, transmit, their errors, the overflows, the link, and a system error.
/// FreeBSD's `0xC07F` without the timer's bit 14, as receive is not moderated.
pub const MASK: u16 = RX | TX | LINK | SYSTEM_ERROR;
/// All ones: no device answers, or the event is another's.
const ABSENT: u16 = 0xFFFF;

/// **The ISR's**: the causes this interrupt brings under `mask`, with the chip masked and its status
/// acknowledged; `None` if it is no event of the chip's.
pub(super) fn take<C: Chip>(chip: &C, mask: u16) -> Option<u16> {
    let status = chip.read16(ISR);
    if status == ABSENT || status & mask == 0 {
        return None;
    }
    chip.write16(IMR, 0);
    chip.write16(ISR, status);
    Some(status & mask)
}

/// What is set now under `mask`, acknowledged.
pub(super) fn acknowledged<C: Chip>(chip: &C, mask: u16) -> u16 {
    let status = chip.read16(ISR);
    if status == ABSENT || status & mask == 0 {
        return 0;
    }
    chip.write16(ISR, status);
    status & mask
}

/// How many rounds a DPC makes before it gives the CPU back.
pub const ROUNDS: usize = 4;

/// How a DPC's rounds ended.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Rounds {
    /// Nothing was set when the chip was unmasked.
    Done,
    /// The status kept setting through every round: the chip is masked, and these causes are owed.
    /// The DPC does not queue itself, as a drain runs what is queued until none is, and the CPU
    /// would never leave it.
    Busy(u16),
}

/// **A DPC's rounds**, with the chip masked: `handle` each round's causes, `first` the first's, and
/// the status read again after each. A system error is dropped from `mask` once seen. With nothing
/// set the chip is unmasked and its status read once more; a bit already set there raises no MSI,
/// so it is the next round's. At most [`ROUNDS`] rounds.
pub(super) fn rounds<C: Chip>(
    chip: &C,
    mask: &core::sync::atomic::AtomicU32,
    first: u16,
    mut handle: impl FnMut(u16),
) -> Rounds {
    use core::sync::atomic::Ordering;
    let mut causes = first;
    for _ in 0..ROUNDS {
        let now = after(mask.load(Ordering::Acquire) as u16, causes);
        mask.store(now as u32, Ordering::Release);
        handle(causes);
        causes = acknowledged(chip, now);
        if causes == 0 {
            if !unmask(chip, now) {
                return Rounds::Done;
            }
            causes = acknowledged(chip, now);
        }
    }
    Rounds::Busy(causes)
}

/// What a round's causes ask: the link read, receive drained, transmit reclaimed.
pub fn work(causes: u16) -> (bool, bool, bool) {
    (causes & LINK != 0, causes & RX != 0, causes & TX != 0)
}

/// **The chip unmasked, then its status read once more.** Whether a bit was already set, which
/// raises no MSI: the chip is masked again, for another round.
pub(super) fn unmask<C: Chip>(chip: &C, mask: u16) -> bool {
    chip.write16(IMR, mask);
    let status = chip.read16(ISR);
    let again = status != ABSENT && status & mask != 0;
    if again {
        chip.write16(IMR, 0);
    }
    again
}

/// **The mask after `causes`**: a system error is asked for once, as one that recurs would
/// interrupt without end.
pub(super) fn after(mask: u16, causes: u16) -> u16 {
    if causes & SYSTEM_ERROR != 0 { mask & !SYSTEM_ERROR } else { mask }
}

/// What the watch found pending that no interrupt announced.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Unannounced {
    /// No interrupt was ever taken: MSI does not fire.
    NeverAnInterrupt,
    /// Interrupts came, and this one was lost.
    Lost,
}

/// **The watch's look**: a bit the mask holds pending on an unmasked chip, while no interrupt came
/// since the last look (`taken`, then `was`). A masked chip is a DPC's, mid-run.
pub(super) fn unannounced<C: Chip>(chip: &C, mask: u16, taken: u32, was: u32) -> Option<Unannounced> {
    let unmasked = chip.read16(IMR) != 0;
    let status = chip.read16(ISR);
    let pending = status != ABSENT && status & mask != 0;
    match (unmasked && pending && taken == was, taken) {
        (false, _) => None,
        (true, 0) => Some(Unannounced::NeverAnInterrupt),
        (true, _) => Some(Unannounced::Lost),
    }
}
