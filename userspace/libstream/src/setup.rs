//! The process **setup message** — how a shell hands a pipeline stage its standard
//! streams and `argv`, and `answer_help`, the `--help` of a program handed them. See
//! `docs/spec/pipeline-stdio.md`.
//!
//! The pure, transport-agnostic half: the `arg0` bootstrap descriptor, the TSM1 payload
//! codec, and the mapping between a stream **presence bitmap** and the ordered
//! transferred handles. The sender (the shell) and the receiver (the stage) share these.
//!
//! ## Tiers
//!
//! A child is spawned with `arg0` set by [`bootstrap_arg0`]. `arg0 == 0` — the value
//! every non-stage spawner passes — means **Tier 0**: register-only, no setup message
//! ([`setup_is_pending`] is `false`). A Tier-1 stage gets a versioned descriptor with
//! [`SETUP_PENDING`](self) set, and its runtime receives one setup message.
//!
//! ## Message
//!
//! The stream endpoints ride as transferred handles in the IPC message, packed in the
//! canonical order **stdin, stdout, stderr** (only those present — see [`Streams`]). The
//! payload is a TSM1 `Record { streams: Int, argv: List<String>, env: Record, terminal: Int,
//! shown: Int }`
//! ([`SetupPayload`]); fields are appended without a version bump, as readers ignore
//! fields they don't know.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

/// The largest setup payload that fits one IPC message: `IPC_MSG_SIZE` (4096) less the
/// header (24) and the handle slots (8 × 8). Stated, not imported, so the wire core keeps no
/// dependencies; under `io` an assertion ties it to `IPC_PAYLOAD_SIZE`.
pub const SETUP_PAYLOAD_MAX: usize = 4096 - 24 - 8 * 8;

#[cfg(feature = "io")]
const _: () = assert!(SETUP_PAYLOAD_MAX == libkern::abi::IPC_PAYLOAD_SIZE);

use crate::wire::{
    ByteSource, Record, Result, Schema, TypeModifiers, TypeTag, Value, WireError, read_value, write_value,
};

/// The bootstrap-descriptor version this build speaks (the low byte of a Tier-1 `arg0`).
pub const BOOTSTRAP_VERSION: u8 = 1;

/// `arg0` bit 8 — a setup message is queued on the child's bootstrap endpoint.
const SETUP_PENDING: u64 = 1 << 8;

/// The `arg0` a parent passes to `sys_process_spawn`: the descriptor version, plus
/// [`SETUP_PENDING`](self) when a setup message will follow. (A Tier-0 child takes `0`.)
pub fn bootstrap_arg0(setup_pending: bool) -> u64 {
    let mut a = BOOTSTRAP_VERSION as u64;
    if setup_pending {
        a |= SETUP_PENDING;
    }
    a
}

/// Whether `arg0` is a recognised descriptor asking the runtime to receive a setup message.
/// `arg0 == 0` and any other version are `false`, so a Tier-0 stage never blocks on one.
pub fn setup_is_pending(arg0: u64) -> bool {
    (arg0 & 0xFF) as u8 == BOOTSTRAP_VERSION && arg0 & SETUP_PENDING != 0
}

/// The environment as names and strings, for `std::env`: a number or a flag written out, an absent
/// value empty, a list of strings joined by `:`, as `PATH` is. Bytes, a handle, a record or a table,
/// or a list holding anything but strings, have no string and are left out.
pub fn environment_strings(env: &Record) -> Vec<(String, String)> {
    let string = |value: &Value| match value {
        Value::Str(s) => Some(s.clone()),
        Value::Int(n) => Some(alloc::format!("{n}")),
        Value::Bool(b) => Some(alloc::format!("{b}")),
        Value::Float(f) => Some(alloc::format!("{f}")),
        Value::Null => Some(String::new()),
        Value::List(items) => {
            let parts: Option<Vec<&str>> = items.iter().map(Value::as_str).collect();
            parts.map(|parts| parts.join(":"))
        }
        _ => None,
    };
    let fields = env.schema.fields.iter().zip(&env.values);
    fields.filter_map(|(field, value)| Some((field.name.clone(), string(value)?))).collect()
}

