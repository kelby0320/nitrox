//! The programs that use `std`: each started as a stage, its stdout and stderr read raw as it writes
//! them, and its end as its parent reads it.

use super::*;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use libkern::KError;
use libkern::abi::{CRASH_ABORTED, EXIT_CRASHED, EXIT_NORMAL, KIND_SEG_FAULT};
use libos::{Carried, Namespace, Notice, Notify, NsMutable, Spawn};
use librsproto::error::error_body;
use librsproto::{
    OP_TTY_INTERRUPT, OP_TTY_OPEN_SIBLING, OP_TTY_READ, OP_TTY_READ_LINE, OP_TTY_SET_MODE, OP_TTY_WRITE, RS_FLAG_ERROR,
    RS_FLAG_REPLY,
};
use libstream::channel::{IpcPort, MsgPort};
use libstream::setup::{StageStreams, bootstrap_arg0, open_pipe, send_stage_setup};
use libstream::wire::{Record, Schema, TypeModifiers, TypeTag, Value};

/// What a program wrote; whether its streams closed, as they do when it ends; the `(kind, code)` of
/// the last `ChildExited`, and whether one was the run's own; and the reads its terminal answered.
pub(super) struct Ran {
    pub(super) out: Vec<u8>,
    pub(super) err: Vec<u8>,
    pub(super) closed: bool,
    end: Option<(u32, i32)>,
    pub(super) ours: bool,
    exits: Vec<(u32, i32)>,
    pub(super) reads: usize,
    /// What it wrote on its terminal.
    pub(super) screen: Vec<u8>,
}

/// A line the played terminal answers as `Ctrl-C` cuts a read short: an `Interrupt`, then the read
/// answered empty.
pub(super) const INTERRUPT: &[u8] = b"\x03";

/// What a stage is handed beside its stdout and stderr.
#[derive(Default)]
pub(super) struct Given<'a> {
    /// Messages fed on its stdin; none hands it no stdin.
    pub(super) stdin: Option<&'a [&'a [u8]]>,
    /// Its stdin ends by closing; otherwise its last message is marked the last, and it stays open.
    pub(super) stdin_closes: bool,
    /// The lines a terminal boot-probe plays answers its reads with, then `Ctrl-D`; [`INTERRUPT`]
    /// answers one as `Ctrl-C` does.
    pub(super) terminal: Option<&'a [&'a [u8]]>,
    /// The terminal answers no read until stdout holds this.
    pub(super) hold: Option<&'a [u8]>,
    /// Its stdout is shown on that terminal.
    pub(super) shown: bool,
    /// How many terminals of their own the terminal gives on asking, each reading the same lines;
    /// it refuses any more `WouldBlock`, as a full tty server does.
    pub(super) siblings: usize,
    /// Each read's answer is sent after the last one's again, as a reply left unread would be.
    pub(super) stale: bool,
    /// Its stderr is handed without `DUPLICATE`.
    pub(super) bare_stderr: bool,
    /// Its root is a namespace of its own, empty.
    pub(super) bare_root: bool,
    /// Its root is this namespace, made for it.
    pub(super) namespace: Option<&'a Handle<Namespace, NsMutable>>,
    /// What the terminal answers its raw reads with, a read each, then `Ctrl-D`.
    pub(super) keys: Option<&'a [&'a [u8]]>,
    /// Each sends an `Interrupt` before the reply to the write that puts it on the screen.
    pub(super) interrupt_at: &'a [&'a [u8]],
    /// How busy the machine is while the screen holds the one and not the other.
    pub(super) sampled: Option<&'a Sampled<'a>>,
    /// Each whole line of its stdout is printed as it comes, for a gate that answers it.
    pub(super) relay: bool,
    /// How long it may run, in milliseconds, past the ten seconds a stage is given.
    pub(super) within_ms: Option<u64>,
}

/// How often another CPU than the sampler's was busy, of how many looks, between two screens.
pub(super) struct Sampled<'a> {
    pub(super) from: &'a [u8],
    pub(super) to: &'a [u8],
    pub(super) busy: Cell<(u32, u32)>,
}

/// The terminal boot-probe plays: the lines it answers, the siblings it gave, the last answer.
struct Played<'a> {
    given: &'a Given<'a>,
    reads: usize,
    siblings: Vec<Handle<Channel, Only>>,
    granted: usize,
    last: Option<Vec<u8>>,
    typed: usize,
    screen: Vec<u8>,
    interrupted: usize,
}

