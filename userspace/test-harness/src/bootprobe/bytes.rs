//! Programs that speak bytes meeting programs that speak the typed stream: the shell's two
//! adapters, run as stages, and the shell placing them.

use super::std_programs::{Given, Ran, failed, run_given};
use super::*;
use libkern::abi::EXIT_NORMAL;
use libos::Notify;
use libstream::wire::{Record, Schema, StreamFlags, TypeModifiers, TypeTag, Value};
use libstream::{Item, TableReader, TableWriter};

fn zero(kind: u32, code: i32) -> bool {
    (kind, code) == (EXIT_NORMAL, 0)
}

/// `program` fed `messages` on its stdin, which then closes.
fn fed(root: Root<'_>, notify: &Handle<Notify, Only>, program: &str, messages: &[&[u8]]) -> Option<Ran> {
    let given = Given { stdin: Some(messages), stdin_closes: true, ..Given::default() };
    let path = alloc::format!("/bin/{program}");
    run_given(root, notify, (&path, &[program], &Record::default()), &given, None, zero)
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