/// **The environment a child is sent, from the strings `std::env` holds**: each a string, but one
/// unchanged from what [`environment_strings`] made of `sent` keeps its type and value there, and a
/// list changed is split again on `:`, so a `PATH` stays the list a native program reads, an empty
/// string an empty list. **A variable of `sent` with no string**, which `std::env` never saw, is
/// passed on as it came where `kept` says the child keeps it.
pub fn environment_record(vars: &[(String, String)], sent: &Record, kept: impl Fn(&str) -> bool) -> Record {
    let strings = environment_strings(sent);
    let mut record = Record::default();
    let mut push = |name: &str, ty, modifiers, value| {
        record.schema = core::mem::take(&mut record.schema).field(name, ty, modifiers);
        record.values.push(value);
    };
    for (name, value) in vars {
        let at = sent.schema.fields.iter().position(|f| f.name == *name);
        let unchanged = strings.iter().any(|(n, v)| n == name && v == value);
        let (ty, modifiers, typed) = match at.map(|i| (&sent.schema.fields[i], &sent.values[i])) {
            Some((field, was)) if unchanged => (field.ty, field.modifiers, was.clone()),
            Some((field, _)) if field.ty == TypeTag::List => {
                let parts = value.split(':').filter(|_| !value.is_empty()).map(|p| Value::Str(String::from(p)));
                (TypeTag::List, field.modifiers, Value::List(parts.collect()))
            }
            _ => (TypeTag::String, TypeModifiers::NONE, Value::Str(value.clone())),
        };
        push(name, ty, modifiers, typed);
    }
    for (field, value) in sent.schema.fields.iter().zip(&sent.values) {
        if !strings.iter().any(|(n, _)| *n == field.name) && kept(&field.name) {
            push(&field.name, field.ty, field.modifiers, value.clone());
        }
    }
    record
}

/// Presence bit for `stdin` in a [`Streams`] bitmap.
pub const STREAM_STDIN: u32 = 1 << 0;
/// Presence bit for `stdout`.
pub const STREAM_STDOUT: u32 = 1 << 1;
/// Presence bit for `stderr`.
pub const STREAM_STDERR: u32 = 1 << 2;

/// The three defined stream bits.
const STREAM_MASK: u32 = STREAM_STDIN | STREAM_STDOUT | STREAM_STDERR;

/// A stage's standard-stream handles, each optional (a *source* has no `stdin`, a *sink*
/// no `stdout`).
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub struct Streams {
    /// The read end of the upstream pipe, if any.
    pub stdin: Option<u64>,
    /// The write end of the downstream pipe, if any.
    pub stdout: Option<u64>,
    /// The shared diagnostic sink, if any.
    pub stderr: Option<u64>,
}

impl Streams {
    /// The presence bitmap: which of `stdin`/`stdout`/`stderr` are set.
    pub fn bitmap(&self) -> u32 {
        let mut b = 0;
        if self.stdin.is_some() {
            b |= STREAM_STDIN;
        }
        if self.stdout.is_some() {
            b |= STREAM_STDOUT;
        }
        if self.stderr.is_some() {
            b |= STREAM_STDERR;
        }
        b
    }

    /// The present handles in canonical order (`stdin`, `stdout`, `stderr`), as packed
    /// into the message.
    pub fn ordered(&self) -> Vec<u64> {
        [self.stdin, self.stdout, self.stderr].into_iter().flatten().collect()
    }

    /// Pair a presence `bitmap` with the ordered transferred `handles`, producing the
    /// named streams. Errors ([`WireError::SchemaMismatch`]) if `bitmap` sets an unknown
    /// bit or `handles.len()` disagrees with the number of present streams.
    pub fn from_bitmap(bitmap: u32, handles: &[u64]) -> Result<Streams> {
        if bitmap & !STREAM_MASK != 0 {
            return Err(WireError::SchemaMismatch);
        }
        if handles.len() != (bitmap & STREAM_MASK).count_ones() as usize {
            return Err(WireError::SchemaMismatch);
        }
        let mut it = handles.iter().copied();
        let stdin = if bitmap & STREAM_STDIN != 0 { it.next() } else { None };
        let stdout = if bitmap & STREAM_STDOUT != 0 { it.next() } else { None };
        let stderr = if bitmap & STREAM_STDERR != 0 { it.next() } else { None };
        Ok(Streams { stdin, stdout, stderr })
    }
}

/// The decoded setup-message payload. The stream *handles* travel out-of-band as
/// transferred IPC handles, reunited via [`Streams::from_bitmap`].
#[derive(Clone, PartialEq, Debug, Default)]
pub struct SetupPayload {
    /// The stream presence bitmap (matches the packed transferred handles).
    pub streams: u32,
    /// Command-line arguments; `argv[0]` is the program name by convention.
    pub argv: Vec<String>,
    /// The environment, as a TSM1 `Record` — **not** `key=value` strings.
    ///
    /// Typed so that `PATH` is a `List<String>`: a path containing a colon is representable
    /// and a reader expecting the wrong type gets a schema mismatch, not a silent misparse.
    /// `cwd` is a conventional entry; there is no `getcwd` for it to disagree with. Empty
    /// for a sender that has none.
    pub env: Record,
    /// A **terminal** handle follows the stream handles.
    ///
    /// Not one of [`Streams`]: a program holds it *as well as* its stdin/stdout. It exists
    /// because `/dev/tty` cannot name a *particular* terminal; an emulator hands its shell
    /// its own.
    pub terminal: bool,
    /// `stdout` is shown on the terminal as it comes, so the stage may draw there instead.
    pub shown: bool,
}

