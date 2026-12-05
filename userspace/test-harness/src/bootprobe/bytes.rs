//! Programs that speak bytes meeting programs that speak the typed stream: the shell's two
//! adapters, run as stages, and the shell placing them.

use super::std_programs::{Given, Ran, failed, run_given};
use super::*;
use alloc::vec::Vec;
use libkern::abi::EXIT_NORMAL;
use libos::Notify;
use libstream::wire::{Record, Schema, StreamFlags, TypeModifiers, TypeTag, Value};
use libstream::{Item, TableReader, TableWriter};

pub(super) fn zero(kind: u32, code: i32) -> bool {
    (kind, code) == (EXIT_NORMAL, 0)
}

/// `program` fed `messages` on its stdin, which then closes.
fn fed(root: Root<'_>, notify: &Handle<Notify, Only>, program: &str, messages: &[&[u8]]) -> Option<Ran> {
    fed_to_end(root, notify, program, messages, 0)
}

/// [`fed`], ending with `code`.
fn fed_to_end(
    root: Root<'_>,
    notify: &Handle<Notify, Only>,
    program: &str,
    messages: &[&[u8]],
    code: i32,
) -> Option<Ran> {
    let given = Given { stdin: Some(messages), stdin_closes: true, ..Given::default() };
    let path = alloc::format!("/bin/{program}");
    let ends = move |kind, end| (kind, end) == (EXIT_NORMAL, code);
    run_given(root, notify, (&path, &[program], &Record::default()), &given, None, ends)
}

