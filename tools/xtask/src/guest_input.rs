//! Keys and clicks sent to the guest, each waited on until it is seen to land.

use crate::*;

/// The compositor's line for a press at `(x, y)`, up to the window it went to: **a receipt that
/// ended in `y` would be met by every `y` it starts**.
pub(crate) fn press_line(x: i32, y: i32) -> String {
    format!("compositor: press at x={x} y={y} win=")
}

/// Position the pointer, click, and **confirm where the press landed**, retrying if none did. **One
/// that landed elsewhere is an error**: it has acted, and a click again would undo a *toggle*.
/// `Qmp::pointer` remembers a confirmed press, so clicks walk instead of re-pinning with a burst
/// that overruns the guest's input ring. Answers the window pressed: an id, or `none`.
pub(crate) fn click_at(qmp: &mut Qmp, session: &mut Session, x: i32, y: i32) -> R<String> {
    click_with(qmp, session, "left", (x, y), PER_ATTEMPT)
}

/// [`click_at`] with the right button: a context menu's gesture, confirmed as a click is.
pub(crate) fn right_click_at(qmp: &mut Qmp, session: &mut Session, x: i32, y: i32) -> R<String> {
    click_with(qmp, session, "right", (x, y), PER_ATTEMPT)
}

const PER_ATTEMPT: std::time::Duration = std::time::Duration::from_secs(10);

fn click_with(
    qmp: &mut Qmp,
    session: &mut Session,
    button: &str,
    (x, y): (i32, i32),
    per_attempt: std::time::Duration,
) -> R<String> {
    const ATTEMPTS: u32 = 3;
    for attempt in 1..=ATTEMPTS {
        let from = session.transcript().len();
        move_pointer_to(qmp, x, y)?;
        qmp.send_button(button, true)?;
        qmp.send_button(button, false)?;
        if session.expect_within(&press_line(x, y), per_attempt)? {
            qmp.pointer = Some((x, y));
            // This does not wait for the release: that wait made the drag step below fail
            // deterministically, one serial line later.
            return session.rest_of_line();
        }
        qmp.pointer = None;
        println!("  note: the press did not land at ({x}, {y}) on attempt {attempt}/{ATTEMPTS}");
        if let Some(line) = session.transcript()[from..].lines().find(|l| l.contains("compositor: press at x=")) {
            return Err(format!("a click at ({x}, {y}) landed elsewhere, and has acted: {line}").into());
        }
        session.skip_to_end()?;
    }
    Err(format!(
        "the pointer never reached ({x}, {y}) in {ATTEMPTS} attempts. Injection is relative and \
         unacknowledged, so anything that eats a delta leaves a permanent offset. Since \
         2026-08-26 `input-server` carries the motion of an undeliverable batch forward instead \
         of discarding it, and `burst_holds_its_position` gates that — so a failure here is \
         more likely a mis-aimed click than lost movement. Check that gate's verdict first, \
         then look for `input batch DROPPED (SYN_DROPPED)` in the transcript. Not motion QEMU \
         held: a press waits for it to be sent (`Qmp::settle`)"
    )
    .into())
}

/// Press the left button at `(x, y)` and wait until it lands: QEMU's USB mouse folds motion sent
/// after a press into the press's own report, whose motion the press comes after.
pub(crate) fn press_at(qmp: &mut Qmp, session: &mut Session, x: i32, y: i32) -> R<()> {
    move_pointer_to(qmp, x, y)?;
    qmp.send_button("left", true)?;
    session.expect(&press_line(x, y))
}

