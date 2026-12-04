//! Children through `std::process`: started by name and by path, fed, read, waited on, two at once
//! from two threads, one that crashes and one asked to stop. Each step checked, and a line printed
//! for each, which boot-probe matches. Its first argument picks another run: `terminal`, `stop`,
//! `wedge` and `bare`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{ErrorKind, Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{env, hint, io, net, thread, time};

/// The system's allocator, which waits while `HELD` is set, as a heap's lock held by a thread that
/// faulted would.
struct Holdable;

static HELD: AtomicBool = AtomicBool::new(false);

// SAFETY: each call is `System`'s, made with what it was given.
unsafe impl GlobalAlloc for Holdable {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        while HELD.load(Ordering::Acquire) {
            hint::spin_loop();
        }
        // SAFETY: the caller's layout, as `GlobalAlloc::alloc` requires.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `alloc` with `layout`, which is `System`'s.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Holdable = Holdable;

fn main() {
    match env::args().nth(1).as_deref() {
        Some("terminal") => terminal(),
        Some("stop") => stop(),
        Some("wedge") => wedge(),
        Some("bare") => bare(),
        _ => every_way(),
    }
}

/// A child that reads its parent's terminal gets one of its own; one the terminal refuses runs
/// without.
fn terminal() {
    for what in ["a terminal of its own", "one refused"] {
        let out = Command::new("std-child").arg("line").stdin(Stdio::inherit()).output().expect("run");
        print!("{what}: {}", String::from_utf8_lossy(&out.stdout));
    }
}

/// Waits on a child that waits for ever, holding our stdout, until we are asked to stop.
fn stop() {
    println!("waiting on a child that waits");
    let _ = Command::new("std-stop").status();
}

/// A child ends while another thread holds the allocator, then that thread faults: the fault must
/// still end us.
fn wedge() {
    let _child = Command::new("std-child").args(["exit", "0", "50"]).stdout(Stdio::null()).spawn().expect("started");
    thread::spawn(|| {
        HELD.store(true, Ordering::Release);
        thread::sleep(time::Duration::from_millis(200));
        // SAFETY: an undefined instruction, raised on purpose: it ends the program crashed.
        unsafe { std::arch::asm!("ud2") };
    });
    loop {
        thread::park();
    }
}

/// Our stderr came without `DUPLICATE`, so a child cannot inherit it.
fn bare() {
    let status = Command::new("std-child").args(["exit", "0"]).stdout(Stdio::null()).status();
    println!("inheriting a stream it could not keep: {:?}", status.map(|s| s.to_string()).map_err(|e| e.kind()));
}

fn every_way() {
    let out = Command::new("std-child").args(["exit", "7"]).output().expect("run by name");
    assert_eq!((out.status.code(), &out.stdout[..]), (Some(7), &b"child exits 7\n"[..]));
    println!("by name, its output read: {}", out.status);

    let mut echo = Command::new("std-child")
        .arg("echo")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("started");
    echo.stdin.take().expect("its stdin").write_all(b"hello child\n").expect("fed");
    let fed = echo.wait_with_output().expect("waited");
    assert!(fed.status.success());
    assert_eq!((&fed.stdout[..], &fed.stderr[..]), (&b"HELLO CHILD\n"[..], &b"read 12 bytes\n"[..]));
    println!("fed 12 bytes, read them back, and its stderr");

    let env = Command::new("/bin/std-child")
        .arg("env")
        .env("GREETING", "from the parent")
        .env_remove("REMOVED")
        .current_dir("..")
        .output()
        .expect("run by path");
    print!("{}", String::from_utf8_lossy(&env.stdout));

    match Command::new("std-child").arg("env").env_clear().output() {
        Ok(out) => print!("env cleared, by name: {}", String::from_utf8_lossy(&out.stdout)),
        Err(e) => println!("env cleared: {:?}", e.kind()),
    }
    let unset = Command::new("std-child").arg("cwd").env_remove("PWD").output().expect("run");
    print!("PWD removed: {}", String::from_utf8_lossy(&unset.stdout));
    let big = "x".repeat(5000);
    let too_large = Command::new("std-child").arg(&big).status().map(|s| s.to_string()).map_err(|e| e.kind());
    println!("too large a setup: {too_large:?}");

    let status = Command::new("std-child").args(["exit", "0"]).status().expect("run");
    println!("inherited stdout, then {status}");

    // The quick one ends while only the slow one's waiter waits, which must leave it for its own.
    let quiet = |code: &str, ms: &str| {
        Command::new("std-child").args(["exit", code, ms]).stdout(Stdio::null()).spawn().expect("started")
    };
    let slow = thread::spawn(move || quiet("3", "100").wait().expect("waited"));
    let quick = thread::spawn(move || {
        let mut child = quiet("4", "10");
        thread::sleep(std::time::Duration::from_millis(50));
        child.wait().expect("waited")
    });
    let (slow, quick) = (slow.join().expect("joined"), quick.join().expect("joined"));
    assert_eq!((slow.code(), quick.code()), (Some(3), Some(4)), "each its own end");
    println!("two children at once, from two threads: {:?} and {:?}", slow.code(), quick.code());

    let crashed = Command::new("std-child").arg("panic").stderr(Stdio::null()).status().expect("run");
    assert!(!crashed.success() && crashed.code().is_none());
    println!("one that panicked: {crashed}");

    let mut parked = Command::new("std-stop").stdout(Stdio::null()).spawn().expect("started");
    assert!(parked.try_wait().expect("asked").is_none(), "still running");
    parked.kill().expect("asked to stop");
    println!("one asked to stop: {}", parked.wait().expect("waited"));

    let mut id = Command::new("std-child").arg("id").stdout(Stdio::piped()).spawn().expect("started");
    let mut said = String::new();
    id.stdout.take().expect("its stdout").read_to_string(&mut said).expect("read");
    assert_eq!(said.trim().parse::<u32>().ok(), Some(id.id()), "its pid, as its handle says");
    assert!(id.wait().expect("waited").success());
    println!("its pid is the one it reads, and not ours: {}", id.id() != process_id());

    let (mut reader, writer) = io::pipe().expect("a pipe");
    let piped = Command::new("std-child").args(["exit", "5"]).stdout(writer).status().expect("run");
    let mut through = String::new();
    reader.read_to_string(&mut through).expect("read");
    println!("through a pipe of ours: {} {}", through.trim(), piped);

    let missing = Command::new("no-such-program").spawn().map(|_| ()).map_err(|e| e.kind());
    assert_eq!(missing, Err(ErrorKind::NotFound));
    let net = net::TcpStream::connect("127.0.0.1:1").map(|_| ()).map_err(|e| e.kind());
    assert_eq!(net, Err(ErrorKind::Unsupported));
    println!("no such program: not found; net: unsupported");
}

fn process_id() -> u32 {
    std::process::id()
}
