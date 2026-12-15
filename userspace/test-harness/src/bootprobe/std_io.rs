//! `std`'s I/O: a program for each area, run as a stage, its every line matched, and its `0` exit
//! required, so an area that answered `Unsupported`, which each program checks for, fails it.

use super::std_programs::{Given, INTERRUPT, Ran, failed, run_given};
use super::*;
use alloc::sync::Arc;
use libkern::abi::{EXIT_CRASHED, EXIT_NORMAL, KIND_ILLEGAL_INSN};
use libos::Notify;
use libstream::wire::{Record, Schema, TypeModifiers, TypeTag, Value};

/// An environment of strings, and a `PATH` that is a list, as the shell gives every stage.
pub(super) fn env_of(vars: &[(&str, &str)], path: &[&str]) -> Record {
    let mut schema = Schema::new();
    let mut values = Vec::new();
    for (name, value) in vars {
        schema = schema.field(name, TypeTag::String, TypeModifiers::NONE);
        values.push(Value::Str((*value).into()));
    }
    let path: Arc<[Value]> = path.iter().map(|p| Value::Str((*p).into())).collect();
    Record {
        schema: schema.field("PATH", TypeTag::List, TypeModifiers::NONE),
        values: [values, alloc::vec![Value::List(path)]].concat(),
    }
}

/// `path` run with `argv`, `env` and `given`, ending normally with `0`; `None` if it did not start.
fn run_to_zero(
    root: Root<'_>,
    notify: &Handle<Notify, Only>,
    started: (&str, &[&str], &Record),
    given: &Given<'_>,
) -> Option<Ran> {
    run_given(root, notify, started, given, None, |kind, code| (kind, code) == (EXIT_NORMAL, 0))
}

/// What `ran` should have printed and how it should have ended, judged.
fn judged(what: &[u8], ran: &Ran, want: &[u8]) -> bool {
    match () {
        _ if ran.out != want => failed(what, b"not what it was to print", ran),
        _ if !ran.err.is_empty() => failed(what, b"it wrote to stderr", ran),
        _ if !ran.ours => failed(what, b"no normal exit with 0", ran),
        _ => words::verdict_line(what, None),
    }
}

/// **`std::fs` makes, reads, writes, seeks, cuts, grows, renames, copies, lists, states and
/// removes** files and directories under the working directory, and leaves nothing behind.
pub(super) fn std_files_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's files: written, read, sought, cut, renamed, listed and removed";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let env = env_of(&[("PWD", "/system")], &["/bin"]);
    let Some(ran) = run_to_zero(root, notify, ("/bin/std-files", &["std-files"], &env), &Given::default()) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let want: &[u8] = b"made std-files, and moved into it\n\
        written and read: 12 bytes\n\
        sought and written over: hello, FILE\n\
        appended, cut to 5 and grown to 4100\n\
        300000 bytes written, read back and stated\n\
        a write past the end, at 70000, grew the file to 170000\n\
        create_new refused a taken name, and made a fresh one\n\
        renamed, and copied 300000 bytes\n\
        listed big.bin 300000\n\
        listed copy.bin 300000\n\
        listed fresh.txt 0\n\
        listed renamed.txt 4100\n\
        listed sparse.bin 170000\n\
        listed sub/\n\
        stated a directory, and a file made within the hour\n\
        canonical: /system/std-files/copy.bin\n\
        removed a file, a directory, and the whole tree\n";
    if ran.ours && ran.out == want && libfs::is_directory(root, "/system/std-files") {
        return failed(WHAT, b"its directory was left behind", &ran);
    }
    judged(WHAT, &ran, want)
}