/// Split a setup message's transferred handles into its streams and its terminal.
///
/// The receiver's `handles` is a fixed zero-initialised array, so a terminal claimed with
/// none transferred is refused rather than read back as `Some(0)`.
pub fn split_handles(payload: &SetupPayload, handles: &[u64]) -> Result<(Streams, Option<u64>)> {
    let n = (payload.streams & STREAM_MASK).count_ones() as usize;
    if n + usize::from(payload.terminal) > handles.len() {
        return Err(WireError::SchemaMismatch);
    }
    let streams = Streams::from_bitmap(payload.streams, &handles[..n])?;
    let terminal = if payload.terminal { Some(handles[n]) } else { None };
    Ok((streams, terminal))
}

impl SetupPayload {
    /// Encode as a TSM1 `Record { streams: Int, argv: List<String>, env: Record, terminal: Int,
    /// shown: Int }`.
    ///
    /// Fields are **appended**, never inserted: [`decode`](Self::decode) reads by position,
    /// so reordering them would break every existing stage.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let schema = Schema::new()
            .field("streams", TypeTag::Int, TypeModifiers::NONE)
            .field("argv", TypeTag::List, TypeModifiers::NONE)
            .field("env", TypeTag::Record, TypeModifiers::NONE)
            .field("terminal", TypeTag::Int, TypeModifiers::NONE)
            .field("shown", TypeTag::Int, TypeModifiers::NONE);
        let argv: Vec<Value> = self.argv.iter().map(|s| Value::Str(s.clone())).collect();
        let record = Record {
            schema,
            values: vec![
                Value::Int(self.streams as i64),
                Value::List(Arc::from(argv)),
                Value::Record(Arc::new(self.env.clone())),
                Value::Int(self.terminal as i64),
                Value::Int(self.shown as i64),
            ],
        };
        let mut buf = Vec::new();
        write_value(&mut buf, &Value::Record(Arc::new(record)))?;
        // Checked here, not at the send site, so every sender gets the same refusal.
        if buf.len() > SETUP_PAYLOAD_MAX {
            return Err(WireError::SetupTooLarge);
        }
        Ok(buf)
    }

    /// Decode a payload written by [`encode`](Self::encode).
    ///
    /// Reads by **position**, and treats every field past `argv` as optional: a newer
    /// sender's extra fields are ignored, and an older sender's message still decodes with
    /// `env` empty and no terminal.
    pub fn decode(bytes: &[u8]) -> Result<SetupPayload> {
        let mut src = ByteSource::new(bytes);
        let value = read_value(&mut src, TypeTag::Record)?;
        let record = value.as_record().ok_or(WireError::SchemaMismatch)?;
        if record.values.len() < 2 {
            return Err(WireError::SchemaMismatch);
        }
        let streams = record.values[0].as_int().ok_or(WireError::SchemaMismatch)? as u32;
        let list = record.values[1].as_list().ok_or(WireError::SchemaMismatch)?;
        let mut argv = Vec::with_capacity(list.len());
        for item in list {
            argv.push(String::from(item.as_str().ok_or(WireError::SchemaMismatch)?));
        }
        let env = record.values.get(2).and_then(|v| v.as_record()).cloned().unwrap_or_default();
        let terminal = record.values.get(3).and_then(|v| v.as_int()).unwrap_or(0) != 0;
        let shown = record.values.get(4).and_then(|v| v.as_int()).unwrap_or(0) != 0;
        Ok(SetupPayload { streams, argv, env, terminal, shown })
    }
}

/// Whether `argv` asks for `--help`, as a coreutil reads it: an argument after the program's name,
/// and before any `--`, that is `--help`.
pub fn asks_for_help(argv: &[String]) -> bool {
    argv.iter().skip(1).take_while(|a| a.as_str() != "--").any(|a| a == "--help")
}

#[cfg(all(test, feature = "io"))]
pub(crate) use self::io_stage::say_help;
#[cfg(feature = "io")]
pub use self::io_stage::{
    StageSetup, StageStreams, answer_help, open_pipe, receive_setup, send_stage_setup, stage_setup_fits,
};

