//! The QMP connection: keys, buttons, the wheel and pointer motion injected, and screendumps.

use crate::mouse_trace::MouseTrace;
use crate::*;

/// How many events [`Qmp::connect`] reads past before it must see QEMU's greeting.
const MAX_EVENTS_BEFORE_GREETING: usize = 8;

/// What [`qmp_args`] has QEMU trace, and [`Qmp::connect`] requires.
const MOUSE_EVENTS: [&str; 2] = ["ps2_mouse_send_packet", "ps2_mouse_reset"];

/// A minimal QMP client over a Unix socket, without a JSON library: it reads back only `"return"`
/// or `"error"`.
pub(crate) struct Qmp {
    stream: std::os::unix::net::UnixStream,
    buf: Vec<u8>,
    /// Where the guest's pointer is, when a press receipt has confirmed it: **the pointer is
    /// relative and unacknowledged, so this is the only way to know**. Cleared whenever an attempt
    /// does not land.
    pub(crate) pointer: Option<(i32, i32)>,
    /// The size of the screen the guest was booted with, which is where the pointer's clamp is;
    /// [`move_pointer_to`] refuses to pin without it rather than assume a corner.
    pub(crate) screen: Option<DisplaySize>,
    mouse: MouseTrace,
}

/// Where QEMU's trace goes when its QMP socket is `sock`: beside it. Its PS/2 and SCSI traces share
/// it, as QEMU writes one log.
pub(crate) fn trace_log(sock: &Path) -> PathBuf {
    sock.with_extension("trace")
}

/// A QMP server at `sock`, and the mouse's trace that [`Qmp::settle`] reads.
pub(crate) fn qmp_args(cmd: &mut Command, sock: &Path) {
    let log = trace_log(sock);
    let _ = fs::remove_file(&log);
    cmd.arg("-qmp").arg(format!("unix:{},server=on,wait=off", sock.display()));
    for event in MOUSE_EVENTS {
        cmd.arg("-trace").arg(event);
    }
    cmd.arg("-D").arg(log);
}

