//! A program's start: its main thread's TLS block, its setup message, a runtime thread that owns
//! its notification queue, then `main`, whose return ends the process.

use libkern::abi::CRASH_ABORTED;
use libkern::{RawHandle, Rights};
use libos::boot::Start;
use libos::tls::Template;
use libos::{Channel, Deadline, Handle, Namespace, Notice, Notify, NsReadOnly, Only, WaitSet};
use libstream::setup::{environment_strings, receive_setup, setup_is_pending};
use libstream::wire::Record;

use crate::ffi::OsString;
use crate::sync::atomic::{AtomicBool, Ordering};
use crate::sync::{Mutex, OnceLock};
use crate::sys::pipe::Stream;

/// The arguments the setup message brought.
pub(crate) static ARGS: OnceLock<Vec<OsString>> = OnceLock::new();
/// The environment it brought, as strings, which `set_var` changes.
pub(crate) static ENV: Mutex<Vec<(OsString, OsString)>> = Mutex::new(Vec::new());
/// The environment as it came, typed, which a child is sent where `ENV` has not changed it.
pub(crate) static SENT_ENV: OnceLock<Record> = OnceLock::new();
/// The stage's stdin, fed it by the stage before or the shell; `None` if it was handed none.
pub(crate) static STDIN: Mutex<Option<Stream>> = Mutex::new(None);
/// The stage's stdout, `None` if it was handed none.
pub(crate) static STDOUT: Mutex<Option<Stream>> = Mutex::new(None);
/// The stage's stderr, likewise.
pub(crate) static STDERR: Mutex<Option<Stream>> = Mutex::new(None);
/// A second handle to each of its streams, `[stdin, stdout, stderr]`, for a child that inherits
/// one, as a stream is lent to a read or write for as long as it waits; or why one could not be
/// made.
pub(crate) static INHERITED: OnceLock<[libos::Result<Option<Handle<Channel, Only>>>; 3]> = OnceLock::new();
/// The namespace the program resolves names in, if it was given one.
pub(crate) static ROOT: OnceLock<Handle<Namespace, NsReadOnly>> = OnceLock::new();
/// The terminal the stage was handed, which it reads when it is fed nothing.
pub(crate) static TERMINAL: OnceLock<Handle<Channel, Only>> = OnceLock::new();
/// Whether its stdout is shown on that terminal as it comes.
pub(crate) static SHOWN: AtomicBool = AtomicBool::new(false);
/// Whether it was handed a stdin, which it then reads in place of the terminal.
pub(crate) static FED: AtomicBool = AtomicBool::new(false);

const RUNTIME_STACK: usize = 16 * 1024;

/// An ELF note, as `PT_NOTE` holds one.
#[repr(C, align(4))]
struct Note {
    namesz: u32,
    descsz: u32,
    kind: u32,
    name: [u8; 8],
    desc: [u8; 8],
}

/// The note every program `std` links carries: its stdio is bytes, not the typed stream a native
/// program speaks (`docs/spec/program-notes.md`).
#[used]
#[unsafe(link_section = ".note.nitrox.stdio")]
static STDIO_NOTE: Note = Note { namesz: 7, descsz: 5, kind: 1, name: *b"Nitrox\0\0", desc: *b"bytes\0\0\0" };

/// The program's TLS template, which every thread's block is a copy of.
pub(crate) fn tls_template() -> Option<Template> {
    unsafe extern "C" {
        static __ehdr_start: u8;
    }
    // SAFETY: the link script loads this program's ELF and program headers where `__ehdr_start` is.
    unsafe { Template::of_program(&raw const __ehdr_start) }
}

/// The program's entry, which the target's link script names: the kernel's bootstrap registers in.
#[unsafe(no_mangle)]
pub extern "C" fn _start(rdi: u64, rsi: u64, rdx: u64, rcx: u64) -> ! {
    unsafe extern "C" {
        fn main(argc: i32, argv: *const *const u8) -> i32;
    }
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let mut start = unsafe { Start::from_registers(rdi, rsi, rdx, rcx) };
    // First, so a fault in anything after it ends the program.
    if let Some(notify) = start.notify.take() {
        start_runtime(notify);
    }
    if let Some(template) = tls_template() {
        // SAFETY: the template is the program's own, which nothing writes, and nothing on this
        // thread has read TLS yet.
        let tls = unsafe { libos::tls::Block::new(&template) }.and_then(|block| unsafe { block.install_for_good() });
        if tls.is_err() {
            libos::crash(CRASH_ABORTED);
        }
    }
    // SAFETY: a field of a static; reading it is what links the note into every program.
    unsafe { core::ptr::read_volatile(&raw const STDIO_NOTE.kind) };
    take_setup(&mut start);
    if let Some(root) = start.root.take() {
        let _ = ROOT.set(root);
    }
    // SAFETY: the program's `main`, which rustc makes around its `fn main`.
    let code = unsafe { main(0, core::ptr::null()) };
    libos::exit(code)
}

