//! The programs that use `std`: each started as a stage, its stdout and stderr read raw as it writes
//! them, and its end as its parent reads it.

use super::*;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use libkern::KError;
use libkern::abi::{CRASH_ABORTED, EXIT_CRASHED, EXIT_NORMAL, KIND_SEG_FAULT};
use libos::{Notice, Notify, Spawn};
use libstream::setup::{StageStreams, bootstrap_arg0, open_pipe, send_stage_setup};
use libstream::wire::{Record, Schema, TypeModifiers, TypeTag, Value};

/// What a program wrote; whether its streams closed, as they do when it ends; and the `(kind, code)`
/// of the last `ChildExited`, and whether one was the run's own.
struct Ran {
    out: Vec<u8>,
    err: Vec<u8>,
    closed: bool,
    end: Option<(u32, i32)>,
    ours: bool,
    exits: Vec<(u32, i32)>,
}

/// Run `path` as a stage, reading stdout and stderr until both close, asking it to stop once stdout
/// ends with `stop_after`; its end is a `ChildExited` that `ours` takes. `None` if it did not start.
fn run(
    root: Root<'_>,
    notify: &Handle<Notify, Only>,
    (path, argv, env): (&str, &[&str], &Record),
    stop_after: Option<&[u8]>,
    ours: impl Fn(u32, i32) -> bool,
) -> Option<Ran> {
    while matches!(notify.recv(), Ok(Some(_))) {}
    let ((setup, theirs), (out, out_end), (err, err_end)) =
        (open_pipe(4).ok()?, open_pipe(8).ok()?, open_pipe(8).ok()?);
    let mut spawn = block_on(Spawn::path(root, path)).ok()?;
    spawn.arg0(bootstrap_arg0(true));
    spawn.grant(theirs, exits::ALL).ok()?;
    let child = spawn.spawn().ok()?;
    let streams = StageStreams { stdin: None, stdout: Some(out_end), stderr: Some(err_end), shown: false };
    send_stage_setup(&setup, streams, None, argv, env, Deadline::NEVER).ok()?;
    let (mut written, mut open, mut asked) = ([Vec::new(), Vec::new()], [true, true], stop_after.is_none());
    let (deadline, mut msg) = (clock_ns() + 10_000 * MS, Msg::new());
    while open.iter().any(|&o| o) && clock_ns() < deadline {
        for (i, ch) in [&out, &err].into_iter().enumerate() {
            while open[i] {
                match ch.recv(&mut msg) {
                    Ok(_) => written[i].extend_from_slice(msg.payload()),
                    Err(e) => {
                        open[i] = e.code() != KError::PeerClosed;
                        break;
                    }
                }
            }
        }
        if !asked && stop_after.is_some_and(|said| written[0].ends_with(said)) {
            asked = child.terminate().is_ok();
        }
        let mut set = WaitSet::<2>::new();
        let _ =
            [(open[0], &out), (open[1], &err)].into_iter().filter(|w| w.0).try_for_each(|w| set.add(w.1).map(|_| ()));
        let _ = set.wait(Deadline::at(deadline.min(clock_ns() + 50 * MS)));
    }
    let (exits, found) = (RefCell::new(Vec::new()), Cell::new(false));
    let take = || {
        while let Ok(Some(n)) = notify.recv() {
            if let Notice::ChildExited { kind, code, .. } = Notice::of(&n) {
                exits.borrow_mut().push((kind, code));
                found.set(found.get() || ours(kind, code));
            }
        }
        found.get()
    };
    // A moment past its own exit, so a second one, which a run ends with none of, is seen.
    if words::until(10_000, take) {
        words::until(200, || take() && false);
    }
    let (exits, [out, err]) = (exits.into_inner(), written);
    let end = exits.last().copied();
    Some(Ran { out, err, closed: !open.iter().any(|&o| o), end, ours: found.get(), exits })
}

/// A failure, with what the program wrote and how it ended.
fn failed(what: &[u8], why: &[u8], ran: &Ran) -> bool {
    let (kind, code) = ran.end.unwrap_or((u32::MAX, 0));
    Line::new()
        .s(b"boot-probe: ")
        .s(what)
        .s(b" FAIL: ")
        .s(why)
        .s(b"; ended ")
        .u(kind as u64)
        .s(b"/")
        .x(code as u32 as u64)
        .s(b"; stdout: ")
        .s(&ran.out)
        .s(b"; stderr: ")
        .s(&ran.err)
        .end();
    false
}

