//! **Between the two kinds of stream** (`docs/spec/program-notes.md`): bytes cut into a
//! text-fallback stream of lines, and a typed stream written out as text, each as it comes. The
//! `lines` and `text` coreutils run them as stages; the shell runs them in itself, at its own end
//! of a pipeline.

use alloc::string::String;
use alloc::vec::Vec;

use crate::display;
use crate::table::write_text_fallback;
use crate::wire::{
    ByteSource, REC_DATA, REC_ERROR, REC_TERMINATOR, Result, Schema, StreamFlags, Table, Value, WireError,
    WireErrorRecord, decode_header, read_row_values,
};

/// The longest line kept whole: a longer one is cut into lines this long.
pub const LINE_MAX: usize = 1 << 20;

/// The most bytes a stream may hold unread, waiting for the rest of one item: a record larger is
/// refused `TooLarge`, so a length that lies cannot hold unbounded memory.
pub const PENDING_MAX: usize = 1 << 22;

/// Bytes cut into lines as they come: each line without its newline, or the carriage return and
/// newline that end it, as the shell's `open` cuts a file; invalid UTF-8 replaced.
#[derive(Default)]
pub struct Lines {
    partial: Vec<u8>,
}

impl Lines {
    /// Take `bytes`, handing `line` each line they complete.
    pub fn push(&mut self, mut bytes: &[u8], line: &mut impl FnMut(String)) {
        while let Some(at) = bytes.iter().position(|&b| b == b'\n') {
            if at == 0 && self.partial.last() == Some(&b'\r') {
                self.partial.pop();
            }
            self.extend(bytes[..at].strip_suffix(b"\r").unwrap_or(&bytes[..at]), line);
            line(self.take());
            bytes = &bytes[at + 1..];
        }
        self.extend(bytes, line);
    }

    /// The last line, if the bytes ended without a newline.
    pub fn finish(mut self) -> Option<String> {
        (!self.partial.is_empty()).then(|| self.take())
    }

    fn extend(&mut self, mut bytes: &[u8], line: &mut impl FnMut(String)) {
        while self.partial.len() + bytes.len() > LINE_MAX {
            let room = LINE_MAX - self.partial.len();
            self.partial.extend_from_slice(&bytes[..room]);
            line(self.take());
            bytes = &bytes[room..];
        }
        self.partial.extend_from_slice(bytes);
    }

    fn take(&mut self) -> String {
        let line = String::from_utf8_lossy(&self.partial).into_owned();
        self.partial.clear();
        line
    }
}

/// What a typed stream says, an item at a time.
#[derive(Clone, PartialEq, Debug)]
pub enum Event {
    /// Its header: the flags and the schema every row follows.
    Header(StreamFlags, Schema),
    /// A row.
    Row(Vec<Value>),
    /// A structured error, which the reader reports.
    Error(WireErrorRecord),
    /// The terminator, with the producer's exit status. Nothing follows.
    End(i32),
}

/// A typed stream decoded as its bytes come: an item once all of it has.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    read: usize,
    schema: Option<Schema>,
    done: bool,
}

impl Decoder {
    /// Take more of the stream.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.read * 2 >= self.buf.len() {
            self.buf.drain(..self.read);
            self.read = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// The next item the bytes so far hold whole; `None` until more come, and after the end or an
    /// error. A stream that is not one is an error, once.
    #[allow(clippy::should_implement_trait, reason = "its `None` is \"not yet\", which an iterator's is not")]
    pub fn next(&mut self) -> Option<Result<Event>> {
        if self.done {
            return None;
        }
        let mut src = ByteSource::new(&self.buf[self.read..]);
        let item = match &self.schema {
            None => decode_header(&mut src).map(|(flags, schema)| Event::Header(flags, schema)),
            Some(schema) => match src.take(1).map(|tag| tag[0]) {
                Ok(REC_DATA) => read_row_values(&mut src, schema).map(Event::Row),
                Ok(REC_ERROR) => WireErrorRecord::decode_body(&mut src).map(Event::Error),
                Ok(REC_TERMINATOR) => src.take(4).map(|n| Event::End(i32::from_le_bytes([n[0], n[1], n[2], n[3]]))),
                Ok(other) => Err(WireError::BadRecordTag(other)),
                Err(e) => Err(e),
            },
        };
        let used = self.buf.len() - self.read - src.remaining();
        match item {
            Err(WireError::UnexpectedEof) if self.buf.len() - self.read <= PENDING_MAX => None,
            Err(WireError::UnexpectedEof) => self.fail(WireError::TooLarge),
            Err(e) => self.fail(e),
            Ok(event) => {
                self.read += used;
                match &event {
                    Event::Header(_, schema) => self.schema = Some(schema.clone()),
                    Event::End(_) => self.done = true,
                    _ => {}
                }
                Some(Ok(event))
            }
        }
    }

