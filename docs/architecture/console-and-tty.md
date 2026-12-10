# Console and TTY

**Status: stages 1–4 built; last checked 2026-11-17**, when a program came to page on its terminal
(pre-Phase-7 Part G.3), and earlier that day a terminal gained a size: a window's emulator tells
the server its grid and a program asks it (`Tty::Size`, G.2). On
2026-10-19 the line discipline gained a cursor and the editing keys, which `nxsh` acts on and
canonical mode drops (pre-Phase-7 Part C.2). On
2026-10-02 a stage's diagnostics gained a level — an error, a warning or a notice, each drawn its own way — and `nxsh --help` started writing to the terminal it was handed rather than to `kprint` (the laptop polish's Part E). On 2026-09-30 a program `with` runs in a view started getting the stage's `stderr` (it had none, so on the laptop it printed nothing). On 2026-09-23 every stage `nxsh` spawns started getting a terminal of its own — a sibling of the shell's, on the same backend, minted by `Tty::OpenSibling` (administration Part A.2). Before that, on 2026-09-17, a *stage's* diagnostics stopped going to `kprint` and started reaching the terminal the shell holds (Phase 5 Part H.1). The server exists, `/dev/tty` is a capability, and
its clients have moved: `session-mgr`'s login and `nxsh`'s REPL both read through it, echo
control is a request rather than a parameter, and the editing loop with history lives in the
shell against the raw-read op. **Stage 4 — the second backend — landed with Milestone 5
Part C**: a terminal emulator hands the server a channel with `Tty::AttachBackend` and the
discipline writes to it instead of the serial console, so `nxterm` hosts a real `nxsh`. Routing
is **per backend**: input and `Ctrl-C` reach the terminals on the backend they came from and no
others. **The grid grew a selection in M12 Part E** — the one M5 deferred alongside the clipboard —
which is `libterm`'s rather than the server's: see [`clipboard.md`](clipboard.md). Job control and
terminal emulation remain unbuilt.

This Status line has been wrong twice, in both directions, which is worth one sentence: it said
"its clients have not moved yet" until 2026-08-12 while the staging list below had marked all
three ✅ on the day they landed, and it said stage 4 was "not built" on the day the code merged
until the PR #194 review caught it.

The wire contract is [`rsproto-tty-ops.md`](../spec/rsproto-tty-ops.md) (written 2026-08-13,
when Part C gave the category a second channel role); this document is the design behind it.

Written 2026-08-03 as a scoping pass, because "the console/tty server" was referenced as a gate
in four documents without existing anywhere. This says what it owns, what it does not, and what
had to be decided before it could be built. Verified against source 2026-08-12.

## What exists today

Verified against the source rather than recalled:

**Input is a capability.** `/dev/console` is a char-class `DeviceNode` served by an in-kernel
driver (`drivers::console`): COM1 RX IRQ → ring → a parked `sys_io_submit(Read)`. A process
that has the handle can read; one that does not, cannot. The driver delivers **raw bytes** and
says so — "echo and line editing live in userspace".

**Output is not — at the console.** There is no write path there at all: the console's
`CharBackend` has no `submit_write` — the hook exists since Phase 6 Part B.5, for a keyboard's
lights, and the console leaves it empty — and `SYS_DEBUG_KPRINT` is an ambient debug syscall that
takes no handle.

**What reaches a person now travels a handle, and that changed in two steps.** A shell hosted in
a terminal writes its prompt, its results and its errors to the **tty** it was handed
(2026-08-12); and since 2026-09-17 a *stage's* diagnostics do too — `nxsh` gives every program it
spawns a send end of one shared `stderr` and drains it into that terminal
(`userspace/nxsh/src/main.rs`), as does `display`'s output. Since 2026-09-30 so does a program a
stage runs **in a view**: `with` hands it a duplicate of its own `stderr`, which needs the stage's
to carry `DUPLICATE` — until then it did not, and such a program's every line went to `kprint`.
Before that a program's diagnostics
fell back to `kprint`, which reaches COM1 and nothing else, so on a machine with no serial port
they reached nobody at all; the laptop Phase 5 targets is what made that visible.

