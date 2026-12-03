//! stdout and stderr: raw bytes on the stage's channels, a message a write, as large as a message
//! holds; a stream the stage was not handed takes everything and keeps nothing.

use libkern::abi::IPC_PAYLOAD_SIZE;
use libos::Deadline;
use libstream::channel::IpcPort;
use libstream::wire::WireError;

use crate::io;
use crate::sync::Mutex;
use crate::sys::pal::start::{STDERR, STDOUT};

pub struct Stdin;
pub struct Stdout;
pub struct Stderr;

impl Stdin {
    pub const fn new() -> Stdin {
        Stdin
    }
}

// TODO(std-stdin): stdin reads raw bytes from the fed channel or the terminal; until then it is empty.
impl io::Read for Stdin {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

impl Stdout {
    pub const fn new() -> Stdout {
        Stdout
    }
}

impl io::Write for Stdout {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        write(&STDOUT, buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stderr {
    pub const fn new() -> Stderr {
        Stderr
    }
}

impl io::Write for Stderr {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        write(&STDERR, buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Send as much of `buf` as a message holds on `stream`'s channel, waiting while its peer's ring is
/// full: how much, or `BrokenPipe` once the peer has gone.
fn write(stream: &Mutex<Option<IpcPort>>, buf: &[u8]) -> io::Result<usize> {
    let mut port = stream.lock().unwrap_or_else(|e| e.into_inner());
    let Some(port) = port.as_mut() else { return Ok(buf.len()) };
    let chunk = &buf[..buf.len().min(IPC_PAYLOAD_SIZE)];
    match port.send_by(chunk, false, Deadline::NEVER) {
        Ok(()) => Ok(chunk.len()),
        Err(WireError::PeerClosed) => Err(io::ErrorKind::BrokenPipe.into()),
        Err(_) => Err(io::Error::other("the stream refused a write")),
    }
}

pub const STDIN_BUF_SIZE: usize = 0;

pub fn is_ebadf(_err: &io::Error) -> bool {
    false
}

pub fn panic_output() -> Option<impl io::Write> {
    Some(Stderr::new())
}
