//! What `net`, `lookup`, `ping` and `connect` decide before they touch the network: their operands,
//! the lines a byte stream makes, the words for a refusal, and a stream written as it is produced.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::stage::{EXIT_FAILURE, Port, Stage};
use libkern::KError;
use libkern::abi::IPC_PAYLOAD_SIZE;
use libnet::NetEndpoint;
use libos::Deadline;
use libstream::channel::ChannelSink;
use libstream::display::{render_f64, render_i64};
use libstream::table::{TableReader, TableWriter};
use libstream::wire::WireError;
use libstream::{Item, Schema, StreamFlags, TypeModifiers, TypeTag, Value};

/// Where a session binds the network stack.
pub const NET: &str = "/dev/net";

/// The port a DNS server is asked at when none is given.
pub const DNS_PORT: u16 = 53;

/// The most echoes `ping` sends.
pub const COUNT_MAX: u32 = 1000;

/// A port: decimal digits alone, 1 to 65,535.
pub fn parse_port(s: &str) -> Option<u16> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u16>().ok().filter(|&p| p != 0)
}

/// `HOST:PORT`, split at its last colon.
pub fn parse_host_port(s: &str) -> Option<(&str, u16)> {
    let (host, port) = s.rsplit_once(':')?;
    if host.is_empty() {
        return None;
    }
    Some((host, parse_port(port)?))
}

/// `ADDRESS[:PORT]`, a dotted quad, the port [`DNS_PORT`] where none is given.
pub fn parse_server(s: &str) -> Option<NetEndpoint> {
    let (address, port) = match s.split_once(':') {
        Some((a, p)) => (a, parse_port(p)?),
        None => (s, DNS_PORT),
    };
    Some(NetEndpoint { addr: libnet::parse_address(address)?, port })
}

/// An echo count: 1 to [`COUNT_MAX`].
pub fn parse_count(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok().filter(|n| (1..=COUNT_MAX).contains(n))
}

/// `argv` without the value of `--long`, which follows it or is joined by `=`, and the value; the
/// flag itself stays, for the parser to set. `None` for a flag with no value, or given twice.
pub fn take_value(argv: &[String], long: &str) -> Option<(Vec<String>, Option<String>)> {
    let flag = format!("--{long}");
    let joined = format!("--{long}=");
    let mut out = Vec::new();
    let mut value = None;
    let mut it = argv.iter().enumerate();
    while let Some((i, arg)) = it.next() {
        // `argv[0]` is the program, and what follows a bare `--` is operands.
        if i == 0 {
            out.push(arg.clone());
            continue;
        }
        if arg == "--" {
            out.extend(argv[i..].iter().cloned());
            break;
        }
        let taken =
            if *arg == flag { Some(it.next()?.1.clone()) } else { arg.strip_prefix(joined.as_str()).map(String::from) };
        match taken {
            Some(v) => {
                if value.replace(v).is_some() {
                    return None;
                }
                out.push(flag.clone());
            }
            None => out.push(arg.clone()),
        }
    }
    Some((out, value))
}

/// What arrives in pieces, as lines: a partial line is kept until its `\n` or the end.
#[derive(Default)]
pub struct Lines {
    partial: Vec<u8>,
}

impl Lines {
    /// A reader with nothing kept.
    pub fn new() -> Lines {
        Lines::default()
    }

    /// The lines `bytes` completes, without their `\n`.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut done = Vec::new();
        for &b in bytes {
            if b == b'\n' {
                done.push(core::mem::take(&mut self.partial));
            } else {
                self.partial.push(b);
            }
        }
        done
    }

    /// The partial line at the end, if there is one.
    pub fn finish(&mut self) -> Option<Vec<u8>> {
        if self.partial.is_empty() { None } else { Some(core::mem::take(&mut self.partial)) }
    }
}

/// A typed stream as lines, a row to a line with its fields joined by tabs; `None` if it does not
/// decode.
pub fn render_lines(bytes: &[u8]) -> Option<Vec<String>> {
    let mut reader = TableReader::new(bytes).ok()?;
    let mut lines = Vec::new();
    while let Some(item) = reader.next() {
        let Ok(Item::Row(row)) = item else { break };
        let cells: Vec<String> = row.iter().map(cell).collect();
        lines.push(cells.join("\t"));
    }
    Some(lines)
}

fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => String::from(if *b { "true" } else { "false" }),
        Value::Int(i) => render_i64(*i),
        Value::Float(f) => render_f64(*f),
        Value::Str(s) => s.clone(),
        _ => String::from("?"),
    }
}

/// The words for a refused lookup of `name`.
pub fn lookup_refusal(name: &str, e: libnet::Error) -> String {
    match e.kerror {
        KError::NotFound => format!("lookup: {name}: no such name"),
        KError::TimedOut => format!("lookup: {name}: no server answered"),
        KError::IoError => format!("lookup: {name}: the server failed to answer it"),
        KError::TooLarge => format!("lookup: {name}: the name is too long"),
        KError::InvalidArgument => format!("lookup: {name}: not a name"),
        KError::WouldBlock => String::from("lookup: too many lookups at once; try again"),
        _ => format!("lookup: {name}: {}", e.words()),
    }
}

/// A deadline `ms` from now.
pub fn within(ms: u64) -> Deadline {
    Deadline::after(ms.saturating_mul(1_000_000)).unwrap_or(Deadline::NEVER)
}

/// Wait `ms` in steps of at most 100, and say whether it was all waited: `false` once the stage is
/// asked to stop.
pub fn pause(stage: &Stage, mut ms: u64) -> bool {
    while ms > 0 {
        if stage.terminate_requested() {
            return false;
        }
        let step = ms.min(100);
        let _ = libos::time::sleep(step * 1_000_000);
        ms -= step;
    }
    !stage.terminate_requested()
}

fn write_failed(stage: &Stage) -> ! {
    stage.die(format!("{}: write failed\n", stage.name("net")).as_bytes(), EXIT_FAILURE)
}

/// A stage's stdout, written as rows are made: each is sent at once.
pub struct Out<'a> {
    stage: &'a Stage,
    writer: Option<TableWriter<ChannelSink<Port<'a>>>>,
}

impl<'a> Out<'a> {
    /// A table of `schema`.
    pub fn table(stage: &'a Stage, schema: &Schema) -> Out<'a> {
        Out::begin(stage, StreamFlags::NONE, schema)
    }

    /// Text, a row a line.
    pub fn text(stage: &'a Stage) -> Out<'a> {
        let schema = Schema::new().field("line", TypeTag::String, TypeModifiers::NONE);
        Out::begin(stage, StreamFlags::TEXT_FALLBACK, &schema)
    }

    fn begin(stage: &'a Stage, flags: StreamFlags, schema: &Schema) -> Out<'a> {
        let mut writer = stage.stdout().map(|port| TableWriter::new(ChannelSink::new(port, IPC_PAYLOAD_SIZE)));
        if let Some(w) = &mut writer {
            match w.write_schema(flags, schema) {
                Ok(()) | Err(WireError::PeerClosed) => {}
                Err(_) => write_failed(stage),
            }
        }
        Out { stage, writer }
    }

    /// Send a row. With no stdout it is said as a notice instead; `false` once the reader has gone.
    pub fn row(&mut self, values: &[Value]) -> bool {
        let Some(w) = &mut self.writer else {
            let cells: Vec<String> = values.iter().map(cell).collect();
            self.stage.note(format!("{}\n", cells.join("\t")).as_bytes());
            return true;
        };
        match w.write_row(values).and_then(|()| w.sink_mut().flush()) {
            Ok(()) => true,
            Err(WireError::PeerClosed) => false,
            Err(_) => write_failed(self.stage),
        }
    }

    /// Send a line of text.
    pub fn line(&mut self, bytes: &[u8]) -> bool {
        self.row(&[Value::Str(String::from_utf8_lossy(bytes).into_owned())])
    }

    /// End the stream.
    pub fn finish(mut self) {
        let Some(w) = &mut self.writer else { return };
        match w.finish_with_status(0).and_then(|()| w.sink_mut().finish()) {
            Ok(()) | Err(WireError::PeerClosed) => {}
            Err(_) => write_failed(self.stage),
        }
    }
}

#[cfg(test)]
mod tests;