**What is still ambient** is the fallback: a shell with *no* terminal — a Tier-0 stage, a script
run where there is none, anything before the login chain — still writes through `SYS_DEBUG_KPRINT`, holding no handle, so
a process with an empty namespace can still write to the console and nothing can redirect, pipe,
capture or log that output. The console remains half a capability; the half that is missing is
now narrower than "all output". See `docs/rationale/deferred-decisions.md`,
`TODO(tty-server)`.

**Line editing is duplicated three times** — `eshell`, `session-mgr`'s login, and `nxsh`'s REPL
each implement backspace, echo, and line accumulation over the raw byte stream. They have
already diverged once: `session-mgr`'s `read_line` returned on CR/LF without echoing it while
`nxsh`'s loop echoed CRLF, which is why the password prompt rendered as `alicepassword:` for
weeks.

**Password entry is echo-suppression by convention.** `read_line(..., echo: false)` is a
parameter each caller must remember to pass. A client that forgets echoes the password.

**The single-reader assumption is undocumented in the consumers.** The driver notes it
("single-reader (eshell) in Phase 2"), but today `session-mgr` reads for login and `nxsh` reads
at the prompt. They alternate rather than overlap — session-mgr's login finishes before the
shell spawns, and it reads again only after the shell exits — so this is fragile rather than
broken. A second concurrent reader would race for bytes with no arbiter.

## What the TTY server owns

1. **The line discipline.** Canonical vs raw mode, echo on/off, backspace, word-erase, kill,
   and the line buffer. One implementation instead of three.
2. **The output path.** A writable object, so printing becomes a capability like everything
   else and `SYS_DEBUG_KPRINT` reverts to being what it is: a kernel debug facility for init
   and eshell, before a tty exists.
3. **Exclusive ownership of the raw device.** It holds `/dev/console`; sessions do not. That
   removes the multi-reader race by construction rather than by convention.
4. **Per-session isolation.** Two sessions must not see each other's input.

## What it does not own

Naming these keeps the scope honest — each is a separate design problem that this server would
otherwise absorb by accident.

- **Job control.** `fg`/`&` need process groups, which do not exist in this kernel (no `pgid`
  anywhere), and cannot be built on signals, which the design rejects outright. Interrupting a
  foreground pipeline has to be expressed with the notification queue and process handles. That
  is its own design, and it is *not* a prerequisite for the rest of the rich REPL.
- **Key events.** Shift-Enter continuation needs to distinguish a modifier, which a serial byte
  stream structurally cannot express. The keyboard driver now exists (`/dev/input/raw/0`, M3 Part A); what remains is routing
  those events to a terminal, which is the display + input
  slice), not on this. The rich REPL therefore splits: history, reverse-search and completion
  need cooked lines and can land here; anything needing modifiers cannot.
- **Terminal emulation.** ANSI parsing, scrollback, and a rendered grid belong to the
  compositor terminal, and they do: `libterm` and `nxterm` own them. This server is shaped so
  that terminal is simply another *backend* — the serial console, or an emulator's channel —
  and it contains none of that emulation.

  **What the shell says to its terminal goes the same way — through the bytes, not through
  this server.** Since 2026-09-22 `nxsh` writes `OSC 7` beside every prompt (`ESC ] 7 ; <path>
  BEL`), which is how a terminal learns the shell's working directory; `nxterm` shows it beside
  the window's name. It also emits **SGR** for the four things it knows are structural — the
  banner, the prompt, a table's header row and a diagnostic — and only when there is a terminal
  to read it, so a shell with none writes plain text. **The question is asked in two places**,
  because two kinds of code emit: the library asks
  [`Host::styled`](../../userspace/nxsh/src/host.rs) (the table header, which `display` renders),
  and the REPL loop knows its own `tty` and tests it directly (the banner, the prompt, and the
  diagnostics it and its stages print). **A stage's diagnostic is painted by its level**
  (2026-10-02): an error in the colour of the shell's own, a warning in its own, and a notice
  plain — see [`pipeline-stdio.md`](../spec/pipeline-stdio.md) § *A diagnostic, and its level*.
  `Host::diag` paints nothing: a script's diagnostics are plain, as is `time`'s line. **The
  shell rather than each program**: output here is a
  typed stream the shell renders, so colouring its renderer once colours every program's output,
  where a Unix terminal needs a `--color` flag and an `isatty` check per tool. It is an ordinary escape sequence in the output stream, so the discipline
  passes it through untouched, a backend that does not read it swallows it, and nothing here
  needed an op. The payload is an absolute path rather than the `file://` URL the sequence
  conventionally carries — see `libterm::parse::Parser::directory` for why. `cargo xtask
  check-terminal` is what holds the three crates to the same bytes.

