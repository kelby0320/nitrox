//! `nxsh` — the Nitrox shell, host side: the [`Host`] implementation behind the library. It
//! resolves a program image, creates pipes, spawns a process per stage, reaps exits, and reads the
//! last stage's stream.
//!
//! ```text
//! nxsh script.nx      # run a script
//! nxsh -c 'SOURCE'    # run one line
//! ```
//!
//! The pipes between stages are bounded IPC channels and the stages run concurrently (§1). Stages
//! are spawned before any is reaped: reaping one at a time would deadlock once a stage produced
//! more than one channel's worth. Only the last stage's output is read into memory, to become a
//! `Value`.
//!
//! Exit codes are distinct on purpose: a harness must tell a malformed script from one that ran and
//! reported failure.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use libkern::Rights;
use libkern::abi::{IPC_PAYLOAD_SIZE, NS_ENTRY_PATH_MAX};
use libos::boot::Start;
use libos::log::{self, Line};
use libos::{Channel, Deadline, File, Handle, MapRead, Msg, Namespace, NsReadOnly, Only, WaitSet, block_on};
use libstream::channel::{Feed, IpcPort, MsgPort};
use libstream::setup::{StageStreams, receive_setup, setup_is_pending};
use notices::Notices;
use nxsh::adapt::place;
use nxsh::host::{Host, PipelineRun, StageSpec, StageStatus, Unasked};
use nxsh::notes::Kind;
use nxsh::pipeline::{Pipeline, Stage};
use nxsh::{Interp, RunMode};
use tty::Tty;
use watch::{Running, Watch, terminate_all};

#[global_allocator]
static ALLOC: libheap::Heap = libheap::Heap;

/// The commit this shell was built from (`xtask` sets it), named in the banner; else `unknown`.
const BUILD_COMMIT: &str = match option_env!("NITROX_COMMIT") {
    Some(c) => c,
    None => "unknown",
};

const EXIT_OK: i64 = 0;
const EXIT_SCRIPT_FAILED: i64 = 1;
const EXIT_PARSE_ERROR: i64 = 2;
const EXIT_USAGE: i64 = 64;

/// Where an unqualified program name is looked up: a short fixed list, not an ambient search path.
/// A session sees the programs its namespace was built with; `/initramfs/sbin` is absent because no
/// session namespace binds `/initramfs`.
const PROGRAM_DIRS: &[&str] = &["/bin/"];

/// What `--help` prints.
const HELP: &str = "usage: nxsh [SCRIPT [ARG...] | -c SOURCE [ARG...]]\n\
    \n\
    The shell. With nothing, a prompt; with SCRIPT, its lines; with -c, SOURCE;\n\
    each with the ARGs after it as $args. `man shell` is a tour of it.\n\
    \n\
    \x20 -c SOURCE    run SOURCE, a line or several\n\
    \x20 -h, --help   show this help and exit\n";

/// Cap on a captured stage output, so a spawned program cannot run the shell out of memory.
const MAX_CAPTURE: usize = 1 << 20;

mod notices;
mod plain;
mod stage;
mod stages;
mod tty;
mod watch;

struct NitroxHost {
    namespace: Handle<Namespace, NsReadOnly>,
    notices: Rc<Notices>,
    /// The terminal: the prompt's, or the one a script was handed. `None` when there is none.
    tty: Option<Rc<Tty>>,
    /// Whether the terminal's echo is off for good, as the prompt's editor writes what is typed.
    echo_off: bool,
}

impl NitroxHost {
    /// Say `text` where the person will see it: the terminal if there is one, else the kernel log,
    /// which reaches COM1 only.
    fn say(&mut self, text: &str) {
        match &self.tty {
            Some(tty) => tty.write_crlf(text.strip_suffix('\n').unwrap_or(text)),
            None => log::write(text.as_bytes()),
        }
    }

    fn resolve_program(&mut self, name: &str) -> Result<Handle<File, MapRead>, String> {
        if nxsh::exec::is_path_head(name) {
            return lookup(&self.namespace, name).ok_or_else(|| alloc::format!("`{name}` does not resolve"));
        }
        for dir in PROGRAM_DIRS {
            if let Some(h) = lookup(&self.namespace, &alloc::format!("{dir}{name}")) {
                return Ok(h);
            }
        }
        Err(alloc::format!("`{name}` is not a program"))
    }
}

