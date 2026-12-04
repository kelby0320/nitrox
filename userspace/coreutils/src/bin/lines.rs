//! `lines` — bytes on stdin, a table of their lines on stdout: the adapter the shell places after
//! a program that writes bytes, where the typed stream is read. Its note says its stdin is bytes,
//! so the shell places nothing before it.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use coreutils::adapter::{StdioNote, each_message};
use coreutils::stage::{EXIT_FAILURE, EXIT_OK, EXIT_USAGE, Stage};
use coreutils::usage::LINES;
use libkern::abi::IPC_PAYLOAD_SIZE;
use libos::boot::Start;
use libos::{exit, log};
use libstream::adapt::Lines;
use libstream::channel::ChannelSink;
use libstream::table::TableWriter;
use libstream::{Schema, StreamFlags, TypeModifiers, TypeTag, Value, WireError};

#[global_allocator]
static ALLOC: libheap::Heap = libheap::Heap;

#[used]
#[unsafe(link_section = ".note.nitrox.stdio")]
static STDIO: StdioNote<8> = StdioNote::new(b"bytes-in");

#[unsafe(no_mangle)]
pub extern "C" fn _start(rdi: u64, rsi: u64, rdx: u64, rcx: u64) -> ! {
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let start = unsafe { Start::from_registers(rdi, rsi, rdx, rcx) };
    let stage = Stage::enter(start);
    let args = match LINES.parse(&stage.argv) {
        Ok(a) => a,
        Err(_) => stage.die(b"lines: unrecognized option (try --help)\n", EXIT_USAGE),
    };
    if args.help() {
        stage.answer(LINES.help().as_bytes());
    }
    if args.version() {
        stage.answer(LINES.version().as_bytes());
    }
    if !args.operands.is_empty() {
        stage.die(b"lines: it reads stdin, and takes no operand (try --help)\n", EXIT_USAGE);
    }
    let Some(stdout) = stage.stdout() else { stage.die(b"lines: no stdout to write to\n", EXIT_USAGE) };
    let mut out = TableWriter::new(ChannelSink::new(stdout, IPC_PAYLOAD_SIZE));
    let schema = Schema::new().field("line", TypeTag::String, TypeModifiers::NONE);
    let wrote = out.write_schema(StreamFlags::TEXT_FALLBACK, &schema);
    let (mut cut, mut said) = (Lines::default(), wrote);
    let read = each_message(&stage, |bytes| {
        let mut lines = Vec::new();
        cut.push(bytes, &mut |line| lines.push(line));
        said = said.and_then(|()| write(&mut out, lines)).and_then(|()| out.sink_mut().flush());
        said.is_ok()
    });
    let last = cut.finish().map_or(Ok(()), |line| write(&mut out, alloc::vec![line]));
    let ended = said.and(last).and_then(|()| out.finish_with_status(0)).and_then(|()| out.sink_mut().finish());
    match (read, ended) {
        // The reader has gone: nothing more is wanted.
        (_, Err(WireError::PeerClosed)) => exit(EXIT_OK),
        (Err(_), _) => stage.die(b"lines: stdin could not be read\n", EXIT_FAILURE),
        (_, Err(_)) => stage.die(b"lines: stdout could not be written\n", EXIT_FAILURE),
        (Ok(()), Ok(())) => exit(EXIT_OK),
    }
}

fn write(out: &mut TableWriter<ChannelSink<coreutils::stage::Port<'_>>>, lines: Vec<String>) -> Result<(), WireError> {
    lines.into_iter().try_for_each(|line| out.write_row(&[Value::Str(line)]))
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    log::write(b"lines: panic\n");
    exit(EXIT_FAILURE)
}
