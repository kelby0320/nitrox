//! QEMU's trace of its PS/2 mouse: whether it has sent the guest all that a gate injected.
//!
//! The device queues four packets and **holds** what does not fit until the next injected event:
//! motion adds up, and a press and its release cancel out. It cannot be asked what it holds.

use crate::*;

/// The most motion one packet carries on an axis (`hw/input/ps2.c`): a packet under it on both
/// carried all there was.
const CLAMP: i32 = 127;

/// A reader of the trace, from where it last read.
pub(crate) struct MouseTrace {
    log: PathBuf,
    read: u64,
    state: State,
}

struct State {
    /// The guest has been sent a packet since the machine's reset: it has a PS/2 mouse, and reads it.
    in_use: bool,
    /// Everything injected has been sent.
    sent: bool,
}

impl MouseTrace {
    /// The trace QEMU was told to write to `log`, which it makes as it starts.
    pub(crate) fn new(log: PathBuf) -> R<MouseTrace> {
        if !log.exists() {
            let at = log.display();
            return Err(
                format!("QEMU writes no trace to {at}: it needs `qmp_args`, and the `log` trace backend").into()
            );
        }
        Ok(MouseTrace { log, read: 0, state: State { in_use: false, sent: true } })
    }

    /// An event is about to be injected: only a packet traced from here says it was sent.
    pub(crate) fn injecting(&mut self) -> R<()> {
        self.catch_up()?;
        self.state.sent = false;
        Ok(())
    }

    /// Whether QEMU holds nothing of what was injected. Always, where the guest has no PS/2 mouse.
    pub(crate) fn all_sent(&mut self) -> R<bool> {
        self.catch_up()?;
        Ok(!self.state.in_use || self.state.sent)
    }

    pub(crate) fn log(&self) -> &Path {
        &self.log
    }

    fn catch_up(&mut self) -> R<()> {
        use std::io::{Read as _, Seek as _};
        let mut f = fs::File::open(&self.log)?;
        f.seek(std::io::SeekFrom::Start(self.read))?;
        let mut new = Vec::new();
        f.read_to_end(&mut new)?;
        // Whole lines only: the rest is read once it is written.
        let whole = new.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        self.read += whole as u64;
        for line in String::from_utf8_lossy(&new[..whole]).lines() {
            self.state.line(line)?;
        }
        Ok(())
    }
}

impl State {
    fn line(&mut self, line: &str) -> R<()> {
        if line.contains("ps2_mouse_reset ") {
            self.in_use = false;
        } else if line.contains("ps2_mouse_send_packet") {
            // Skipped, it would read as no mouse to wait for.
            let (x, y) = packet(line).ok_or_else(|| format!("QEMU's mouse trace is worded another way: {line:?}"))?;
            self.in_use = true;
            self.sent = x.abs() < CLAMP && y.abs() < CLAMP;
        }
        Ok(())
    }
}

/// The motion of a packet's line, `ps2_mouse_send_packet 0x… x 5 y -3 z 0 bs 0x28`.
fn packet(line: &str) -> Option<(i32, i32)> {
    let mut words = line.split_once("ps2_mouse_send_packet ")?.1.split_whitespace().skip(1);
    let mut axis = |name: &str| (words.next()? == name).then(|| words.next()?.parse().ok())?;
    Some((axis("x")?, axis("y")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESET: &str = "ps2_mouse_reset 0x5ff63e2f6878";

    fn sent(x: i32, y: i32) -> String {
        format!("ps2_mouse_send_packet 0x5ff63e2f6878 x {x} y {y} z 0 bs 0x8")
    }

    /// A trace file holding `text`, removed when it is dropped.
    struct Log(PathBuf);

    impl Log {
        fn holding(text: &str) -> Log {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("xtask-mouse-{}-{n}.trace", std::process::id()));
            fs::write(&path, text).unwrap();
            Log(path)
        }

        fn append(&self, text: &str) {
            use std::io::Write as _;
            fs::OpenOptions::new().append(true).open(&self.0).unwrap().write_all(text.as_bytes()).unwrap();
        }
    }

    impl Drop for Log {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_packet_under_the_clamp_carried_all_there_was() {
        for (x, y, all) in
            [(0, 0, true), (126, -126, true), (127, 0, false), (-127, 0, false), (0, 127, false), (5, -127, false)]
        {
            let log = Log::holding(&format!("{RESET}\n"));
            let mut t = MouseTrace::new(log.0.clone()).unwrap();
            t.injecting().unwrap();
            log.append(&format!("{}\n", sent(x, y)));
            assert_eq!(t.all_sent().unwrap(), all, "a packet of ({x}, {y})");
        }
    }

    #[test]
    fn only_a_packet_after_the_event_says_it_was_sent() {
        let log = Log::holding(&format!("{RESET}\n{}\n", sent(0, 0)));
        let mut t = MouseTrace::new(log.0.clone()).unwrap();
        assert!(t.all_sent().unwrap(), "nothing injected");
        t.injecting().unwrap();
        assert!(!t.all_sent().unwrap(), "the packet was there before");
        log.append(&format!("{}\nps2_mouse_send_packet 0x5ff63e2f6878 x 2 y", sent(127, 0)));
        assert!(!t.all_sent().unwrap(), "two pixels are held, or their line is half written");
        log.append(" 0 z 0 bs 0x8\n");
        assert!(t.all_sent().unwrap());
    }

    #[test]
    fn a_guest_with_no_ps2_mouse_is_not_waited_for() {
        let log = Log::holding("");
        let mut t = MouseTrace::new(log.0.clone()).unwrap();
        t.injecting().unwrap();
        assert!(t.all_sent().unwrap(), "no packet was ever sent");
        log.append(&format!("{RESET}\n{}\n", sent(100, 0)));
        t.injecting().unwrap();
        assert!(!t.all_sent().unwrap(), "now one was");
        log.append(&format!("{RESET}\n"));
        assert!(t.all_sent().unwrap(), "the machine was reset, and reads no mouse yet");
    }

    #[test]
    fn a_trace_qemu_does_not_write_is_refused() {
        let gone = { Log::holding("").0.clone() };
        let e = MouseTrace::new(gone).err().expect("refused").to_string();
        assert!(e.contains("qmp_args") && e.contains("`log` trace backend"), "{e}");
    }

    #[test]
    fn a_packet_worded_another_way_is_an_error() {
        for line in
            [" 0x5f dx 127 dy 0 dz 0 bs 0x8", " 0x5f x 127 dy 0", " 0x5f x 127", " 0x5f x many y 0", ": x 127 y 0"]
        {
            let log = Log::holding(&format!("{RESET}\nps2_mouse_send_packet{line}\n"));
            let mut t = MouseTrace::new(log.0.clone()).unwrap();
            let e = t.all_sent().err().unwrap_or_else(|| panic!("{line:?} was passed over")).to_string();
            assert!(e.contains(line), "{e}");
        }
    }
}