## Shape — the decisions

**The `Tty` rsproto category is `0x0Bxx`** (`../spec/rsproto-wire-format.md`). It sat on
`0x09xx` from this server's first commit until 2026-08-06 without a registry row, colliding
op-for-op with `Surface`, which the registry had assigned that range. It moved when
allocating `Input` surfaced the clash. No message changed shape — a channel only ever carries
one category's ops, which is why nothing broke and why nothing noticed — only the numbers.


### It is a userspace resource server

Like the fs-server, the profile server and the logging service: spawned by a supervisor, bound
into namespaces by a supervisor, never self-registering. It holds `/dev/console` and is bound
at **`/dev/tty`** in each session namespace by whichever supervisor built it — `session-mgr`
for the serial column and, since M7 Part D, `desktop-session-mgr` for the graphical one. Both
bind it through the same `libsession::build_namespace`.

**A graphical session gets `/dev/tty` but not `/dev/console`**, and the two are less different
than that reads: a tty minted through this server sits on the **console backend**, so a
graphical program that resolved `/dev/tty` would be reading the same physical console the
serial column's login is using. Nothing does today — `desktop-shell` never resolves it — and
`TODO(gui-dev-tty)` is where that is tracked, with its trigger now fired.

The consequence is the point: **a session gets `/dev/tty` and not `/dev/console`.** It cannot
reach the raw device at all, because the name is not in its namespace.

### A client gets an IPC channel, not a device node

Two candidates:

- **Extend the char device** with `CharBackend::submit_write` and hand out a `DeviceNode`. Keeps
  `sys_io_submit` as the one I/O verb, but requires kernel work, and a byte device has nowhere
  to put "turn echo off" or "give me raw mode" — those become out-of-band syscalls or ioctl-like
  warts.
- **An IPC channel** (recommended). The tty server is userspace; the way to talk to a userspace
  server here is IPC. Mode changes are ordinary requests on the same channel rather than a
  second mechanism, and it needs no kernel change.

The cost of the channel is that reading a line is a round trip rather than a device read. For an
interactive terminal that is irrelevant.

### Output becomes a write on that channel

`nxsh` writes its prompt and results to its tty handle instead of `kprint`. This is the change
that makes shell output redirectable, and the one that lets a test capture it without scraping
serial.

`eshell` deliberately keeps `kprint`: it is the emergency path that runs when the filesystem —
and therefore the tty server — may not exist.

### One server, many ttys — and which channel gets bound

A tty is *requested*: resolving `/dev/tty` mints a fresh channel for the caller, exactly as
resolving `/log/<principal>` does.

**The distinction that cost an afternoon.** A channel plays one of two roles, and they are
indistinguishable by type:

| Role | Speaks | Who binds it |
|---|---|---|
| **forwarding endpoint** | `Namespace::Resolve`, sent by the kernel | init at `/dev/tty` in the root ns; `session-mgr` **or `desktop-session-mgr`** at `/dev/tty` in each session it builds |
| **minted tty channel** | `Tty::ReadLine` / `Write` / `SetMode` / `Close` | nobody — it is *held*, not bound |

