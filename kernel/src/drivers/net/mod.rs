//! **A NIC's node**, every NIC driver's (`docs/spec/io-operation.md` § *Net nodes*). A driver keeps
//! a [`Nic`] under a lock of its own. Reads drain in place, under the lock, straight into the
//! reader's buffer, as a `MemoryObject`'s frames are reached without one; completions take none.

pub mod stream;
pub mod write;

#[cfg(test)]
mod tests;

use crate::drivers::reader::{self, Drain, ParkedRead, ReadNow, Reader, Submitted};
use crate::libkern::IrqSpinLock;
use crate::libkern::net::{NET_IO_MAX, NET_RECORD_MAX, NET_STATE_RECORD_LEN};
use crate::object::header::Ref;
use crate::object::{MemoryObject, PendingOperation};
use crate::syscall::error::KError;
pub use stream::{Rx, State, Stream};
pub use write::{StagedWrite, Tx, WriteNow, Writes};

/// One NIC's node.
pub struct Nic<R, T> {
    /// Its reader, whose stream holds the receive ring and the state.
    pub reader: Reader<Stream<R>>,
    /// Its writes.
    pub writes: Writes,
    /// Its transmit ring.
    pub tx: T,
}

impl<R: Rx, T: Tx> Nic<R, T> {
    /// A NIC brought up with `state`.
    pub const fn new(rx: R, tx: T, state: State) -> Nic<R, T> {
        Nic { reader: Reader::over(Stream::new(rx, state)), writes: Writes::new(), tx }
    }
}

/// A read's bytes: at least the longest record, lest it floor to nothing while a frame waits.
pub fn read_len(max_len: u64) -> Result<usize, KError> {
    if max_len < NET_RECORD_MAX as u64 {
        return Err(KError::InvalidArgument);
    }
    Ok((max_len as usize).min(NET_IO_MAX))
}

/// A read of `nic`, served at once if frames wait, else parked. Thread context.
pub fn read<R: Rx, T: Tx>(
    nic: &IrqSpinLock<Nic<R, T>>,
    buffer: &Ref<MemoryObject>,
    po: &Ref<PendingOperation>,
    buf_offset: u64,
    max_len: u64,
) -> Result<(), KError> {
    let max = read_len(max_len)?;
    let found = reader::read_or_park(
        || reclaim(nic),
        || {
            let mut nic = nic.lock();
            let drained = match nic.reader.ring.is_empty() {
                false => nic.reader.ring.drain_to(buffer, buf_offset, max),
                true => 0,
            };
            match drained {
                0 => nic.reader.park(|| ParkedRead::new(po, buffer, buf_offset, max)),
                n => ReadNow::Drained(n),
            }
        },
    );
    match found {
        Submitted::Drained(n) => {
            crate::sched::complete_pending_op(po, 0, n as u64);
            Ok(())
        }
        Submitted::Parked => Ok(()),
        Submitted::Busy => Err(KError::WouldBlock),
        Submitted::Gone => Err(KError::PeerClosed),
    }
}

/// A write to `nic`, completed once every frame is on the transmit ring. Thread context.
pub fn write<R: Rx, T: Tx>(
    nic: &IrqSpinLock<Nic<R, T>>,
    buffer: &Ref<MemoryObject>,
    po: &Ref<PendingOperation>,
    buf_offset: u64,
    len: u64,
) -> Result<(), KError> {
    let mut staged = Some(StagedWrite::stage(buffer, buf_offset, len, po)?);
    loop {
        reclaim(nic);
        let now = {
            let mut guard = nic.lock();
            let Nic { writes, tx, .. } = &mut *guard;
            writes.submit(&mut staged, tx)
        };
        match now {
            WriteNow::Retry => core::hint::spin_loop(),
            WriteNow::Parked => return Ok(()),
            WriteNow::Busy => return Err(KError::WouldBlock),
            WriteNow::Done => {
                if let Some(write) = &staged {
                    write.finish();
                }
                return Ok(());
            }
        }
    }
}

/// `nic`'s state record, written into `buffer` at once: the bytes written.
pub fn query<R: Rx, T: Tx>(
    nic: &IrqSpinLock<Nic<R, T>>,
    buffer: &MemoryObject,
    buf_offset: u64,
    len: u64,
) -> Result<u64, KError> {
    if len < NET_STATE_RECORD_LEN as u64 {
        return Err(KError::InvalidArgument);
    }
    let record = nic.lock().reader.ring.state().record();
    buffer.copy_in(buf_offset as usize, &record);
    Ok(record.len() as u64)
}

/// The DPC's receive half. A read given only bad frames is parked again: 0 bytes reads as an end.
pub fn on_rx<R: Rx, T: Tx>(nic: &IrqSpinLock<Nic<R, T>>) {
    let ready = {
        let mut guard = nic.lock();
        let nic = &mut *guard;
        nic.reader.lend_live().map(|read| {
            let (buffer, offset, max) = read.target();
            let n = nic.reader.ring.drain_to(buffer, offset, max);
            (read, n)
        })
    };
    match ready {
        Some((read, 0)) => nic.lock().reader.restore(read),
        Some((read, n)) => {
            reader::finish(&read, n);
            nic.lock().reader.owe(read);
        }
        None => {}
    }
}

/// The DPC's transmit half: more of a parked write placed as descriptors free.
pub fn on_tx<R: Rx, T: Tx>(nic: &IrqSpinLock<Nic<R, T>>) {
    let done = {
        let mut guard = nic.lock();
        let Nic { writes, tx, .. } = &mut *guard;
        tx.reclaim();
        writes.resume(tx)
    };
    if let Some(write) = done {
        write.finish();
        nic.lock().writes.owe(write);
    }
}

/// The link as the device now reports it; a change is served to a parked read at once.
pub fn link<R: Rx, T: Tx>(nic: &IrqSpinLock<Nic<R, T>>, link_up: bool, full_duplex: bool, speed_mbps: u16) {
    if nic.lock().reader.ring.set_link(link_up, full_duplex, speed_mbps) {
        on_rx(nic);
    }
}

/// Drop what the DPC finished with: thread context, outside the lock, as the drops free memory.
pub fn reclaim<R: Rx, T: Tx>(nic: &IrqSpinLock<Nic<R, T>>) {
    let owed = {
        let mut nic = nic.lock();
        (nic.reader.take_owed(), nic.writes.take_owed())
    };
    drop(owed);
}
