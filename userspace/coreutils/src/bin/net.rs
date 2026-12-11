//! `net` — the network interfaces, as `netstack`'s table has them: its schema and its rows as they
//! are, whatever columns the stack gives them.

#![no_std]
#![no_main]

extern crate alloc;

use coreutils::net::{NET as NET_PATH, Out};
use coreutils::stage::{EXIT_FAILURE, EXIT_OK, EXIT_USAGE, Stage};
use coreutils::usage::NET;
use libos::boot::Start;
use libos::{exit, log};
use libstream::wire::Table;

#[global_allocator]
static ALLOC: libheap::Heap = libheap::Heap;

#[unsafe(no_mangle)]
pub extern "C" fn _start(rdi: u64, rsi: u64, rdx: u64, rcx: u64) -> ! {
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let start = unsafe { Start::from_registers(rdi, rsi, rdx, rcx) };
    let stage = Stage::enter(start);
    let args = match NET.parse(&stage.argv) {
        Ok(a) => a,
        Err(_) => stage.die(b"net: unrecognized option (try --help)\n", EXIT_USAGE),
    };
    if args.help() {
        stage.answer(NET.help().as_bytes());
    }
    if args.version() {
        stage.answer(NET.version().as_bytes());
    }
    if !args.operands.is_empty() {
        stage.die(b"net: takes no operands (try --help)\n", EXIT_USAGE);
    }
    let path = alloc::format!("{NET_PATH}/interfaces.tsm");
    let Ok(bytes) = libfs::read(&stage.namespace, &path) else {
        stage.die(b"net: no network stack in this session (nothing at /dev/net)\n", EXIT_FAILURE)
    };
    let Ok(table) = Table::decode(&bytes) else {
        stage.die(b"net: the interfaces' table did not decode\n", EXIT_FAILURE)
    };
    let mut out = Out::table(&stage, &table.schema);
    for row in &table.rows {
        if !out.row(row) {
            break;
        }
    }
    out.finish();
    exit(EXIT_OK)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    log::write(b"net: panic\n");
    exit(EXIT_FAILURE)
}