/// The sender (a shell spawning a stage) and receiver ([`receive_setup`]) sides of
/// the setup message, over real IPC, behind `io`. Like [`channel::IpcPort`](crate::channel)
/// but carries transferred handles.
#[cfg(feature = "io")]
mod io_stage {
    use super::{STREAM_MASK, SetupPayload, split_handles};
    use crate::channel::{ChannelSink, IpcPort, MsgPort, recv_msg, send_msg};
    use crate::wire::{Record, Result, WireError};
    use alloc::boxed::Box;
    use alloc::string::String;
    use alloc::vec::Vec;
    use libkern::IPC_HANDLE_MAX;
    use libos::{Carried, Channel, Deadline, Handle, Msg, Only, Ref};

    /// The endpoints of a stage's standard streams, owned: each is closed if it is not sent.
    #[derive(Default)]
    pub struct StageStreams {
        /// The read end of the upstream pipe, if any.
        pub stdin: Option<Handle<Channel, Only>>,
        /// The write end of the downstream pipe, if any.
        pub stdout: Option<Handle<Channel, Only>>,
        /// The shared diagnostic sink, if any.
        pub stderr: Option<Handle<Channel, Only>>,
        /// `stdout` is shown on the terminal as it comes. See [`SetupPayload::shown`].
        pub shown: bool,
    }

    impl StageStreams {
        fn bitmap(&self) -> u32 {
            let present = |h: &Option<Handle<Channel, Only>>, bit| if h.is_some() { bit } else { 0 };
            present(&self.stdin, super::STREAM_STDIN)
                | present(&self.stdout, super::STREAM_STDOUT)
                | present(&self.stderr, super::STREAM_STDERR)
        }
    }

    /// Create a pipe (an IPC channel pair) of queue depth `depth`: endpoints `(a, b)`, both owned.
    pub fn open_pipe(depth: u32) -> Result<(Handle<Channel, Only>, Handle<Channel, Only>)> {
        Handle::<Channel, Only>::pair(depth).map_err(|_| WireError::SinkFull)
    }

    fn stage_payload(streams: &StageStreams, terminal: bool, argv: &[&str], env: &Record) -> SetupPayload {
        SetupPayload {
            streams: streams.bitmap(),
            argv: argv.iter().map(|s| String::from(*s)).collect(),
            env: env.clone(),
            terminal,
            shown: streams.shown,
        }
    }

    /// Whether the setup message [`send_stage_setup`] would send fits in one, checked before the
    /// stage is started: `SetupTooLarge` if it does not.
    pub fn stage_setup_fits(streams: &StageStreams, terminal: bool, argv: &[&str], env: &Record) -> Result<()> {
        stage_payload(streams, terminal, argv, env).encode().map(|_| ())
    }