impl Host for NitroxHost {
    fn run(
        &mut self,
        stages: &[StageSpec],
        input: Option<&[u8]>,
        strict: bool,
        shown: bool,
        env: &libstream::wire::Record,
    ) -> Result<PipelineRun, String> {
        if stages.is_empty() {
            return Ok(PipelineRun::default());
        }
        // Resolve every image first, the adapters' too: a chain that cannot run must not leave half
        // its stages spawned.
        let mut asked = Vec::with_capacity(stages.len());
        for s in stages {
            match self.resolve_stage(s, env) {
                Ok(r) => asked.push(Some(r)),
                Err(e) => {
                    // Said on the debug console too: under `nxterm` errors go to a grid that
                    // renders only under `test-harness`, so an unfound command would fail silently.
                    Line::new().s(b"nxsh: could not resolve `").s(s.program.as_bytes()).s(b"`").end();
                    return Err(e);
                }
            }
        }
        let steps = place(&asked.iter().flatten().map(|r| r.2).collect::<Vec<_>>());
        let mut images = stage::Images(Vec::with_capacity(steps.len()));
        let (mut argvs, mut placed) = (Vec::with_capacity(steps.len()), Vec::with_capacity(steps.len()));
        for step in &steps {
            let (name, (img, argv, kinds)) = match (step, step.adapter()) {
                (nxsh::adapt::Step::Asked(i), _) => {
                    (stages[*i].program.clone(), asked[*i].take().ok_or("a stage placed twice")?)
                }
                (_, Some((name, want))) => {
                    let spec = StageSpec { program: String::from(name), argv: alloc::vec![String::from(name)] };
                    let r = self.resolve_stage(&spec, env)?;
                    if r.2 != want {
                        return Err(alloc::format!("`/bin/{name}` does not say it is the adapter its place needs"));
                    }
                    (String::from(name), r)
                }
                (_, None) => return Err(String::from("a step with no program")),
            };
            images.0.push(Some(img));
            argvs.push(argv);
            placed.push((name, kinds));
        }
        let plan: Vec<Stage<'_>> = placed.iter().map(|(name, kinds)| Stage { name, kinds: *kinds }).collect();
        let bytes_in = plan.first().is_some_and(|s| s.kinds.stdin == Kind::Bytes);
        let bytes_out = plan.last().is_some_and(|s| s.kinds.stdout == Kind::Bytes);
        // A program that reads bytes is fed the value as text.
        let fed = match input {
            Some(stream) if bytes_in => Some(
                libstream::adapt::text_of(stream)
                    .map_err(|_| String::from("the piped value could not be written as text"))?,
            ),
            other => other.map(<[u8]>::to_vec),
        };

        let (notices, tty) = (self.notices.clone(), self.tty.clone());
        let tty = tty.as_deref();
        // A program that writes bytes, last and shown, is shown on the terminal as it writes.
        let shown_tty = tty.filter(|_| shown && bytes_out);
        let mut p = Pipeline::new(stages::Stages::new(self, images, &argvs, env));
        let ends = p.start(&plan, fed.is_some(), shown)?;
        // Fed in the waits below as the head reads, once everything downstream runs: a head that
        // writes as it reads stops reading while its output is unread.
        let feed = ends.feed.zip(fed).and_then(|(tx, bytes)| {
            let port = IpcPort::owning(p.sys.take_channel(tx)?);
            p.close(tx);
            Some(Feed::new(port, bytes, IPC_PAYLOAD_SIZE))
        });
        // Its first read passes on a `Ctrl-C` a setup exchange recorded (`test-interactive` 19).
        let mut watch = Watch::new(tty, &notices, &ends, feed);

        // Read the tail *before* reaping: a stage that has filled its channel is waiting
        // for this reader, so reaping first would deadlock any producer larger than one
        // pipe's worth.
        let mut output: Option<Vec<u8>> = None;
        if let Some((rx, tail)) = ends.capture.and_then(|rx| Some((rx, p.sys.take_channel(rx)?))) {
            // The terminal is watched here, not only in `reap` (§11h): the tail's output does not
            // close until the last stage exits, so `sleep 60 | …` blocks here. Diagnostics are
            // shown here too, with or without a terminal, or a long job's progress would arrive
            // as a wall of text at the end.
            //
            // One loop that waits, reads and takes the tail's messages one at a time rather than
            // through `ChannelReceiver::receive`, which loops on `rx` alone: a stage blocked on its
            // 37th unread diagnostic would never send its `last` message.
            let mut port = IpcPort::owning(tail);
            let mut bytes: Vec<u8> = Vec::new();
            let mut complete = false;
            let mut overflowed = false;
            loop {
                // Before blocking: a waiter arriving after a message was enqueued never sees that
                // edge, and the tty queues the interrupt in the same console read as the line that
                // started the pipeline.
                watch.read(&mut p);
                let waited = {
                    let mut set = WaitSet::<6>::new();
                    let _ = set.add(port.channel());
                    watch.add(&p, &mut set);
                    set.wait(Deadline::NEVER)
                };
                let found = match waited {
                    Ok(found) if !found.is_empty() => found,
                    _ => break, // the wait failed; there is nothing more to read
                };
                watch.waited(&found);
                // Only `rx` means output; reading on any other wake would block.
                if found.contains(0) {
                    let before = bytes.len();
                    match port.recv(&mut bytes) {
                        Ok(last) => complete = last,
                        // A program that writes bytes ends its output by closing it.
                        Err(libstream::wire::WireError::PeerClosed) if bytes_out => complete = true,
                        // The peer closed without finishing: a fragment of a typed stream is not
                        // for the evaluator.
                        Err(_) => break,
                    }
                    if let Some(tty) = shown_tty {
                        plain::show(tty, &bytes[before..]);
                        bytes.truncate(before);
                    }
                    if complete {
                        break;
                    }
                    if bytes.len() > MAX_CAPTURE {
                        overflowed = true;
                        break;
                    }
                }
            }
            watch.read(&mut p);
            if overflowed {
                return Err(String::from("a stage produced more output than nxsh will hold"));
            }
            // What a program that writes bytes said is its lines, none among them; shown, it was
            // its own.
            output = match (complete, bytes_out, shown_tty) {
                (true, true, None) => libstream::adapt::lines_of(&bytes).ok(),
                (true, false, _) if !bytes.is_empty() => Some(bytes),
                _ => None,
            };
            drop(port);
            p.close(rx);
        }

        let reaped = reap(&mut p, &mut watch, &plan, strict);
        p.reaped();
        watch.finish(&mut p);

        Ok(PipelineRun { stages: reaped, output })
    }

    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, String> {
        libfs::read(&self.namespace, path).map_err(|e| match e {
            libfs::FileError::NotFound => alloc::format!("cannot open `{path}`"),
            libfs::FileError::TooLarge => alloc::format!("`{path}` is too large to open"),
            _ => alloc::format!("cannot read `{path}`"),
        })
    }

