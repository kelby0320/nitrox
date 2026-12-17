//! **A page rendered by Blitz**: `blitz-render` paints its own page at AVX2 from the faces in
//! `/system/fonts`. This passes its lines on to the serial line, where `test-qemu` holds its hash to
//! the host's render of the same program.

use super::std_programs::{Given, failed, run_given};
use super::*;
use libkern::abi::EXIT_NORMAL;
use libos::Notify;
use libstream::wire::Record;

/// The lines `blitz-render` prints, each of which it must.
const LINES: [&[u8]; 4] =
    [b"blitz-render: pixels ", b"blitz-render: bands ", b"blitz-render: took ", b"blitz-render: peak "];

pub(super) fn a_page_renders_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"a page renders, Blitz on the CPU";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let argv = ["blitz-render", "--simd", "avx2", "/system/fonts", "-", "-"];
    let started = ("/bin/blitz-render", &argv[..], &Record::default());
    let zero = |kind, code| (kind, code) == (EXIT_NORMAL, 0);
    let Some(ran) = run_given(root, notify, started, &Given::default(), None, zero) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    for line in ran.out.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        Line::new().s(b"boot-probe: ").s(line).end();
    }
    let has = |want: &[u8]| ran.out.windows(want.len()).any(|w| w == want);
    match () {
        _ if !ran.ours => failed(WHAT, b"no normal exit with 0", &ran),
        _ if !LINES.iter().all(|line| has(line)) => failed(WHAT, b"not its four lines", &ran),
        _ if !ran.err.is_empty() => failed(WHAT, b"stderr written", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}