/// **stdin reads what it is fed**, a line split across messages and a last one with no newline, and
/// **a terminal's lines when it is fed nothing**, until `Ctrl-D`; each stream says whether it is a
/// terminal as its setup message does.
pub(super) fn std_stdin_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's stdin reads a fed stream and a terminal, and says which";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let started = ("/bin/std-stdin", &["std-stdin"][..], &Record::default());
    let fed: &[&[u8]] = &[b"first line\nsec", b"", b"ond\n", b"no newline at the end"];
    let want: &[u8] = b"read 10 bytes: first line\nread 6 bytes: second\nread 21 bytes: no newline at the end\n\
        stdin is a terminal: false\nstdout is a terminal: false\n";
    for (closes, what) in
        [(false, &b"std's stdin, fed to its last message"[..]), (true, b"std's stdin, fed and closed")]
    {
        let given = Given { stdin: Some(fed), stdin_closes: closes, ..Given::default() };
        let Some(ran) = run_to_zero(root, notify, started, &given) else {
            return words::verdict_line(what, Some(b"not started"));
        };
        if !judged(what, &ran, want) {
            return false;
        }
    }
    let typed: &[&[u8]] = &[b"typed at a terminal", INTERRUPT, b"and a second line"];
    let asked: &[u8] = b"asked while stdin was read: true\n";
    // Each answer after the last one's again, which a read must not take for its own.
    let given = Given { terminal: Some(typed), shown: true, hold: Some(asked), stale: true, ..Given::default() };
    let at_terminal = ("/bin/std-stdin", &["std-stdin", "--ask-while-reading"][..], &Record::default());
    let Some(ran) = run_to_zero(root, notify, at_terminal, &given) else {
        return words::verdict_line(WHAT, Some(b"not started, at a terminal"));
    };
    if ran.reads != 4 {
        return failed(WHAT, b"not a read for each line, one cut short by Ctrl-C and one for Ctrl-D", &ran);
    }
    let want: &[u8] = b"asked while stdin was read: true\n\
        read 19 bytes: typed at a terminal\nread 17 bytes: and a second line\n\
        stdin is a terminal: true\nstdout is a terminal: true\n";
    judged(WHAT, &ran, want)
}

/// **`std::env` reads the arguments and environment sent, and the working directory is `PWD`**:
/// moved through, refused a name that is not there and one that is a file, and set and removed.
pub(super) fn std_env_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's environment and working directory";
    const FILE: &str = "/system/std-env-file";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    if libfs::write(root, FILE, b"a file\n").is_err() {
        return words::verdict_line(WHAT, Some(b"its file was not written"));
    }
    let env = env_of(&[("GREETING", "hello there"), ("HOME", "/home/tester"), ("PWD", "/system")], &["/bin", "/sbin"]);
    let started = ("/bin/std-env", &["std-env", "std-env-file"][..], &env);
    let ran = run_to_zero(root, notify, started, &Given::default());
    let removed = libfs::remove_entry(root, FILE).is_ok();
    let Some(ran) = ran else { return words::verdict_line(WHAT, Some(b"not started")) };
    let want: &[u8] = b"args: std-env | std-env-file\n\
        var GREETING=hello there\nvar HOME=/home/tester\nvar PATH=/bin:/sbin\nvar PWD=/system\n\
        PATH splits into /bin, /sbin\n\
        current dir: /system\n\
        moved up to /\n\
        moved down to /system, and refused nowhere and a file\n\
        set ADDED=yes, removed GREETING: true\n\
        home /home/tester, temp /tmp\n";
    if !removed {
        return failed(WHAT, b"its file was not removed after", &ran);
    }
    judged(WHAT, &ran, want)
}

/// **`Instant` moves forward through a sleep, and `SystemTime` is the wall clock's**: within 5 s of
/// what this process reads from it.
pub(super) fn std_clock_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's clocks: an instant moves forward, the wall clock is the kernel's";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let started = ("/bin/std-clock", &["std-clock"][..], &Record::default());
    let Some(ran) = run_to_zero(root, notify, started, &Given::default()) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let Ok(wall) = time::wall() else { return words::verdict_line(WHAT, Some(b"no wall clock here")) };
    let said = (wall / 1_000_000_000).abs_diff(seconds(&ran.out).unwrap_or(0));
    let mut want = b"an instant moved forward through a 30 ms sleep\nwall clock: ".to_vec();
    want.extend_from_slice(alloc::format!("{} s since the epoch\n", seconds(&ran.out).unwrap_or(0)).as_bytes());
    if said > 5 {
        return failed(WHAT, b"its wall clock is more than 5 s from the kernel's", &ran);
    }
    judged(WHAT, &ran, &want)
}

