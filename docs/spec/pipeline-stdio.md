# Pipeline stdio & the process setup message

How a shell-spawned command receives its standard streams (`stdin`/`stdout`/`stderr`)
and command-line arguments (`argv`), and the wire contract for the **setup message**
that carries them.

**Status:** Pre-stabilization. This is the C3 CLI-substrate prereq
(`docs/planning/shell-coreutils-plan.md`); the ABI call is recorded in the decision
log (2026-07-23, "C3 ABI call"). It adds **no kernel or ABI-hash change** — it is a
userspace convention layered on the existing register bootstrap
(`process-spawn-args.md`). Exact byte offsets are canonical in `libos`/`libstream`;
this document is the contract those pin.

## Why a message, not more registers

A pipeline stage needs `{notif, namespace, stdin, stdout, stderr, argv}` (and later
`env`). The spawn bootstrap delivers four registers and **no strings** — it cannot
carry `argv`, and coreutils need it from the first milestone. Rather than grow the
register/handle budget (still can't carry strings) or introduce a kernel-marshaled
stack block (a hash-invalidating, rebuild-the-world change), the extra capabilities
and arguments arrive as **one IPC message** the parent sends after spawn — the same
pattern init already uses to hand `fs-server` its block device. The kernel already
provides every hard part: bounded-queue backpressure and `PeerClosed` on the IPC
channel (`kernel/src/object/ipc_channel.rs`), inline handle transfer (`IPC_HANDLE_MAX
= 8`), and `sys_channel_create(end0, end1, queue_depth)` to mint pipes.

## Two tiers

Bootstrap is **pay-per-use**. The register bootstrap is the universal, zero-syscall
floor; the setup message is opt-in.

- **Tier 0 — register-only, zero syscalls.** `{notif, namespace, arg0, one endpoint}`
  from registers, exactly as today. `init` (kernel-spawned, no parent to message it)
  and every existing service/leaf-shell stay here **unchanged**. Selected by
  `arg0 == 0` — the value every current spawner already passes.
- **Tier 1 — register + one setup recv (opt-in).** A stage calls
  `libstream::setup::receive_setup`, which receives + parses the setup message on its
  bootstrap endpoint. The parent sends it before/as the stage starts, so the recv is
  normally **pre-queued and non-blocking**.

## The `arg0` bootstrap descriptor

`rcx` (`SpawnArgs.arg0`) **is the bootstrap descriptor — in every spawned process, the one
meaning it has**; pid 1, which no spawn makes, has the clock node there
([`process-spawn-args.md`](process-spawn-args.md)). This is the single process-spawn convention: no program repurposes
`arg0` (or `endpoint`, or any register) for private payload. A program that needs
parameters gets them from `argv` in the setup message (Tier 1), never from `arg0`.
(This governs `sys_process_spawn`; `sys_thread_create`'s `arg0` is a separate,
in-process thread argument and is unaffected.)

`arg0 == 0` is **Tier 0** — no descriptor, register-only. A non-zero descriptor:

| Bits | Field | Meaning |
|---|---|---|
| `[7:0]` | `version` | Bootstrap-descriptor version, for format evolution. `0` ⇒ no descriptor (Tier 0). This ABI is version `1`. |
| `[8]` | `SETUP_PENDING` | A setup message is queued on the bootstrap endpoint (`rdx`); the runtime should receive it. |
| `[63:9]` | reserved | Must be `0`. |

A Tier-1 stage is spawned with `arg0 = 0x0000_0000_0000_0101` (`version = 1`,
`SETUP_PENDING`). A generic `_start` runtime reads `arg0` for *any* program: if
`SETUP_PENDING` is set it recvs the setup message; otherwise it returns the
register-only view and makes no syscall. Because `arg0` has exactly one meaning,
that detection is unambiguous — no magic marker is needed.

> The legacy `parent`/`child` demo programs predate this convention and abuse `arg0`
> as a private role/seed field. They are the only violators; every real service
> already passes `arg0 == 0`. They are slated to be rewritten as a conforming test
> harness (decision log, 2026-07-24) and are not part of normal bringup.

## The setup message

One IPC message, parent → child, on the child's bootstrap endpoint (the handle the
kernel installed at spawn and surfaced in `rdx`).