The kernel adopts **any** bound `IpcChannel` as a userspace server, so binding a minted tty
channel produces a namespace entry that answers `Namespace::Resolve` with `Unsupported` — a
`/dev/tty` that exists and cannot be opened. Both are `IpcChannel`s; only the role differs,
and only the binder knows which it holds.

So a session binds a **forwarding endpoint**: `service-mgr`'s route to the terminal server, handed
down service-mgr → session-mgr alongside the fs and profile endpoints `init` handed `service-mgr`,
and the same object the root's `/dev/tty` is bound to, as `/home` shares the fs-server's. A resolve
on it continues into whichever terminal server is running (administration Part E.1b; the server's
own endpoint was handed down until then, and `init` started and bound the server until Part E.1a).
Every program in the session then resolves its own terminal.

**A stage's terminal is not resolved; it is handed down** (administration Part A.2, 2026-09-23).
A resolve mints a terminal on the console, so a stage that resolved `/dev/tty` inside `nxterm`
would prompt on a serial port nobody is looking at. Instead `nxsh` sends `Tty::OpenSibling` on
its own terminal before spawning each stage, and passes the result in the setup message. The
sibling lives on the shell's backend, so the rules for a shared backend decide everything else:
- input goes to whichever terminal is waiting, which during a pipeline is the stage's, since the
  shell only listens for an interrupt;
- `Ctrl-C` reaches both, so the shell can stop the pipeline and a prompt the stage holds ends;
- each terminal has its own echo setting.

A sibling is freed when its stage exits, like any terminal, and `test-interactive` compares the open
count across two identical commands to prove it. There are only fourteen (fifteen until
administration Part E.2 gave the control channel a wait slot), and a stage the server cannot give
one runs without it.

**One consequence for the shell.** Asking for a sibling is a tty exchange, and a `Ctrl-C` that
lands during it is taken by the exchange and recorded rather than left queued. So after spawning
a pipeline, `nxsh` checks the flag as well as waiting for a new interrupt. Otherwise a stage
interrupted while it was being set up ran to completion, which `test-interactive`'s step 19
caught.

### What ends a terminal

A program's terminal ends when the **program** exits: its handle closes, the server sees
`PeerClosed`, and frees the tty. Exit-context teardown makes that prompt.

`Tty::Close` remains for the case that needs it — a supervisor ending a terminal it holds,
as `session-mgr` does with the one it used for the login prompt. It is the revocation point
because a refcounted handle cannot be taken back; the server declining to serve is what
ends the terminal regardless of who still holds the other end.

## Staging

**A migration constraint discovered while building stage 1a, and it shapes the rest.** The
console driver is single-reader, and until every client has moved onto this server,
`session-mgr`'s login and `nxsh`'s REPL still read the device directly. A
permanently-outstanding read in the server *steals their input* — the interactive login test
timed out waiting for a password prompt whose keystrokes the server had swallowed.

So the server submitted a console read **only when a terminal was actually waiting for a
line**. A terminal with no reader competed with nobody, which is what let clients migrate
one at a time instead of all at once. Once every client had moved, the read became permanent
(`userspace/tty-server/src/main.rs`): `Ctrl-C` has to be seen while the shell is busy, when
nobody is waiting for input, and the server is now the console's only reader.

1. **The server, with the line discipline and a writable path.** ✅ 2026-08-03 `session-mgr` and `nxsh` move
   onto it; the three copies of line editing collapse into one. `eshell` stays on the raw device
   and `kprint`.
2. **Echo control as a request**, retiring the `echo: bool` parameter. Password entry becomes
   "the server is in no-echo mode", which a client cannot forget. ✅ 2026-08-03 —
   `session-mgr`'s login moved onto the tty and its copy of the line editor is deleted.
   (An earlier draft of this line said "one terminal per session, closed when the session
   ends". Stage 1c changed that: the session binds the *forwarding endpoint*, so each
   program resolves its own terminal and a terminal ends when its holder exits. See
   "What ends a terminal" below.)
