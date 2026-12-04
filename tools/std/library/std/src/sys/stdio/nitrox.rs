//! The stage's streams, raw bytes: stdin a message at a time from the channel it is fed, else a
//! line at a time from its terminal; stdout and stderr a message a write, as large as a message
//! holds. A stream the stage was not handed reads nothing, and takes everything and keeps nothing.

use libkern::KError;
use libkern::abi::IPC_PAYLOAD_SIZE;
use libos::{Carried, Channel, Deadline, Handle, Msg, Only, WaitSet};
use librsproto::{OP_TTY_INTERRUPT, OP_TTY_READ_LINE};
use libstream::channel::IpcPort;
use libstream::wire::WireError;

use crate::io;
use crate::sync::Mutex;
use crate::sync::atomic::Ordering;
use crate::sys::pal::start::{FED, SHOWN, STDERR, STDIN, STDOUT, TERMINAL};

pub struct Stdin;
pub struct Stdout;
pub struct Stderr;

impl Stdin {
    pub const fn new() -> Stdin {
        Stdin
    }
}

/// What a read took and the caller had no room for, handed out before anything is read again; and
/// whether the stream it is fed has ended, by its last message or its peer's close.
static UNREAD: Mutex<(Vec<u8>, bool)> = Mutex::new((Vec::new(), false));

impl io::Read for Stdin {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut guard = UNREAD.lock().unwrap_or_else(|e| e.into_inner());
        let (unread, ended) = &mut *guard;
        let mut fed = STDIN.lock().unwrap_or_else(|e| e.into_inner());
        // An empty message is read past, as only the stream's end reads as nothing.
        while unread.is_empty() && !buf.is_empty() && !*ended {
            match (fed.as_mut(), TERMINAL.get()) {
                (Some(port), _) => match port.recv_by(unread, Deadline::NEVER) {
                    Ok(last) => *ended = last == Some(true),
                    Err(WireError::PeerClosed) => *ended = true,
                    Err(_) => return Err(io::Error::other("stdin's stream refused a read")),
                },
                (None, Some(terminal)) => {
                    read_line(terminal, unread)?;
                    break;
                }
                (None, None) => break,
            }
        }
        let n = buf.len().min(unread.len());
        buf[..n].copy_from_slice(&unread[..n]);
        unread.drain(..n);
        Ok(n)
    }
}

/// A line typed at `terminal`, its newline put back; nothing at `Ctrl-D` on an empty line, which
/// the terminal answers `PeerClosed`, as a closed stream is. **A read `Ctrl-C` cut short is read
/// again**: the terminal answers it empty, after an `Interrupt`, and the shell, whose the interrupt
/// is, asks the stage to stop, which the runtime thread does.
fn read_line(terminal: &Handle<Channel, Only>, line: &mut Vec<u8>) -> io::Result<()> {
    let mut msg = Box::new(Msg::new());
    let refused = |_| io::Error::other("the terminal refused a read");
    loop {
        let interrupted = ask_line(terminal, &mut msg).map_err(refused)?;
        let reply = librsproto::decode(msg.payload()).map_err(|_| refused(libos::Error::from(KError::IoError)))?;
        if !reply.is_error() && interrupted && reply.body.is_empty() {
            continue;
        }
        if !reply.is_error() {
            line.extend_from_slice(reply.body);
            line.push(b'\n');
            return Ok(());
        }
        return match librsproto::error::parse_error(reply.body) {
            Some(e) if e.kerror == KError::PeerClosed as i32 => Ok(()),
            Some(e) => Err(io::Error::from_raw_os_error(e.kerror)),
            None => Err(io::Error::other("the terminal answered nonsense")),
        };
    }
}

/// Send `ReadLine` on `terminal` and wait for its answer in `msg`: whether an `Interrupt` came
/// first.
fn ask_line(terminal: &Handle<Channel, Only>, msg: &mut Msg) -> libos::Result<bool> {
    let bad = || libos::Error::from(KError::InvalidArgument);
    let len = librsproto::encode(msg.payload_mut(), OP_TTY_READ_LINE, 1, 0, &[], 0).ok_or_else(bad)?;
    msg.set_len(len).map_err(|_| bad())?;
    terminal.send(msg, &mut Carried::new())?;
    let mut interrupted = false;
    loop {
        let mut set = WaitSet::<1>::new();
        set.add(terminal)?;
        set.wait(Deadline::NEVER)?;
        match terminal.recv(msg) {
            Err(e) if e.code() == KError::WouldBlock => continue,
            Err(e) => return Err(e),
            Ok(_) => {}
        }
        match librsproto::decode(msg.payload()).map(|m| (m.op, m.request_id)) {
            Ok((OP_TTY_INTERRUPT, 0)) => interrupted = true,
            Ok((_, 1)) => return Ok(interrupted),
            _ => {}
        }
    }
}

/// stdin reads the terminal when it is fed nothing; stdout is shown there when the shell says so.
/// Each is fixed at the start, so the question never waits on a read.
pub fn is_terminal(stdin: bool) -> bool {
    if stdin { TERMINAL.get().is_some() && !FED.load(Ordering::Relaxed) } else { SHOWN.load(Ordering::Relaxed) }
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

pub const STDIN_BUF_SIZE: usize = crate::sys::io::DEFAULT_BUF_SIZE;

pub fn is_ebadf(_err: &io::Error) -> bool {
    false
}

pub fn panic_output() -> Option<impl io::Write> {
    Some(Stderr::new())
}