fn run(
    root: Root<'_>,
    notify: &Handle<Notify, Only>,
    started: (&str, &[&str], &Record),
    stop_after: Option<&[u8]>,
    ours: impl Fn(u32, i32) -> bool,
) -> Option<Ran> {
    run_given(root, notify, started, &Given::default(), stop_after, ours)
}

/// Run `path` as a stage handed `given`, reading stdout and stderr until both close, asking it to
/// stop once stdout ends with `stop_after`; its end is a `ChildExited` that `ours` takes. `None` if
/// it did not start.
pub(super) fn run_given(
    root: Root<'_>,
    notify: &Handle<Notify, Only>,
    (path, argv, env): (&str, &[&str], &Record),
    given: &Given<'_>,
    stop_after: Option<&[u8]>,
    ours: impl Fn(u32, i32) -> bool,
) -> Option<Ran> {
    while matches!(notify.recv(), Ok(Some(_))) {}
    let ((setup, theirs), (out, out_end), (err, err_end)) =
        (open_pipe(4).ok()?, open_pipe(8).ok()?, open_pipe(8).ok()?);
    let (fed, stdin) = match given.stdin {
        Some(messages) => {
            let (fed, end) = open_pipe(messages.len().max(1) as u32).ok()?;
            let mut fed = IpcPort::owning(fed);
            let last = |i: usize| i + 1 == messages.len() && !given.stdin_closes;
            messages.iter().enumerate().try_for_each(|(i, m)| fed.send(m, last(i))).ok()?;
            ((!given.stdin_closes).then_some(fed), Some(end))
        }
        None => (None, None),
    };
    let (tty, tty_end) = match given.terminal {
        Some(_) => open_pipe(4).ok().map(|(ours, end)| (Some(ours), Some(end)))?,
        None => (None, None),
    };
    let empty = if given.bare_root { Some(Handle::<Namespace, NsMutable>::create().ok()?) } else { None };
    let mut spawn = block_on(Spawn::path(root, path)).ok()?;
    if let Some(ns) = given.namespace.or(empty.as_ref()) {
        spawn.namespace(ns);
    }
    spawn.arg0(bootstrap_arg0(true));
    spawn.grant(theirs, exits::ALL).ok()?;
    let child = spawn.spawn().ok()?;
    let err_end = if given.bare_stderr { err_end.without_duplicate().ok()? } else { err_end };
    let streams = StageStreams { stdin, stdout: Some(out_end), stderr: Some(err_end), shown: given.shown };
    send_stage_setup(&setup, streams, tty_end, argv, env, Deadline::NEVER).ok()?;
    let mut played = Played {
        given,
        reads: 0,
        siblings: Vec::new(),
        granted: 0,
        last: None,
        typed: 0,
        screen: Vec::new(),
        interrupted: 0,
    };
    let (mut written, mut open, mut asked) = ([Vec::new(), Vec::new()], [true, true], stop_after.is_none());
    let (deadline, mut msg) = (clock_ns() + given.within_ms.unwrap_or(10_000) * MS, Msg::new());
    let mut relayed = 0;
    while open.iter().any(|&o| o) && clock_ns() < deadline {
        let held = given.hold.is_some_and(|h| !written[0].windows(h.len()).any(|w| w == h));
        if let (Some(tty), false) = (&tty, held) {
            played.answer(tty);
        }
        for (i, ch) in [&out, &err].into_iter().enumerate() {
            while open[i] {
                match ch.recv(&mut msg) {
                    Ok(_) => {
                        written[i].extend_from_slice(msg.payload());
                        while let Some(end) =
                            written[0][relayed..].iter().position(|b| *b == b'\n').filter(|_| given.relay && i == 0)
                        {
                            Line::new().s(b"boot-probe: ").s(&written[0][relayed..relayed + end]).end();
                            relayed += end + 1;
                        }
                    }
                    Err(e) => {
                        open[i] = e.code() != KError::PeerClosed;
                        break;
                    }
                }
            }
        }
        if let Some(sampled) = given.sampled
            && played.shows(sampled.from)
            && !played.shows(sampled.to)
        {
            let (busy, looks) = sampled.busy.get();
            sampled.busy.set((busy + u32::from(others_busy(root).unwrap_or(true)), looks + 1));
        }
        if !asked && stop_after.is_some_and(|said| written[0].ends_with(said)) {
            asked = child.terminate().is_ok();
        }
        let mut set = WaitSet::<3>::new();
        let waited = [(open[0], Some(&out)), (open[1], Some(&err)), (true, tty.as_ref())];
        let _ = waited.into_iter().filter_map(|(o, ch)| ch.filter(|_| o)).try_for_each(|ch| set.add(ch).map(|_| ()));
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
    drop(fed);
    let (reads, screen) = (played.reads, played.screen);
    Some(Ran { out, err, closed: !open.iter().any(|&o| o), end, ours: found.get(), exits, reads, screen })
}

impl Played<'_> {
    fn shows(&self, what: &[u8]) -> bool {
        self.screen.windows(what.len()).any(|w| w == what)
    }

    /// Answer each request queued on `tty` and on each sibling it gave, as a terminal would.
    fn answer(&mut self, tty: &Handle<Channel, Only>) {
        self.answer_on(tty);
        let mut siblings = core::mem::take(&mut self.siblings);
        for sibling in &siblings {
            self.answer_on(sibling);
        }
        siblings.append(&mut self.siblings);
        self.siblings = siblings;
    }

    /// A read gets the next line, and once they are all read `PeerClosed`, as `Ctrl-D` on an empty
    /// line is; [`INTERRUPT`] an `Interrupt` and the read answered empty. A request for a sibling
    /// is granted while [`Given::siblings`] allows. Anything else is refused `Unsupported`.
    fn answer_on(&mut self, tty: &Handle<Channel, Only>) {
        let (mut msg, mut reply) = (Msg::new(), Msg::new());
        while tty.recv(&mut msg).is_ok() {
            let Ok(asked) = librsproto::decode(msg.payload()) else { continue };
            let (mut out, mut body, mut carried) = ([0u8; 512], [0u8; 64], Carried::new());
            let reading = asked.op == OP_TTY_READ_LINE;
            let line = self.given.terminal.and_then(|lines| lines.get(self.reads)).filter(|_| reading);
            if line == Some(&INTERRUPT) {
                let n = librsproto::encode(&mut out, OP_TTY_INTERRUPT, 0, RS_FLAG_REPLY, &[], 0).unwrap_or(0);
                if reply.set(&out[..n]).is_ok() {
                    let _ = tty.send(&reply, &mut Carried::new());
                }
            }
            let line = line.map(|l| if *l == INTERRUPT { &[][..] } else { l });
            // A raw read gets the next keys, then `Ctrl-D`; a write is kept as the screen.
            let keys = self.given.keys.filter(|_| asked.op == OP_TTY_READ).map(|keys| {
                self.typed += 1;
                keys.get(self.typed - 1).copied().unwrap_or(b"\x04")
            });
            if asked.op == OP_TTY_WRITE {
                self.screen.extend_from_slice(asked.body);
                let due = self.given.interrupt_at.get(self.interrupted).filter(|at| self.shows(at));
                if due.is_some() {
                    self.interrupted += 1;
                    let n = librsproto::encode(&mut out, OP_TTY_INTERRUPT, 0, RS_FLAG_REPLY, &[], 0).unwrap_or(0);
                    if reply.set(&out[..n]).is_ok() {
                        let _ = tty.send(&reply, &mut Carried::new());
                    }
                }
            }
            let done = matches!(asked.op, OP_TTY_WRITE | OP_TTY_SET_MODE).then_some(&[][..]);
            let line = line.or(keys).or(done);
            let sibling = (asked.op == OP_TTY_OPEN_SIBLING && self.granted < self.given.siblings)
                .then(|| open_pipe(4).ok())
                .flatten();
            self.granted += usize::from(sibling.is_some());
            let len = match (line, sibling) {
                (Some(line), _) => librsproto::encode(&mut out, asked.op, asked.request_id, RS_FLAG_REPLY, line, 0),
                (_, Some((ours, theirs))) => {
                    self.siblings.push(ours);
                    let _ = carried.push(theirs);
                    librsproto::encode(&mut out, asked.op, asked.request_id, RS_FLAG_REPLY, &[], 0)
                }
                _ => {
                    let why = match asked.op {
                        OP_TTY_READ_LINE => KError::PeerClosed,
                        OP_TTY_OPEN_SIBLING => KError::WouldBlock,
                        _ => KError::Unsupported,
                    };
                    let n = error_body(&mut body, why as i32, 0, b"").unwrap_or(0);
                    librsproto::encode(
                        &mut out,
                        asked.op,
                        asked.request_id,
                        RS_FLAG_REPLY | RS_FLAG_ERROR,
                        &body[..n],
                        0,
                    )
                }
            };
            self.reads += usize::from(reading);
            let Some(len) = len else { continue };
            if let (true, true, Some(last)) = (reading, self.given.stale, &self.last)
                && reply.set(last).is_ok()
            {
                let _ = tty.send(&reply, &mut Carried::new());
            }
            if reply.set(&out[..len]).is_ok() {
                let _ = tty.send(&reply, &mut carried);
            }
            if reading {
                self.last = Some(out[..len].to_vec());
            }
        }
    }
}

