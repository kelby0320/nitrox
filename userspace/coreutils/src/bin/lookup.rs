//! `lookup` — a name's addresses, asked of the lease's DNS servers or of one.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;

use coreutils::net::{NET, Out, lookup_refusal, parse_server, take_value};
use coreutils::stage::{EXIT_FAILURE, EXIT_OK, EXIT_USAGE, Stage};
use coreutils::usage::LOOKUP;
use libos::boot::Start;
use libos::{exit, log};
use libstream::{Schema, TypeModifiers, TypeTag, Value};

#[global_allocator]
static ALLOC: libheap::Heap = libheap::Heap;

#[unsafe(no_mangle)]
pub extern "C" fn _start(rdi: u64, rsi: u64, rdx: u64, rcx: u64) -> ! {
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let start = unsafe { Start::from_registers(rdi, rsi, rdx, rcx) };
    let stage = Stage::enter(start);
    let Some((argv, server)) = take_value(&stage.argv, "server") else {
        stage.die(b"lookup: --server needs an address, once (try --help)\n", EXIT_USAGE)
    };
    let args = match LOOKUP.parse(&argv) {
        Ok(a) => a,
        Err(_) => stage.die(b"lookup: unrecognized option (try --help)\n", EXIT_USAGE),
    };
    if args.help() {
        stage.answer(LOOKUP.help().as_bytes());
    }
    if args.version() {
        stage.answer(LOOKUP.version().as_bytes());
    }
    let [name] = args.operands.as_slice() else { stage.die(b"lookup: one NAME (try --help)\n", EXIT_USAGE) };
    let server = match (args.has("server"), server) {
        (true, Some(text)) => match parse_server(&text) {
            Some(endpoint) => Some(endpoint),
            None => stage.die(format!("lookup: {text}: not an address (try --help)\n").as_bytes(), EXIT_USAGE),
        },
        _ => None,
    };
    let found = match libnet::lookup(&stage.namespace, NET, name, server) {
        Ok(found) => found,
        Err(e) => stage.die(format!("{}\n", lookup_refusal(name, e)).as_bytes(), EXIT_FAILURE),
    };
    let schema = Schema::new()
        .field("name", TypeTag::String, TypeModifiers::NONE)
        .field("address", TypeTag::String, TypeModifiers::NONE)
        .field("ttl", TypeTag::Int, TypeModifiers::NONE);
    let mut out = Out::table(&stage, &schema);
    for ([a, b, c, d], ttl) in found {
        let row = [Value::Str(name.clone()), Value::Str(format!("{a}.{b}.{c}.{d}")), Value::Int(i64::from(ttl))];
        if !out.row(&row) {
            break;
        }
    }
    out.finish();
    exit(EXIT_OK)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    log::write(b"lookup: panic\n");
    exit(EXIT_FAILURE)
}
