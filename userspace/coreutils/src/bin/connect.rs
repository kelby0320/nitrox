//! `connect` — a TCP connection on stdio: what is piped in is sent, and what arrives is written as
//! lines. With `--listen` it waits for one connection instead of making one.
//!
//! Nothing upstream means nothing is sent and the writing half is not shut, so the peer is heard
//! out; with something upstream it is shut once that is sent.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::vec::Vec;

use coreutils::net::{Lines, NET, Out, parse_host_port, parse_port, render_lines, take_value, within};
use coreutils::stage::{EXIT_FAILURE, EXIT_OK, EXIT_USAGE, Stage};
use coreutils::usage::CONNECT;
use libkern::KError;
use libnet::{Socket, endpoint_text};
use libos::boot::Start;
use libos::{exit, log};
use libstream::channel::ChannelReceiver;

#[global_allocator]
static ALLOC: libheap::Heap = libheap::Heap;

/// The most upstream text read before sending it.
const MAX_UPSTREAM: usize = 1 << 20;

/// Bytes asked of a read at a time.
const CHUNK: usize = 3968;

#[unsafe(no_mangle)]
pub extern "C" fn _start(rdi: u64, rsi: u64, rdx: u64, rcx: u64) -> ! {
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let start = unsafe { Start::from_registers(rdi, rsi, rdx, rcx) };
    let stage = Stage::enter(start);
    let Some((argv, port)) = take_value(&stage.argv, "listen") else {
        stage.die(b"connect: --listen needs a port, once (try --help)\n", EXIT_USAGE)
    };
    let args = match CONNECT.parse(&argv) {
        Ok(a) => a,
        Err(_) => stage.die(b"connect: unrecognized option (try --help)\n", EXIT_USAGE),
    };
    if args.help() {
        stage.answer(CONNECT.help().as_bytes());
    }
    if args.version() {
        stage.answer(CONNECT.version().as_bytes());
    }
    let mut socket = match (args.has("listen"), port, args.operands.as_slice()) {
        (true, Some(text), []) => match parse_port(&text) {
            Some(port) => listen(&stage, port),
            None => stage.die(b"connect: --listen needs a port from 1 to 65535 (try --help)\n", EXIT_USAGE),
        },
        (false, _, [target]) => match parse_host_port(target) {
            Some((host, port)) => dial(&stage, host, port),
            None => stage.die(b"connect: HOST:PORT, the port from 1 to 65535 (try --help)\n", EXIT_USAGE),
        },
        _ => stage.die(b"connect: HOST:PORT or --listen PORT (try --help)\n", EXIT_USAGE),
    };
    if let Some(stdin) = stage.stdin() {
        let bytes = match ChannelReceiver::new(stdin).receive(MAX_UPSTREAM) {
            Ok(b) => b,
            Err(_) => stage.die(b"connect: could not read the upstream stream\n", EXIT_FAILURE),
        };
        let Some(lines) = render_lines(&bytes) else {
            stage.die(b"connect: the upstream stream did not decode\n", EXIT_FAILURE)
        };
        let mut text = Vec::new();
        for line in &lines {
            text.extend_from_slice(line.as_bytes());
            text.push(b'\n');
        }
        let mut rest = &text[..];
        while !rest.is_empty() {
            if stage.terminate_requested() {
                exit(EXIT_OK);
            }
            match socket.write(rest, within(200)) {
                Ok(n) => rest = &rest[n.min(rest.len())..],
                Err(e) if e.kerror == KError::TimedOut => {}
                Err(e) => stage.die(format!("connect: {}\n", e.words()).as_bytes(), EXIT_FAILURE),
            }
        }
        if let Err(e) = socket.shutdown() {
            stage.die(format!("connect: {}\n", e.words()).as_bytes(), EXIT_FAILURE);
        }
    }
    let mut out = Out::text(&stage);
    let mut lines = Lines::new();
    let mut buf = [0u8; CHUNK];
    let mut sent = true;
    while sent {
        if stage.terminate_requested() {
            break;
        }
        match socket.read(&mut buf, within(200)) {
            Ok(0) => {
                if let Some(rest) = lines.finish() {
                    out.line(&rest);
                }
                break;
            }
            Ok(n) => {
                for line in lines.push(&buf[..n]) {
                    sent = out.line(&line);
                    if !sent {
                        break;
                    }
                }
            }
            Err(e) if e.kerror == KError::TimedOut => {}
            Err(e) => {
                out.finish();
                stage.die(format!("connect: {}\n", e.words()).as_bytes(), EXIT_FAILURE);
            }
        }
    }
    out.finish();
    exit(EXIT_OK)
}

/// A connection to `host`, a dotted quad or a name.
fn dial(stage: &Stage, host: &str, port: u16) -> Socket {
    let addr = match libnet::parse_address(host) {
        Some(addr) => addr,
        None => match libnet::lookup(&stage.namespace, NET, host, None) {
            Ok(found) => match found.first() {
                Some((addr, _)) => *addr,
                None => stage.die(format!("connect: {host}:{port}: not found\n").as_bytes(), EXIT_FAILURE),
            },
            Err(e) => stage.die(format!("connect: {host}:{port}: {}\n", e.words()).as_bytes(), EXIT_FAILURE),
        },
    };
    let [a, b, c, d] = addr;
    let path = format!("{NET}/tcp/{a}.{b}.{c}.{d}:{port}");
    match Socket::open(&stage.namespace, &path, within(35_000)) {
        Ok((socket, _)) => socket,
        Err(e) => stage.die(format!("connect: {host}:{port}: {}\n", e.words()).as_bytes(), EXIT_FAILURE),
    }
}

/// The first connection to `port`.
fn listen(stage: &Stage, port: u16) -> Socket {
    let path = format!("{NET}/tcp-listen/{port}");
    let mut listener = match Socket::open(&stage.namespace, &path, within(5_000)) {
        Ok((listener, _)) => listener,
        Err(e) if e.kerror == KError::NotFound => {
            stage.die(b"connect: listening needs the net-listen grant: run it with `with admin`\n", EXIT_FAILURE)
        }
        Err(e) if e.kerror == KError::AlreadyExists => {
            stage.die(format!("connect: port {port} is in use\n").as_bytes(), EXIT_FAILURE)
        }
        Err(e) => stage.die(format!("connect: {}\n", e.words()).as_bytes(), EXIT_FAILURE),
    };
    stage.note(format!("connect: listening on {port}\n").as_bytes());
    loop {
        if stage.terminate_requested() {
            exit(EXIT_OK);
        }
        match listener.accept(within(200)) {
            Ok((socket, addresses)) => {
                stage.note(format!("connect: from {}\n", endpoint_text(addresses.peer)).as_bytes());
                return socket;
            }
            Err(e) if e.kerror == KError::TimedOut => {}
            Err(e) => stage.die(format!("connect: {}\n", e.words()).as_bytes(), EXIT_FAILURE),
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    log::write(b"connect: panic\n");
    exit(EXIT_FAILURE)
}