/// **A `std` program past the limits a spawn and a heap had**: `std-big`'s 6 MiB table in its
/// image and 32 MiB `.bss`, a 40 MiB vector grown in place, and a 64 MiB zeroed one. Its memory is
/// judged here: little resident at its start, as a `.bss` made at load would not be; its drop
/// giving the vector's pages back; and the zeroed vector holding only the pages read of it.
pub(super) fn std_big_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std-big: an image past 4 MiB, segments past 16 MiB, a lazy heap past 16 MiB";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let started = ("/bin/std-big", &["std-big"][..], &Record::default());
    let Some(ran) = run_to_zero(root, notify, started, &Given::default()) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    if !ran.ours {
        return failed(WHAT, b"no normal exit with 0", &ran);
    }
    let Some((start, fell, cost)) = big_memory(&ran.out) else {
        return failed(WHAT, b"no line of its memory", &ran);
    };
    let mut want = b"a 6 MiB table in its image, every word where it belongs\n\
        a 32 MiB .bss, zero where read and kept where written\n\
        a 40 MiB vector, filled, read back, and grown by half in place\n\
        a 64 MiB zeroed vector, zero where read\n"
        .to_vec();
    let memory = alloc::format!(
        "resident {start} MiB at start; fell {fell} MiB on the drop; the zeroed vector cost {cost} KiB\n"
    );
    want.extend_from_slice(memory.as_bytes());
    match () {
        _ if start >= 16 => failed(WHAT, b"16 MiB or more resident at its start: its .bss made at load", &ran),
        _ if fell < 36 => failed(WHAT, b"its 40 MiB vector's drop gave back under 36 MiB", &ran),
        _ if cost > 1024 => failed(WHAT, b"its zeroed vector held over 1 MiB, three pages read of it", &ran),
        _ => judged(WHAT, &ran, &want),
    }
}

/// `std-big`'s last line: MiB resident at its start, MiB given back on the drop, KiB the zeroed
/// vector held.
fn big_memory(out: &[u8]) -> Option<(u64, u64, u64)> {
    let text = core::str::from_utf8(out).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("resident "))?;
    let (start, rest) = line.split_once(" MiB at start; fell ")?;
    let (fell, rest) = rest.split_once(" MiB on the drop; the zeroed vector cost ")?;
    let cost = rest.strip_suffix(" KiB")?;
    Some((start.parse().ok()?, fell.parse().ok()?, cost.parse().ok()?))
}

fn seconds(out: &[u8]) -> Option<u64> {
    let text = core::str::from_utf8(out).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("wall clock: "))?;
    line.strip_suffix(" s since the epoch")?.parse().ok()
}

/// **Random bytes come from the kernel's generator**: two runs' hashes, and `getrandom`'s buffers,
/// differ, none all zeros; with no generator, `getrandom` refuses.
pub(super) fn std_random_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's hash keys and getrandom's bytes are random, from /dev/entropy";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let started = ("/bin/std-random", &["std-random"][..], &Record::default());
    let (Some(one), Some(two)) =
        (run_to_zero(root, notify, started, &Given::default()), run_to_zero(root, notify, started, &Given::default()))
    else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let quiet = |ran: &Ran| ran.ours && ran.err.is_empty();
    let zeros = [b'0'; 64];
    let random = match (said_random(&one), said_random(&two)) {
        _ if !quiet(&one) || !quiet(&two) => failed(WHAT, b"a run wrote to stderr, or did not end 0", &two),
        (Some(a), Some(b)) if a.hash == b.hash => failed(WHAT, b"two runs hashed alike", &two),
        (Some(a), Some(b)) if [a.one, a.two, b.one, b.two].contains(&&zeros[..]) => {
            failed(WHAT, b"getrandom filled a buffer with zeros", &two)
        }
        (Some(a), Some(b)) if a.one == a.two || b.one == b.two => {
            failed(WHAT, b"getrandom filled two buffers alike", &two)
        }
        (Some(a), Some(b)) if [a.one, a.two].iter().any(|x| [b.one, b.two].contains(x)) => {
            failed(WHAT, b"getrandom filled a buffer alike in two runs", &two)
        }
        (Some(_), Some(_)) => words::verdict_line(WHAT, None),
        _ => failed(WHAT, b"not a map, a hash and two buffers", &one),
    };
    random & std_random_no_generator(root, notify)
}

