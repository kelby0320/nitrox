use super::*;

/// A system that fails one call when asked to, and records what became of every handle it made.
#[derive(Default)]
struct Fake {
    next: u64,
    made: Vec<u64>,
    closed: Vec<u64>,
    moved: Vec<u64>,
    children: Vec<u64>,
    terminated: Vec<u64>,
    shown: Vec<usize>,
    /// Each stage's `stderr`, by the sink it duplicates: `(stage, sink)`.
    stderrs: Vec<(usize, u64)>,
    duplicated: Vec<(u64, u64)>,
    awaited: bool,
    calls: usize,
    fail_at: Option<usize>,
}

impl Fake {
    fn failing(at: Option<usize>) -> Fake {
        Fake { fail_at: at, ..Fake::default() }
    }
    fn handle(&mut self) -> u64 {
        self.next += 1;
        self.made.push(self.next);
        self.next
    }
    fn fails(&mut self) -> bool {
        self.calls += 1;
        self.fail_at == Some(self.calls - 1)
    }
}

impl Sys for &mut Fake {
    fn pipe(&mut self, _depth: u32) -> Option<(u64, u64)> {
        (!self.fails()).then(|| (self.handle(), self.handle()))
    }
    fn spawn(&mut self, _stage: usize, setup: u64) -> Option<(u64, u32)> {
        if self.fails() {
            return None;
        }
        self.moved.push(setup);
        let child = self.handle();
        self.children.push(child);
        Some((child, pid_of(child)))
    }
    fn duplicate(&mut self, sink: u64) -> Option<u64> {
        let dup = (!self.fails()).then(|| self.handle())?;
        self.duplicated.push((dup, sink));
        Some(dup)
    }
    fn terminal(&mut self) -> Option<u64> {
        (!self.fails()).then(|| self.handle())
    }
    fn send_setup(&mut self, stage: usize, _setup: u64, streams: Streams, terminal: Option<u64>, shown: bool) -> bool {
        self.moved.extend(streams.ordered().into_iter().chain(terminal));
        let sink = streams.stderr.and_then(|e| self.duplicated.iter().find(|d| d.0 == e)).map(|d| d.1);
        self.stderrs.extend(sink.map(|sink| (stage, sink)));
        if shown {
            self.shown.push(stage);
        }
        !self.fails()
    }
    fn say(&mut self, _what: &str) {}
    fn close(&mut self, h: u64) {
        self.closed.push(h);
    }
    fn terminate(&mut self, child: u64) {
        self.terminated.push(child);
    }
    fn await_exits(&mut self, pids: &[u32], exits: &mut Vec<Exit>) {
        self.awaited = true;
        exits.extend(pids.iter().map(|&pid| (pid, 0, false)));
    }
}

fn pid_of(child: u64) -> u32 {
    1000 + child as u32
}

/// Every handle `f` made was given back once, closed or moved, and each stage was stopped and its
/// exit waited for unless `reaped`.
fn given_back(f: &Fake, reaped: bool, tag: &str) {
    for h in &f.made {
        let closed = f.closed.iter().filter(|&c| c == h).count();
        let moved = f.moved.iter().filter(|&m| m == h).count();
        assert_eq!((closed, moved, closed + moved), (closed, moved, 1), "{tag}: handle {h}");
    }
    for c in &f.children {
        assert_eq!(f.terminated.contains(c), !reaped, "{tag}: stage {c} stopped");
    }
    assert_eq!(f.awaited, !reaped && !f.children.is_empty(), "{tag}: exits waited for");
}

