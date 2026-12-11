//! `ping` — echoes to a host, a second apart, a row for each as it is answered. A row for an echo
//! nothing answered has no `ms`; the exit status says whether any came back.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;

use coreutils::net::{NET, Out, parse_count, pause, take_value, within};
use coreutils::stage::{EXIT_FAILURE, EXIT_OK, EXIT_USAGE, Stage};
use coreutils::usage::PING;
use libkern::KError;
use libnet::Socket;
use libos::boot::Start;
use libos::{exit, log};
use libstream::{Schema, TypeModifiers, TypeTag, Value};

#[global_allocator]
static ALLOC: libheap::Heap = libheap::Heap;

/// Bytes of payload in each echo.
const PAYLOAD: usize = 56;

#[unsafe(no_mangle)]
pub extern "C" fn _start(rdi: u64, rsi: u64, rdx: u64, rcx: u64) -> ! {
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let start = unsafe { Start::from_registers(rdi, rsi, rdx, rcx) };
    let stage = Stage::enter(start);
    let Some((argv, count)) = take_value(&stage.argv, "count") else {
        stage.die(b"ping: --count needs a number, once (try --help)\n", EXIT_USAGE)
    };
    let args = match PING.parse(&argv) {
        Ok(a) => a,
        Err(_) => stage.die(b"ping: unrecognized option (try --help)\n", EXIT_USAGE),
    };
    if args.help() {
        stage.answer(PING.help().as_bytes());
    }
    if args.version() {
        stage.answer(PING.version().as_bytes());
    }
    let [host] = args.operands.as_slice() else { stage.die(b"ping: one HOST (try --help)\n", EXIT_USAGE) };
    let count = match (args.has("count"), count) {
        (true, Some(text)) => match parse_count(&text) {
            Some(n) => n,
            None => stage.die(b"ping: --count is a number from 1 to 1000 (try --help)\n", EXIT_USAGE),
        },
        _ => 4,
    };
    let [a, b, c, d] = match libnet::parse_address(host) {
        Some(addr) => addr,
        None => match libnet::lookup(&stage.namespace, NET, host, None) {
            Ok(found) => match found.first() {
                Some((addr, _)) => *addr,
                None => stage.die(format!("ping: {host}: no such name\n").as_bytes(), EXIT_FAILURE),
            },
            Err(e) => stage.die(format!("ping: {host}: {}\n", e.words()).as_bytes(), EXIT_FAILURE),
        },
    };
    let address = format!("{a}.{b}.{c}.{d}");
    let path = format!("{NET}/ping/{address}");
    let mut socket = match Socket::open(&stage.namespace, &path, within(5_000)) {
        Ok((socket, _)) => socket,
        Err(e) => stage.die(format!("ping: {host}: {}\n", e.words()).as_bytes(), EXIT_FAILURE),
    };
    let schema = Schema::new()
        .field("seq", TypeTag::Int, TypeModifiers::NONE)
        .field("address", TypeTag::String, TypeModifiers::NONE)
        .field("ms", TypeTag::Float, TypeModifiers::NULLABLE);
    let mut out = Out::table(&stage, &schema);
    let mut payload = [0u8; PAYLOAD];
    for (i, byte) in payload.iter_mut().enumerate() {
        *byte = i as u8;
    }
    let mut answered = 0u32;
    let mut failure: Option<String> = None;
    for seq in 0..count {
        if seq > 0 && !pause(&stage, 1000) {
            break;
        }
        let ms = match socket.echo(seq as u16, &payload, within(6_000)) {
            Ok(ns) => {
                answered += 1;
                Value::Float(ns as f64 / 1_000_000.0)
            }
            Err(e) if e.kerror == KError::TimedOut => Value::Null,
            Err(e) => {
                failure = Some(format!("ping: {host}: {}\n", e.words()));
                break;
            }
        };
        if !out.row(&[Value::Int(i64::from(seq)), Value::Str(address.clone()), ms]) {
            break;
        }
    }
    out.finish();
    if let Some(why) = failure {
        stage.die(why.as_bytes(), EXIT_FAILURE);
    }
    exit(if answered > 0 { EXIT_OK } else { EXIT_FAILURE })
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    log::write(b"ping: panic\n");
    exit(EXIT_FAILURE)
}