/// The environment `std-hello` is given: a string, and a list of strings, as `PATH` is.
fn hello_env() -> Record {
    let schema = Schema::new().field("GREETING", TypeTag::String, TypeModifiers::NONE).field(
        "PATH",
        TypeTag::List,
        TypeModifiers::NONE,
    );
    let path: Arc<[Value]> = alloc::vec![Value::Str("/bin".into()), Value::Str("/sbin".into())].into();
    Record { schema, values: alloc::vec![Value::Str("hello there".into()), Value::List(path)] }
}

/// **A `std` program starts as a stage**: a thread-local's template copied (it starts at 100), its
/// arguments and environment from its setup message, stdout raw bytes, and `main`'s return its exit.
pub(super) fn a_std_program_starts_and_prints_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"a std program starts, and prints its arguments and environment";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let started = ("/bin/std-hello", &["std-hello", "one", "two words"][..], &hello_env());
    let Some(ran) = run(root, notify, started, None, |kind, code| (kind, code) == (EXIT_NORMAL, 72)) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let want: &[u8] =
        b"arg 0: std-hello\narg 1: one\narg 2: two words\nenv GREETING=hello there\nenv PATH=/bin:/sbin\nlines 105\n";
    match () {
        _ if ran.out != want => failed(WHAT, b"not what it was to print", &ran),
        _ if !ran.err.is_empty() || !ran.closed => failed(WHAT, b"stderr written, or a stream left open", &ran),
        _ if !ran.ours => failed(WHAT, b"no normal exit with 72, main's return", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}

/// **A panic writes its message, and ends the program crashed**, `CRASH_ABORTED` its code: not a
/// trap, which would leave its thread suspended and the program never ending.
pub(super) fn a_std_panic_ends_its_program_crashed_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"a std program that panics says why, and ends crashed";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let started = ("/bin/std-panic", &["std-panic"][..], &Record::default());
    let Some(ran) = run(root, notify, started, None, |kind, code| (kind, code) == (EXIT_CRASHED, CRASH_ABORTED)) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let said = ran.err.windows(27).any(|w| w == b"std-panic panics on purpose");
    match () {
        _ if ran.out != b"std-panic: about to panic\n" || !said => failed(WHAT, b"not what it was to write", &ran),
        _ if !ran.ours => failed(WHAT, b"no crash with CRASH_ABORTED", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}

/// **A thread run into its stack's guard ends the program crashed**, through the runtime thread: a
/// segment fault its code, as the kernel reports every page fault.
pub(super) fn a_std_stack_overflow_ends_its_program_crashed_test(
    root: Root<'_>,
    notify: Option<&Handle<Notify, Only>>,
) -> bool {
    const WHAT: &[u8] = b"a std program that overflows its stack ends crashed";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let started = ("/bin/std-overflow", &["std-overflow"][..], &Record::default());
    let overflowed = |kind, code| (kind, code) == (EXIT_CRASHED, KIND_SEG_FAULT as i32);
    let Some(ran) = run(root, notify, started, None, overflowed) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    match () {
        _ if ran.out != b"std-overflow: recursing\n" => failed(WHAT, b"not what it was to print", &ran),
        _ if !ran.ours => failed(WHAT, b"no crash on its fault", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}

/// **A `std` program asked to stop stops**, as a native stage does: one parked for ever ends, a normal
/// exit with `0`, once its parent asks.
pub(super) fn a_std_program_asked_to_stop_stops_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"a std program asked to stop stops";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let started = ("/bin/std-stop", &["std-stop"][..], &Record::default());
    let waiting: &[u8] = b"std-stop: waiting\n";
    let Some(ran) = run(root, notify, started, Some(waiting), |kind, code| (kind, code) == (EXIT_NORMAL, 0)) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    match () {
        _ if ran.out != waiting => failed(WHAT, b"it did not say it was waiting", &ran),
        _ if !ran.closed => failed(WHAT, b"it had not ended in 10 s of being asked", &ran),
        _ if ran.exits != [(EXIT_NORMAL, 0)] => failed(WHAT, b"not one normal exit with 0 alone", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}