const TYPED: Kinds = Kinds { stdin: Kind::Typed, stdout: Kind::Typed, stderr: Kind::Typed, as_program: false };
const BYTES: Kinds = Kinds { stdin: Kind::Bytes, stdout: Kind::Bytes, stderr: Kind::Bytes, as_program: false };
const NAMES: [Stage<'static>; 3] =
    [Stage { name: "a", kinds: TYPED }, Stage { name: "b", kinds: BYTES }, Stage { name: "c", kinds: TYPED }];

/// **Each call of a start failing in turn leaves nothing behind**: every handle made is closed or
/// moved once, and every stage spawned is stopped and waited for. The old start leaked every pipe
/// from the first failing call on and left its stages blocked for ever.
#[test]
fn a_start_failing_at_any_call_gives_everything_back() {
    let mut all = Fake::failing(None);
    Pipeline::new(&mut all).start(&NAMES, true, false).unwrap();
    assert_eq!(all.calls, 3 + 6 * NAMES.len(), "three pipes, one a bytes stage's stderr, then six calls a stage");
    for at in 0..all.calls {
        let mut f = Fake::failing(Some(at));
        let started = Pipeline::new(&mut f).start(&NAMES, true, false).is_ok();
        given_back(&f, false, &format!("call {at} failing, started {started}"));
    }
}

/// **A pipeline left once started**, as at an output past what the shell holds, closes its ends and
/// stops and waits for its stages; reaped, it closes their handles and stops none.
#[test]
fn a_started_pipeline_gives_everything_back_left_or_reaped() {
    let mut f = Fake::failing(None);
    let mut p = Pipeline::new(&mut f);
    let ends = p.start(&NAMES, true, false).unwrap();
    assert!(ends.feed.is_some() && ends.capture.is_some());
    drop(p);
    given_back(&f, false, "left");

    let mut f = Fake::failing(None);
    let mut p = Pipeline::new(&mut f);
    let ends = p.start(&NAMES, false, false).unwrap();
    assert_eq!(ends.feed, None);
    for h in [ends.capture.unwrap(), ends.diagnostics, ends.plain.unwrap()] {
        p.close(h);
    }
    let pids: Vec<Exit> = p.children().into_iter().map(|c| (pid_of(c), 0, false)).collect();
    p.exits().extend(pids);
    p.reaped();
    drop(p);
    given_back(&f, true, "reaped");
}

/// **A started pipeline holds only the ends it hands back, and its stages**: each setup end and its
/// own copy of the diagnostic sink are closed as it starts, or the sink's read end would never see
/// its last writer go.
#[test]
fn a_start_keeps_only_its_ends_and_stages() {
    let mut f = Fake::failing(None);
    let mut p = Pipeline::new(&mut f);
    let ends = p.start(&NAMES, true, false).unwrap();
    let fake = &p.sys;
    let open = |h: &&u64| !fake.closed.contains(h) && !fake.moved.contains(h);
    let mut held: Vec<u64> = fake.made.iter().filter(open).copied().collect();
    let mut want = vec![ends.feed.unwrap(), ends.capture.unwrap(), ends.diagnostics, ends.plain.unwrap()];
    want.extend(&fake.children);
    held.sort();
    want.sort();
    assert_eq!(held, want);
}

/// **Only a shown pipeline's last stage is told so**: the stages before it feed another stage.
#[test]
fn only_the_last_stage_of_a_shown_pipeline_is_told_it_is_shown() {
    for (shown, want) in [(true, vec![NAMES.len() - 1]), (false, vec![])] {
        let mut f = Fake::failing(None);
        Pipeline::new(&mut f).start(&NAMES, false, shown).unwrap();
        assert_eq!(f.shown, want, "shown {shown}");
    }
}

/// **A stage that writes bytes to its `stderr` shares a channel of their own**, not the diagnostic
/// sink, whose messages open with a level byte; a chain with none makes no such channel.
#[test]
fn a_bytes_stage_gets_the_plain_stderr_and_a_typed_one_the_diagnostics() {
    let mut f = Fake::failing(None);
    let ends = Pipeline::new(&mut f).start(&NAMES, false, false).unwrap();
    let (diagnostics_sink, plain_sink) = (ends.diagnostics + 1, ends.plain.unwrap() + 1);
    assert_eq!(f.stderrs, vec![(0, diagnostics_sink), (1, plain_sink), (2, diagnostics_sink)]);
    let mut f = Fake::failing(None);
    let typed = [Stage { name: "a", kinds: TYPED }];
    assert_eq!(Pipeline::new(&mut f).start(&typed, false, false).unwrap().plain, None);
}

/// **Each stage's exit is its own, by its pid**, whatever order the exits come in.
#[test]
fn an_exit_is_paired_with_its_stage_by_pid() {
    let mut f = Fake::failing(None);
    let mut p = Pipeline::new(&mut f);
    p.start(&NAMES, false, false).unwrap();
    let children = p.children();
    p.exits().push((pid_of(children[2]), 3, false));
    assert_eq!((p.exit_of(0), p.exit_of(2), p.all_exited()), (None, Some((3, false)), false));
    p.exits().push((99_999, 7, true));
    p.exits().push((pid_of(children[0]), 1, true));
    p.exits().push((pid_of(children[1]), 0, false));
    assert_eq!((p.exit_of(0), p.exit_of(1), p.all_exited()), (Some((1, true)), Some((0, false)), true));
    p.reaped();
}
