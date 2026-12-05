use super::*;
use crate::table::{Item, TableReader, TableWriter};
use crate::wire::{TypeModifiers, TypeTag};
use alloc::string::ToString;
use alloc::vec;

fn cut(pushes: &[&[u8]]) -> (Vec<String>, Option<String>) {
    let (mut lines, mut cut) = (Vec::new(), Lines::default());
    for bytes in pushes {
        cut.push(bytes, &mut |line| lines.push(line));
    }
    (lines, cut.finish())
}

/// A stream of `rows` under `schema`, ending with `status`.
fn stream(flags: StreamFlags, schema: &Schema, rows: &[Vec<Value>], status: i32) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut tw = TableWriter::new(&mut buf);
    tw.write_schema(flags, schema).unwrap();
    for row in rows {
        tw.write_row(row).unwrap();
    }
    tw.finish_with_status(status).unwrap();
    buf
}

fn one(name: &str, ty: TypeTag) -> Schema {
    Schema::new().field(name, ty, TypeModifiers::NULLABLE)
}

fn s(text: &str) -> Value {
    Value::Str(text.to_string())
}

#[test]
fn bytes_are_cut_into_lines_wherever_their_pushes_part() {
    assert_eq!(cut(&[b"ab", b"c\nd", b"\n", b"e"]), (vec!["abc".into(), "d".into()], Some("e".into())));
    assert_eq!(cut(&[b"\n\n"]), (vec!["".into(), "".into()], None), "empty lines are lines");
    assert_eq!(cut(&[b"a\r\nb\rc\n"]).0, vec!["a".to_string(), "b\rc".into()], "a CR ends a line before a LF");
    assert_eq!(cut(&[b"a\r", b"\nb\r"]), (vec!["a".to_string()], Some("b\r".into())), "wherever the push parts");
    assert_eq!(cut(&[b"a\xffb\n"]).0, vec!["a\u{fffd}b".to_string()], "invalid UTF-8 replaced");
    assert_eq!(cut(&[]), (vec![], None));
}

#[test]
fn a_line_is_cut_at_its_bound() {
    let whole = [vec![b'x'; LINE_MAX], b"\n".to_vec()].concat();
    let (lines, last) = cut(&[&whole]);
    assert_eq!((lines.len(), lines[0].len(), last), (1, LINE_MAX, None), "at the bound, whole");
    let over = [vec![b'x'; LINE_MAX + 1], b"\n".to_vec()].concat();
    let (lines, _) = cut(&[&over[..LINE_MAX - 1], &over[LINE_MAX - 1..]]);
    assert_eq!(lines.iter().map(String::len).collect::<Vec<_>>(), vec![LINE_MAX, 1], "past it, cut");
}

#[test]
fn a_stream_decodes_the_same_a_byte_at_a_time() {
    let schema =
        Schema::new().field("n", TypeTag::Int, TypeModifiers::NONE).field("s", TypeTag::String, TypeModifiers::NONE);
    let bytes = stream(StreamFlags::NONE, &schema, &[vec![Value::Int(1), s("one")], vec![Value::Int(2), s("two")]], 3);
    let mut whole = Decoder::default();
    whole.push(&bytes);
    let all: Vec<Event> = core::iter::from_fn(|| whole.next()).map(Result::unwrap).collect();
    let mut trickle = (Decoder::default(), Vec::new());
    for b in &bytes {
        trickle.0.push(core::slice::from_ref(b));
        while let Some(event) = trickle.0.next() {
            trickle.1.push(event.unwrap());
        }
    }
    assert_eq!(trickle.1, all);
    assert_eq!(all.len(), 4);
    assert_eq!((&all[0], &all[3]), (&Event::Header(StreamFlags::NONE, schema), &Event::End(3)));
    assert!(whole.ended() && trickle.0.ended());
}