    /// Whether the stream ended with its terminator: one cut short did not.
    pub fn ended(&self) -> bool {
        self.done && self.schema.is_some()
    }

    /// Whether no byte of a stream has come: a writer that ended before it wrote one sent none.
    pub fn untouched(&self) -> bool {
        self.schema.is_none() && !self.done && self.buf.len() == self.read
    }

    fn fail(&mut self, e: WireError) -> Option<Result<Event>> {
        self.done = true;
        self.schema = None;
        Some(Err(e))
    }
}

/// A typed stream written as text, uncoloured: a one-column stream, a text-fallback one among them,
/// a line a row as each comes; any other table aligned as the shell's `display` lays it out, once
/// it has ended.
#[derive(Default)]
pub struct Text {
    lines: bool,
    table: Option<Table>,
}

impl Text {
    /// Append to `out` the text `event` adds. An error record adds none: the reader reports it.
    pub fn take(&mut self, event: Event, out: &mut Vec<u8>) {
        match event {
            Event::Header(flags, schema) => {
                // Not the flag: a stream that claims it with more than one column is a table, as
                // `display` shows it, whose other columns a line would hide.
                self.lines = schema.fields.len() == 1;
                self.table = (!self.lines).then(|| Table { flags, schema, rows: Vec::new() });
            }
            Event::Row(row) if self.lines => {
                if let Some(cell) = row.first().filter(|c| **c != Value::Null) {
                    out.extend_from_slice(display::value(cell).as_bytes());
                }
                out.push(b'\n');
            }
            Event::Row(row) => {
                if let Some(table) = &mut self.table {
                    table.rows.push(row);
                }
            }
            Event::Error(_) => {}
            Event::End(_) => {
                let Some(table) = self.table.take() else { return };
                let laid = display::table(&table);
                for line in laid.header.iter().chain(&laid.rows) {
                    out.extend_from_slice(line.as_bytes());
                    out.push(b'\n');
                }
            }
        }
    }
}

/// `stream`, a whole typed stream, as text: what a stage that reads bytes is fed. Its error records
/// are left out; a stream that is not one, or is cut short, is an error.
pub fn text_of(stream: &[u8]) -> Result<Vec<u8>> {
    let (mut decoder, mut text, mut out) = (Decoder::default(), Text::default(), Vec::new());
    decoder.push(stream);
    while let Some(event) = decoder.next() {
        text.take(event?, &mut out);
    }
    if !decoder.ended() {
        return Err(WireError::UnexpectedEof);
    }
    Ok(out)
}

/// `bytes`, a stage's whole output, as a text-fallback stream, a row a line: what the shell makes
/// of what a program that writes bytes said, when it is a value.
pub fn lines_of(bytes: &[u8]) -> Result<Vec<u8>> {
    let (mut cut, mut lines) = (Lines::default(), Vec::new());
    cut.push(bytes, &mut |line| lines.push(line));
    lines.extend(cut.finish());
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut stream = Vec::new();
    write_text_fallback(&mut stream, &lines, 0)?;
    Ok(stream)
}

#[cfg(test)]
#[path = "adapt_tests.rs"]
mod tests;