3. **History and reverse-search**, once there is one place that owns line state.
   ✅ 2026-08-03 — `nxsh` reads raw, links the discipline, and keeps its own ring;
   `Ctrl-R` searches it. History and search are pure logic in `nxsh`'s library half, so
   they host-test; the terminal work stays in the binary half.

   **Tab completion joined it on 2026-09-10** and is the same shape: `nxsh::complete`
   decides — where the word begins, whether a command or a path belongs there, what the
   candidates are, how the list is laid out — and the binary half writes the bytes. The
   decision half tests against a `MockHost` in a second; the byte half is proved by
   `test-interactive` pressing Tab at a real prompt.

   Stage 3 is complete except **schema-aware** completion, which is the separate piece
   needing the schema work — `filter siz<TAB>` → `size`, from a pipeline's statically known
   shape. What remains of §11's rich REPL past that needs the rest of the input arm — the driver landed in M3 Part A, but modifier
   state and routing are `libinput` and the compositor (M3 Part C) — or
   a process-group concept (job control).
4. Later, independently: job control (needs a process-group concept), key events (needs the
   input arm above the driver), terminal emulation (needs the compositor).

### Stage 4 — the second backend ✅ 2026-08-13

Milestone 5 Part C. A terminal emulator resolves `/dev/tty` like any program, hands the server
the far end of a channel with `Tty::AttachBackend`, and gives the terminal itself to the shell
it spawns — keeping the backend. That is a pty with the pieces renamed: the emulator holds what
a master would be, and the discipline is here rather than in the kernel.

Two things changed shape and are worth naming, because both were assumptions rather than code:

- **Routing is per backend.** Input goes to a waiting terminal *on the backend it arrived from*,
  and `Ctrl-C` reaches that backend's terminals and no others. It used to go to the first waiter
  anywhere and broadcast to everything, justified by "a session has one" — see the errata below.
- **The terminal handle is handed down, not resolved.** `/dev/tty` is a namespace binding, so a
  program cannot resolve its way to a *particular* window; the emulator passes the handle in the
  child's setup message. Making the *resolved* path work inside a window needs a namespace built
  per application, which is [`graphical-session.md`](graphical-session.md) §6.1's
  question and Milestone 7's work (`TODO(gui-dev-tty)`).

**A terminal's size is its backend's** (pre-Phase-7 Part G.2). `nxterm` sends its grid with the
attach and again at every refit (`Tty::Resize`), and every terminal on the window — the shell's and
each stage's sibling — answers it to `Tty::Size`. Nothing is pushed: `nxsh` asks after every read
and at `Ctrl-C`, so its line and its completion listing fit a window refitted mid-line, and `man`
asks before it renders. The
console's size is unknown, as a serial line cannot say, and a program draws to 80 columns there.

**A program pages on its terminal** (pre-Phase-7 Part G.3) where the shell tells it its output is
shown there ([`pipeline-stdio.md`](../spec/pipeline-stdio.md) § Payload): `page`, and `man`
through the same pager in the coreutils library. It draws in place of writing its output, on the
**alternate screen** `libterm` keeps (`ESC [ ? 1049 h`, and `l` to leave), which comes up clear,
keeps no history, and gives back the screen it covered; it reads the keys raw, a byte at a time so
that what is typed after `q` stays queued for the shell, decodes them as the shell does
(`libline::Keys`), and asks the size at every key. It turns no echo off: the server echoes a
canonical read only. `Ctrl-C`, an `Interrupt` or a read answered empty, leaves it as `q` does. The
shell's `ask` reads the same way, a byte at a time with no echo to turn off, so what is typed after
an answer is the next reader's. A serial line's far terminal may have
no alternate screen, and the pages then stay in its scrollback.

## Stage 3 — line editing, history, and where they belong

Scoping pass, 2026-08-03. Stage 3 reads as "add history", and the interesting part is that
deciding *where* it lives decides the shape of everything after it.

### What Linux does

Worth being precise, because the split is the useful part:

- **The kernel's `N_TTY` line discipline** implements *canonical mode*: erase (backspace),
  kill (`Ctrl-U`), word-erase (`Ctrl-W`), reprint (`Ctrl-R`), and returning completed lines.
  That is the whole of it. It has no history, no arrow keys, no completion.