/// **The adapters convert as they read**: `lines` cuts bytes into a table of lines wherever its
/// messages part, invalid UTF-8 replaced; `text` writes a table aligned and a text stream as lines,
/// each fed in pieces that part mid-record.
pub(super) fn the_adapters_convert_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"the adapters: lines wraps bytes as a table, text writes a table as text";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let Some(ran) = fed(root, notify, "lines", &[b"one\ntw", b"o\xff\nthree"]) else {
        return words::verdict_line(WHAT, Some(b"lines did not start"));
    };
    let rows = TableReader::new(&ran.out)
        .ok()
        .filter(|r| r.flags().contains(StreamFlags::TEXT_FALLBACK))
        .map(|mut r| core::iter::from_fn(|| r.next()).collect::<Vec<_>>());
    let line = |s: &str| Ok(Item::Row(alloc::vec![Value::Str(s.into())]));
    let want = alloc::vec![line("one"), line("two\u{fffd}"), line("three"), Ok(Item::End(0))];
    if rows != Some(want) || !ran.ours {
        return failed(WHAT, b"lines: not one text row a line", &ran);
    }
    let schema =
        Schema::new().field("name", TypeTag::String, TypeModifiers::NONE).field("n", TypeTag::Int, TypeModifiers::NONE);
    let mut table = Vec::new();
    let mut tw = TableWriter::new(&mut table);
    let wrote = tw
        .write_schema(StreamFlags::NONE, &schema)
        .and_then(|()| tw.write_row(&[Value::Str("a".into()), Value::Int(1)]))
        .and_then(|()| tw.write_row(&[Value::Str("bcd".into()), Value::Int(22)]))
        .and_then(|()| tw.finish_with_status(0));
    if wrote.is_err() {
        return words::verdict_line(WHAT, Some(b"the table did not encode"));
    }
    let (first, rest) = table.split_at(table.len() - 7);
    let Some(ran) = fed(root, notify, "text", &[first, rest]) else {
        return words::verdict_line(WHAT, Some(b"text did not start"));
    };
    match () {
        _ if ran.out != b"name  n\na     1\nbcd   22\n" => {
            failed(WHAT, b"text: not the table as the shell lays it out", &ran)
        }
        _ if !ran.err.is_empty() || !ran.ours => failed(WHAT, b"text: a diagnostic, or no normal exit", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}

/// **`text` fails on what is not a stream, and on a stream cut short**, which it shows as far as it
/// came: each said on its stderr, and its exit 1.
pub(super) fn text_fails_on_what_is_not_a_whole_stream_test(
    root: Root<'_>,
    notify: Option<&Handle<Notify, Only>>,
) -> bool {
    const WHAT: &[u8] = b"text fails on what is not a stream, and on one cut short";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let Some(ran) = fed_to_end(root, notify, "text", &[b"name  n\n"], 1) else {
        return words::verdict_line(WHAT, Some(b"text did not start"));
    };
    if find(&ran.err, b"text: stdin is not a stream").is_none() || !ran.out.is_empty() || !ran.ours {
        return failed(WHAT, b"bytes: not refused as no stream, ending 1", &ran);
    }
    let schema =
        Schema::new().field("name", TypeTag::String, TypeModifiers::NONE).field("n", TypeTag::Int, TypeModifiers::NONE);
    let mut table = Vec::new();
    let mut tw = TableWriter::new(&mut table);
    let wrote = tw
        .write_schema(StreamFlags::NONE, &schema)
        .and_then(|()| tw.write_row(&[Value::Str("a".into()), Value::Int(1)]));
    if wrote.is_err() {
        return words::verdict_line(WHAT, Some(b"the table did not encode"));
    }
    let Some(ran) = fed_to_end(root, notify, "text", &[&table], 1) else {
        return words::verdict_line(WHAT, Some(b"text did not start"));
    };
    match () {
        _ if ran.out != b"name  n\na     1\n" => failed(WHAT, b"cut short: not shown as far as it came", &ran),
        _ if find(&ran.err, b"text: the stream ended before its end").is_none() || !ran.ours => {
            failed(WHAT, b"cut short: not said, ending 1", &ran)
        }
        _ => words::verdict_line(WHAT, None),
    }
}

/// What nxsh's prompt is typed, a command a line, and what each must show between its own line and
/// the next: every one of its parts, in any order, as a program's stderr may come before its output
/// or after.
const TYPED: &[(&str, &[&str])] = &[
    // A program that writes bytes, its output taken as a table of lines.
    ("std-filter a b c | count", &["\n3\n"]),
    // A file's text fed to a program that reads bytes, its stderr said as a line.
    ("open /system/e-feed.txt | std-filter", &["ONE TWO\n", "std-filter: read 8 bytes"]),
    // Bytes to bytes, a direct pipe; the last shown as it writes.
    ("std-filter a b | std-filter", &["\nA\nB\n", "std-filter: read 4 bytes"]),
    ("std-filter x y", &["\nx\ny\n"]),
    // Shown as it wrote, it left no value behind.
    ("$last.value == null", &["\ntrue\n"]),
    // A table into a program that reads bytes: `text` placed between, the table laid out.
    ("list /system | std-filter", &["\nNAME  ", "KIND"]),
    ("$last.status.stages | count", &["\n3\n"]),
    // Bytes into a program that reads a table: `lines` placed between.
    ("std-filter a b | text", &["\na\nb\n"]),
    // `lines` typed by hand: its stdin is bytes, so nothing more is placed.
    ("std-filter a b | lines | count", &["\n2\n"]),
    // The second stage ends first, the first crashing later at its closed stdout: each exit its
    // own.
    ("std-child exit 3 500 | std-filter x", &["\nx\n", "`std-child` crashed"]),
];

/// `screen` without its escape sequences and carriage returns.
pub(super) fn plain(screen: &[u8]) -> Vec<u8> {
    let (mut out, mut i) = (Vec::with_capacity(screen.len()), 0);
    while i < screen.len() {
        match screen[i] {
            0x1b => {
                i += 2;
                while i < screen.len() && !(0x40..=0x7e).contains(&screen[i]) {
                    i += 1;
                }
            }
            b'\r' => {}
            b => out.push(b),
        }
        i += 1;
    }
    out
}

pub(super) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// **The shell places the adapters where a program that speaks bytes meets one that speaks the
/// typed stream**, feeds and takes bytes at its own ends, shows a bytes stage's stderr, and counts
/// the adapters among a chain's stages: nxsh's prompt typed at, at a terminal boot-probe plays.
pub(super) fn the_shell_places_the_adapters_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"the shell meets programs that speak bytes, at its prompt";
    const FEED: &str = "/system/e-feed.txt";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    if libfs::write(root, FEED, b"one two\n").is_err() {
        return words::verdict_line(WHAT, Some(b"its file was not written"));
    }
    let lines: Vec<Vec<u8>> = TYPED.iter().map(|(line, _)| [line.as_bytes(), b"\r"].concat()).collect();
    let keys: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
    let given = Given { terminal: Some(&[]), keys: Some(&keys), ..Given::default() };
    let env = super::std_io::env_of(&[("PWD", "/system"), ("HOME", "/system")], &["/bin"]);
    let ran = run_given(root, notify, ("/bin/nxsh", &["nxsh"], &env), &given, None, zero);
    let removed = libfs::remove_entry(root, FEED).is_ok();
    let Some(mut ran) = ran else { return words::verdict_line(WHAT, Some(b"nxsh did not start")) };
    // Its stdout is empty, as a shell's: what a failure prints is the screen.
    ran.out = plain(&ran.screen);
    let screen = &ran.out;
    let mut at = 0;
    for (i, (line, shows)) in TYPED.iter().enumerate() {
        let Some(start) = find(&screen[at..], line.as_bytes()).map(|p| at + p + line.len()) else {
            return failed(WHAT, line.as_bytes(), &ran);
        };
        let next = TYPED.get(i + 1).and_then(|(l, _)| find(&screen[start..], l.as_bytes())).map(|p| start + p);
        let shown = &screen[start..next.unwrap_or(screen.len())];
        if let Some(missing) = shows.iter().find(|s| find(shown, s.as_bytes()).is_none()) {
            return failed(WHAT, missing.as_bytes(), &ran);
        }
        at = start;
    }
    match () {
        _ if !ran.ours => failed(WHAT, b"nxsh did not end 0 at Ctrl-D", &ran),
        _ if !removed => failed(WHAT, b"its file was not removed", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}
