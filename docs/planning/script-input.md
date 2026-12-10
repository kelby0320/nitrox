# Script input: `ask`

**Status: detailed and built 2026-12-10**, on `main` at #493's merge (`781b2088`), between Phase
8's B.1 and B.2. One PR. **The maintainer's calls: an operator in the shell, `ask PROMPT`, beside `display`;
and built now, before B.2.**

## Why

A script reads files with `open` and writes with `display`, but cannot ask the person anything.
nxsh's builtins are `cd`, `exit` and `help`; a pipeline's first stage has no stdin; and
`libprompt`'s `ask_line_on`, which `account --password` and `nxinstall` ask through, is a library
no command exposes.

## Where it starts

Measured on `main` at `781b2088`:
- **A script's shell keeps no terminal.** Every stage, a script's `nxsh` among them, is handed a
  terminal of its own, a sibling on the window's backend (administration Part A.2). Script mode
  drops it: its `display` and its diagnostics go to the kernel log through `SYS_DEBUG_KPRINT`,
  which a serial line shows and a window does not. So in `nxterm` a script's `display` reaches no
  one, and the stages it runs get no terminal, so `with` cannot ask for a password there. That is
  the "ambience" `TODO(tty-server)` still names.
- **A sibling is the stage's to read**: input goes to whichever terminal waits, `Ctrl-C` reaches
  both, and each has its own echo ([`console-and-tty.md`](../architecture/console-and-tty.md)).
- **The prompt's editor is a statement's**: Enter continues an unclosed `(`, a line goes into the
  history, and Tab completes a command. `editor::Editor`, host-tested.
- **The operators are one table** (`operators.rs`), which the parser, `help` and
  `shell-operators(7)` read, and whose every example a test runs against a `MockHost`.
- **`eval.rs` is at its size entry**: what it gains, it gives up.

## The work

- **`ask [PROMPT]`**, an in-and-out operator beside `display`, its prompt its operand or what the
  pipe brings: `let name = ask "Name? "`. It writes the prompt, reads a line with the shell's own
  editor, and is that line, a `String`.
  - **`Ctrl-C` stops it** as it stops a statement anywhere: the error `interrupted`.
  - **`Ctrl-D` on an empty line** is an error, `the input ended`, which `try` catches.
  - **With no terminal**, an error saying so: a script run with none, a stage given none.
- **The editor answers a question too**: `Editor::answer`, where Enter always ends the line, and
  nothing goes into the shell's history or is completed. Every key that edits a line is the same.
- **`ask` goes on the `Host`**, so `MockHost` answers from a queue, `None` an ended input, and
  records each prompt. The real host reads its terminal, with the terminal's echo off while it
  asks.
- **A script's shell keeps the terminal it is handed.** Its `display`, its diagnostics and its
  `ask` go there, `Ctrl-C` is noticed between its statements, and its stages are given siblings of
  it. With none, the kernel log, as now. `TODO(tty-server)`'s entry says what this closes.
- **`display` moves out of `eval.rs`** with `ask`, into a module of the two, so `eval.rs` stays
  within its entry.
- **Docs**: `ask` in `shell-language.md` and `shell-operators(7)`, from the table; `shell(7)`'s
  scripts section; the deferral; the decision log.
- **Deferred, with its entry: `ask --secret`**, echo off, `TODO(ask-secret)`. A string in the shell
  is never scrubbed as `libprompt`'s buffers are, so a password held there wants its own design.

## Tests

- **Host**:
  - `ask`'s value, its prompt from the operand or the pipe, an ended input as an error `try`
    catches, an interrupt as `interrupted`, and no terminal;
  - the editor's answer mode: Enter on a line holding `(` ends it, Tab inserts nothing, and the
    history is untouched;
  - `ask`'s example, run against a `MockHost` that answers it.
- **`test-interactive`**, on serial: `ask` at the prompt, answered, its value shown.
- **`check-terminal`**, in `nxterm`: a script that asks and displays, answered in the window, and
  the answer and the display on the grid. A script's `display` reached no window before.
- Each is controlled against its mutation: `ask` refused, the answer mode continuing a line, the
  script's terminal dropped.

**Built 2026-12-10** ([`shell-language.md`](../spec/shell-language.md) v1.6, §10b and §11i). Where
it departs:
- **`display` and `ask` are `Interp` methods in `eval/terminal.rs`**, a child of `eval`, so they
  reach its private evaluator: `eval.rs` is 12 lines shorter, and its size entry with it.
- **`ask` reads a byte at a time**, in `nxsh::answer` over a `Keyboard` the real terminal
  implements, and the prompt hands a line's `ask` what it read past the line, so what is typed
  after an answer is the next reader's (the review: first, what followed Enter was dropped).
- **No echo is turned off**: the server never echoes a raw read (the review).
- **A terminal that closes while `ask` waits ends the script**, past any `catch`, and `ask` and
  `display` refuse a second value (the review).
- **The gates' prompts**: `test-interactive`'s are made by `++`, as a prompt typed in the line that
  asks is in that line's echo, which the session refuses to wait for; `check-terminal` waits for
  `who:`, as `nxterm` logs a row without its trailing blanks, and types its `\` through a key
  `type_text` gained.
- **Controls**: `ask` refused fails its three tests and its example; the answer mode continuing a
  line, or completing on Tab, fails the editor's; the script's terminal dropped fails
  `check-terminal` at `who:`, the script's own error, `ask` has no terminal to ask on, going to the
  kernel log.