- **History, reverse-search and completion live in userspace libraries** — GNU readline,
  libedit — linked into the application. Not in the kernel, and not in a server.
- **An interactive program turns canonical mode off.** `bash` clears `ICANON` and `ECHO` via
  `termios` and does *all* editing itself: it wants the keystrokes, not the lines.
- **Arrow keys are escape sequences** (`Up` = `ESC [ A`), parsed by the application against
  terminfo. The kernel passes the bytes through untouched.

One detail sharpens it: `Ctrl-R` means *reprint the line* to `N_TTY` and *reverse-search
history* to readline. The same key means different things at the two layers because the
layers do not overlap — the kernel's editing is what you get when the application does none.

### What that maps to here

Our `Discipline` is `N_TTY`: canonical mode, in the server, returning lines. The question is
whether history joins it there or goes in the shell.

**The decisive argument is completion, not history.** §11 wants *schema-aware* tab
completion — completing on a command's typed parameters. That needs the shell's knowledge of
commands, schemas and bindings, which the tty server does not have and should not acquire.
And completion is not a separate feature bolted beside history: they are the same editing
loop, dispatching on different keys against the same line buffer. Put history in the server
and completion in the shell, and there are two editors fighting over one line.

So the editing loop belongs where completion must be: **in the shell**. Which is exactly the
conclusion Linux reached, for the same reason.

### The obvious objection

*Does that not recreate the fourth copy of line editing we just deleted?*

No, and the distinction matters. The three copies we removed were three **implementations**.
What Linux has is one implementation deployed as a **library**. We already have that: the
discipline is a crate of its own, `libline`, with no syscalls in it, precisely so it can be
linked rather than reimplemented. `nxsh` linking it is not a fourth copy; it is the second
*deployment* of the first copy. (It was `tty-server`'s library half until 2026-10-19, when the
shell came to call more of it than the server does.)

Being honest about the residual cost: two deployments of one implementation can still
diverge in *use* — canonical mode in the server for simple readers, raw mode in the shell
for interactive ones — and a bug fixed in one call path is not automatically exercised in the
other. The discipline's host tests cover it either way.

### What it needs

- **A raw read** returning *available bytes* rather than waiting for a line. The shell reads
  this way, gets keystrokes, and echoes through the write path it already has.

  Built 2026-08-03 as `Tty::Read`, and **without** the `TTY_MODE_RAW` flag this section
  first proposed: two read ops say the same thing with less state. A client asks for what it
  wants per read, and cannot leave a terminal in a mode some later reader did not expect —
  which is a hazard `termios` has and this does not need to inherit.
- **Escape-sequence recognition.** Built: the discipline reads a CSI (`ESC [`) and an SS3
  (`ESC O`) to its final byte, keeping the CSI's first parameter, and reports Up, Down, Left,
  Right, Home, End and Delete (`ESC [ 3 ~`, and the `1~`/`7~` and `4~`/`8~` forms other
  terminals send). Anything else is consumed and never reaches the line, but for a byte that
  cannot end an SS3, Enter say, which ends it and is acted on. Page Up and Page Down
  (`ESC [ 5 ~`, `ESC [ 6 ~`) are reported too, for a program reading keys; the line takes no page. **Canonical mode drops
  every key**, as Linux's line discipline knows no cursor; `nxsh`, reading raw, acts on them.
