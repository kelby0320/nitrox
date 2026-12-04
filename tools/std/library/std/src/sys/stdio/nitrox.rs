//! The stage's streams, raw bytes (`pipe::Stream`): stdin from the channel it is fed, else a line
//! at a time from its terminal; stdout and stderr a message a write. A stream the stage was not
//! handed reads nothing, and takes everything and keeps nothing.

use libkern::KError;
use libos::{Carried, Channel, Deadline, Handle, Msg, Only, WaitSet};
use librsproto::{OP_TTY_INTERRUPT, OP_TTY_OPEN_SIBLING, OP_TTY_READ_LINE};

use crate::io;
use crate::sync::atomic::{AtomicU64, Ordering};
use crate::sync::{Mutex, MutexGuard};
use crate::sys::pal::start::{FED, SHOWN, STDERR, STDIN, STDOUT, TERMINAL};
use crate::sys::pipe::Stream;

pub struct Stdin;
pub struct Stdout;
pub struct Stderr;

impl Stdin {
    pub const fn new() -> Stdin {
        Stdin
    }
}

/// The terminal's one client at a time, as a reply to one request is not another's; and what a line
/// it gave held that a read had no room for.
static TERMINAL_USE: Mutex<Vec<u8>> = Mutex::new(Vec::new());

fn terminal_use() -> MutexGuard<'static, Vec<u8>> {
    TERMINAL_USE.lock().unwrap_or_else(|e| e.into_inner())
}

fn held(stream: &Mutex<Option<Stream>>) -> MutexGuard<'_, Option<Stream>> {
    stream.lock().unwrap_or_else(|e| e.into_inner())
}

impl io::Read for Stdin {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(fed) = held(&STDIN).as_mut() {
            return fed.read(buf);
        }
        let Some(terminal) = TERMINAL.get() else { return Ok(0) };
        let mut line = terminal_use();
        if line.is_empty() && !buf.is_empty() {
            read_line(terminal, &mut line)?;
        }
        let n = buf.len().min(line.len());
        buf[..n].copy_from_slice(&line[..n]);
        line.drain(..n);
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
        let (interrupted, _) = ask(terminal, &mut msg, OP_TTY_READ_LINE).map_err(refused)?;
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

/// Send `op` on `terminal` and wait for its answer in `msg`: whether an `Interrupt` came first, and
/// the handles the answer brought. **Each request has an id of its own**, so a reply an earlier ask
/// left unread is not taken for this one's.
fn ask(terminal: &Handle<Channel, Only>, msg: &mut Msg, op: u16) -> libos::Result<(bool, Carried)> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let bad = || libos::Error::from(KError::InvalidArgument);
    let len = librsproto::encode(msg.payload_mut(), op, id, 0, &[], 0).ok_or_else(bad)?;
    msg.set_len(len).map_err(|_| bad())?;
    terminal.send(msg, &mut Carried::new())?;
    let mut interrupted = false;
    loop {
        let mut set = WaitSet::<1>::new();
        set.add(terminal)?;
        set.wait(Deadline::NEVER)?;
        let brought = match terminal.recv(msg) {
            Err(e) if e.code() == KError::WouldBlock => continue,
            Err(e) => return Err(e),
            Ok(brought) => brought,
        };
        match librsproto::decode(msg.payload()).map(|m| (m.op, m.request_id)) {
            Ok((OP_TTY_INTERRUPT, 0)) => interrupted = true,
            Ok((answered, to)) if (answered, to) == (op, id) => return Ok((interrupted, brought)),
            _ => {}
        }
    }
}

/// Another terminal on the stage's own, for a child that reads it: `None` if the stage has none, or
/// the terminal gave none, and the child runs without, as the shell's stages do. A read waiting on
/// another thread holds the terminal until its line comes (`TODO(std-terminal-one-asker)`).
pub(crate) fn terminal_for_a_child() -> Option<Handle<Channel, Only>> {
    let terminal = TERMINAL.get()?;
    let _one_at_a_time = terminal_use();
    let mut msg = Box::new(Msg::new());
    let (_, mut brought) = ask(terminal, &mut msg, OP_TTY_OPEN_SIBLING).ok()?;
    let refused = librsproto::decode(msg.payload()).map_or(true, |m| m.is_error());
    brought.take(0).filter(|_| !refused)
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
        held(&STDOUT).as_mut().map_or(Ok(buf.len()), |out| out.write(buf))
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
        held(&STDERR).as_mut().map_or(Ok(buf.len()), |err| err.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub const STDIN_BUF_SIZE: usize = crate::sys::io::DEFAULT_BUF_SIZE;

pub fn is_ebadf(_err: &io::Error) -> bool {
    false
}

pub fn panic_output() -> Option<impl io::Write> {
    Some(Stderr::new())
}