/// Inject a burst of motion across a full-screen repaint and check that none of it was lost. The
/// assertion is arithmetic: every delta is known, the start is pinned in a corner, and the
/// compositor reports where a press landed. The burst is sent as fast as QMP accepts it, right
/// after a desktop switch, so it is faster than the guest can drain.
pub(crate) fn burst_holds_its_position(
    qmp: &mut Qmp,
    session: &mut Session,
    chord: &dyn Fn(&mut Qmp, bool, &str) -> R<()>,
) -> R<()> {
    // Pinned **without a click to confirm it**: the clamp makes the corner certain, and the corner
    // is on the bottom bar, where a click opens the overview.
    let screen = qmp.screen.ok_or("burst_holds_its_position: the screen's size is unset")?;
    let corner = screen.corner();
    for _ in 0..screen.pin_motions() {
        qmp.send_motion(100, 100)?;
    }
    qmp.pointer = Some(corner);
    // Let that drain: the chord below is a key, and an overflow may drop a key (`SYN_DROPPED`),
    // where motion is recovered. Settled too, or the burst's first motion takes what QEMU held.
    std::thread::sleep(std::time::Duration::from_millis(500));
    qmp.settle()?;

    // Up and left, inside the screen all the way: a clamp would hide the loss this looks for.
    const K: i32 = 120;
    const DX: i32 = -6;
    const DY: i32 = -3;
    let want = (corner.0 + K * DX, corner.1 + K * DY);

    // To desktop 1, as switching to the desktop already showing says nothing. **The motion goes in
    // immediately after the chord, not after the acknowledgement**, which comes after the stall the
    // burst must land in; placed there, this gate passed against an `input-server` that discards
    // motion. It is safe for the chord, whose keys are queued first: a full ring refuses the last.
    chord(qmp, false, "1")?;
    for _ in 0..K {
        qmp.send_motion(DX, DY)?;
    }
    session.expect("desktop-shell: switched to ")?;

    // Settle before reading: the click that reads the position is a *button*, droppable like any
    // other.
    std::thread::sleep(std::time::Duration::from_millis(500));

    // Not `click_at`, whose retry would correct for the bug under test.
    qmp.send_button("left", true)?;
    qmp.send_button("left", false)?;
    if session.expect_within(&press_line(want.0, want.1), std::time::Duration::from_secs(20))? {
        qmp.pointer = Some(want);
        println!("  ok: {K} motions across a full-screen repaint arrived to the pixel");
        return Ok(());
    }
    qmp.pointer = None;
    Err(format!(
        "input gate FAILED: {K} injected motions of ({DX}, {DY}) from {corner:?} did not put \
         the cursor at ({}, {}). A relative delta that does not arrive cannot be recovered — \
         `input-server` must carry the motion of an undeliverable batch forward and re-emit it, \
         rather than counting it as a `SYN_DROPPED` gap. Look for `input batch DROPPED` in the \
         transcript: a gap here means the compositor was busy and the deferral did not cover it",
        want.0, want.1
    )
    .into())
}

/// Type a line into a windowed terminal, then Enter. **Paced by a delay, not a receipt**: the
/// terminal's echo goes into its grid, rendered under `test-harness` only, and a dropped PS/2 batch
/// eats a keystroke.
pub(crate) fn type_at_terminal(qmp: &mut Qmp, line: &str) -> R<()> {
    // **A bare Enter first**: `ESC` is the meta prefix and eats the next byte, and an Escape
    // pressed to dismiss a menu reaches the terminal when no popup is open (`desktop` becomes
    // `esktop`).
    std::thread::sleep(PER_KEY);
    press(qmp, "ret")?;
    type_text(qmp, line)?;
    std::thread::sleep(PER_KEY);
    press(qmp, "ret")?;
    Ok(())
}

const PER_KEY: std::time::Duration = std::time::Duration::from_millis(40);

/// Type `text` and nothing else. **The wait comes before each key, including the first**: the
/// first character after a click that repaints was swallowed.
pub(crate) fn type_text(qmp: &mut Qmp, text: &str) -> R<()> {
    for c in text.chars() {
        std::thread::sleep(PER_KEY);
        let (qcode, shift) = qcode_for(c)?;
        if shift {
            qmp.send_key("shift", true)?;
        }
        press(qmp, &qcode)?;
        if shift {
            qmp.send_key("shift", false)?;
        }
    }
    Ok(())
}