struct Said<'a> {
    hash: &'a [u8],
    one: &'a [u8],
    two: &'a [u8],
}

fn said_random(ran: &Ran) -> Option<Said<'_>> {
    let text = core::str::from_utf8(&ran.out).ok()?;
    let mut lines = text.lines();
    (lines.next()? == "a map of 1000 keys").then_some(())?;
    let hash = lines.next()?.strip_prefix("hash ")?;
    let (one, two) = lines.next()?.strip_prefix("bytes ")?.split_once(' ')?;
    let whole = lines.next().is_none() && hash.len() == 16 && one.len() == 64 && two.len() == 64;
    whole.then_some(Said { hash: hash.as_bytes(), one: one.as_bytes(), two: two.as_bytes() })
}

fn std_random_no_generator(root: Root<'_>, notify: &Handle<Notify, Only>) -> bool {
    const WHAT: &[u8] = b"getrandom with no generator in the namespace: refused, NotFound";
    let given = Given { bare_root: true, ..Given::default() };
    let started = ("/bin/std-random", &["std-random", "no-generator"][..], &Record::default());
    let Some(ran) = run_to_zero(root, notify, started, &given) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    judged(WHAT, &ran, b"no generator: getrandom refused, Some(NotFound)\n")
}

/// **`std::process` starts children as the shell starts stages**: by name through `PATH` and by
/// path, fed, read and waited on, two at once from two threads each getting its own end, one that
/// crashed and one asked to stop, each with its own pid.
pub(super) fn std_process_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's processes: started, fed, read and waited on, two at once";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let env = env_of(&[("PWD", "/system"), ("REMOVED", "yes")], &["/bin"]);
    let Some(ran) = run_to_zero(root, notify, ("/bin/std-process", &["std-process"], &env), &Given::default()) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let want: &[u8] = b"by name, its output read: exit status: 7\n\
        fed 12 bytes, read them back, and its stderr\n\
        GREETING=from the parent\nREMOVED unset\ncwd /\nPATH=/bin\n\
        env cleared, by name: GREETING=\nREMOVED unset\ncwd /system\nPATH=\n\
        PWD removed: cwd /system\n\
        too large a setup: Err(ArgumentListTooLong)\n\
        child exits 0\ninherited stdout, then exit status: 0\n\
        two children at once, from two threads: Some(3) and Some(4)\n\
        one that panicked: crashed: 0x1ff\n\
        one asked to stop: exit status: 0\n\
        its pid is the one it reads, and not ours: true\n\
        through a pipe of ours: child exits 5 exit status: 5\n\
        no such program: not found\n";
    judged(WHAT, &ran, want)
}

/// **`std::net` through `netstack`**: a name the test image's `network.toml` resolves, the host's
/// echo server, a refused port, loopback, two threads on one stream, a clone, UDP, and what is not
/// supported (`ports/std-net`).
pub(super) fn std_net_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] =
        b"std's sockets: looked up, connected, listened on, shared by threads, datagrams, a hundred at once";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let env = env_of(&[("PWD", "/system")], &["/bin"]);
    let Some(ran) = run_to_zero(root, notify, ("/bin/std-net", &["std-net"], &env), &Given::default()) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let want: &[u8] = b"gate.nitrox.test is 10.0.2.99, and none.nitrox.test is not found\n\
        the echo server: a line there and back, a read timed out and one that would block, and its end after ours\n\
        a port nothing listens on: connection refused\n\
        over loopback: a listener at a port it was given, a line each way, and each end's addresses\n\
        two threads on one stream: a read waiting with no timeout, and a write the peer waits for\n\
        a stream's clone reads what its peer writes\n\
        UDP over loopback: sent, peeked, received from its sender, and a connected socket's stray dropped\n\
        over loopback: a listener at a port it was given, a line each way, and each end's addresses\n\
        nodelay set and read back; IPv6 unsupported\n\
        writes cut short: nonblocking and timed out, each sent only what it said it took\n\
        datagrams that cannot leave: refused nonblocking, and timed out\n\
        a second acceptor's turn, localhost, peek, a read shutdown, connect_timeout, an address in use, and UDP's timeouts\n\
        256 KiB over loopback, whole\n\
        a hundred connections to the echo server at once, each its own bytes back\n";
    judged(WHAT, &ran, want) & std_net_no_stack(root, notify)
}