#[test]
fn a_stream_cut_short_has_not_ended_and_one_that_is_not_one_fails_once() {
    let bytes = stream(StreamFlags::NONE, &one("n", TypeTag::Int), &[vec![Value::Int(1)]], 0);
    let mut short = Decoder::default();
    short.push(&bytes[..bytes.len() - 1]);
    while short.next().is_some() {}
    assert!(!short.ended());
    assert!(!short.untouched());
    let mut none = Decoder::default();
    none.push(&[]);
    assert!(none.untouched() && none.next().is_none() && !none.ended(), "no byte at all is no stream");
    let mut one = Decoder::default();
    one.push(&bytes[..1]);
    assert!(one.next().is_none() && !one.untouched(), "a byte is the start of one");
    let mut bad = Decoder::default();
    bad.push(b"TSM2 and the rest");
    assert_eq!(bad.next(), Some(Err(WireError::BadMagic)));
    assert_eq!((bad.next(), bad.ended()), (None, false));
}

#[test]
fn an_item_unfinished_past_its_bound_is_refused() {
    let schema = one("s", TypeTag::String);
    let head = stream(StreamFlags::NONE, &schema, &[], 0);
    let header = head.len() - 5;
    let record = |n: usize| {
        let whole = stream(StreamFlags::NONE, &schema, &[vec![s(&"x".repeat(n))]], 0);
        whole[header..whole.len() - 5].to_vec()
    };
    let overhead = record(0).len();
    for (pending, refused) in [(PENDING_MAX, false), (PENDING_MAX + 1, true)] {
        let r = record(pending + 1 - overhead);
        let mut d = Decoder::default();
        d.push(&head[..header]);
        assert!(matches!(d.next(), Some(Ok(Event::Header(..)))));
        d.push(&r[..r.len() - 1]);
        assert_eq!(d.next().map(|e| e.is_err()), refused.then_some(true), "{pending} bytes waiting");
    }
}

#[test]
fn a_text_stream_and_a_column_are_written_a_line_a_row_as_they_come() {
    let mut text = (Text::default(), Vec::new());
    text.0.take(Event::Header(StreamFlags::TEXT_FALLBACK, one("line", TypeTag::String)), &mut text.1);
    text.0.take(Event::Row(vec![s("first")]), &mut text.1);
    assert_eq!(text.1, b"first\n", "before the stream ends");
    text.0.take(Event::Row(vec![Value::Null]), &mut text.1);
    text.0.take(Event::End(0), &mut text.1);
    assert_eq!(text.1, b"first\n\n", "a null cell a blank line");
    let numbers = stream(StreamFlags::NONE, &one("n", TypeTag::Int), &[vec![Value::Int(1)], vec![Value::Int(22)]], 0);
    assert_eq!(text_of(&numbers).unwrap(), b"1\n22\n", "one column: no header");
    let schema =
        Schema::new().field("a", TypeTag::String, TypeModifiers::NONE).field("b", TypeTag::Int, TypeModifiers::NONE);
    let claimed = stream(StreamFlags::TEXT_FALLBACK, &schema, &[vec![s("x"), Value::Int(1)]], 0);
    assert_eq!(text_of(&claimed).unwrap(), b"a  b\nx  1\n", "two columns flagged as text: a table still");
}

#[test]
fn a_table_is_laid_out_as_the_shell_shows_it_once_it_ends() {
    let schema =
        Schema::new().field("name", TypeTag::String, TypeModifiers::NONE).field("n", TypeTag::Int, TypeModifiers::NONE);
    let rows = [vec![s("a"), Value::Int(1)], vec![s("bcd"), Value::Int(22)]];
    let mut text = (Text::default(), Vec::new());
    text.0.take(Event::Header(StreamFlags::NONE, schema.clone()), &mut text.1);
    text.0.take(Event::Row(rows[0].clone()), &mut text.1);
    text.0
        .take(Event::Error(WireErrorRecord { code: 5, message: "no".into(), field_name: String::new() }), &mut text.1);
    assert!(text.1.is_empty(), "a table waits for its widths; an error is not text");
    text.0.take(Event::Row(rows[1].clone()), &mut text.1);
    text.0.take(Event::End(0), &mut text.1);
    let laid = display::table(&Table { flags: StreamFlags::NONE, schema, rows: rows.to_vec() });
    let mut want = String::new();
    for line in laid.header.iter().chain(&laid.rows) {
        want.push_str(line);
        want.push('\n');
    }
    assert_eq!(String::from_utf8(text.1).unwrap(), want);
    assert!(!want.contains('\x1b'), "uncoloured");
}