    /// Replace `path` with `bytes` (`save`).
    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        libfs::save(&self.namespace, path, bytes).map_err(|e| match e {
            libfs::SaveError::Write(libfs::FileError::TooLarge) => alloc::format!("`{path}` is too large to save"),
            _ => alloc::format!("cannot save `{path}`"),
        })
    }

    fn exists(&mut self, path: &str) -> bool {
        // A path can be real in three ways, and `cd` must accept all three.
        // 1. It names a binding, or sits above one (`/`, `/bin`): nothing resolves at it, but
        // `list` shows it, so ask the namespace the same question `list` does.
        if binding_at_or_under(&self.namespace, path) {
            return true;
        }
        // 2. It resolves to an object — an ordinary file.
        if lookup::<File, MapRead>(&self.namespace, path).is_some() {
            return true;
        }
        // 3. A *directory* does not resolve to a mappable object, so a failed lookup
        //    is not proof of absence — a directory session is what answers for one.
        let mut msg = Msg::new();
        match librsproto::session::Dir::resolve(&self.namespace, path, &mut msg) {
            Ok(d) => {
                d.close();
                true
            }
            Err(_) => false,
        }
    }

    fn commands(&mut self) -> Vec<String> {
        // The list `resolve_program` searches, so Tab never offers a name the shell would fail to
        // run.
        let mut out = Vec::new();
        for dir in PROGRAM_DIRS {
            let path = dir.strip_suffix('/').unwrap_or(dir);
            if let Ok(entries) = libfs::list_directory(&self.namespace, path) {
                for e in entries {
                    out.push(String::from_utf8_lossy(e.name()).into_owned());
                }
            }
        }
        out
    }

    fn list_dir(&mut self, dir: &str) -> Vec<(String, bool)> {
        // The filesystem-and-namespace union `list` shows; `cd` and Tab must ask the same question
        // (`nxsh/CLAUDE.md`).
        match libfs::list_directory(&self.namespace, dir) {
            Ok(entries) => entries
                .iter()
                .map(|e| (String::from_utf8_lossy(e.name()).into_owned(), e.kind == librsproto::file::DIRENT_KIND_DIR))
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    fn diag(&mut self, text: &str) {
        // Not painted: every caller but one is script mode, whose host has no terminal and
        // plain-text output. The exception is `time`'s line, plain on purpose since it is read off a
        // laptop screen and a serial console. It also arrives in fragments, so there is no whole run
        // to bracket; the REPL paints in `run_and_render`.
        self.say(text);
    }

    /// §11h. A non-blocking receive: this runs at every statement boundary and must never park.
    /// Anything waiting is the unsolicited interrupt.
    fn interrupted(&mut self) -> bool {
        // A terminate request, between statements: read off the notification channel here too, so a
        // loop that runs no stage still sees it. `reap` has counted every exit before a pipeline
        // returns.
        self.notices.drain(&mut Vec::new());
        if self.notices.stop_asked() {
            return true;
        }
        let Some(tty) = &self.tty else { return false };
        tty.poll_interrupt();
        self.notices.take_interrupt() || self.notices.stop_asked()
    }

    /// The kernel's monotonic clock, for `time`.
    fn now_ns(&mut self) -> Option<u64> {
        libos::time::now().ok()
    }

    /// The prompt's editor, answering: echo off while it edits, as it writes what is typed.
    fn ask(&mut self, prompt: &str) -> Result<String, Unasked> {
        let tty = self.tty.clone().ok_or(Unasked::NoTerminal)?;
        if !self.echo_off {
            tty.set_echo(false);
        }
        let answer = answer(&tty, &self.notices, prompt);
        if !self.echo_off {
            tty.set_echo(true);
        }
        answer
    }

    /// `display`'s output goes to the terminal when there is one, else to the kernel log. A shell
    /// with no terminal still writes without a handle, so nothing can redirect it.
    /// TODO(tty-server): `docs/rationale/deferred-decisions.md`.
    fn out(&mut self, text: &str) {
        self.say(text);
    }

    fn styled(&mut self) -> bool {
        self.tty.is_some()
    }
}

/// **A line typed on `tty` after `prompt`**, through an answering editor; an interrupt is `^C`, and
/// what was typed after Enter in the same read is dropped.
fn answer(tty: &Tty, notices: &Notices, prompt: &str) -> Result<String, Unasked> {
    tty.write(prompt.as_bytes());
    let mut editor = nxsh::editor::Editor::answer();
    editor.set_prompt(prompt.rsplit('\n').next().unwrap_or("").chars().count());
    let mut history = nxsh::history::History::new();
    let mut chunk = [0u8; 64];
    loop {
        if notices.stop_asked() {
            return Err(Unasked::Interrupted);
        }
        let n = tty.read(&mut chunk).ok_or(Unasked::Closed)?;
        let cols = tty.size().map(|s| usize::from(s.cols));
        if notices.take_interrupt() {
            tty.write(&editor.interrupt(cols));
            return Err(Unasked::Interrupted);
        }
        editor.set_width(cols);
        let read = &chunk[..n];
        for (i, &b) in read.iter().enumerate() {
            let none = &mut |w: &str| nxsh::complete::Completion::none(w.len());
            for out in editor.feed(b, read.get(i + 1).copied(), &mut history, none) {
                match out {
                    nxsh::editor::Out::Write(bytes) => tty.write(&bytes),
                    nxsh::editor::Out::Run(line) => return Ok(line),
                    nxsh::editor::Out::Eof => return Err(Unasked::Ended),
                    nxsh::editor::Out::Prompt | nxsh::editor::Out::Continuation => {}
                }
            }
        }
    }
}

/// Collect each stage's `ChildExited`, by its pid, and report each stage the shell started, an
/// adapter among them, in the order of the chain.
fn reap(p: &mut Running<'_>, watch: &mut Watch<'_>, stages: &[Stage<'_>], strict: bool) -> Vec<StageStatus> {
    loop {
        // Wait on the terminal as well as the children: this is the only place `Ctrl-C` is noticed
        // while a stage is slow (§11h). What stages say is shown here too: a pipeline with nothing
        // on its tail spends the whole job in this loop. A stage asked to stop that ignores it is
        // still waited for.
        watch.read(p);
        if p.all_exited() {
            break;
        }
        let waited = {
            let mut set = WaitSet::<5>::new();
            watch.add(p, &mut set);
            set.wait(Deadline::NEVER)
        };
        if let Ok(found) = waited {
            watch.waited(&found);
        }
    }

    let mut out = Vec::with_capacity(stages.len());
    let mut aborted = false;
    for (i, s) in stages.iter().enumerate() {
        let command = String::from(s.name);
        if aborted {
            out.push(StageStatus { command, exit_status: 0, crashed: false, cancelled: true });
            continue;
        }
        let (code, crashed) = p.exit_of(i).unwrap_or((0, false));
        if strict && (code != 0 || crashed) {
            aborted = true;
            // §1's eager abort: the later stages are asked to stop.
            terminate_all(p);
        }
        out.push(StageStatus { command, exit_status: code, crashed, cancelled: false });
    }
    out
}

/// Resolve `path` to a handle of the kind the caller expects, with **file** rights — mapping and
/// stat.
fn lookup<T, M>(ns: &Handle<Namespace, NsReadOnly>, path: &str) -> Option<Handle<T, M>> {
    lookup_rights(ns, path, Rights::MAP_READ | Rights::INSPECT)
}

/// Resolve `path` asking for `rights`.
///
/// A char device is not a file: `/dev/console` is read with `READ`, not `MAP_READ | INSPECT`. The
/// wrong rights give a handle that resolves and then fails every read.
fn lookup_rights<T, M>(ns: &Handle<Namespace, NsReadOnly>, path: &str, rights: Rights) -> Option<Handle<T, M>> {
    block_on(ns.lookup(path, rights)).ok()
}

fn run(
    root: Handle<Namespace, NsReadOnly>,
    notices: Rc<Notices>,
    argv: &[String],
    env: libstream::wire::Record,
    terminal: Option<Handle<Channel, Only>>,
) -> i64 {
    let mut host = NitroxHost { namespace: root, notices, tty: None, echo_off: false };

    let mut script_path: Option<String> = None;
    let source = match argv.get(1).map(|s| s.as_str()) {
        Some("-c") => match argv.get(2) {
            Some(src) => src.clone(),
            None => {
                host.diag("nxsh: -c needs a script\n");
                return EXIT_USAGE;
            }
        },
        Some("--help") | Some("-h") => {
            // On the terminal it was handed: script mode keeps none for the host, and the kernel
            // log reaches nobody on a machine with no serial port.
            match terminal {
                Some(t) => Tty::new(t, host.notices.clone()).write_crlf(HELP.trim_end()),
                None => host.out(HELP),
            }
            return EXIT_OK;
        }
        Some(path) => match nxsh::paths::resolve(nxsh::paths::pwd_of(&env), path).and_then(|abs| {
            let bytes = host.read_file(&abs)?;
            script_path = Some(abs);
            Ok(bytes)
        }) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(s) => s,
                Err(_) => {
                    host.diag("nxsh: script is not valid UTF-8\n");
                    return EXIT_PARSE_ERROR;
                }
            },
            Err(e) => {
                host.diag("nxsh: ");
                host.diag(&e);
                host.diag("\n");
                return EXIT_PARSE_ERROR;
            }
        },
        None => return repl(host, env, terminal),
    };
    // A script keeps the terminal it was handed: its `display`, diagnostics and `ask` go there, and
    // its stages are given siblings of it. With none, the kernel log.
    host.tty = terminal.map(|t| Rc::new(Tty::new(t, host.notices.clone())));
    let base = script_path.as_deref().map(nxsh::paths::dir_of);
    let script = match nxsh::parse_script_in(&source, base) {
        Ok(s) => s,
        Err(e) => {
            let mut msg = String::from("nxsh: parse error on line ");
            msg.push_str(&nxsh::value::render_i64(e.line as i64));
            msg.push_str(": ");
            msg.push_str(e.message);
            msg.push('\n');
            host.diag(&msg);
            return EXIT_PARSE_ERROR;
        }
    };

    let mut interp = Interp::with_host(alloc::boxed::Box::new(host), RunMode::Script);
    interp.set_env(env);
    interp.set_args(argv.iter().skip(if argv.get(1).is_some_and(|a| a == "-c") { 3 } else { 2 }).cloned().collect());
    if let Some(abs) = &script_path {
        interp.mark_loading(abs);
    }
    match interp.run(&script) {
        Ok(_) => EXIT_OK,
        // §11f: `exit N` sets the script's status; it is not a failure.
        Err(e) if e.is_exit() => e.exit.unwrap_or(0) as i64,
        Err(e) => {
            let mut msg = String::from("nxsh: ");
            msg.push_str(&e.message);
            msg.push('\n');
            interp.host_mut().diag(&msg);
            EXIT_SCRIPT_FAILED
        }
    }
}