/// Whether a CPU other than the caller's is running something or has something ready, as
/// `/proc/sched/stats` says: the caller's own CPU is running it. `None` if it could not be read.
fn others_busy(root: Root<'_>) -> Option<bool> {
    let stats = lookup::<File, MapRead, _>(root, "/proc/sched/stats", Rights::MAP_READ).ok()?;
    let mut text = [0u8; 4096];
    stats.map(4096).ok()?.read_into(0, &mut text).ok()?;
    let field = |line: &[u8], name: &[u8]| {
        let at = line.windows(name.len()).position(|w| w == name)? + name.len();
        Some(line[at..].iter().take_while(|b| b.is_ascii_digit()).fold(0u64, |n, b| n * 10 + u64::from(b - b'0')))
    };
    let cpus = text.split(|&b| b == b'\n').filter(|l| l.starts_with(b"cpu="));
    let (running, ready) = cpus.fold((0, 0), |(running, ready), l| {
        (running + u64::from(field(l, b" idle=") == Some(0)), ready + field(l, b" ready=").unwrap_or(0))
    });
    Some(running > 1 || ready > 0)
}

/// A failure, with what the program wrote and how it ended.
pub(super) fn failed(what: &[u8], why: &[u8], ran: &Ran) -> bool {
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
        .end();
    // In parts, on lines of their own, as a line holds only so much: a panic says why on stderr.
    for part in ran.out.chunks(96) {
        Line::new().s(b"boot-probe: ").s(what).s(b" stdout: ").s(part).end();
    }
    Line::new().s(b"boot-probe: ").s(what).s(b" stderr: ").s(&ran.err).end();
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

/// The waits on a word that blocked, and the waiters a wake ended, in the whole system so far.
fn word_counts(root: Root<'_>) -> Option<(u64, u64)> {
    Some((words::sched_count(root, b"word_waits=")?, words::sched_count(root, b"word_wakes=")?))
}

/// **`std`'s threads and locks run**, on threads of their own: every check of `std-threads` passes, it
/// ends `0`, and the kernel counts its threads' waits on a word that blocked, and the waiters wakes
/// ended, each past a floor, so locks that spun, or wakes that woke no one, fail.
pub(super) fn std_threads_and_locks_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's threads and locks run, waiting in the kernel";
    // Half the ping-pong's 2000 rounds, each of which leaves one side blocked till the other wakes it.
    const FLOOR: u64 = 1000;
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let (Some(before), Ok(cpus)) = (word_counts(root), libos::system::cpus(root)) else {
        return words::verdict_line(WHAT, Some(b"no word counts, or no /proc/cpus"));
    };
    let started = ("/bin/std-threads", &["std-threads"][..], &Record::default());
    let Some(ran) = run(root, notify, started, None, |kind, code| (kind, code) == (EXIT_NORMAL, 0)) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let after = word_counts(root).unwrap_or(before);
    let (waits, wakes) = (after.0 - before.0, after.1 - before.1);
    Line::new().s(b"boot-probe: std-threads waited ").u(waits).s(b" times, woken ").u(wakes).end();
    let mut want: Vec<u8> = b"mutex: 4 named threads added 80000\n\
        condvar: 2000 rounds there and back\n\
        rwlock: 3 readers saw 500 writes whole\n\
        once: ran once for 8 threads\n\
        condvar: a 30 ms wait timed out no sooner; a 20 ms sleep slept as long; a yield returned\n\
        stacks: 8 threads at once on 192 MiB each, 4 MiB deep; one asked for none, 32 KiB\n\
        detached: one while it ran, one after\n\
        thread-locals: 26 dropped at their threads' ends\n\
        cpus "
        .to_vec();
    want.extend_from_slice(alloc::format!("{cpus}\n").as_bytes());
    match () {
        _ if ran.out != want => failed(WHAT, b"not what it was to print", &ran),
        _ if !ran.ours => failed(WHAT, b"no normal exit with 0", &ran),
        _ if waits < FLOOR || wakes < FLOOR => failed(WHAT, b"too few waits or wakes in the kernel", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}