/// **`std::net` in a namespace with no stack** says there is none, and asks for no grant.
fn std_net_no_stack(root: Root<'_>, notify: &Handle<Notify, Only>) -> bool {
    const WHAT: &[u8] = b"std's sockets with no stack in the namespace: each says so";
    let env = env_of(&[("PWD", "/")], &[]);
    let given = Given { bare_root: true, ..Given::default() };
    let Some(ran) = run_to_zero(root, notify, ("/bin/std-net", &["std-net", "no-stack"], &env), &given) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    judged(WHAT, &ran, b"no stack in the namespace: a listener, a datagram socket and a dial each say so\n")
}

/// `std-process` run as `mode`, as a stage handed `given`, in `/system`.
fn process_run(
    root: Root<'_>,
    notify: &Handle<Notify, Only>,
    mode: &str,
    given: &Given<'_>,
    stop_after: Option<&[u8]>,
    ours: impl Fn(u32, i32) -> bool,
) -> Option<Ran> {
    let env = env_of(&[("PWD", "/system")], &["/bin"]);
    run_given(root, notify, ("/bin/std-process", &["std-process", mode], &env), given, stop_after, ours)
}

/// **A child that reads its parent's terminal gets a terminal of its own**, as a stage does; one
/// the terminal refuses runs without, as a stage does.
pub(super) fn std_child_terminal_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's children: a terminal of their own, or none when it is refused";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let typed: &[&[u8]] = &[b"typed for the child"];
    let given = Given { terminal: Some(typed), siblings: 1, ..Given::default() };
    let zero = |kind, code| (kind, code) == (EXIT_NORMAL, 0);
    let Some(ran) = process_run(root, notify, "terminal", &given, None, zero) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    judged(WHAT, &ran, b"a terminal of its own: line: typed for the child\none refused: no line\n")
}

/// **A program asked to stop asks its children to stop**, so one holding its stdout lets it close.
pub(super) fn std_children_stop_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's children: asked to stop with their parent";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let waiting: &[u8] = b"std-stop: waiting\n";
    let zero = |kind, code| (kind, code) == (EXIT_NORMAL, 0);
    match process_run(root, notify, "stop", &Given::default(), Some(waiting), zero) {
        None => words::verdict_line(WHAT, Some(b"not started")),
        Some(ran) if !ran.closed => failed(WHAT, b"its stdout stayed open", &ran),
        Some(ran) => judged(WHAT, &ran, b"waiting on a child that waits\nstd-stop: waiting\n"),
    }
}

/// **A child's end never waits on the allocator**: one comes while another thread holds it, and
/// then faults, and the program must end crashed by that fault rather than never.
pub(super) fn std_children_fault_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's children: an end read while the allocator is held";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let faulted = |kind, code| (kind, code) == (EXIT_CRASHED, KIND_ILLEGAL_INSN as i32);
    match process_run(root, notify, "wedge", &Given::default(), None, faulted) {
        None => words::verdict_line(WHAT, Some(b"not started")),
        Some(ran) if !ran.ours => failed(WHAT, b"no crash by its fault", &ran),
        Some(_) => words::verdict_line(WHAT, None),
    }
}

/// **A stream a program could not keep a second handle to is refused to a child**, not handed none.
pub(super) fn std_children_bare_stream_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"std's children: a stream it could not keep, refused";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let given = Given { bare_stderr: true, ..Given::default() };
    let zero = |kind, code| (kind, code) == (EXIT_NORMAL, 0);
    let Some(ran) = process_run(root, notify, "bare", &given, None, zero) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    judged(WHAT, &ran, b"inheriting a stream it could not keep: Err(PermissionDenied)\n")
}