/// The interactive loop (§11): read, edit, parse, evaluate, print. Continuation only where the
/// parser can prove a statement incomplete (§11b, `nxsh::repl`).
fn repl(mut host: NitroxHost, env: libstream::wire::Record, terminal: Option<Handle<Channel, Only>>) -> i64 {
    // The session's terminal, a channel rather than the raw device. Handed down if the parent gave
    // one (a terminal emulator hands over the terminal whose backend it holds; `/dev/tty` cannot
    // name a particular window), resolved otherwise as a serial login does. See
    // `docs/architecture/graphical-session.md` §6.1.
    let chan = match terminal {
        Some(t) => t,
        None => {
            let Some(t) = lookup_rights(&host.namespace, "/dev/tty", Rights::SEND | Rights::RECV | Rights::WAIT) else {
                log::write(b"nxsh: /dev/tty not found\r\n");
                return EXIT_USAGE;
            };
            t
        }
    };
    let notices = host.notices.clone();
    let tty = Rc::new(Tty::new(chan, notices.clone()));
    host.tty = Some(tty.clone());
    host.echo_off = true;

    let mut interp = Interp::with_host(alloc::boxed::Box::new(host), RunMode::Repl);
    interp.set_env(env);

    // The shell edits its own input, as `bash` does with `ICANON` cleared: history and completion
    // are its knowledge and share one editing loop with backspace and kill. The discipline is
    // linked, not reimplemented. Server-side echo goes off because only the shell knows what the
    // screen should show after a recall.
    tty.set_echo(false);
    let mut editor = nxsh::editor::Editor::new();

    tty.write(b"\r\n");
    let banner = alloc::format!("nxsh: interactive shell, Nitrox {BUILD_COMMIT} (Ctrl-D or `exit` to leave)");
    tty.write(nxsh::style::paint(true, nxsh::style::BANNER, &banner).as_bytes());
    tty.write(b"\r\n");

    let mut history = nxsh::history::History::new();
    let prompt = |editor: &mut nxsh::editor::Editor, interp: &Interp| {
        let position = interp.cwd().unwrap_or("/");
        tty.write(nxsh::repl::prompt(position, true).as_bytes());
        editor.set_prompt(nxsh::repl::prompt_width(position));
    };
    prompt(&mut editor, &interp);

    let mut chunk = [0u8; 64];
    loop {
        if notices.stop_asked() {
            notices::stop();
        }
        let n = match tty.read(&mut chunk) {
            Some(n) => n,
            // The terminal is gone: leave, rather than spin on a dead channel.
            None => {
                log::write(b"nxsh: terminal closed\r\n");
                return EXIT_OK;
            }
        };
        // `Ctrl-C` at a prompt discards the line (§11h): the byte became an event, so the read came
        // back empty. The tty only reports it; what it means is the caller's decision.
        if notices.take_interrupt() {
            // The width as it is now: a second interrupt the exchange steps over answers the next
            // read at once.
            tty.write(&editor.interrupt(tty.size().map(|s| usize::from(s.cols))));
            prompt(&mut editor, &interp);
            continue;
        }
        // After the check above: an interrupt queued behind this read's bytes is the line's, and
        // the exchange records it for the line's first checkpoint.
        editor.set_width(tty.size().map(|s| usize::from(s.cols)));
        let read = &chunk[..n];
        for (i, &b) in read.iter().enumerate() {
            for out in editor.feed(b, read.get(i + 1).copied(), &mut history, &mut |whole| interp.complete(whole)) {
                match out {
                    nxsh::editor::Out::Write(bytes) => tty.write(&bytes),
                    nxsh::editor::Out::Prompt => prompt(&mut editor, &interp),
                    nxsh::editor::Out::Continuation => {
                        tty.write(nxsh::repl::continuation_prompt().as_bytes());
                        editor.set_prompt(nxsh::repl::continuation_prompt().chars().count());
                    }
                    nxsh::editor::Out::Run(src) => {
                        if let Some(status) = run_and_render(&mut interp, &tty, &src) {
                            return status;
                        }
                        prompt(&mut editor, &interp);
                    }
                    nxsh::editor::Out::Eof => return EXIT_OK,
                }
            }
        }
    }
}