impl Qmp {
    /// Connect and complete the capabilities handshake, retrying briefly: QEMU creates the socket
    /// as it starts.
    pub(crate) fn connect(path: &Path) -> R<Qmp> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let stream = loop {
            match std::os::unix::net::UnixStream::connect(path) {
                Ok(s) => break s,
                Err(_) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => return Err(format!("connect QMP socket {}: {e}", path.display()).into()),
            }
        };
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(30)))
            .map_err(|e| format!("qmp read timeout: {e}"))?;
        let mouse = MouseTrace::new(trace_log(path))?;
        let mut q = Qmp { stream, buf: Vec::new(), pointer: None, screen: None, mouse };
        // An event can arrive before the greeting (QEMU starts the guest before greeting): skip a
        // few, so a socket that never greets still fails.
        let mut greeting = q.read_line()?;
        for _ in 0..MAX_EVENTS_BEFORE_GREETING {
            if !greeting.contains("\"event\"") {
                break;
            }
            greeting = q.read_line()?;
        }
        if !greeting.contains("QMP") {
            return Err(format!("unexpected QMP greeting: {greeting}").into());
        }
        q.execute(r#"{"execute":"qmp_capabilities"}"#)?;
        for event in MOUSE_EVENTS {
            q.require_traced(event)?;
        }
        Ok(q)
    }

    /// Refuse a QEMU that does not trace `event`: its absence would read as nothing happening.
    pub(crate) fn require_traced(&mut self, event: &str) -> R<()> {
        let reply =
            self.execute(&format!(r#"{{"execute":"trace-event-get-state","arguments":{{"name":"{event}"}}}}"#))?;
        if !reply.contains(r#""state": "enabled""#) {
            return Err(format!("QEMU does not trace {event}: {reply}").into());
        }
        Ok(())
    }

    /// QEMU's trace, as [`qmp_args`] placed it.
    pub(crate) fn trace(&self) -> &Path {
        self.mouse.log()
    }

    fn read_line(&mut self) -> R<String> {
        use std::io::Read as _;
        loop {
            if let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let line = String::from_utf8_lossy(&self.buf[..i]).into_owned();
                self.buf.drain(..=i);
                return Ok(line);
            }
            let mut chunk = [0u8; 4096];
            let n = self.stream.read(&mut chunk).map_err(|e| format!("qmp read: {e}"))?;
            if n == 0 {
                return Err("qmp socket closed".into());
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Send one command and wait for its reply, skipping the asynchronous events QEMU interleaves.
    pub(crate) fn execute(&mut self, json: &str) -> R<String> {
        use std::io::Write as _;
        self.stream.write_all(format!("{json}\n").as_bytes()).map_err(|e| format!("qmp write: {e}"))?;
        self.stream.flush().map_err(|e| format!("qmp flush: {e}"))?;
        loop {
            let line = self.read_line()?;
            if line.contains("\"event\"") {
                continue; // asynchronous event, not our reply
            }
            if line.contains("\"error\"") {
                return Err(format!("qmp command failed: {json} -> {line}").into());
            }
            if line.contains("\"return\"") {
                return Ok(line);
            }
            return Err(format!("unexpected qmp reply: {line}").into());
        }
    }

    /// Run a **human monitor** command through QMP and return its text output.
    pub(crate) fn hmp(&mut self, cmd: &str) -> R<String> {
        let escaped = cmd.replace('\\', "\\\\").replace('"', "\\\"");
        let reply = self
            .execute(&format!(r#"{{"execute":"human-monitor-command","arguments":{{"command-line":"{escaped}"}}}}"#))?;
        Ok(unescape_json_return(&reply))
    }

    pub(crate) fn send_key(&mut self, qcode: &str, down: bool) -> R<()> {
        self.execute(&format!(
            r#"{{"execute":"input-send-event","arguments":{{"events":[{{"type":"key",
               "data":{{"down":{down},"key":{{"type":"qcode","data":"{qcode}"}}}}}}]}}}}"#
        ))?;
        Ok(())
    }

    /// Press or release a button, **with nothing held before it and it not held after**: a press
    /// takes only 127 px of held motion with it, and one held with its release is no click at all.
    pub(crate) fn send_button(&mut self, button: &str, down: bool) -> R<()> {
        self.settle()?;
        self.send_button_now(button, down)?;
        self.settle()
    }

    /// [`send_button`](Self::send_button), to be held if QEMU has no room for it.
    pub(crate) fn send_button_now(&mut self, button: &str, down: bool) -> R<()> {
        self.inject(&format!(r#"{{"type":"btn","data":{{"down":{down},"button":"{button}"}}}}"#))
    }

    /// Turn the wheel one detent: **a button, not an axis**, in QEMU's model, and only the *down*
    /// edge counts.
    pub(crate) fn send_wheel(&mut self, down: bool) -> R<()> {
        let button = if down { "wheel-down" } else { "wheel-up" };
        self.send_button(button, true)?;
        self.send_button(button, false)
    }

    pub(crate) fn send_motion(&mut self, dx: i32, dy: i32) -> R<()> {
        self.inject(&format!(
            r#"{{"type":"rel","data":{{"axis":"x","value":{dx}}}}},
               {{"type":"rel","data":{{"axis":"y","value":{dy}}}}}"#
        ))
    }

    /// Motion and a press in one batch, so one report carries both.
    pub(crate) fn send_motion_and_press(&mut self, dx: i32, button: &str) -> R<()> {
        self.inject(&format!(
            r#"{{"type":"rel","data":{{"axis":"x","value":{dx}}}}},
               {{"type":"btn","data":{{"down":true,"button":"{button}"}}}}"#
        ))
    }

    /// Inject pointer events as one batch.
    fn inject(&mut self, events: &str) -> R<()> {
        self.mouse.injecting()?;
        self.execute(&format!(r#"{{"execute":"input-send-event","arguments":{{"events":[{events}]}}}}"#))?;
        Ok(())
    }

    /// Wait until QEMU has sent the guest all the pointer input it was given, **which is not yet
    /// the guest having read it**: the last four packets can be in the queue. What is held goes out
    /// with an event that moves nothing, which cannot add input, as the guest makes room.
    pub(crate) fn settle(&mut self) -> R<()> {
        self.settle_within(std::time::Duration::from_secs(10))
    }

    fn settle_within(&mut self, limit: std::time::Duration) -> R<()> {
        let start = std::time::Instant::now();
        while !self.all_sent()? {
            if start.elapsed() > limit {
                let log = self.trace().display();
                return Err(format!(
                    "QEMU still holds pointer input after {limit:?}, by its trace ({log}): the guest has stopped \
                     reading its mouse, or QEMU writing its trace"
                )
                .into());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.send_motion(0, 0)?;
        }
        Ok(())
    }

    /// Whether QEMU holds no pointer input, without waiting.
    pub(crate) fn all_sent(&mut self) -> R<bool> {
        self.mouse.all_sent()
    }

    pub(crate) fn screendump(&mut self, path: &Path) -> R<()> {
        let p = path.to_str().ok_or("screendump path is not UTF-8")?;
        self.execute(&format!(r#"{{"execute":"screendump","arguments":{{"filename":"{p}"}}}}"#))?;
        Ok(())
    }
}

/// Pull the string value of a QMP `"return"` field out of a reply line and undo the JSON escaping.
pub(crate) fn unescape_json_return(line: &str) -> String {
    let Some(start) = line.find(r#""return""#) else { return String::new() };
    let rest = &line[start + 8..];
    let Some(open) = rest.find('"') else { return String::new() };
    let body = &rest[open + 1..];
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('u') => {
                    for _ in 0..4 {
                        let _ = chars.next();
                    }
                    out.push('?');
                }
                Some(other) => out.push(other),
                None => break,
            },
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const GREETING: &str = "{\"QMP\": {\"version\": {}, \"capabilities\": []}}\n";

    /// A QMP server stand-in on a fresh socket, with its trace beside it.
    pub(crate) struct FakeQemu {
        sock: PathBuf,
        seen: Arc<Mutex<Vec<&'static str>>>,
    }

    impl FakeQemu {
        /// Write `opening`, then answer each command, noting it, until `reply` gives nothing. It is
        /// given the command and how many pointer events came before it.
        fn new(opening: &str, mut reply: impl FnMut(&str, usize) -> Option<String> + Send + 'static) -> FakeQemu {
            use std::io::{BufRead as _, Write as _};
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let sock = std::env::temp_dir().join(format!("xtask-qmp-{}-{n}.sock", std::process::id()));
            let _ = fs::remove_file(&sock);
            fs::write(trace_log(&sock), "").unwrap();
            let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (opening, notes) = (opening.to_string(), seen.clone());
            std::thread::spawn(move || {
                let (mut s, _) = listener.accept().unwrap();
                s.write_all(opening.as_bytes()).unwrap();
                let mut lines = std::io::BufReader::new(s.try_clone().unwrap()).lines();
                let mut command = String::new();
                while let Some(Ok(line)) = lines.next() {
                    command.push_str(&line);
                    // A command may span lines; no string in one holds a brace.
                    if command.matches('{').count() != command.matches('}').count() {
                        continue;
                    }
                    let mut notes = notes.lock().unwrap();
                    let Some(answer) = reply(&command, notes.len()) else { return };
                    notes.extend(match command.as_str() {
                        c if c.contains("btn") => Some("button"),
                        c if c.matches(r#""value":0"#).count() == 2 => Some("nothing"),
                        c if c.contains("rel") => Some("motion"),
                        _ => None,
                    });
                    drop(notes);
                    command.clear();
                    let _ = s.write_all(answer.as_bytes());
                }
            });
            FakeQemu { sock, seen }
        }

        /// One that traces `packets` as the pointer events come, the motion of each on X, and goes
        /// away after a thousand.
        pub(crate) fn sending(packets: &'static [Option<i32>]) -> (FakeQemu, Qmp) {
            let log = Arc::new(Mutex::new(PathBuf::new()));
            let at = log.clone();
            let q = FakeQemu::new(GREETING, move |command, before| {
                use std::io::Write as _;
                if command.contains("input-send-event")
                    && let Some(Some(x)) = packets.get(before)
                {
                    let mut f = fs::OpenOptions::new().append(true).open(&*at.lock().unwrap()).unwrap();
                    writeln!(f, "ps2_mouse_send_packet 0x5f x {x} y 0 z 0 bs 0x8").unwrap();
                }
                (before < 1000).then(|| ok(command))
            });
            *log.lock().unwrap() = trace_log(&q.sock);
            let qmp = Qmp::connect(&q.sock).unwrap();
            (q, qmp)
        }

        pub(crate) fn seen(&self) -> Vec<&'static str> {
            self.seen.lock().unwrap().clone()
        }
    }

    impl Drop for FakeQemu {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.sock);
            let _ = fs::remove_file(trace_log(&self.sock));
        }
    }

    /// QEMU's answer to a command that works.
    fn ok(command: &str) -> String {
        let traced = command.contains("trace-event-get-state");
        let answer = if traced { r#"[{"name": "an_event", "state": "enabled"}]"# } else { "{}" };
        format!("{{\"return\": {answer}}}\n")
    }

    /// An event before the greeting is skipped, not taken for it; one past the bound fails as a
    /// socket that never greets.
    #[test]
    fn qmp_connect_reads_past_events_to_the_greeting() {
        const RESUME: &str = "{\"timestamp\": {\"seconds\": 1, \"microseconds\": 2}, \"event\": \"RESUME\"}\n";
        let connect = |events: usize| {
            let q = FakeQemu::new(&format!("{}{GREETING}", RESUME.repeat(events)), |c, _| Some(ok(c)));
            Qmp::connect(&q.sock)
        };
        assert!(connect(0).is_ok(), "the ordinary order");
        assert!(connect(1).is_ok(), "an event first");
        assert!(connect(MAX_EVENTS_BEFORE_GREETING).is_ok(), "as many as allowed");
        let e = connect(MAX_EVENTS_BEFORE_GREETING + 1).err().expect("one too many");
        assert!(e.to_string().contains("unexpected QMP greeting"), "{e}");
    }

    #[test]
    fn a_qemu_that_does_not_trace_its_mouse_is_refused() {
        for event in MOUSE_EVENTS {
            for answer in [
                r#"{"return": [{"name": "an_event", "state": "disabled"}]}"#,
                r#"{"return": [{"name": "an_event", "state": "unavailable"}]}"#,
                r#"{"error": {"class": "GenericError", "desc": "unknown event"}}"#,
            ] {
                let q = FakeQemu::new(GREETING, move |command, _| {
                    Some(if command.contains(event) { format!("{answer}\n") } else { ok(command) })
                });
                let e = Qmp::connect(&q.sock).err().unwrap_or_else(|| panic!("{event}: {answer} accepted")).to_string();
                assert!(e.contains(event), "{e}");
            }
        }
    }

    #[test]
    fn settle_sends_empty_motion_until_a_packet_carries_the_rest() {
        let (q, mut qmp) = FakeQemu::sending(&[Some(127), None, None, Some(73)]);
        qmp.send_motion(200, 0).unwrap();
        qmp.settle().unwrap();
        assert_eq!(q.seen(), ["motion", "nothing", "nothing", "nothing"]);
        qmp.settle().unwrap();
        assert_eq!(q.seen().len(), 4, "nothing is held");
    }

    #[test]
    fn settle_gives_up_by_name_where_no_packet_comes() {
        let (q, mut qmp) = FakeQemu::sending(&[Some(127)]);
        qmp.send_motion(200, 0).unwrap();
        let e = qmp.settle_within(Duration::from_millis(50)).expect_err("given up").to_string();
        assert!(e.contains("still holds pointer input") && e.contains(trace_log(&q.sock).to_str().unwrap()), "{e}");
    }

    #[test]
    fn settle_sends_nothing_where_the_guest_has_no_ps2_mouse() {
        let (q, mut qmp) = FakeQemu::sending(&[]);
        qmp.send_motion(200, 0).unwrap();
        qmp.settle().unwrap();
        assert_eq!(q.seen(), ["motion"]);
    }

    #[test]
    fn a_button_waits_before_it_and_after() {
        let (q, mut qmp) = FakeQemu::sending(&[Some(127), Some(73), None, Some(0)]);
        qmp.send_motion(200, 0).unwrap();
        qmp.send_button("left", true).unwrap();
        assert_eq!(q.seen(), ["motion", "nothing", "button", "nothing"]);
    }
}