#[test]
fn text_of_a_stream_cut_short_is_an_error() {
    let bytes = stream(StreamFlags::TEXT_FALLBACK, &one("line", TypeTag::String), &[vec![s("a")]], 0);
    assert_eq!(text_of(&bytes).unwrap(), b"a\n");
    assert_eq!(text_of(&bytes[..bytes.len() - 1]), Err(WireError::UnexpectedEof));
}

#[test]
fn a_programs_bytes_become_a_text_stream_a_row_a_line() {
    let wrapped = lines_of(b"one\ntwo\xff\nthree").unwrap();
    let mut reader = TableReader::new(&wrapped).unwrap();
    assert!(reader.flags().contains(StreamFlags::TEXT_FALLBACK));
    let rows: Vec<Item> = core::iter::from_fn(|| reader.next()).map(Result::unwrap).collect();
    assert_eq!(
        rows,
        vec![Item::Row(vec![s("one")]), Item::Row(vec![s("two\u{fffd}")]), Item::Row(vec![s("three")]), Item::End(0)]
    );
    assert_eq!(text_of(&wrapped).unwrap(), "one\ntwo\u{fffd}\nthree\n".as_bytes(), "and back, with its newline");
}

#[test]
fn an_error_record_is_an_event_and_an_unknown_record_fails_the_stream() {
    let schema = one("n", TypeTag::Int);
    let mut bytes = Vec::new();
    let mut tw = TableWriter::new(&mut bytes);
    let error = WireErrorRecord { code: 5, message: "no".into(), field_name: String::new() };
    tw.write_schema(StreamFlags::NONE, &schema).unwrap();
    tw.write_error(&error).unwrap();
    tw.write_row(&[Value::Int(1)]).unwrap();
    tw.finish_with_status(0).unwrap();
    let mut d = Decoder::default();
    d.push(&bytes);
    let events: Vec<Event> = core::iter::from_fn(|| d.next()).map(Result::unwrap).collect();
    let want = [Event::Header(StreamFlags::NONE, schema.clone()), Event::Error(error), Event::Row(vec![Value::Int(1)])];
    assert_eq!(events, [&want[..], &[Event::End(0)]].concat());
    assert!(d.ended());
    let head = stream(StreamFlags::NONE, &schema, &[], 0);
    let unknown = [&head[..head.len() - 5], &[0x7f, 0, 0, 0, 0]].concat();
    let mut d = Decoder::default();
    d.push(&unknown);
    assert!(matches!(d.next(), Some(Ok(Event::Header(..)))));
    assert_eq!((d.next(), d.next()), (Some(Err(WireError::BadRecordTag(0x7f))), None));
}

#[test]
fn a_stream_that_fails_past_its_header_has_not_ended() {
    let schema = one("n", TypeTag::Int);
    let head = stream(StreamFlags::NONE, &schema, &[], 0);
    let broken = [&head[..head.len() - 5], &[0x7f, 0, 0, 0, 0]].concat();
    let mut d = Decoder::default();
    d.push(&broken);
    while d.next().is_some() {}
    assert!(!d.ended() && !d.untouched(), "failed, not ended");
    assert_eq!(text_of(&broken), Err(WireError::BadRecordTag(0x7f)));
}

#[test]
fn what_has_been_read_is_let_go_as_more_comes() {
    let schema = one("n", TypeTag::Int);
    let rows: Vec<Vec<Value>> = (0..100).map(|n| vec![Value::Int(n)]).collect();
    let bytes = stream(StreamFlags::NONE, &schema, &rows, 0);
    let (first, rest) = bytes.split_at(bytes.len() * 3 / 4);
    let mut d = Decoder::default();
    d.push(first);
    let mut events: Vec<Event> = core::iter::from_fn(|| d.next()).map(Result::unwrap).collect();
    let read = d.read;
    assert!(read * 2 >= first.len(), "more than half read");
    d.push(rest);
    assert_eq!((d.read, d.buf.len()), (0, first.len() - read + rest.len()), "only what is unread kept");
    events.extend(core::iter::from_fn(|| d.next()).map(Result::unwrap));
    assert_eq!(events.len(), 102);
    assert_eq!(events[101], Event::End(0));
}