/// Run one line, render what it produced, and report whether the shell was asked to leave.
///
/// The loop intercepts nothing: `exit` is a shell-state builtin (§3) whose status travels the error
/// channel, and a special case in the driver is a second implementation of the language (it once
/// made `exit 1` fail). Do not add a case there.
fn run_and_render(interp: &mut Interp, tty: &Tty, src: &str) -> Option<i64> {
    match interp.run_line(src) {
        Ok(Some(text)) => {
            tty.write_crlf(&text);
            None
        }
        Ok(None) => None,
        Err(e) if e.is_exit() => Some(e.exit.unwrap_or(0) as i64),
        Err(e) => {
            // The REPL's error path: `Host::diag` is the script path, whose host has no terminal.
            // The newline goes after the painted message, never inside it; see
            // [`repl::diagnostic`](nxsh::repl::diagnostic).
            let mut msg = nxsh::repl::diagnostic(&e.message, true);
            msg.push('\n');
            tty.write_crlf(&msg);
            None
        }
    }
}

/// Is `path` a binding in `ns`, or an ancestor of one? The namespace walk `list` uses, as a yes/no
/// question. `/` is true by construction.
fn binding_at_or_under(ns: &Handle<Namespace, NsReadOnly>, path: &str) -> bool {
    if path == "/" {
        return true;
    }
    let exact = path.trim_end_matches('/');
    // One trailing slash, so "is an ancestor of" cannot match `/binary` for `/bin`.
    let mut prefix = String::from(exact);
    prefix.push('/');

    for entry in ns.bindings() {
        let Ok(entry) = entry else {
            return false; // the walk ends at the first refusal
        };
        let len = (entry.path_len as usize).min(NS_ENTRY_PATH_MAX);
        let Ok(bound) = core::str::from_utf8(&entry.path[..len]) else {
            continue;
        };
        if bound == exact || bound.starts_with(&prefix) {
            return true;
        }
    }
    false
}

