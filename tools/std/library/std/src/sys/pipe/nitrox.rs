//! A pipe is one end of an IPC channel carrying raw bytes, a message a write, as large as a message
//! holds: what a stage's streams are, and a child's.

use libkern::abi::IPC_PAYLOAD_SIZE;
use libos::{Channel, Deadline, Handle, Only, Ref, WaitSet};
use libstream::channel::IpcPort;
use libstream::wire::WireError;

use crate::fmt;
use crate::io::{self, BorrowedCursor, IoSlice, IoSliceMut};
use crate::sync::{Mutex, MutexGuard};

/// The most messages a pipe holds before a write waits.
const DEPTH: u32 = 8;

/// One end of a channel, read and written as bytes.
pub struct Stream {
    port: IpcPort,
    /// What a read took and its caller had no room for, handed out before anything is read again.
    unread: Vec<u8>,
    /// The peer has closed, or sent its last message.
    ended: bool,
}

impl Stream {
    pub(crate) fn new(end: Handle<Channel, Only>) -> Stream {
        Stream { port: IpcPort::owning(end), unread: Vec::new(), ended: false }
    }

    pub(crate) fn channel(&self) -> Ref<'_, Channel, Only> {
        self.port.channel()
    }

    pub(crate) fn into_endpoint(self) -> Handle<Channel, Only> {
        self.port.into_endpoint()
    }

    /// Whatever is here: what a read left, else messages as they come, waiting by `deadline`. An
    /// empty message is read past, as only the stream's end reads as nothing.
    pub(crate) fn read_by(&mut self, buf: &mut [u8], deadline: Deadline) -> io::Result<usize> {
        while self.unread.is_empty() && !buf.is_empty() && !self.ended {
            match self.port.recv_by(&mut self.unread, deadline) {
                Ok(Some(last)) => self.ended = last,
                Ok(None) => break,
                Err(WireError::PeerClosed) => self.ended = true,
                Err(_) => return Err(io::Error::other("a stream refused a read")),
            }
        }
        let n = buf.len().min(self.unread.len());
        buf[..n].copy_from_slice(&self.unread[..n]);
        self.unread.drain(..n);
        Ok(n)
    }

    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_by(buf, Deadline::NEVER)
    }

    /// Send as much of `buf` as a message holds, waiting while the peer's ring is full: how much,
    /// or `BrokenPipe` once the peer has gone.
    pub fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let chunk = &buf[..buf.len().min(IPC_PAYLOAD_SIZE)];
        match self.port.send_by(chunk, false, Deadline::NEVER) {
            Ok(()) => Ok(chunk.len()),
            Err(WireError::PeerClosed) => Err(io::ErrorKind::BrokenPipe.into()),
            Err(_) => Err(io::Error::other("a stream refused a write")),
        }
    }

    /// Everything to the stream's end, appended to `out`.
    pub fn read_to_end(&mut self, out: &mut Vec<u8>) -> io::Result<usize> {
        let start = out.len();
        out.append(&mut self.unread);
        let mut chunk = [0u8; IPC_PAYLOAD_SIZE];
        loop {
            match self.read(&mut chunk)? {
                0 => return Ok(out.len() - start),
                n => out.extend_from_slice(&chunk[..n]),
            }
        }
    }
}

pub struct Pipe(Mutex<Stream>);

/// A pipe's two ends: what is written to the second is read from the first.
pub fn pipe() -> io::Result<(Pipe, Pipe)> {
    let (read, write) = Handle::<Channel, Only>::pair(DEPTH).map_err(crate::sys::pal::names::error)?;
    Ok((Pipe::new(read), Pipe::new(write)))
}

impl Pipe {
    pub(crate) fn new(end: Handle<Channel, Only>) -> Pipe {
        Pipe(Mutex::new(Stream::new(end)))
    }

    fn stream(&self) -> MutexGuard<'_, Stream> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn into_endpoint(self) -> Handle<Channel, Only> {
        self.0.into_inner().unwrap_or_else(|e| e.into_inner()).into_endpoint()
    }

    pub fn try_clone(&self) -> io::Result<Self> {
        let rights = libkern::Rights::SEND | libkern::Rights::RECV | libkern::Rights::WAIT;
        let copy = self.stream().channel().duplicate(rights | libkern::Rights::DUPLICATE | libkern::Rights::TRANSFER);
        Ok(Pipe::new(copy.map_err(crate::sys::pal::names::error)?))
    }

    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        self.stream().read(buf)
    }

    pub fn read_buf(&self, cursor: BorrowedCursor<'_, u8>) -> io::Result<()> {
        io::default_read_buf(|buf| self.read(buf), cursor)
    }

    pub fn read_vectored(&self, bufs: &mut [IoSliceMut<'_>]) -> io::Result<usize> {
        io::default_read_vectored(|b| self.read(b), bufs)
    }

    pub fn is_read_vectored(&self) -> bool {
        false
    }

    pub fn read_to_end(&self, buf: &mut Vec<u8>) -> io::Result<usize> {
        self.stream().read_to_end(buf)
    }

    pub fn write(&self, buf: &[u8]) -> io::Result<usize> {
        self.stream().write(buf)
    }

    pub fn write_vectored(&self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        io::default_write_vectored(|b| self.write(b), bufs)
    }

    pub fn is_write_vectored(&self) -> bool {
        false
    }
}

impl fmt::Debug for Pipe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pipe").field("channel", &self.stream().channel().raw().0).finish()
    }
}

/// Both pipes read to their ends at once, so a child that fills one while its parent waits on
/// the other does not stop.
pub fn read_both(out: Pipe, stdout: &mut Vec<u8>, err: Pipe, stderr: &mut Vec<u8>) -> io::Result<()> {
    let (mut out, mut err) = (out.stream(), err.stream());
    let mut chunk = [0u8; IPC_PAYLOAD_SIZE];
    while !(out.ended && err.ended && out.unread.is_empty() && err.unread.is_empty()) {
        for (stream, into) in [(&mut *out, &mut *stdout), (&mut *err, &mut *stderr)] {
            loop {
                match stream.read_by(&mut chunk, Deadline::POLL)? {
                    0 => break,
                    n => into.extend_from_slice(&chunk[..n]),
                }
            }
        }
        let mut set = WaitSet::<2>::new();
        for stream in [&*out, &*err].into_iter().filter(|s| !s.ended) {
            set.add(stream.channel()).map_err(crate::sys::pal::names::error)?;
        }
        if !(out.ended && err.ended) {
            set.wait(Deadline::NEVER).map_err(crate::sys::pal::names::error)?;
        }
    }
    Ok(())
}
