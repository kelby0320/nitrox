//! `text` — a stream on stdin, written out as text on stdout: the adapter the shell places before
//! a program that reads bytes. Its note says its stdout is bytes, so what it writes, its `--help`
//! too, is text, not a stream; its stderr stays the typed diagnostics every stage writes.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use coreutils::adapter::{StdioNote, each_message};
use coreutils::stage::{EXIT_FAILURE, EXIT_OK, EXIT_USAGE, Port, Stage};
use coreutils::usage::TEXT;
use libkern::abi::IPC_PAYLOAD_SIZE;
use libos::boot::Start;
use libos::{exit, log};
use libstream::ByteSink;
use libstream::WireError;
use libstream::adapt::{Decoder, Event, Text};
use libstream::channel::ChannelSink;
use libstream::wire::Result;

#[global_allocator]
static ALLOC: libheap::Heap = libheap::Heap;

#[used]
#[unsafe(link_section = ".note.nitrox.stdio")]
static STDIO: StdioNote<12> = StdioNote::new(b"bytes-out");

#[unsafe(no_mangle)]
pub extern "C" fn _start(rdi: u64, rsi: u64, rdx: u64, rcx: u64) -> ! {
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let start = unsafe { Start::from_registers(rdi, rsi, rdx, rcx) };
    let stage = Stage::enter(start);
    let args = match TEXT.parse(&stage.argv) {
        Ok(a) => a,
        Err(_) => stage.die(b"text: unrecognized option (try --help)\n", EXIT_USAGE),
    };
    let Some(stdout) = stage.stdout() else { stage.die(b"text: no stdout to write to\n", EXIT_USAGE) };
    let mut out = ChannelSink::new(stdout, IPC_PAYLOAD_SIZE);
    if args.help() || args.version() {
        let said = if args.help() { TEXT.help() } else { TEXT.version() };
        let _ = out.put(said.as_bytes()).and_then(|()| out.finish());
        exit(EXIT_OK);
    }
    if !args.operands.is_empty() {
        stage.die(b"text: it reads stdin, and takes no operand (try --help)\n", EXIT_USAGE);
    }
    let (mut decoder, mut text, mut said, mut bad) = (Decoder::default(), Text::default(), Ok(()), false);
    let read = each_message(&stage, |bytes| {
        decoder.push(bytes);
        let mut written = Vec::new();
        while let Some(event) = decoder.next() {
            match event {
                Ok(Event::Error(e)) => stage.diag(e.message.as_bytes()),
                Ok(event) => text.take(event, &mut written),
                Err(_) => bad = true,
            }
        }
        said = said.and_then(|()| put(&mut out, &written));
        said.is_ok() && !bad
    });
    // Cut short, a table is still shown as far as it came, and the end is reported; a writer that
    // wrote nothing has its own failure to report.
    let short = read.is_ok() && !bad && !decoder.ended() && !decoder.untouched();
    let mut rest = Vec::new();
    if short {
        text.take(Event::End(0), &mut rest);
    }
    let ended = said.and_then(|()| put(&mut out, &rest)).and_then(|()| out.finish());
    match (read, ended) {
        // The reader has gone: nothing more is wanted.
        (_, Err(WireError::PeerClosed)) => exit(EXIT_OK),
        (Err(_), _) => stage.die(b"text: stdin could not be read\n", EXIT_FAILURE),
        _ if bad => stage.die(b"text: stdin is not a stream (TSM1)\n", EXIT_FAILURE),
        _ if short => stage.die(b"text: the stream ended before its end\n", EXIT_FAILURE),
        (_, Err(_)) => stage.die(b"text: stdout could not be written\n", EXIT_FAILURE),
        (Ok(()), Ok(())) => exit(EXIT_OK),
    }
}

fn put(out: &mut ChannelSink<Port<'_>>, bytes: &[u8]) -> Result<()> {
    out.put(bytes).and_then(|()| out.flush())
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    log::write(b"text: panic\n");
    exit(EXIT_FAILURE)
}