### Transferred handles

The present stream endpoints ride in `IpcMsg.handles[]`, packed contiguously in the
canonical order **stdin, stdout, stderr** — only those present are included. The
`streams` bitmap (below) says which are present, so the *k*-th set bit maps to the
*k*-th transferred handle. **A terminal, when the `terminal` field is set, follows the
streams** as the next handle. Room remains (`IPC_HANDLE_MAX = 8`) for later additions
(a working-directory handle, extra streams) appended after those; a stage today takes the
handles its fields name and closes any after them.

- **stdin** — the read end of the upstream pipe (a `sys_channel_create` endpoint).
  Absent for a *source* stage (no upstream).
- **stdout** — the write end of the downstream pipe. Absent for a *sink* stage.
- **stderr** — a **shared diagnostic sink** (design §1: "separate from the pipe,
  surfaces to display/log"), *not* a per-adjacency pipe. The parent typically passes
  the same shared send-end (a `DUPLICATE`) to every stage in a pipeline, with `SEND`,
  `TRANSFER` **and `DUPLICATE`**: a stage may hand its `stderr` on and keep its own, as `with`
  does for the program it runs in a view. Without `DUPLICATE` that program starts with no
  `stderr` and its diagnostics fall back to the kernel log (2026-09-30).

### Payload

A TSM1 `Record` value (the C2 codec, `docs/spec/typed-stream-format.md`) — the setup
message is one structured value, not a data stream:

| Field | Type | Meaning |
|---|---|---|
| `streams` | `Int` | Presence bitmap: bit 0 `stdin`, bit 1 `stdout`, bit 2 `stderr`. Set bits, ascending, index the packed transferred handles. |
| `argv` | `List<String>` | Command-line arguments; `argv[0]` is the program name by convention. |
| `env` | `Record` | The environment. Typed, not `key=value` strings. Empty when the spawner has none. |
| `terminal` | `Int` | Non-zero: a **terminal channel** follows the stream handles. Absent or zero: none. |
| `shown` | `Int` | Non-zero: `stdout` is the statement's value, **shown on the terminal as it comes**. Absent or zero: not. |

The exact record schema is pinned in `libstream::setup` (the sender, `send_stage_setup`) and
consumed by `receive_setup` (the receiver). **The handles a sender gives are gone on every
return**: moved by a send the kernel took, or closed by `send_stage_setup` when the message could
not be made or the kernel refused it. A sender never closes one, so none is closed twice and none is left open.

**A terminal is not a stream, which is why it is not a `streams` bit.** It answers `SetMode` and
delivers `Interrupt`, and a program holds it *as well as* its stdin and stdout. A fourth bit would
not even decode: `Streams::from_bitmap` refuses any bit outside the three streams. The field exists
because `/dev/tty` mints a terminal rather than naming one, so a program cannot resolve its way to
a *particular* window's terminal. A terminal emulator hands the shell it hosts the terminal it
attached its backend to (Milestone 5 Part C, 2026-08-13), and since 2026-09-23 `nxsh` hands each
stage it spawns a **sibling** of its own terminal, minted with `Tty::OpenSibling` on the same
backend (administration Part A.2). coreutils' `Stage` exposes it as `terminal`; a stage handed
none — one run by a shell with no terminal, or one spawned when the tty server had no terminal to
spare — sees `None`. This table lacked the field until
2026-09-23, when a plan that depended on it proposed re-adding it as a bit.

**`shown` is what lets a program draw on its terminal in place of its output**, as `man` pages:
the shell sets it on the last stage of a statement the REPL displays — a pipeline, a command or a
bare name run as one, its last stage a program — and nowhere else. A stage whose output is
assigned (`let x = man ls`), piped on (`man | count`), an operand (`(man ls) + 1`) or a script's
is not told, so it writes its output as ever. A spawner other than the shell sets nothing, but the
view broker tells a program in a view what `with` was told (`rsproto-views-ops.md` § `Request`).

**Fields are read by position, and may only be appended.** `SetupPayload::decode` takes
`streams` and `argv` positionally and treats everything after them as optional, which is
what lets a newer spawner add a field without rebuilding every stage in the image.
Reordering or inserting a field breaks every stage at once, and nothing would report it as
anything but a schema mismatch — so appending is the only safe edit. Both directions are
covered by tests in `libstream::setup`: a new payload decoded by the current reader, and an
**old two-field payload** decoded by it too.

**A payload that does not fit `IPC_PAYLOAD_SIZE` is refused with `SetupTooLarge`**, which
is deliberately not `SinkFull`: a full channel is a transport condition a caller may retry,
while this is a configuration problem — usually an environment that outgrew the message —
and retrying will never help. The escape, when it starts to matter, is a memory object
carrying the block; this message already transfers handles.

### The environment

A TSM1 `Record`, so it is **typed**. That removes a bug class rather than being merely
tidier: `PATH` is a `List<String>` rather than a colon-joined string, so a path *containing*
a colon is representable and no two readers can disagree about how to split it. A reader
expecting the wrong type gets a schema mismatch instead of a silent misparse.

`cwd` is a conventional entry, as `PWD` is in Unix — and safer here, because there is no
second source of truth (no `getcwd`) for it to disagree with. A shell sets it only after
verifying the path resolves.

**Tier 0 has no environment, for the same reason it has no `argv`**: there is no setup
message. That is not a gap. A process spawned without one was handed nothing to start
from, which is the whole meaning of the tier.

Rationale for carrying the environment here rather than binding it in the namespace —
including why identity (`/session/user`) deliberately stays a namespace binding — is in
`docs/planning/shell-coreutils-plan.md` § Milestone 3.5 and the decision log, 2026-07-30.

## Pipe semantics (kernel-provided)

The setup message only *wires* the endpoints; the stream behaviour is the IPC
channel's:

- **Backpressure** — each pipe is a `sys_channel_create` channel with a bounded queue
  (`queue_depth`). A blocking send on a full peer ring is held until the consumer
  drains it; no shell-level flow control.
- **Early-consumer close** (`yes | head -1`) — when a consumer closes its read end,
  the producer's next send surfaces `PeerClosed`. Library code
  (`libstream`/`libos`) treats that as "stop producing, exit cleanly." No signals.
- **Fatal stage failure** — the parent (which spawned every stage) observes
  `ChildExited` on its notification channel; stage lifecycle is not in-band.

## Two kinds of stream

**A stream carries either the typed stream (`typed-stream-format.md`) or raw bytes.** Every native
program speaks the first; a program Rust's `std` builds speaks the second, and says so with the
`stdio` note its ELF carries (`program-notes.md`). The shell reads each stage's note at launch,
from the image it spawns (an interpreter's, for a script), and acts on what each stream carries.
**A stage whose note says `as-program`, as `with`'s does, carries what the program it runs says**:
the shell reads that program's note from `/bin`, where the view broker finds it too.

| Where | Typed to typed | Bytes to bytes | Bytes to typed | Typed to bytes |
|---|---|---|---|---|
| Between two stages | a pipe | a pipe | `lines` placed between | `text` placed between |

**The adapters are programs in `/bin`**, each with a note of its own: `lines` (`bytes-in`) reads
bytes and writes `Table<{line: String}>`, text-fallback, a row a line as each comes, without the
newline or the carriage return and newline that end it, as `open` cuts a file's lines; `text`
(`bytes-out`) reads the stream and writes it as text, a one-column stream a line a row as each
comes and any other table as `display` shows it, uncoloured, once it ends. Typed by hand, each is
taken by its note as any program is, so `prog | lines` places nothing more. An adapter whose note
does not say what its place needs is an error, not a guess.

**At the shell's own ends of a pipeline**, it converts in itself, with the same code
(`libstream::adapt`):
- **Fed**, a stage that reads bytes is given the value written as text, as `text` would write it.
  Any stage is fed a message at a time as it reads, while the shell reads what the pipeline writes:
  a stage that writes as it reads, its output unread, would stop reading, and a shell blocked on
  feeding it would never read that output.
- **Taken as a value**, what a stage that writes bytes said is its lines, `lines`' table, empty
  when it said nothing; its output ends when it closes it.
- **Last and shown** (§ Payload's `shown`), a stage that writes bytes has them written to the
  terminal as they come, each newline a line's end there; the statement then has no value.

**A stage that writes bytes to its `stderr` gets a channel of its own**, shared with the other such
stages of the pipeline, not the diagnostic sink below, whose messages open with a level byte. The
shell reads it as lines, each sender's bytes kept to its newline by the pid the kernel stamps on
each message, and shows each as an error.

## A diagnostic, and its level

**A diagnostic is one message on `stderr`, its payload the text** — a whole line, or several,
never part of one: the sink is shared between every stage of a pipeline, so a partial line would
interleave with another stage's. No message on it is `last`, since the sink outlives any one stage.

**A message may begin with a level byte** (the laptop polish's Part E, 2026-10-02), framed and read
by `libstream::diag`:

| First byte | Level | Means | The shell draws it |
|---|---|---|---|
| `0x01` | notice | progress, a result said in words, an answer | plain |
| `0x02` | warning | something the person may have wanted, and is not getting | bright yellow (`SGR 93`) |
| anything else | error | something went wrong | bright red (`SGR 91`), as its own errors |

**A message without a level byte is an error, whole**, byte for byte — which is every message a
sender that predates the levels writes, so nothing that was an error stopped being one. The byte
is stripped before the text is shown; a stage with no `stderr` writes the text alone to the
kernel log.

**What was asked for is not a diagnostic.** A program's `--help` and `--version` are its answer:
the coreutils (`Stage::answer`) write them to `stdout` as a `TEXT_FALLBACK` stream
(`typed-stream-format.md`), which the shell prints as lines and a pipeline can take, and send them
as a notice only without a `stdout` or when the write fails; `nxinstall`, which has no `--version`,
answers `--help` the same way, and so do the applications, `nxedit`, `nxfiles` and `nxterm`, before
they open a window (`libstream::setup::answer_help`, which takes their streams only when asked).
**`nxsh` is the exception**: a shell keeps none of its streams, so `nxsh --help` writes on
the terminal it was handed, and through `kprint` only without one, and cannot be piped. **Progress
stays on `stderr`**, as notices: `stdout` is the pipeline's value, which the shell shows only when
the pipeline ends.

## Not this

- **No kernel stack-resident bootstrap block.** Considered and deferred — its only
  win is "zero syscalls at entry," at the cost of a hash-invalidating kernel change
  and a changed `_start` for every binary. See the decision log (2026-07-23).
- **No `SPAWN_MAX_HANDLES` / register-count change.** Streams are *transferred in a
  message*, not installed at spawn, so the spawn ABI is untouched (`SPAWN_MAX_HANDLES`
  stays 4).
- **No `/dev/stdin`-style namespace plumbing.** Streams are handles delivered as data,
  not namespace-bound resources.

## See also

- `docs/spec/process-spawn-args.md` — the register bootstrap this layers on.
- `docs/spec/typed-stream-format.md` — TSM1 (`argv` is a `List<String>`).
- `docs/spec/ipc-message-format.md` — the IPC message envelope + handle transfer.
- `docs/spec/shell-language.md` §1 — the pipeline execution model.