#[unsafe(no_mangle)]
pub extern "C" fn _start(notif: u64, ns: u64, endpoint: u64, arg0: u64) -> ! {
    // SAFETY: the kernel's bootstrap registers, read once, here.
    let mut start = unsafe { Start::from_registers(notif, ns, endpoint, arg0) };
    let endpoint: Option<Handle<Channel, Only>> = start.take_handle0();
    let setup = if setup_is_pending(start.arg0) {
        endpoint.as_ref().and_then(|e| receive_setup(e, Deadline::NEVER).ok().flatten())
    } else {
        None
    };
    // The streams are the shell's for its life, though it reads none of them.
    let (argv, env, terminal, _streams) = match setup {
        Some(s) => (s.argv, s.env, s.terminal, s.streams),
        _ => (Vec::new(), libstream::wire::Record::default(), None, StageStreams::default()),
    };
    // Reported from the receiving end, the only end that proves anything: a parent that sent no
    // setup message and one that sent an empty environment look identical from outside. A login
    // gate waits on this line (`nxsh: up`). It goes to the debug console, not the tty: under
    // `nxterm` the grid renders only under `test-harness`.
    Line::new().s(b"nxsh: up (env: ").u(env.values.len() as u64).s(b" fields)").end();
    let notices = Rc::new(Notices::new(start.notify.take()));
    let Some(root) = start.root.take() else {
        log::write(b"nxsh: no root namespace\n");
        libos::exit(EXIT_USAGE as i32)
    };
    libos::exit(run(root, notices, &argv, env, terminal) as i32)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    log::write(b"nxsh: panic\n");
    libos::exit(EXIT_SCRIPT_FAILED as i32)
}