/// Take the setup message, if the spawner sent one: a program that cannot read what it was asked to
/// do must not guess.
fn take_setup(start: &mut Start) {
    let endpoint = start.take_handle0::<Channel, Only>();
    if !setup_is_pending(start.arg0) {
        return;
    }
    let Some(setup) = endpoint.as_ref().and_then(|ep| receive_setup(ep, Deadline::NEVER).ok().flatten()) else {
        libos::crash(CRASH_ABORTED);
    };
    let _ = ARGS.set(setup.argv.into_iter().map(OsString::from).collect());
    let env = environment_strings(&setup.env).into_iter().map(|(k, v)| (k.into(), v.into())).collect();
    *ENV.lock().unwrap_or_else(|e| e.into_inner()) = env;
    let _ = SENT_ENV.set(setup.env);
    let streams = [setup.streams.stdin, setup.streams.stdout, setup.streams.stderr];
    let second =
        |h: &Option<Handle<Channel, Only>>| h.as_ref().map(|h| h.duplicate(Rights::from_bits(u64::MAX))).transpose();
    let _ = INHERITED.set([second(&streams[0]), second(&streams[1]), second(&streams[2])]);
    let [stdin, stdout, stderr] = streams;
    FED.store(stdin.is_some(), Ordering::Relaxed);
    *STDIN.lock().unwrap_or_else(|e| e.into_inner()) = stdin.map(Stream::new);
    *STDOUT.lock().unwrap_or_else(|e| e.into_inner()) = stdout.map(Stream::new);
    *STDERR.lock().unwrap_or_else(|e| e.into_inner()) = stderr.map(Stream::new);
    SHOWN.store(setup.streams.shown, Ordering::Relaxed);
    if let Some(terminal) = setup.terminal {
        let _ = TERMINAL.set(terminal);
    }
    // The endpoint stays open for the process's life, as a native stage's does.
    let _ = endpoint.map(Handle::into_raw);
}

/// Start the runtime thread, or end the program crashed: one that ran without it would ignore a stop,
/// and a fault would leave its thread suspended, the program never ending.
fn start_runtime(notify: Handle<Notify, Only>) {
    let Ok(stack) = libos::thread::Stack::new(RUNTIME_STACK) else { libos::crash(CRASH_ABORTED) };
    if libos::thread::start(runtime, stack, notify.into_raw().0).is_err() {
        libos::crash(CRASH_ABORTED);
    }
}

/// The notification queue's one reader: a stop ends the process `0`, as a native stage's does; a fault
/// ends it crashed; either asks its children to stop first. A child's end is kept for its `Child`.
/// **It has no TLS block**, and runs only what reads none: `libos`, and `children`.
extern "C" fn runtime(_: u64, _: u64, _: u64, raw: u64) -> ! {
    // SAFETY: the queue's handle, `start_runtime` gave this thread alone.
    let notify = unsafe { Handle::<Notify, Only>::from_raw(RawHandle(raw), Rights::WAIT) };
    loop {
        let mut set = WaitSet::<1>::new();
        if set.add(&notify).is_err() || set.wait(Deadline::NEVER).is_err() {
            libos::crash(CRASH_ABORTED);
        }
        while let Ok(Some(n)) = notify.recv() {
            match Notice::of(&n) {
                Notice::Stop => {
                    super::children::stop_all(true);
                    libos::exit(0)
                }
                Notice::Fault(kind) => {
                    super::children::stop_all(false);
                    libos::crash(kind as i32)
                }
                Notice::ChildExited { pid, kind, code } => super::children::ended(pid, (kind, code)),
                _ => {}
            }
        }
    }
}