/// **Type an answer at a prompt a program is waiting at, then Enter**, like [`type_at_terminal`]
/// but with no leading Enter, which at a prompt would be an empty answer.
pub(crate) fn type_answer(qmp: &mut Qmp, text: &str) -> R<()> {
    type_text(qmp, text)?;
    std::thread::sleep(PER_KEY);
    press(qmp, "ret")?;
    Ok(())
}

pub(crate) fn press(qmp: &mut Qmp, qcode: &str) -> R<()> {
    qmp.send_key(qcode, true)?;
    qmp.send_key(qcode, false)?;
    Ok(())
}

/// **`boot-probe`'s verdict, `PASS`**, waited for up to a minute. Only `test-qemu` exits on it, so
/// a gate that never read it passed while the probe failed. Read from the transcript, not with
/// `expect`, which would consume what the gate waits for next, and as a whole line.
pub(crate) fn expect_probe_pass(s: &Session) -> R<()> {
    const VERDICT: &str = "boot-probe: test-harness verdict ";
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let t = s.transcript();
        if t.lines().any(|l| l.contains("boot-probe: test-harness verdict PASS")) {
            return Ok(());
        }
        if t.lines().any(|l| l.contains("boot-probe: test-harness verdict FAIL")) {
            let failed: Vec<&str> = t.lines().filter(|l| l.contains("boot-probe:") && l.contains("FAIL")).collect();
            return Err(format!("boot-probe failed on this machine: {}", failed.join(" | ")).into());
        }
        if std::time::Instant::now() > deadline {
            return Err(format!("no `{VERDICT}…` line within a minute of the gate's end").into());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// **The PS/2 keyboard's lights since the kernel reset it**, from QEMU's `ps2_set_ledstate` trace,
/// in PS/2's order (Scroll Lock bit 0, Num Lock bit 1, Caps Lock bit 2), starting with the reset's
/// zero. The firmware sets its own lights first, so only what follows the last reset counts.
fn ps2_lights(log: &Path) -> Vec<u8> {
    ps2_lights_in(&fs::read_to_string(log).unwrap_or_default())
}

/// [`ps2_lights`] of the trace's text: **the value is the line's last word**, as the event's name
/// holds `ledstate` too.
pub(crate) fn ps2_lights_in(text: &str) -> Vec<u8> {
    let mut lights = Vec::new();
    for line in text.lines() {
        if line.contains("ps2_reset_keyboard") {
            lights.clear();
        } else if line.contains("ps2_set_ledstate")
            && let Some(v) = line.rsplit(' ').next().and_then(|v| v.parse().ok())
        {
            lights.push(v);
        }
    }
    lights
}

/// Wait until the keyboard's lights since its reset are **exactly** `want`, so a write too many
/// fails here rather than passing as the next step's value.
pub(crate) fn wait_ps2_lights(log: &Path, want: &[u8], what: &str) -> R<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let got = ps2_lights(log);
        if got == want {
            println!("  ok: {what}: the keyboard's lights went {want:?}");
            return Ok(());
        }
        if std::time::Instant::now() > deadline {
            return Err(format!(
                "{what}: the PS/2 keyboard's lights since the kernel reset it are {got:?}, not \
                 {want:?} (PS/2's order: 2 is Num Lock, 4 Caps Lock)"
            )
            .into());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// **Press `qcode` at a terminal**, with Shift if `shift`, and wait for its grid to show `line`
/// followed by `shows`. **A row is reported with its trailing blanks trimmed**, so a space is
/// waited for as the row before it.
pub(crate) fn key_echoed(
    qmp: &mut Qmp,
    session: &mut Session,
    line: &mut String,
    qcode: &str,
    shift: bool,
    shows: &str,
) -> R<()> {
    if shift {
        qmp.send_key("shift", true)?;
    }
    press(qmp, qcode)?;
    if shift {
        qmp.send_key("shift", false)?;
    }
    line.push_str(shows);
    session.expect(&format!("nxterm: grid> {}", line.trim_end()))?;
    Ok(())
}

/// The QMP key code for `c`, and whether it needs shift held. A silently dropped character makes a
/// *different command*.
pub(crate) fn qcode_for(c: char) -> R<(String, bool)> {
    let s = |t: &str, shift: bool| Ok((t.to_string(), shift));
    match c {
        'a'..='z' => s(&c.to_string(), false),
        'A'..='Z' => s(&c.to_ascii_lowercase().to_string(), true),
        '0'..='9' => s(&c.to_string(), false),
        ' ' => s("spc", false),
        '-' => s("minus", false),
        '_' => s("minus", true),
        '/' => s("slash", false),
        '.' => s("dot", false),
        ',' => s("comma", false),
        '"' => s("apostrophe", true),
        '\'' => s("apostrophe", false),
        '(' => s("9", true),
        ')' => s("0", true),
        '|' => s("backslash", true),
        '\\' => s("backslash", false),
        '{' => s("bracket_left", true),
        '}' => s("bracket_right", true),
        ':' => s("semicolon", true),
        other => Err(format!(
            "no qcode for {other:?} — add one to `qcode_for` rather than letting a command line \
             lose a character"
        )
        .into()),
    }
}

/// Type `text` at the greeter, one character at a time, waiting for each redraw: a word injected at
/// once outruns a client that repaints between keystrokes.
pub(crate) fn type_at_greeter(qmp: &mut Qmp, session: &mut Session, text: &str) -> R<()> {
    for c in text.chars() {
        let qcode = match c {
            'a'..='z' => {
                let mut s = String::new();
                s.push(c);
                s
            }
            '0'..='9' => c.to_string(),
            ' ' => "spc".to_string(),
            '-' => "minus".to_string(),
            other => {
                return Err(format!(
                    "check-login cannot type {other:?}: add its qcode to `type_at_greeter`. \
                     The demo credentials are lowercase, digits, space and hyphen; a new one \
                     outside that set needs a mapping rather than a silent skip"
                )
                .into());
            }
        };
        press(qmp, &qcode)?;
        // The redraw is the receipt. **One receipt is not one keystroke**: the greeter presents
        // once per drained batch, so the loop can run a receipt ahead; this is pacing, not
        // acknowledgement.
        session.expect("desktop-session-mgr: greeter redraw ")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::qmp::tests::FakeQemu;
    use crate::session::tests::scripted;
    use std::time::Duration;

    /// A click at (60, 12), its guest saying `line` over and over, and how many buttons were sent.
    fn click_answered_by(line: &str) -> (R<String>, usize) {
        let (q, mut qmp) = FakeQemu::sending(&[]);
        qmp.pointer = Some((60, 12));
        let script = format!("while :; do echo '{line}'; sleep 0.05; done");
        let (_alone, mut session) = scripted(&script, "click-in-a-test");
        let hit = click_with(&mut qmp, &mut session, "left", (60, 12), Duration::from_millis(500));
        (hit, q.seen().iter().filter(|e| **e == "button").count())
    }

    #[test]
    fn a_click_answers_the_window_it_pressed() {
        for (line, window) in [
            ("compositor: press at x=60 y=12 win=3", "3"),
            ("compositor: press at x=60 y=12 win=24", "24"),
            ("compositor: press at x=60 y=12 win=none", "none"),
        ] {
            let (hit, buttons) = click_answered_by(line);
            assert_eq!((hit.unwrap().as_str(), buttons), (window, 2));
        }
    }

    #[test]
    fn a_click_that_lands_off_its_point_fails_and_is_not_tried_again() {
        for at in ["x=62 y=12", "x=60 y=120", "x=60 y=1", "x=160 y=12"] {
            let (hit, buttons) = click_answered_by(&format!("compositor: press at {at} win=3"));
            let e = hit.expect_err(at).to_string();
            assert!(e.contains("landed elsewhere") && e.contains(at), "{e}");
            assert_eq!(buttons, 2, "{at}: one click");
        }
    }
}