    /// Send the setup message on `channel`, the shell's end of the stage's bootstrap endpoint.
    ///
    /// The streams and the terminal are taken: moved to the stage when the kernel holds the
    /// message, closed on any return before that. `deadline` bounds how long the message waits for
    /// room in the stage's ring; past it the message and its handles are dropped and the send fails
    /// `SinkFull`.
    pub fn send_stage_setup<'a>(
        channel: impl Into<Ref<'a, Channel, Only>>,
        streams: StageStreams,
        terminal: Option<Handle<Channel, Only>>,
        argv: &[&str],
        env: &Record,
        deadline: Deadline,
    ) -> Result<()> {
        // `encode` enforces `IPC_PAYLOAD_SIZE` and reports `SetupTooLarge`, not `SinkFull`.
        let payload = stage_payload(&streams, terminal.is_some(), argv, env).encode()?;
        let mut msg = Box::new(Msg::new());
        msg.set(&payload).map_err(|_| WireError::SetupTooLarge)?;
        let mut handles = Carried::new();
        // At most three streams and a terminal, against room for `IPC_HANDLE_MAX`.
        for h in [streams.stdin, streams.stdout, streams.stderr, terminal].into_iter().flatten() {
            handles.push(h).map_err(|_| WireError::SchemaMismatch)?;
        }
        send_msg(channel.into(), &msg, &mut handles, deadline)
    }

    /// A Tier-1 stage's setup: its standard streams and `argv`, its handles owned.
    pub struct StageSetup {
        /// The stream endpoints (`stdin`/`stdout`/`stderr`), mapped from the message.
        pub streams: StageStreams,
        /// The command-line arguments (`argv[0]` is the program name).
        pub argv: Vec<String>,
        /// The environment this stage was given (empty if none); Tier 0 has none, as it has no
        /// setup message.
        pub env: Record,
        /// The terminal this stage was handed, if its parent gave it one; otherwise it resolves
        /// `/dev/tty`. See [`SetupPayload::terminal`].
        pub terminal: Option<Handle<Channel, Only>>,
    }

    /// When `argv` asks for `--help` ([`asks_for_help`](super::asks_for_help)): `lines` said, and
    /// the program ended with 0. `take` hands the streams over only then, so a program that goes on
    /// keeps them for its run.
    pub fn answer_help(argv: &[String], take: impl FnOnce() -> Option<StageStreams>, lines: &[&str]) {
        if !super::asks_for_help(argv) {
            return;
        }
        say_help(take().unwrap_or_default(), lines);
        libos::exit(0)
    }

    /// `lines` on `stdout` as text, which a shell prints a line a row. With no `stdout`, or one the
    /// write fails on, they are a notice on `stderr`, as a coreutil's `--help` is, and with neither
    /// they go to the kernel log.
    pub(crate) fn say_help(streams: StageStreams, lines: &[&str]) {
        let wrote = streams.stdout.is_some_and(|out| {
            let mut sink = ChannelSink::new(IpcPort::owning(out), libkern::IPC_PAYLOAD_SIZE);
            crate::table::write_text_fallback(&mut sink, lines, 0).and_then(|()| sink.finish()).is_ok()
        });
        if wrote {
            return;
        }
        let mut text = lines.join("\n");
        text.push('\n');
        let noted = streams.stderr.is_some_and(|err| {
            IpcPort::owning(err).send(&crate::diag::frame(crate::diag::Level::Notice, text.as_bytes()), false).is_ok()
        });
        if !noted {
            libos::log::write(text.as_bytes());
        }
    }

    /// Receive a setup message on `endpoint`, the stage's bootstrap endpoint: `None` if none came
    /// by `deadline`. The handles it names are the result's; any it brought beyond them close.
    pub fn receive_setup<'a>(
        endpoint: impl Into<Ref<'a, Channel, Only>>,
        deadline: Deadline,
    ) -> Result<Option<StageSetup>> {
        let mut msg = Box::new(Msg::new());
        let Some(mut sent) = recv_msg(endpoint.into(), &mut msg, deadline)? else {
            return Ok(None);
        };
        let payload = SetupPayload::decode(msg.payload())?;
        // Checked before any handle is taken, so a refused message closes all it brought.
        split_handles(&payload, &[0; IPC_HANDLE_MAX][..sent.len()])?;
        // Streams first, the terminal after: what the payload names, and no more; the rest
        // close as `sent` drops.
        let mut next = 0;
        let mut take = |present: bool| -> Result<Option<Handle<Channel, Only>>> {
            if !present {
                return Ok(None);
            }
            next += 1;
            sent.take(next - 1).map(Some).ok_or(WireError::SchemaMismatch)
        };
        let streams = StageStreams {
            stdin: take(payload.streams & super::STREAM_STDIN != 0)?,
            stdout: take(payload.streams & super::STREAM_STDOUT != 0)?,
            stderr: take(payload.streams & super::STREAM_STDERR != 0)?,
            shown: payload.shown,
        };
        debug_assert_eq!(streams.bitmap(), payload.streams & STREAM_MASK);
        let terminal = take(payload.terminal)?;
        Ok(Some(StageSetup { streams, argv: payload.argv, env: payload.env, terminal }))
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_environment_reads_as_strings_where_its_values_have_one() {
        use alloc::string::ToString;
        let path: Arc<[Value]> = vec![Value::Str("/bin".into()), Value::Str("/usr/bin".into())].into();
        let mixed: Arc<[Value]> = vec![Value::Str("/bin".into()), Value::Int(1)].into();
        let fields = [
            ("PWD", TypeTag::String, Value::Str("/home/a".into())),
            ("DEPTH", TypeTag::Int, Value::Int(-2)),
            ("SHOWN", TypeTag::Bool, Value::Bool(true)),
            ("RATIO", TypeTag::Float, Value::Float(1.5)),
            ("UNSET", TypeTag::Null, Value::Null),
            ("PATH", TypeTag::List, Value::List(path)),
            ("ODD", TypeTag::List, Value::List(mixed)),
            ("BLOB", TypeTag::Bytes, Value::Bytes(vec![1])),
        ];
        let mut schema = Schema::new();
        for (name, ty, _) in &fields {
            schema = schema.field(name, *ty, TypeModifiers::NONE);
        }
        let env = Record { schema, values: fields.iter().map(|f| f.2.clone()).collect() };
        let strings: Vec<(String, String)> = [
            ("PWD", "/home/a"),
            ("DEPTH", "-2"),
            ("SHOWN", "true"),
            ("RATIO", "1.5"),
            ("UNSET", ""),
            ("PATH", "/bin:/usr/bin"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(environment_strings(&env), strings, "a list with a number, and bytes, have no string");
    }

    /// **A child's environment keeps the types it was sent where the strings did not change**: a
    /// `PATH` its list, a number its number; one changed is a string, and a list changed a list
    /// again.
    #[test]
    fn a_childs_environment_keeps_the_types_it_was_sent() {
        use alloc::string::ToString;
        let path: Arc<[Value]> = vec![Value::Str("/bin".into()), Value::Str("/sbin".into())].into();
        let schema = Schema::new()
            .field("PATH", TypeTag::List, TypeModifiers::NONE)
            .field("DEPTH", TypeTag::Int, TypeModifiers::NONE)
            .field("MORE", TypeTag::List, TypeModifiers::NONE)
            .field("LEVEL", TypeTag::Int, TypeModifiers::NONE);
        let more: Arc<[Value]> = vec![Value::Str("/a".into())].into();
        let values = vec![Value::List(path.clone()), Value::Int(3), Value::List(more), Value::Int(2)];
        let sent = Record { schema, values };
        let vars: Vec<(String, String)> =
            [("DEPTH", "4"), ("MORE", "/a:/b"), ("NEW", "x"), ("PATH", "/bin:/sbin"), ("LEVEL", "2")]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
        let child = environment_record(&vars, &sent, |_| true);
        let field = |name: &str| {
            let i = child.schema.fields.iter().position(|f| f.name == name).unwrap();
            (child.schema.fields[i].ty, child.values[i].clone())
        };
        assert_eq!(field("PATH"), (TypeTag::List, Value::List(path)), "unchanged: the list it was");
        assert_eq!(field("DEPTH"), (TypeTag::String, Value::Str("4".into())), "changed: a string");
        assert_eq!(field("LEVEL"), (TypeTag::Int, Value::Int(2)), "unchanged: the number it was");
        let both: Arc<[Value]> = vec![Value::Str("/a".into()), Value::Str("/b".into())].into();
        assert_eq!(field("MORE"), (TypeTag::List, Value::List(both)), "a list changed, a list again");
        assert_eq!(field("NEW"), (TypeTag::String, Value::Str("x".into())));
        assert_eq!(environment_strings(&child), vars, "and it reads back as the strings it came from");
    }

    /// **A variable with no string**, which `std::env` never saw, passes on as it came unless the
    /// child is not to keep it; and a list emptied is the empty list.
    #[test]
    fn a_variable_with_no_string_passes_on_unless_removed() {
        use alloc::string::ToString;
        let schema = Schema::new().field("KEY", TypeTag::Bytes, TypeModifiers::NONE).field(
            "PATH",
            TypeTag::List,
            TypeModifiers::NONE,
        );
        let path: Arc<[Value]> = vec![Value::Str("/bin".into())].into();
        let sent = Record { schema, values: vec![Value::Bytes(vec![1, 2]), Value::List(path.clone())] };
        let vars = vec![("PATH".to_string(), "/bin".to_string())];
        let names = |r: &Record| r.schema.fields.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let kept = environment_record(&vars, &sent, |_| true);
        assert_eq!(names(&kept), ["PATH", "KEY"]);
        assert_eq!(kept.values, [Value::List(path), Value::Bytes(vec![1, 2])]);
        assert_eq!(names(&environment_record(&vars, &sent, |name| name != "KEY")), ["PATH"]);
        let emptied = environment_record(&[("PATH".to_string(), String::new())], &sent, |_| false);
        assert_eq!(emptied.values, [Value::List(Arc::from([]))]);
    }

    #[test]
    fn a_claimed_terminal_with_no_handle_transferred_is_refused() {
        // Not `Some(0)`: only the transferred `count` proves a handle, not the array bound.
        let claims = SetupPayload { streams: STREAM_STDOUT, terminal: true, ..Default::default() };
        assert!(split_handles(&claims, &[7]).is_err(), "one handle is the stream's");
        let (streams, terminal) = split_handles(&claims, &[7, 9]).expect("both transferred");
        assert_eq!(streams.stdout, Some(7));
        assert_eq!(terminal, Some(9), "the terminal follows the streams");
    }

    #[test]
    fn a_payload_with_no_terminal_ignores_a_handle_beyond_its_streams() {
        let none = SetupPayload { streams: STREAM_STDIN, ..Default::default() };
        let (streams, terminal) = split_handles(&none, &[3, 4]).expect("ok");
        assert_eq!(streams.stdin, Some(3));
        assert_eq!(terminal, None);
    }

    #[test]
    fn a_terminal_survives_the_round_trip_and_its_absence_is_the_default() {
        let with = SetupPayload {
            streams: STREAM_STDOUT,
            argv: alloc::vec![String::from("nxsh")],
            env: Record::default(),
            terminal: true,
            shown: false,
        };
        let got = SetupPayload::decode(&with.encode().unwrap()).unwrap();
        assert_eq!(got, with);
        assert!(got.terminal);

        let without = SetupPayload { terminal: false, ..with.clone() };
        let got = SetupPayload::decode(&without.encode().unwrap()).unwrap();
        assert!(!got.terminal, "a payload with no terminal decoded as having one");
        assert_ne!(with.encode().unwrap(), without.encode().unwrap());
    }

    /// `shown` comes through, and a payload from before it reads as not shown.
    #[test]
    fn shown_survives_the_round_trip_and_its_absence_is_not_shown() {
        let shown = SetupPayload { streams: STREAM_STDOUT, terminal: true, shown: true, ..Default::default() };
        assert_eq!(SetupPayload::decode(&shown.encode().unwrap()).unwrap(), shown);
        let schema = Schema::new()
            .field("streams", TypeTag::Int, TypeModifiers::NONE)
            .field("argv", TypeTag::List, TypeModifiers::NONE)
            .field("env", TypeTag::Record, TypeModifiers::NONE)
            .field("terminal", TypeTag::Int, TypeModifiers::NONE);
        let values = alloc::vec![
            Value::Int(STREAM_STDOUT as i64),
            Value::List(Arc::from(alloc::vec![])),
            Value::Record(Arc::new(Record::default())),
            Value::Int(1),
        ];
        let mut old = alloc::vec::Vec::new();
        write_value(&mut old, &Value::Record(Arc::new(Record { schema, values }))).unwrap();
        let got = SetupPayload::decode(&old).expect("a four-field message still decodes");
        assert!(got.terminal && !got.shown, "{got:?}");
    }

    #[test]
    fn a_sender_that_predates_the_terminal_field_still_decodes() {
        // A three-field message from before `terminal` existed must still decode.
        let schema = Schema::new()
            .field("streams", TypeTag::Int, TypeModifiers::NONE)
            .field("argv", TypeTag::List, TypeModifiers::NONE)
            .field("env", TypeTag::Record, TypeModifiers::NONE);
        let old = Record {
            schema,
            values: alloc::vec![
                Value::Int(STREAM_STDIN as i64),
                Value::List(Arc::from(alloc::vec![Value::Str(String::from("ls"))])),
                Value::Record(Arc::new(Record::default())),
            ],
        };
        let mut buf = alloc::vec::Vec::new();
        write_value(&mut buf, &Value::Record(Arc::new(old))).unwrap();

        let got = SetupPayload::decode(&buf).expect("a three-field message still decodes");
        assert_eq!(got.streams, STREAM_STDIN);
        assert_eq!(got.argv, alloc::vec![String::from("ls")]);
        assert!(!got.terminal, "an absent field is not a terminal");
    }

    #[test]
    fn an_oversized_environment_is_refused_by_name() {
        let mut schema = Schema::new();
        let mut values = Vec::new();
        for i in 0..400 {
            let name = alloc::format!("VAR_{i}");
            schema = schema.field(&name, TypeTag::String, TypeModifiers::NONE);
            values.push(Value::Str(String::from("0123456789012345")));
        }
        let p =
            SetupPayload { argv: alloc::vec![String::from("x")], env: Record { schema, values }, ..Default::default() };
        match p.encode() {
            Err(WireError::SetupTooLarge) => {}
            Err(e) => panic!("expected SetupTooLarge, got {e:?}"),
            Ok(b) => panic!("expected a refusal, encoded {} bytes", b.len()),
        }
    }

    fn env_record() -> Record {
        let schema = Schema::new().field("PWD", TypeTag::String, TypeModifiers::NONE).field(
            "PATH",
            TypeTag::List,
            TypeModifiers::NONE,
        );
        let path: Vec<Value> =
            alloc::vec![Value::Str(String::from("/bin")), Value::Str(String::from("/initramfs/sbin")),];
        Record { schema, values: alloc::vec![Value::Str(String::from("/home/alice")), Value::List(Arc::from(path)),] }
    }

    #[test]
    fn env_round_trips_as_a_typed_record() {
        let p = SetupPayload {
            streams: 0b011,
            argv: alloc::vec![String::from("list"), String::from("--long")],
            env: env_record(),
            ..Default::default()
        };
        let back = SetupPayload::decode(&p.encode().expect("encodes")).expect("decodes");
        assert_eq!(back.streams, p.streams);
        assert_eq!(back.argv, p.argv);
        assert_eq!(back.env, p.env);
        let path = back.env.values[1].as_list().expect("PATH is a List");
        assert_eq!(path.len(), 2);
        assert_eq!(path[0].as_str(), Some("/bin"));
    }

    #[test]
    fn an_absent_environment_is_empty_not_an_error() {
        let p = SetupPayload { argv: alloc::vec![String::from("x")], ..Default::default() };
        let back = SetupPayload::decode(&p.encode().expect("encodes")).expect("decodes");
        assert!(back.env.values.is_empty());
    }

    /// A payload in the old two-field shape, built by hand, decodes with the current reader.
    #[test]
    fn an_old_two_field_payload_still_decodes() {
        let schema = Schema::new().field("streams", TypeTag::Int, TypeModifiers::NONE).field(
            "argv",
            TypeTag::List,
            TypeModifiers::NONE,
        );
        let argv: Vec<Value> = alloc::vec![Value::Str(String::from("old"))];
        let old = Record { schema, values: alloc::vec![Value::Int(0b101), Value::List(Arc::from(argv))] };
        let mut buf = Vec::new();
        write_value(&mut buf, &Value::Record(Arc::new(old))).expect("encodes");

        let back = SetupPayload::decode(&buf).expect("an old payload must still decode");
        assert_eq!(back.streams, 0b101);
        assert_eq!(back.argv, alloc::vec![String::from("old")]);
        assert!(back.env.values.is_empty(), "no env is empty, not garbage");
    }

    /// A truncated payload is still refused: later fields are optional, not any record.
    #[test]
    fn a_payload_missing_argv_is_still_rejected() {
        let schema = Schema::new().field("streams", TypeTag::Int, TypeModifiers::NONE);
        let short = Record { schema, values: alloc::vec![Value::Int(1)] };
        let mut buf = Vec::new();
        write_value(&mut buf, &Value::Record(Arc::new(short))).expect("encodes");
        assert!(SetupPayload::decode(&buf).is_err());
    }
    use super::*;

    #[test]
    fn arg0_descriptor_round_trips() {
        assert!(!setup_is_pending(0));
        assert!(setup_is_pending(bootstrap_arg0(true)));
        assert!(!setup_is_pending(bootstrap_arg0(false)));
        let other_version = (bootstrap_arg0(true) & !0xFF) | 0x02;
        assert!(!setup_is_pending(other_version));
    }

    #[test]
    fn streams_bitmap_and_mapping_round_trip() {
        for s in [
            Streams { stdin: Some(0x10), stdout: Some(0x11), stderr: Some(0x12) },
            Streams { stdin: None, stdout: Some(0x21), stderr: Some(0x22) }, // source stage
            Streams { stdin: Some(0x30), stdout: None, stderr: Some(0x31) }, // sink stage
            Streams { stdin: Some(0x40), stdout: Some(0x41), stderr: None },
            Streams::default(),
        ] {
            let handles = s.ordered();
            assert_eq!(handles.len(), s.bitmap().count_ones() as usize);
            assert_eq!(Streams::from_bitmap(s.bitmap(), &handles).unwrap(), s);
        }
    }

    #[test]
    fn from_bitmap_rejects_bad_input() {
        assert_eq!(Streams::from_bitmap(STREAM_STDIN | STREAM_STDOUT, &[0x1]), Err(WireError::SchemaMismatch));
        // An unknown bit beside stdin, with stdin's handle: only the bit's own check refuses it.
        assert_eq!(Streams::from_bitmap(STREAM_STDIN | 1 << 5, &[0x1]), Err(WireError::SchemaMismatch));
        assert!(Streams::from_bitmap(STREAM_STDIN, &[0x1]).is_ok());
    }

    #[test]
    fn setup_payload_round_trips() {
        for argv in [
            vec![],
            vec![String::from("list")],
            vec![String::from("copy"), String::from("/a"), String::from("/b")],
            vec![String::from("echo"), String::from(""), String::from("héllo")],
        ] {
            let p = SetupPayload { streams: STREAM_STDOUT | STREAM_STDERR, argv, ..Default::default() };
            let bytes = p.encode().unwrap();
            assert_eq!(SetupPayload::decode(&bytes).unwrap(), p);
        }
    }

    #[test]
    fn decode_tolerates_a_trailing_field() {
        // A trailing field of a type the reader does not know is ignored.
        let schema = Schema::new()
            .field("streams", TypeTag::Int, TypeModifiers::NONE)
            .field("argv", TypeTag::List, TypeModifiers::NONE)
            .field("env", TypeTag::String, TypeModifiers::NONE);
        let record = Record {
            schema,
            values: vec![
                Value::Int(STREAM_STDIN as i64),
                Value::List(Arc::from(vec![Value::Str(String::from("sort"))])),
                Value::Str(String::from("PATH=/bin")),
            ],
        };
        let mut bytes = Vec::new();
        write_value(&mut bytes, &Value::Record(Arc::new(record))).unwrap();
        let p = SetupPayload::decode(&bytes).unwrap();
        assert_eq!(p.streams, STREAM_STDIN);
        assert_eq!(p.argv, vec![String::from("sort")]);
    }
}