- **A redraw model.** Built: the discipline holds a cursor, where typing, Backspace, Ctrl-U and
  Ctrl-W act, and says what to write for each edit. Reverse search, history and completion
  replace the line through it, a search's own line included, so it always knows what is shown.
  **Where the terminal says its width** (pre-Phase-7 Part G.2) it places each character by row
  and column from the prompt's width, which `nxsh` tells it with each prompt, moves the cursor
  with `CSI A`/`B`/`C`/`D`, and erases with `CSI K` and `CSI J`. **No cursor is left with a wrap
  pending**: a write that fills a row exactly is followed by a space and a carriage return, which
  leaves the cursor at the next row's start on a terminal that holds the wrap, as xterm and
  `libterm` do, and on one that does not, as `fbcon`. **Nor is that row left joined to the next**
  where the line's text ends on it, at a recalled statement's `\n` or at Enter: up a row and a line
  feed end it. Rows are counted as the terminal lays the text out, and `libterm`'s reflow keeps the
  blanks printed and the cursor's offset, so a line refitted mid-edit is edited at the new width
  from the next key; the end of a row a refit filled is reached by writing its last character, as
  typing reached it. **Where it cannot**, it draws as a dumb
  terminal does, with Backspace and text, and a line that fills its row is drawn wrong there:
  `TODO(serial-size)`, and in canonical mode, whose server does not know where its client's
  prompt ended, `TODO(canonical-wrap)`.

### The cheaper alternative, and why not

**History in the server**: it keeps a per-terminal ring, handles `Up`/`Down` itself, and
returns the recalled line. No raw mode, no client editing, no escape parsing in the shell —
much less work, and it would deliver history and reverse-search now.

It is rejected because it has to be **removed** when completion arrives: the editing loop
moves to the shell at that point, and everything built server-side is thrown away. It also
gives the server shell semantics it should not have, and leaves two shells on one terminal
sharing a history that is not really theirs.

Cheap-now-rewrite-later is the right trade when the later may never come. Here §11 names
completion explicitly, so it will.

### Scope

Stage 3 is **raw mode + the editing loop moving into the shell, with history**.
Reverse-search follows once the redraw model exists; completion is a separate piece needing
the schema work. Splitting them keeps the first landing small enough to verify.

Not in stage 3, unchanged: job control, key events needing modifiers (`Shift-Enter` cannot
be expressed as a serial escape sequence — the driver exists as of M3 Part A, but the
events do not reach a terminal until the compositor routes them), and
terminal emulation.

## Resolved (2026-08-03)

**One server; `session-mgr` closes the tty when the session ends.** It already closes the
session namespace at logout, so this is the same shape: drop the binding, drop its own handle,
and the endpoint's last reference goes with the shell's — the server sees `PeerClosed` and
releases that session's state. Exit-context teardown makes that prompt rather than eventual.

**With one refinement, because closing is not revoking.** Handles are refcounted and this
kernel has no revocation — only `duplicate` and `restrict` — which is inherent to capabilities
rather than a gap. So if any process outlives the session still holding a resolved `/dev/tty`
handle (a background program the shell spawned, inheriting it through the namespace), closing
session-mgr's copy does not take it away, and that orphan keeps a live channel to the console.

The capability-consistent answer is that **the server is the revocation point**: `session-mgr`
tells it the session is over, and it stops honouring that channel regardless of who still holds
the other end. A resource holder declining to serve, not the kernel confiscating. That makes
teardown a guarantee rather than a convention, and it costs one request.

**Backend seam: both backends built (2026-08-13).** The device side was pluggable from the
start — the line discipline talks to a backend, which is the serial console or a channel an
emulator handed over. Building the seam early cost nothing; the claim that retrofitting it
would have cost a rewrite went untested, because the seam held: Part C's server-side change was
a `Sink` enum and a routing split, and the discipline itself was not touched.

**`eshell` is separate, and has to be.** It is the path that runs when the filesystem failed,
so the tty server does not exist when it matters. It keeps the raw `/dev/console` and
`SYS_DEBUG_KPRINT`. The two never overlap because eshell's precondition is the server's
absence — and that is now a stated invariant rather than an accident of timing. **It holds under
`service-mgr` too** (administration Part E.1a): the emergency shell it can ask `init` for is only
for a `critical` server that did not come up at boot, and both critical servers start before the
terminal server does. A critical server that dies later is left to its restart policy.

**`/dev/tty` is the name.** `/dev/console` stays the raw device, held by the server; `/dev/tty`
is the session's cooked view. Close enough to Unix to be unsurprising.
