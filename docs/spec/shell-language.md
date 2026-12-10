# Nitrox: Shell Design Notes (v1.6)

## Status

**Implemented through Milestone 4** (2026-08-04) — `userspace/nxsh`; `time` since Phase 6 Part H.2
(2026-10-08), §3; v1.3's paths, `~`, running a file by its path and `$args` since pre-Phase-7
Part C.1 (2026-10-19), and its line editing (§11c-1) since Part C.2 (2026-10-19); v1.4's `help`
since Part G.4 (2026-11-18); v1.5's `$env` assignment since Part H.6 (2026-11-23); v1.6's `ask` and
a script's terminal since 2026-12-10 ([`script-input.md`](../planning/script-input.md)). This is the language reference: grammar, operators and semantics. Sections
describing `form` and the display integration are **not built** and are tracked in
[`display-arm-plan.md`](../planning/display-arm-plan.md).

Working capture of shell design decisions. Semantics (execution model, error handling, type
system, function semantics), grammar (lexical/expression, statement/control-flow, pattern
matching, literals/ranges/modules), coreutils scope, and REPL/interactive behavior are all now
covered for a first pass. Remaining gaps are listed in §12 — none block implementation of the core
language and shell. Update in place as the design progresses; don't treat this as final.
Companion document: `docs/architecture/ui-composition-model.md` (windows/widgets as resource servers,
window-to-window composition) — graduated to `docs/architecture/` with Milestone 8, upstream of
this one where they touch
(e.g. `form`'s mechanics), but this doc stands on its own for shell/language concerns.

### Changes in v1.6 (2026-12-10, `ask`, and a script's terminal)

- **§10b — `ask [PROMPT]`**: a line the person types after PROMPT, read with the prompt's own
  editor, as a `String`. `Ctrl-C` stops it as it stops a statement; `Ctrl-D` on an empty line is an
  error, `` `ask`: the input ended ``; with no terminal, an error saying so; a terminal that closes
  while it asks ends the script.
- **§11i — a script keeps the terminal it is handed**: its `display`, its diagnostics and its `ask`
  go there, `Ctrl-C` is noticed between its statements, and its stages are given siblings of it.
  Until v1.6 a script dropped it, and in a window its `display` reached no one.

### Changes in v1.5 (2026-11-23, `$env` written through)

- **§9d — an assignment to `$env` writes the environment**: what each program gets, and what `cd`
  and `~` read. A field the environment lacks is a new variable. `PWD` stays `cd`'s to change.
  **`$env` is one environment**, read and written alike at the prompt, in a `def` and in a
  closure (§5a), and no binding takes its name.
  Until v1.5 `$env` could not be assigned, which the shell did not hold: an assignment changed the
  binding alone, and the next `cd` put it back.
- **§3 — `cd` and `exit` take one argument, or none**: a second is refused, and a flag is named as
  one. Each read its first and ignored the rest.

### Changes in v1.4 (2026-11-18, the operators' table and `help`)

- **§3 — `help` is a builtin**: what an operator, a builtin or a keyword does, from the tables the
  shell reads, so `help` is no longer a program's name to take. It may head a pipeline, its value
  going on (`help trim | count`); `cd` and `exit`, which act on the shell, may not, and no builtin
  takes a pipe.
- **§10b — the operators are one table**, `userspace/nxsh/src/operators.rs`: what each takes, a
  line saying what it does, and an example the tests run. `shell-operators(7)` is that table.
- **§7, a sketch from before the grammar settled, is gone**: it used `print`, `ls` and
  `validate_schema`, which never existed.

### Changes in v1.3 (2026-10-19, the shell's paths and line editing)

**These change semantics at the edges.** Every relative path the shell handed the namespace itself
failed, since the kernel refuses a relative lookup, and a program could not be run by its path at
all.

- **§9h — a relative `use` path is relative to the file it is written in**, lexically, and to the
  working directory at the prompt and with `-c`. A cycle is refused.
- **§8c-2 — `~` is `HOME`** at the start of an unquoted word.
- **§3 — a path at a statement's or a stage's head runs it**, and the shell decides what runs: an
  ELF file, a `#!` interpreter, or `nxsh`. A script reads its arguments as `$args`.
- **An error naming a path quotes it**, so a trailing space shows.
- **§11c-1 — the line being typed has a cursor**, and a table says what each key does.
- **§10c/§10d — `rename` takes a path for NEW**, as its program has since it was built, resolved
  against `PWD` like every other operand. It never copies, so a rename across mounts is an error.

### Changes in v1.2 (2026-08-04, language-completeness pass)

**Unlike v1.1, this pass does change semantics.** It comes out of an audit of the built language
against this document, driven by running the interpreter rather than reading the grammar — which
is why several items below are "the design says X and the implementation does Y," and the
resolution is not always that the implementation is wrong.

The through-line: the language could *test* values but not *transform* them, and could not finish
a loop. Everything below is one of those two, or a mechanism this document already specified that
turned out to be unreachable from where it was meant to be used.

- **§2 — errors are now constructible, and `?` is retired.** There is no `Result` *value* in a
  language whose values are exactly what TSM1 can represent, so `?` had nothing to mark and was a
  no-op in the implementation from the start. `fail` replaces it as the missing half: a script can
  now *raise* an error, not just catch one. The error value gains a `kind` vocabulary, and a
  failed pipeline carries its per-stage status **on the error**, which is where §2's "the status is
  in hand" claim actually lands.
- **§6 — `parse T`, the converting sibling of `expect T`.** Conversion ran one way only: `format`
  and `++` produce strings and nothing consumed them. Text read from a file or typed at a prompt
  could never become a number.
- **§6/§8c — `expect`, `assert` and `parse` are legal pipeline stages.** They were expression-only
  in the implementation, so §6's own examples (`ls | filter … | expect Table<{…}>`) did not run.
  The type system's one real mechanism was unreachable from the pipeline it was written for.
- **§9c — `break` and `continue`.** Absent from the statement grammar in v1.1, and their absence
  is load-bearing: with `return` the only early exit, "stop at the first match" cannot be written
  inside a loop without draining it.
- **§9c/§8c — `try`/`catch` is an expression**, so a failure can produce a fallback *value*
  (`let cfg = try { … } catch { default_config() }`). It closes `TODO(try-in-expression-position)`,
  which asked for exactly this and named this pass as the place to do it. Alongside it, §8c's
  `primary` production is corrected: it never listed `block`, `if` or `match`, all of which have
  been expressions since v1 — which is why `try`'s absence looked deliberate.
- **§10b — the operator set grows** by the families that were missing rather than by taste:
  reduction (`sum`/`min`/`max`/`avg`/`reduce`), strings (`split`/`join`/`trim`/`replace`/`upper`/
  `lower`), records (`keys`/`values`/`merge`), numbers (`round`/`floor`/`ceil`/`trunc`/`abs`), and
  `capture` for regex submatches. §10a's own dividing rule puts every one of them here rather than
  in a program.
- **§8a/§8c — `in` joins the comparison tier**, and the sequence operators accept a `String` (its
  characters) and a `Range` (its values), which is where substring, slicing and length come from
  without a second vocabulary.
- **§8e — bitwise operators, deliberately deferred** with the collision analysis recorded, because
  all three conventional symbols are already spoken for.
- **§11f — `exit` takes a status.** **§11h (new) — interrupting**, the question §11g never asked:
  the system has no `SIGINT` to inherit, and nothing replaced it.

### Changes in v1.1 (2026-07-22, consistency pass)

Editorial corrections found while checking the design against the implemented system; **no
semantic decisions were changed**. See `docs/planning/shell-coreutils-plan.md` for the build
plan and the full gap analysis this pass produced.

- **§1** — corrected a stale crate reference (`librt` → `libos`; `librt` was cut, decision log
  2026-07-13; in-process concurrency is libos tasks over `sys_wait`).
- **§9d** — reworded so the `Value` collection representation (`Table`/`List`/`Record`) reads as
  the *planned* enum shape, not an existing one. **Implementation reality (2026-07-22):** the
  in-memory `libstream` `Value` today carries only scalars + `Str`/`Bytes`/`Handle`; the `List`
  (0x07) and `Record` (0x08) wire tags are *reserved but `Unsupported`* in the codec. The whole
  data model in §5c/§6/§9d/§9f — tables, subset-match, CoW rebind, Arc-clone capture — depends on
  adding those variants and their codecs. This is the first substrate item in the build plan, not
  a given. The governing rule "**`Value` is exactly what TSM1 can represent**" (§6) becomes
  literally true once they land; until then it describes the target.
- Renumbered the trailing sections so numbering is contiguous (old §12 → §11 "REPL", old §13 →
  §12 "Open questions"); the missing §11 in v1 was a working-notes gap, not a dropped section.

## 1. Pipeline execution model

- **Concurrency:** Unix-style. Each stage in `a | b | c` is a concurrently-running process,
  streaming records to the next via IPC, not an iterator chain the shell drives serially.
- **Backpressure:** handled by the underlying IPC channel's bounded queue depth. A slow
  consumer's channel fills, the producer's write blocks/awaits. No shell-level flow control needed
  on top of this.
- **Early-consumer cancellation** (the `yes | head -1` case): falls out of existing primitives, no
  new mechanism. `head` reads what it needs and closes its read end; the producer's next write
  surfaces `PeerClosed`, which library code (`libstream`/`libos`) treats as "stop producing, exit
  cleanly." No signals involved, consistent with the system's existing no-signals stance.

### Error propagation — three distinct categories, three different owners

"An error in the pipeline" was ambiguous until split into what's actually being described:

| Category | Mechanism | Owner |
|---|---|---|
| Row-level data error (one record failed, stream continues) | TSM1 `error_tag` record, inline in the body | Each stage decides whether to handle or forward |
| Diagnostic output (warnings, progress, "skipping X") | `stderr` channel — separate from the pipe entirely, each message an error, a warning or a notice ([`pipeline-stdio.md`](pipeline-stdio.md) § *A diagnostic, and its level*) | Bypasses the pipe by default, surfaces to display/log; the shell paints an error red, a warning yellow, and a notice plain |
| Fatal stage failure (a stage crashes outright) | Process lifecycle notification (`ChildExited` / `PeerClosed`) | The shell, which spawned every stage and already watches these |

**Default for row-level errors:** pass-through. A stage with no specific handling for an
`error_tag` record forwards it untouched rather than silently dropping it. Prevents errors from
vanishing just because they were piped through commands that didn't think about them — they
surface wherever something finally looks (`display`, terminal). Deliberately biased toward
visibility over bash's common failure mode of errors disappearing into `| grep foo`.

**Default pipeline policy:** fail loud, don't fail silent. A non-zero or crashed stage anywhere
makes the overall pipeline report as failed by default. This does **not** mean downstream stages
get torn down — a later stage still finishes processing whatever data it already received. **A
program that failed and sent nothing ends the pipeline there**: an operator after it has no value
to work on, and its missing operand would hide the failure that is the answer.

**Eager-abort opt-in — `strict { ... }` block, not a global flag.** Deliberately local and
visible rather than a bash-`pipefail`-style ambient mode switch, consistent with the no-implicit-
capture/no-global-`$?`/no-ambient-env stance used throughout. Inside the block, first stage
failure causes the shell to terminate remaining stages immediately. Needs no new mechanism: the
shell already holds process handles for every stage it spawned, so "abort the rest" is an ordinary
capability-mediated terminate call on handles it already owns — not signal delivery, consistent
with the system's no-signals stance. (**That terminate call does not exist yet**: the right is
granted on every spawned handle and no syscall consumes it, so `strict` currently labels the
remaining stages cancelled rather than stopping them. Same missing piece as §11h, closed by the
same syscall.) Composes independently with `try`/`catch` (`try { strict { a
| b | c } } catch { ... }`) since they govern different things — `strict` changes behavior *during*
execution, `try`/`catch` governs control flow *after* the pipeline resolves.

**Composite exit status — first-class typed value, not a bash-style array hack:**

```rust
struct StageStatus {
    command: String,
    exit_status: i32,
    crashed: bool,     // true = no clean terminator was ever sent (process died unexpectedly)
    cancelled: bool,    // true = the shell proactively terminated this stage (strict-mode abort)
}

struct PipelineStatus {
    stages: Vec<StageStatus>,  // one per stage, in pipeline order
}
```

**Each stage the shell starts is one**, an adapter it placed between a program that writes bytes
and one that reads the stream among them (`pipeline-stdio.md` § Two kinds of stream): `list | prog`,
`prog` a program that reads bytes, reports three, `list`, `text` and `prog`. Each stage's exit is its own, paired by the pid its process
handle states, whatever order the exits come in.

Just a `Record`/`Table` like anything else — no new mechanism. A derived boolean ("all stages
exited 0, none crashed") covers the casual `$?`-equivalent case without losing per-stage detail
for scripts that want it.

## 2. Control flow and error handling

- **`try`/`catch` is an expression (v1.2)** — `let x = try { … } catch { … }`, with the catch branch
  supplying the fallback value. This is the recovery form that replaces what a propagation operator
  would have offered, and it offers more: the branch sees the error, so the default can vary by
  `kind`, log first, or re-raise with `fail`. Grammar and rationale in §9c; it closes
  `TODO(try-in-expression-position)`.
- **`try`/`catch`** — sugar over branching on a Result-shaped value, *not* real exception
  unwinding. No stack-unwinding across unrelated call frames. Consistent with the system's
  rejection of hidden non-local control flow (no signals) elsewhere.
- **`?` operator — retired in v1.2.** It was specified as Rust-style propagation (exit the current
  function, hand the error to the caller) and was implemented as an identity function, which is
  not an oversight so much as the only thing it could be. `?` earns its keep in Rust because the
  *default* there is to return a `Result` **value** that the caller must inspect; `?` is what marks
  the point where you decline to. This language has no `Result` value and cannot have one — §6's
  governing rule is that a value is exactly what TSM1 can represent — so a failing expression does
  not *return* anything to be unwrapped, it fails, and propagation is already the default. `?` had
  nothing left to mark. Removing it costs no expressiveness and stops a decorative operator from
  reading like a load-bearing one.

  **This retires one of `?`'s five jobs and touches none of the others.** The token is doing a lot
  of work in this grammar, and only the postfix-expression form is affected:

  | Form | Meaning | Status |
  |---|---|---|
  | `let a: Int?` | nullable ascription — `a` is an `Int` **or** null (§6, §9e) | unchanged |
  | `{ size?: Int }` | record-shape shorthand for `size: Int?` (§8c) | unchanged |
  | `x?.field` | safe navigation (§9e) | unchanged |
  | `a ?? b` | null coalescing (§9e) | unchanged |
  | `expr?` | Result propagation | **retired** |

  The first two are type-position and the next two are their own tokens (`?.`, `??`); in the parser
  they are separate arms from the postfix one, so "retiring `?`" is a two-arm change and the
  nullable type system is not part of it.
- **`fail` — raising an error, the half that was missing.** `try`/`catch` could catch an error and
  nothing in the language could produce one: the only in-language failure was `assert`, whose
  message is permanently "assertion failed". So a `def` could validate its arguments and could not
  say what was wrong with them — the diagnostic quality the rest of this design insists on was
  available to the interpreter and not to the code written in it.
  ```
  def open_config(path: String) {
      if !(path ~= /\.toml$/) { fail "config must be a .toml file, got: " ++ path }
      ...
  }
  ```
  `fail <String>` is the common form. `fail <Record>` raises that record as the error value, for a
  caller that wants to `match` on more than a message (§9f) — it must carry at least
  `message: String`, and a missing `kind` defaults to `"Error"`.
- **The error value has a shape, and `kind` is a small vocabulary.** `catch (e)` binds an ordinary
  `Record` — deliberately not a new kind of thing, so §9f's pattern matching needs no new grammar
  to take it apart. Every error carries `{ kind: String, message: String }`; some carry more.

  | `kind` | Raised by |
  |---|---|
  | `Error` | `fail` |
  | `TypeError` | a failed ascription — `let x: T`, a parameter, `expect T` |
  | `ParseError` | `parse T` on text that is not a `T` (§6) |
  | `AssertionFailed` | `assert` |
  | `PipelineFailed` | a stage exited non-zero, crashed, or was cancelled (§1) |
  | `Interrupted` | the terminal's interrupt event (§11h) |

  **Subset match (§6) is what keeps this extensible**: a `catch` that reads `e.message` keeps
  working when a kind is added, and one that matches `{ kind: "ParseError" }` says exactly what it
  meant. The vocabulary is expected to grow; it is closed at any given moment so that matching on
  it is worth doing.
- **No global `$?`.** Rejected as ambient state — invisible information flowing outside explicit
  data flow, the same category of thing (ambient authority, implicit env inheritance) rejected
  elsewhere in the system. Dissolved rather than worked around: pipelines are **expressions that
  evaluate to a value** (nushell/PowerShell-style), so there's no separate "go check afterward"
  step for `$?` to exist for. `PipelineStatus` (§1) is the real answer to "what's the status of a
  multi-stage pipeline," not a single scalar pretending to represent several stages.
- **Where `PipelineStatus` actually arrives — corrected in v1.2.** v1.1 said `let result =
  my_pipeline` "puts the status directly in hand." It does not, and cannot: a pipeline's *value*
  is its **data** — that is the whole point of a stage's output being a stream — so the status has
  nowhere to sit in the success case, and in the failure case the pipeline fails loud (§1) and
  never reaches the `let` at all. The implementation split the difference by binding the status
  record to an undocumented name in the current scope, where the failure path then discarded it
  before anyone could read it: the report was built and thrown away in exactly the case it exists
  for.

  **Resolution: a failed pipeline carries its per-stage report on the error value.**
  ```
  try {
      list ./src | count-lines | save ./out.tsm
  } catch (e) {
      # e.kind == "PipelineFailed", and:
      e.stages | filter exit_status != 0 | display
  }
  ```
  `e.stages` is `List<{command: String, exit_status: Int, crashed: Bool, cancelled: Bool}>` — the
  §1 shape, unchanged, delivered where the question is asked. "Did it work" is the `try`/`catch`
  itself; "which stage, and how" is one field away; and the success case stays what it always was,
  the data. No ambient binding, nothing to discard.
- **REPL-only convenience binding** (name TBD, e.g. `$last`): holds the most recent top-level
  pipeline's result, scoped only to the interactive session. Deliberately unavailable inside
  function bodies or scripts — same pattern as Python's `_` / IPython's `Out[]`. Gets back bash's
  ad hoc interactive convenience without reintroducing ambient state into real functions.

## 3. Language shape

- **Split grammar**, not uniform command-invocation-shaped. Real keyword-level syntax for control
  flow (`if`, `for`, `let`, `def`, `try`/`catch`) — not commands that happen to take a block
  argument. Matches what nushell/PowerShell actually do underneath their pipeline-object framing;
  chosen because the shell's language is meant to work as a real scripting language, not just a
  command launcher.
- **Expression-position escape hatch for pipelines:** parens, `(pipeline)`, to use a pipeline
  result where an expression is expected — e.g. `if (files | count) > 0 { ... }`. Follows
  nushell/PowerShell convention directly.
- **Keyword-collision override: `^`**, matching the nushell precedent (`^ls` forces literal
  external resolution, bypassing keyword/builtin/generic-operator lookup entirely). One flag worth
  keeping in mind rather than treating as fully closed: `^` is a common bitwise-XOR symbol in
  C-family languages, so there's a minor collision risk if that operator is wanted later — judged
  low-risk for a pipeline/data-oriented language, but noted rather than silently decided.
- **Four-way command categorization** (resolved by the split-grammar decision plus the
  generic-operator distinction in §5c):

  | Category | Examples | Why |
  |---|---|---|
  | Language keywords | `if`, `for`, `let`, `def`, `try`/`catch`, `break`, `continue`, `fail`, `expect`, `assert` and `parse` as stages, and `time` as a prefix | Pure syntax, not commands at all |
  | Shell-state builtins | `cd`, `exit`, `help` | Act on the shell itself: `cd` and `exit` change its state, which an external process structurally can't reach back and do, and `help` reads the tables the shell parses by. No builtin takes a pipe, and only `help`, which changes nothing, heads one: a stage failing after `cd` would come too late to undo it. A builtin's name at a statement's head is the builtin, given what follows as its words; a name bound to the same word is read there alone, `help`, or in parentheses, `(help) + 1` |
  | Generic value operators | `filter`, `sort`, `select`, `save`, `open`, `each`, `map`, `display`, `ask`, `format`, `last`, `skip`, `dedupe`, and the §10b families: `shell-operators(7)` has each | Generic dispatch over `Value`'s structural shape — can't cross IPC without knowing the schema ahead of time; see §5c and §10b |
  | External programs | `list`, `copy`, `move`, `remove`, `mkdir`, `touch`, `rename`, `date`, `sleep`, `whoami` | Ordinary userspace programs speaking TSM1 on stdio for pipeline composability. **Not** resource servers — resource servers (`fs-server-ext4`, block/device drivers) are a distinct, narrower category of long-running service speaking `librsproto`; an external program may be a *client* of one, but implementing `librsproto` is not required to participate in a shell pipeline. Full scope and naming rationale in §10 |

  **`time PIPELINE`** (Phase 6 Part H.2, 2026-10-08) times a pipeline: it runs as ever and yields
  its value — or its failure — and when it ends a line goes to `stderr` saying how long it took, by
  the kernel's monotonic clock, and what each disk and the page cache did meanwhile, from the device
  manager's `/dev/devices/io.tsm` read before and after
  ([`device-manager.md`](../architecture/device-manager.md) § 5):

  ```text
  time: 12.34 s; blk-0: 1,200 reads 4.8 MiB, 300 writes 5.0 MiB, busy 3.21 s; page-cache: 1,200 fills 4.7 MiB, 300 write-backs 1.2 MiB
  ```

  A device whose counts did not move is left out, and so is a count that did not; with no table
  bound, the line is the time alone; with nothing moved, `no disk I/O`. **It is a prefix, not a
  command**: at a statement's or a stage's head and followed by an argument, `time` takes the
  whole pipeline after it — `time list /home | count` times both stages. Alone, or before `=`,
  it is an ordinary name (D9), and `^time` reaches a program of that name. The line is plain
  ASCII, since it is read off a screen during a measurement and off a serial console by
  `test-interactive`.

  **`with` is taken, by an external program** (administration Part A, 2026-09-23): `with VIEW
  PROGRAM ARGS…` runs a program in a view, through the view broker. It is recorded here so that a
  future keyword does not claim the word — `as`, `in` and `use`, the obvious alternatives, are
  keywords already. Should a keyword ever need it anyway, `^with` still reaches the program.

- **A path at a statement's or a stage's head runs it** (v1.3), as in bash: `./tool x`,
  `../bin/tool`, `/bin/date`, `~/bin/x`, and `^./tool`. The path resolves against `PWD`, after `~`
  expands (§8c-2), and its arguments pass as written. A path anywhere else is a string, so `open
  ./x` and `let p = ./x` are unchanged; a path typed alone at the prompt runs rather than printing
  itself. A bare name is found in `/bin` alone. The program's `argv[0]` is its name as typed, with
  `~` expanded, as bash's is.
- **What runs is the shell's decision**, since the kernel loads only ELF and reads no `#!`:
  - an ELF file is spawned;
  - a file whose first line is `#!` runs the interpreter that line names — a path, or a name in
    `/bin`, with at most one argument — given the file's path and the arguments after it. The
    path resolves as a head's does: `~` expands, and a relative one is against `PWD`, as Linux
    resolves a `#!` against the working directory;
  - any other file runs as an `nxsh` script in a new `nxsh` process, as bash runs a file with no
    `#!`.

  An interpreter must itself be ELF, and a directory is not a program. An empty file runs as an
  empty script, and does nothing. `use` (§9h) is how a file is loaded into this shell instead.
- **A script's arguments are `$args`** (v1.3), a `List<String>`. `nxsh SCRIPT ARG…` and `nxsh -c
  SOURCE ARG…` bind what follows the script or the source; at the prompt it is empty. It is bound
  by the shell and cannot be assigned; `$env`, the environment, can (§9d).

## 4. I/O: `save` / `open` replace redirection

`save <path>` (output) and `open <path>` (input) replace `>` / `<` **entirely** — no leftover
low-level byte-redirect case remains, because TSM1 already auto-wraps unstructured text output
into a single-column `Table<String>`; there's no such thing as a raw untyped byte stream in this
pipeline model to begin with. Format inferred from extension (`.csv`, `.json`, `.txt`, `.tsm`).
**Text ends at its last character that is not a NUL** (PR #371 review): a snapshot such as the
kernel's `/dev/log` is read whole, its last page padded with NULs, which were a last line of them.
**`save` replaces what the file held**, a shorter value shrinking it and an empty one leaving it
empty: it writes a temporary beside the file and renames it over, so a save that fails leaves the
file as it was. **`open` and `save` take a file of at most 8 MiB**, `libfs`'s `MAX_COPY`, and
refuse a larger one.

**`open` accepts multiple paths, concatenating them into one stream** — `open a.txt b.txt`. This
absorbs `cat`'s job entirely (§10a); "open these paths as one stream" is a more natural reading of
what `cat` was ever doing than a second, near-identical verb would be.

**Their paths are words**, read as an external program's and `cd`'s are: `open hello.txt` and
`save Documents/out.txt` name files, where an expression would read a field access and a division.
A computed path is parenthesised, `open (f)`, and evaluated. A block's `{` and a list's `,` end
the paths, so `for line in open log.txt { … }` reads one file.

## 5. Functions

### 5a. Scoping and nesting

- **Named (`def`) functions do not capture their enclosing scope.** A function's parameter list
  is a complete, honest account of its inputs — nothing arrives except what's declared. Same
  reasoning as env vars being explicit namespace-scoped resources instead of ambient inheritance,
  and no global `$?`: anything that can silently read from wherever it happened to be defined
  can't be understood from its signature alone. **`$env` is not one of those**: it is the shell's
  environment, which a function's programs run with whatever it declares, and a function reads and
  writes it as the prompt does (§9d, v1.5).
- **Anonymous closures are the deliberate exception** — they exist specifically to capture nearby
  locals (`ls | filter { |row| row.size > threshold }`), and forcing that through explicit
  parameters would make the common case painful for no real gain. Capture is by value, at
  creation (settled previously) — snapshots the closed-over variables when the closure is defined,
  avoiding the classic "closure captures the loop variable, everyone sees the final value" bug
  class without needing a borrow checker. This mirrors Rust directly: a nested `fn` doesn't
  capture; a `|x| ...` closure does.
- **`def` can nest inside `def`**, for local organization (a helper visible only inside the
  enclosing function). Same no-implicit-capture rule applies to the nested `def` — nesting is a
  visibility scope, not a capability grant. Again mirrors Rust's nested-`fn`-item behavior.
- **`def` bindings are hoisted** within their declaring scope, so two functions (including nested
  helpers) can call each other regardless of textual order — needed for mutual recursion. `let`
  stays sequential (must exist before use), since it's tied to actual evaluation, not a
  declaration.

### 5b. Calling convention — deliberately split from external-program invocation

Script functions and external programs are called differently on purpose, not unified under one
convention. Two different things (running your own code vs. invoking a program) get two different
shapes, which also happens to resolve how closures fit the type system (§5c):

```
# Script functions — parens, named args
def greet(name: String, loud: Bool = false, times: Int = 1) -> String {
    let punctuation = if loud { "!" } else { "." }
    return name ++ punctuation
}

greet("Alice")
greet("Alice", loud: true, times: 3)

# closures — trailing-block style, in-process only
let threshold = 1000
ls | filter { |row| row.size > threshold }

# External programs — bareword, --flag, unchanged
ls --long /some/path
sort size --reverse
```

- **Parameters:** positional for required inputs, named (`loud:`) for the rest — closer to
  keyword arguments than to external `--flag` syntax.
- **Defaults are evaluated fresh per call**, in the function's own parameter scope — not once at
  definition time. Deliberately avoids the classic mutable-default-argument trap (Python's
  `def f(x=[])`, where every caller who omits `x` shares the same object). This also lets a later
  default reference an earlier positional parameter: `def f(a: Int, b: Int = a + 1)`.
- **Variadic (rest) parameters** for the "list of files" case: `def cat_files(...paths:
  List<String>)`. Must be the last positional parameter.
- **Arity / unknown-named-arg mismatch is an error**, not silently padded with null — same
  fail-loud default used throughout (§1).
- **Return: implicit last-expression value; `return` only for early exit.** Matches Rust, and
  matches "pipelines are expressions" (§2) — a function body is itself an expression producing a
  value; `return` exists for exiting *before* the end, not as the normal way to hand back a result.
  (v1.1 named `?` here too; it is retired — see §2.)
- **Pipeline-fill placeholder — settled: explicit `_` required whenever an argument list is
  present; implicit fill only for the bare, argument-free call.** Pure implicit-first-param-fill
  was rejected on a concrete correctness gap: nothing enforces that a function's first parameter
  is always the "data" slot (`def scale(factor: Int, data: Table)` would silently receive the
  piped table into `factor`). Generic value operators get to have implicit fill safely because
  they're a small, closed, system-standardized set where "first thing is the operand" is a hard
  contract; arbitrary `def` functions have no such guarantee, so the language shouldn't guess.
  ```
  ls | summarize                          # bare call, unambiguous — fills the sole slot
  ls | summarize(_, label: "src files")   # explicit list present — _ marks the pipe target
  ```
  Omitting `_` when an argument list is present is a parse-time error, not a silent guess. Applies
  only to `def`-function calls (parens/named convention) — external programs keep implicit stdin
  (a separate, already-settled mechanism) and generic operators keep their existing bareword form.
- `def`'d functions are themselves callable-by-reference (`filter(is_big)`), same as a literal
  closure — falls out for free once functions are real runtime values (§5c), no separate mechanism
  needed.

### 5c. Functions and closures are language-only values — not `Value`, not TSM1

Tying this to the same rule ascription already uses: **`Value` is exactly what TSM1 can
represent — no more, no less.** A closure can't cross a process boundary (nothing to encode it
as), so it was never a candidate for the `Value` enum; adding it would have been the actual
inconsistency — a member of the type system that provably can't survive IPC, sitting next to ones
that can. Named functions and closures are real, first-class, assignable runtime values, they just
live in a category TSM1 was never trying to cover — same relationship Python functions have to
JSON.

**Consequence for the builtin/external boundary:** anything that accepts a closure argument
(`filter`, `each`, `map`, a hypothetical `sort_by { |a,b| ... }`) cannot be an external program —
there's nothing to send over IPC. This is the actual dividing line behind the "generic value
operators" category in §3, and it isn't closure-specific: `sort size` needs the same generic,
schema-agnostic access to an arbitrary `Table` that `sort_by { ... }` does, whether or not a
closure is involved. The real rule: **builtins in this category do generic dispatch over `Value`'s
structural shape; external programs define their own fixed schema.** `save`/`open` belong here too
for the same reason — serializing an arbitrary table means walking whatever columns showed up,
the same generic-schema requirement as `sort`. Not a closed, hardcoded list either — a user-defined
`def` that wants to do its own generic dispatch over an arbitrary `Table` gets the same capability
for free; "generic operator over `Value`" is an open category, not a privileged blessed set.

Practical payoff: most of a typical pipeline (`ls | sort size | take 5 | select name | display`)
costs exactly one process boundary (`ls` producing over IPC) — everything after runs natively on
the in-memory `Value` tree inside the shell process, no re-serialization, no additional spawns.
Meaningfully de-risks how much the builtin/external boundary depends on process-spawn cost, since
the densest, most frequent chains no longer touch it at all.

## 6. Type system

- **`Value` is exactly what TSM1 can represent — no more, no less** (see §5c). This is the
  governing rule for what belongs in the `Value` enum at all: functions and closures are real
  runtime values but are deliberately excluded, since they can't cross a process boundary.
- **Dynamic core**, optional runtime-checked annotations — not static typing. Deliberate choice
  given the language is fully interpreted (no JIT, no compiler — closer to CPython/Lua than to
  Rust in this respect). Static typing's usual payoffs (compiler-driven representation choices,
  JIT specialization) don't apply without a compiler or JIT to exploit them; a sound static system
  would also need a coherent story for the boundary where a script calls an external program whose
  output schema isn't knowable until it actually runs — and that boundary is the majority of what
  a shell script does, not a rare edge case worth walling off.
- **Duck typing over structural types was already the committed core semantic** (`sort`/`filter`/
  `select` already work on whatever fields are present) — the type-annotation question was really
  "what optional layer sits on top of that dynamic core," not "static or dynamic" from scratch.
- **Mismatch is an error, not a warning.** Consistent with the fail-loud pipeline default (§1) — a
  warning can be silently accumulated and ignored, which is the exact failure mode already
  rejected elsewhere.
- **Type annotations are a textual notation for a TSM1 `Schema`, not a separate concept.** The
  wire format already carries `field_count` + typed `Field`s in every stream header before any row
  arrives. `Table<{name: String, size: Int}>` in the language *is* how you write a `Schema` by
  hand; checking an annotation against an incoming value is checking it against the schema already
  in that stream's header.
  - Practical consequence: for `Table` values, the shape check happens **once, at header-read
    time** — not per-row. Cost is independent of row count.
- **Subset match by default.** `Table<{size: Int}>` matches any table containing at least a `size:
  Int` field; extra columns are ignored. Consistent with the duck-typing commitment already
  load-bearing elsewhere — an annotation means "requires at least this shape," not "exactly this
  shape." An `exact` modifier could exist later for the rare case that wants it; not the default.
- **Ascription is the one real mechanism; several things are just spellings of it:**
  - `let x: T = expr` — binding-site ascription.
  - Function parameter / return type annotations — same check, at a call boundary.
  - `expect T` — ascription usable mid-pipeline, in expression position: `ls | filter size > 1000
    | expect Table<{name: String, size: Int}> | display`.
  - All three fail loud on mismatch, same underlying pass-or-throw pattern `try`/`catch` handles.
- **`assert (predicate)` — a sibling to `expect`, not a fold into it.** `expect` checks *shape*
  (schema comparison); `assert` checks a *content* predicate (`ls | assert (count > 0)`). Same
  pipeline slot, same pass-or-throw contract, deliberately kept as separate keywords rather than
  one verb overloaded on argument type — keeps error messages specific ("shape mismatch" vs.
  "assertion failed") rather than merging two different jobs into one grammar rule.
- **`parse T` — conversion, the mechanism v1.1 left out entirely (new in v1.2).** Every conversion
  in v1.1 ran *away* from data and toward text: `format` and `++` and `display` produce strings,
  and nothing consumed one. So a number read from a file (`open` gives `Table<String>` for `.txt`),
  emitted by an external program, or typed at a prompt was stuck as a `String` permanently —
  `"3.5" + 1` is an error and there was nothing to write instead. This is not a missing convenience;
  it is a missing direction.

  **`parse` is `expect`'s converting sibling, and the pairing is the point.** Both take a type
  expression, both fail loud, and the two verbs say which job is being done: `expect T` asserts a
  value already *is* a `T` and passes it through; `parse T` asserts a value can be *read as* a `T`
  and produces one.
  ```
  let n = "42" | parse Int
  let x = "3.5" | parse Float

  open ./sizes.txt | map { |it| it.line | parse Int } | sum

  try { "abc" | parse Int } catch (e) { display e.message }   # kind: "ParseError"
  ```
  - **What a number looks like to `parse` is what it looks like to the lexer.** `parse Int` accepts
    exactly §8e's `int_lit` — decimal, `0x`, `0b`, `_` separators — and `parse Float` exactly
    `float_lit`. One definition of "a numeric literal" for the whole language rather than a second
    one that drifts.
  - **Strict about surrounding whitespace**, deliberately: `" 42 " | parse Int` fails, because
    `trim` exists (§10b) and silently ignoring the difference between `"42"` and `" 42"` is the
    coercion this section spends its fail-loud rule on. The error names the character it choked on.
  - **`parse Bool`** accepts `true`/`false` and nothing else. No `1`/`yes`/`on` — that list is
    exactly where every configuration language has gone wrong.
  - **`parse String` on `Bytes`** validates UTF-8 and fails loud on invalid input; the same verb
    covers it because it is the same question ("can this be read as a `T`?").
  - **`Float` → `Int` is not a `parse`.** It loses information, so it is spelled by the operator
    that says *which way* it loses it: `round`, `floor`, `ceil`, `trunc` (§10b). A cast that
    silently truncates is precisely the fabricated value §1 and §8a refuse elsewhere.
  - **`Int` → `Float` is a `parse Float`** and is lossless. Arithmetic already widens on its own
    (§8a), so this is for the case that wants the type without an arithmetic excuse.
- **`expect`, `assert` and `parse` are pipeline stages — corrected in v1.2.** Every example in this
  section is written mid-pipeline (`ls | filter size > 1000 | expect Table<{…}> | display`,
  `ls | assert (count > 0)`), and none of them ran: the implementation parsed all three as
  expression forms only, so a keyword in stage position was rejected as "a value cannot be a
  pipeline stage". The type system's one real mechanism was reachable only at a binding site or a
  parameter — the two places a shell script spends the least of its time. §8c's grammar now says
  so explicitly rather than leaving it to be inferred from the examples.
- **Escape hatch for external programs:** annotate loosely (`let result: Table = some_tool
  --flag`) or not at all — schema is genuinely unknowable ahead of time, checked only once the
  actual TSM1 header arrives at runtime.
- **Error messages are schema diffs**, not vague type mismatches — possible specifically because
  the check is a real schema comparison:
  ```
  TypeError: summarize() parameter 'data' expects Table<{name: String, size: Int}>
    — got Table<{name: String, email: String}>, missing field 'size'
  ```

## 7. (Removed in v1.4)

§7 was a sketch from before the grammar settled. It used `print`, `ls` and `validate_schema`,
none of which exist, and nothing ran it. §8 and §9 are the grammar, and `shell-operators(7)`
shows each operator with an example the shell's tests run.

## 8. Grammar: lexical and expression layer

First layer of grammar work — literals, operators, precedence, how pipelines and calls actually
parse. Statement/control-flow syntax, pattern matching, and remaining literal forms follow in §9.

### 8a. Precedence (highest to lowest, Rust/C-shaped)

```
1. Postfix         call(), .field, [index]
2. Unary           -x, !x
3. Multiplicative  * / %
4. Additive        + -   ++ (string concat)
5. Comparison      < <= > >=   in (membership, see §10b)
6. Equality        == !=   ~= (regex match, see §10b)
7. Logical AND     &&
8. Logical OR      ||
9. Range           .. ..=
10. Pipe           |     (lowest, left-associative)
```

**`:` is not a general infix expression operator.** Restricted to fixed grammatical positions —
`let x: T`, function params (`name: String`), named args (`loud: true`), record literal fields.
Mid-expression ascription is spelled `expect T`, never bare `expr: T`. Avoids a real parsing
ambiguity between "named argument" and "ascription" at call sites.

### 8b. Bareword predicate arguments desugar to implicit closures

`filter size > 1000` and `filter { |row| row.size > threshold }` aren't two mechanisms — the
bareword form is sugar for an implicit single-parameter closure, the same "one real primitive,
multiple spellings" pattern ascription uses (`let x: T`, a parameter annotation, `expect T` — one
check, three surfaces). Reserved implicit
parameter name: **`it`**. Bare identifiers inside the bareword form resolve as field-shorthand on
`it`:

```
filter size > 1000                    # sugar for:
filter { |it| it.size > 1000 }
```

Generic operators don't need a separate bareword-argument grammar rule at all under this — they
always take a closure; the parser recognizes "bare expression, no `|params|`" as the sugared case.

### 8c. Core expression grammar (sketch)

```
expr        := pipeline
pipeline    := range_expr ( "|" pipeline_stage )*
range_expr  := or_expr ( (".." "="?) or_expr )?
pipeline_stage := call_expr | closure_lit | stage_keyword
stage_keyword  := "expect" type_expr | "parse" type_expr | "assert" "(" expr ")"

call_expr   := IDENT arg_list?
             | IDENT "(" (named_arg | expr | "_") ("," ...)? ")"   # def-function form
arg_list    := (expr | "--" IDENT (expr)? )*                      # bareword/flag form

closure_lit := "{" "|" (param ("," param)*)? "|" statement* "}"   # pipes mandatory, always

or_expr     := and_expr ("||" and_expr)*
and_expr    := eq_expr ("&&" eq_expr)*
eq_expr     := cmp_expr (("==" | "!=") cmp_expr)*
cmp_expr    := add_expr (("<" | "<=" | ">" | ">=" | "in") add_expr)*
add_expr    := mul_expr (("+" | "-" | "++") mul_expr)*
mul_expr    := unary (("*" | "/" | "%") unary)*
unary       := ("-" | "!")? postfix
postfix     := primary ("." IDENT | "[" expr "]")*
primary     := literal | IDENT | "(" pipeline ")" | "_"
             | record_lit | list_lit | closure_lit
             | block | if_expr | match_expr | try_expr        # corrected in v1.2
```

**The last line corrects an omission, not a change.** `if` and `match` and a bare block have been
expressions since v1 — §9a's "blocks are expressions" is built on it, and `let x = if c { 1 } else
{ 2 }` has always worked — but §8c's `primary` never listed them, which is why `try`'s absence from
the same list read as deliberate rather than as the oversight it was. See §9c for `try_expr`.

**`stage_keyword` is new in v1.2** and is the grammar half of §6's correction. `expect`, `parse`
and `assert` are keyword-headed rather than ordinary `call_expr`s — they take a `type_expr` or a
parenthesised predicate, not an `arg_list` — so a pipeline rule that admits only `call_expr` and
`closure_lit` silently excludes them. That is not a licence to add more: these three are the
complete list, they are the ones §3 already files under generic value operators, and each is a
*stage-shaped* check-or-convert on the value flowing past.

**`in` is a comparison, not a keyword collision.** `for x in xs` consumes its `in` inside the
`for_stmt` rule (§9c), before any expression is parsed, so the two never compete for the same
token — the same structural argument §9b makes for keeping conditions below the pipe tier. It
sits at the comparison tier because `x in xs == true` should read the way `x < y == true` does,
and it is deliberately an infix operator rather than a `contains` operator: the pipeline form
would be a second spelling of one idea, and this is the form that reads correctly inside an `if`.

Ranges (`..`/`..=`) are language-only values, not `Value` variants and not TSM1-representable —
same rule as closures (§5c): a range isn't something meant to stream over IPC, it'd be materialized
into a `List<Int>` first if it needed to leave the process. Always ascending, `i64`-typed, no step
syntax yet — deliberately minimal, extensible later if a real need shows up.

`closure_lit` requiring `|params|` even when empty (`||`) fixed a real grammar bug rather than
being a style choice: with the pipes optional, `{ name }` was ambiguous between record-literal
shorthand and a zero-arg closure body. Making the pipes mandatory means `{` followed immediately by
`|` is unambiguously a closure, and anything else in that position is unambiguously a record — and
it's also why `closure_lit` needed adding to `primary` at all, since closures are first-class
assignable values per §5c (`let f = { |x| x + 1 }` wasn't legal grammar before this fix). The
bareword-predicate sugar from §8b is unaffected — it desugars into `{ |it| ... }` under the hood,
so nobody has to type the pipes for that path by hand.

### 8c-1. Computing an argument: parenthesise it

Argument position lexes **words, not expressions** — that is what lets `copy /home/a /home/b`
name two paths and `sort size` name a column, and it is why there is no interpolation (§8d). A
bareword therefore goes through untouched: `copy src /dst-$i.png` passes the literal
`/dst-$i.png`, and `copy src "f-" ++ i` passes three separate words.

**To compute one, wrap it in parentheses.** A parenthesised expression in argument position is
evaluated and its rendered value becomes one argument:

```
for i in 1..50 { copy /home/w.png (format("/home/big-{}.png", i)) }
copy /home/w.png ("/home/big-" ++ i)
```

Without this paragraph the grammar reads as though computing an argument were impossible —
`format(…)` unparenthesised is a *parse error*, because `(` closes a word — and that reading has
already cost once (2026-09-17). Pinned by
`a_parenthesised_argument_to_an_external_program_is_evaluated` in `userspace/nxsh/src/eval.rs`,
which asserts both halves: the parenthesised form is evaluated, the bareword beside it is not.

### 8c-2. `~` is `HOME`

`~` and `~/…` at the start of an **unquoted** word are `HOME` (v1.3): `cd ~`, `open ~/notes.txt`,
`copy ~/a.txt /tmp`. A quoted `"~"` is a literal tilde, a `~` inside a word (`a~b`) is a
character, and `~=` is still the match operator (§10b).

- **An unset `HOME` is an error**, not a fallback: bash falls back to the password database, and
  there is no user identity here to fall back on.
- **`~name` is an error**, where bash leaves it as text: a word that silently means itself is the
  failure §1 refuses.
- **It is expanded where a word becomes a string**, so a program's argument arrives expanded, as in
  bash, and `cd`, `open`, `save` and completion expand it too; an operator's column name does not.
  That is not rewriting the program's paths, which the shell never does: `HOME` is the same to the
  shell and to the program.
- **`HOME` is read from the shell's environment**, where a bare `cd` reads it.

### 8d. String literals — no interpolation; `format()` instead

Rejected full string interpolation (`"hello ${name}"`) on two grounds: it forces the string
literal to become a recursive parse (an embedded expression that can itself contain a string) —
real lexer complexity for a hand-built interpreter with no compiler stage to lean on — and it
reopens the same hazard flagged for `expect`/`assert`: how much is legitimately allowed inside the
braces.

Also rejected Rust-style **named** capture (`format("hello {name}")` resolving `name` from the
calling scope). Rust gets away with this because `format!` is a **macro** — a compile-time
rewrite using the literal token already in the source, never touching a runtime environment table
by string key. Without a macro system, the same surface syntax as an ordinary function call would
require `format` to look up a *string* (`"name"`) against the caller's live scope at call time —
categorically different from every other name resolution in this language, all of which the
parser can see and check. It's a real refactoring trap: rename the variable, and the string
silently breaks with no error pointing at the right place, or worse, silently resolves against an
unrelated variable of the same name if one happens to be in scope.

**Settled: `format` is fully positional/indexed, nothing else.**

```
let world = "world"
format("hello {}", world)              # sequential
format("{1}, you are {0}", 30, name)   # explicit index — reorder or reuse an arg
format("{0} met {0} again", name)      # repeat one arg without repeating it in the call
```

- `{{` / `}}` escape to a literal brace, matching Rust's convention.
- Arity mismatch (too few args, or an index with no matching arg) is an error — same fail-loud
  default used throughout.
- `format` sits in the generic-value-operator category alongside `display` (§3) — it stringifies
  an arbitrary `Value` variant generically, same shape-genericity `sort`/`filter` have over table
  fields, just over `Value` variants instead.
- Deliberately distinct from `display`, not merged: `format` *produces* a `String` for further use
  (a message, a `save` path); `display` *consumes* a value and renders it to a display surface,
  ending the chain. Likely share an internal value-to-string primitive under the hood, but that's
  an implementation detail, not a language-level fold.
- `++` remains available for the trivial single-value case (`"hello " ++ world`) where a template
  is overkill — both exist, aimed at different points on the complexity curve.

### 8e. Comments and remaining literal forms

**Comments:** `#` to end of line — already the de facto convention in every code example in this
document, formalized here. No block-comment form; matches bash/nushell/Ruby, and a
pipeline-oriented language has little need for one.

**Numeric literals:**
```
int_lit   := DIGIT (DIGIT | "_")*
           | "0x" HEXDIGIT (HEXDIGIT | "_")*
           | "0b" BINDIGIT (BINDIGIT | "_")*
float_lit := DIGIT (DIGIT|"_")* "." DIGIT (DIGIT|"_")* (("e"|"E") ("+"|"-")? DIGIT+)?
```
Underscore separators (`1_000_000`) are a lexer-only nicety, stripped at lex time. Hex and binary
included deliberately — systems-adjacent shell, permissions/flags/addresses come up regularly. No
bare leading-zero octal (`010` silently meaning 8 is a real, well-known C/older-JS footgun) — an
explicit `0o` prefix would be added later if octal is ever wanted. No integer-width suffixes
(`i32`/`u8`): `Value::Int` is a single `i64`, nothing for a suffix to select between.

**Bitwise operators: deferred in v1.2, with the reason recorded rather than rediscovered.** The
paragraph above justifies hex and binary literals by "permissions/flags/addresses" and the
language has no way to test a bit — a gap the audit turned up by reading those two facts together.
It stays open on purpose, for two reasons.

First, **every conventional symbol is already spoken for**, and by things far more load-bearing
than bitwise arithmetic: `|` is the pipe, `&` is §11g's background suffix, and `^` is §3's
force-external prefix — which §3 already flagged as an XOR collision risk when it chose it. So the
C spelling is not available at any price, and the realistic design is *named* operators in the
§10b generic set (`band`/`bor`/`bxor`/`shl`/`shr`), landing together with the `0o` literal.

Second, and decisively: **the motivating value does not exist yet.** Nothing in the system hands
the shell a bit field — `list` emits `kind`, not a mode word; capability rights never surface as a
number; there is no octal literal to write a mask with. Designing five operators against a
hypothetical is how a language acquires a vocabulary nobody uses. **Trigger:** the first real bit
field reaching a `Value` — file modes on `list --long`, or a rights word made visible to a script.

**List and record literals:**
```
list_lit     := "[" (expr ("," expr)* ","?)? "]"

record_lit   := "{" (record_field ("," record_field)* ","?)? "}"
record_field := IDENT (":" expr)?          # `{ name }` shorthand for `{ name: name }`
```
Record shorthand (`{ name, size }` for `{ name: name, size: size }`) is a deliberate parallel to
the destructuring shorthand used on the pattern side (§9f) — construction and destructuring share
one shorthand convention rather than two unrelated ideas.

## 9. Grammar: statement and control-flow layer

### 9a. Blocks are expressions

A block's value is the value of its last statement, if that statement is itself
expression-shaped. `let`, `return`, `for`, `while`, `def` don't produce values, so a block ending
in one of those evaluates to `Null` in expression position. This is what makes the
implicit-last-expression function-return rule (§5b) actually work when a function's last statement
is an `if`/`else` — `if`/`else` follows the same rule one level up: its value is whichever
branch's block ran.

No trailing-semicolon convention needed, unlike Rust — Rust needs it specifically because its
statements are semicolon-delimited, and dropping the `;` on a block's last line is what marks "this
is the value." This grammar is newline-delimited, not semicolon-delimited, so that mechanism has
no equivalent problem to solve: the last statement simply *is* the block's value if it's
expression-shaped, full stop.

`if` without `else`, used in expression position, evaluates to `Null` when the condition is false.
No separate static "is this in expression position" check — consistent with the dynamic-core,
check-at-point-of-use approach the type system already takes (see §9e for how ascription defuses
the resulting hazard).

### 9b. Condition/iterable grammar sits below `pipeline`

`if`'s condition and `for`'s iterable are grammatically `or_expr`, not full `pipeline` — one level
below `|` in the precedence table (§8a). This removes a real ambiguity structurally rather than by
convention: if a bare `pipeline` were allowed, `if ls | count > 0 { ... }` couldn't be parsed
unambiguously — is `{ ... }` the `if`-body, or a trailing closure argument being handed to
`count`? Restricting condition/iterable grammar to `or_expr` means a bare pipe simply cannot appear
at a condition's top level, so a pipeline-derived condition *must* be parenthesized — codifying the
convention already used by hand throughout this document: `if (files | count) > 0 { ... }`.

### 9c. Statement grammar (sketch)

```
statement   := let_stmt | mut_stmt | const_stmt | assign_stmt
             | if_stmt | for_stmt | while_stmt
             | def_stmt | strict_stmt
             | return_stmt | break_stmt | continue_stmt | fail_stmt | expr

block       := "{" statement* "}"          # value = last statement, if expression-shaped

let_stmt    := "let" IDENT (":" type_expr)? "=" expr             # immutable, file-private
mut_stmt    := "mut" IDENT (":" type_expr)? "=" expr             # mutable, file-private
const_stmt  := "pub"? "const" IDENT (":" type_expr)? "=" expr    # immutable, exportable

assign_stmt := lvalue "=" expr             # legal only if lvalue's root binding is `mut`
lvalue      := IDENT ("." IDENT | "[" expr "]")*

if_stmt     := "if" or_expr block ("else" (if_stmt | block))?
for_stmt    := "for" IDENT "in" or_expr block
while_stmt  := "while" or_expr block

def_stmt    := "pub"? "def" IDENT "(" param_list? ")" ("->" type_expr)? block
param_list  := param ("," param)* ("," "..." IDENT ":" type_expr)?
param       := IDENT (":" type_expr)? ("=" expr)?

try_expr    := "try" block "catch" ("(" IDENT ")")? block   # an expression (§8c) — v1.2
strict_stmt := "strict" block
return_stmt := "return" expr?

break_stmt    := "break"          # new in v1.2
continue_stmt := "continue"       # new in v1.2
fail_stmt     := "fail" expr      # new in v1.2 — see §2

type_expr   := base_type "?"?
base_type   := IDENT ("<" type_expr ("," type_expr)* ">")?     # Table<...>, List<T>
             | "{" field ("," field)* "}"                      # record shape
field       := IDENT "?"? ":" type_expr
```

**`break` and `continue` (new in v1.2), and why their absence was not cosmetic.** v1.1 shipped
`for` and `while` with `return` as the only early exit — and `return` leaves the whole function, so
"stop at the first match" could not be expressed *inside* a loop at all. The workaround is a
sentinel variable and a loop that keeps running after it has its answer, which is both slower and a
worse thing to read. At a REPL prompt, outside any function, there was no exit at all: an
accidental `while true` was unrecoverable (§11h is the other half of that story).

Three rules, all of them fail-loud and all of them decidable at parse time:

- **Loop-only.** `break` or `continue` outside a `for`/`while` is a parse error, not a runtime one.
  The parser knows whether it is inside a loop body; making the user find out at runtime would be
  choosing the worse of two available diagnostics.
- **They do not cross a function or closure boundary.** `break` inside `filter { |it| … }` is an
  error, not a break of the enclosing loop. The closure is a function body (§5b), and the iteration
  it is being called from belongs to the *operator*, not to the script — there is no loop there for
  the script to break out of. Rust draws the same line for the same reason; here it is stronger,
  because the loop on the other side is not even written in this language.
- **Both are valueless** (§9a): a block ending in `break` evaluates to `Null`, joining `let`,
  `return`, `for`, `while` and `def` on that list.

**No labelled break/continue**, deliberately. Labels need their own grammar (`'outer:`), and they
pay for themselves at a nesting depth shell scripts rarely reach; `return` already covers "get me
out of all of this," which is the case that actually shows up. Revisit if real scripts turn up
three-deep loops that need to escape more than one level.

**`try` is an expression (v1.2) — which is how a failure gets a fallback *value*.** v1.1 put
`try_stmt` among the statements, so a caught result could only reach the outside through a `mut`,
and `let x = try { … } catch { … }` did not parse. That was self-consistent but at odds with §9a:
blocks are expressions, `if` and `match` are already usable in expression position, and a block
ending in `try` already yields its value. `try` was the odd one out.

```
let cfg = try { open ./config.toml } catch { default_config() }

let port = try {
    $env.PORT | parse Int
} catch (e) {
    display "bad PORT (" ++ e.message ++ "), using 8080"
    8080
}
```

**No new syntax was needed, and that is the argument for this shape over the alternatives.** The
catch branch supplies the value by *being a block* (§9a), so there is nothing to learn beyond
"`try` is an expression now." It is also strictly more capable than a shorthand operator would be:
the branch sees `e`, so it can vary the default by `kind`, log first, or re-raise with `fail`.

Three details, none of them a new rule:

- **A catch branch that produces no value yields `Null`** — exactly what an `if` with no `else`
  does in expression position.
- **`try` is a `primary`, not a pipeline stage.** `try { … } catch { … } | display` parses
  unambiguously (the pipe follows the closing brace), but mid-pipeline a `try` would need a fill
  placeholder to say where the operand goes, and §8c's stage list stays closed.
- **One node, not two.** With `?` retired (§2), statement-position `try` is simply an `expr`
  statement — there is one `try` in the tree and one evaluator path, rather than a statement form
  and an expression form that can drift apart.

**Rejected**: a postfix `expr catch <value>` (Zig-shaped) — a second `catch` form whose precedence
against `|` is genuinely ambiguous (`open ./x | count catch 0`); an `or`/`else` fallback keyword —
new keyword that already reads as boolean; and **extending `??` to cover failures — which conflates
two different questions.** `rec.field ?? d` means "this field is legitimately null"; "the open
failed" is not that, and merging them would make `??` silently swallow errors (§9e).

### 9d. Mutability: `let` / `mut` / `const`, and field/index mutation

**`let` is immutable, `mut` is mutable — nushell's actual concrete keywords, not Rust's `let mut`
compound.** Both stated inspirations (nushell, and Rust's own `let`/`let mut` default) land on
immutable-by-default independently, so this isn't a stylistic pick, it's the converged answer.
Deliberately not the Rust *spelling* though — same reasoning that kept `def` over `fn` (§9g):
`mut` as its own keyword doesn't oversell a Rust-adjacent reading experience the way a compound
`let mut` token would, since this remains a dynamically-typed, runtime-checked language.

**`const` is mechanically identical to `let`** — single evaluation, sequential (not hoisted), at
the point it's written — **and earns its keep entirely as a role marker, not a mutability
marker.** With `let` already immutable, a Rust/JS-style "compile-time-evaluable" restriction on
`const` would require inventing a constant-folding evaluator that doesn't otherwise exist anywhere
in this design (§6 already committed to no compiler, no JIT, no compile-time phase at all) — real
new machinery for a benefit that doesn't apply here. Instead, `const`/`def` are the two things a
file is allowed to export (`pub const PI: Float = 3.14159`, matching `pub def`); `let`/`mut` are
strictly local-binding forms, always file-private regardless of mutability. **`pub mut` is
illegal** — exporting live mutable shared state across a module boundary is exactly the
ambient-mutable-state shape this design has refused everywhere else it's come up (ambient env
vars, ambient `$?`, implicit closure capture).

**Field/index "mutation" is sugar for copy-on-write rebind, not real in-place mutation** — `Value`
stays persistent/immutable, on the planned representation for its collection variants
(`Table(Arc<Table>)`, `List(Arc<[Value]>)`, `Record(Arc<...>)`). These variants are an addition
the interpreter brings to the current scalar-only `libstream` `Value`, together with the wire
codecs for the reserved `List`/`Record` tags — see the v1.1 status note and the build plan. The
persistence property below is a property of that intended representation:

```
mut row = { name: "Alice", size: 10 }
row.size = 20              # sugar for: row = { ...row, size: 20 }

mut items = [1, 2, 3]
items[0] = 99               # sugar for: items = list_set(items, 0, 99)
items[0].name = "Bob"       # dot and index paths compose freely
```

Real interior mutability (`Arc<Mutex<...>>`) was deliberately rejected — it would reopen exactly
the aliasing hazard already ruled out for closures (§5a): `let b = a; b.size = 20` silently
changing `a` too, the mutable-default-argument trap wearing a different outfit. Under copy-on-write
sugar, `row` and anything else sharing its underlying `Arc<Table>` are unaffected by an assignment
through a *different* `mut` binding, since nothing is actually mutated — only `mut`-declared
bindings, never `let`, ever get repointed. `lvalue` mutation only legal when the *root* identifier
was declared `mut`; index out-of-range is a fail-loud error, consistent with everywhere else.

**`$env` is the environment, and an assignment to it writes the environment** (v1.5). One rooted
at `$env`, a field (`$env.EDITOR = "nxedit"`), a name index or the whole record
(`$env = ($env | merge {LANG: "C"})`), is applied to a copy. The copy replaces the environment
whole, or is refused whole: every program a pipeline starts after it gets it, and `cd` and `~`
read it. A field the environment lacks is a new variable. It is refused when the copy:
- is not a Record;
- names a variable twice, or one with no name;
- moves or removes `PWD`, which is `cd`'s to change, as `cd` goes only to a directory that exists;
- gives a variable a type other than the one it had, whichever form assigns it (`PATH` is a
  `List`), or holds a null or a Table;
- holds a `HOME` that is not a String, as `cd` and `~` read it as a path;
- could not be handed to a program: a value inside a variable retyped, or more than a program's
  setup message holds.

**`$env` is one environment, not a binding**: the prompt, a `def` and a closure read and write the
same record, so nothing a call writes, or a `cd` in it, leaves the prompt's `$env` behind. No
binding takes its name: a `let`, a parameter, a loop variable, a `catch` or a pattern naming `$env`
is a parse error.

Nice validation this surfaces rather than a new decision: it's *why* capture-by-value closures
(§5a) are cheap and not just correct — "by value" is an `Arc` clone (O(1) refcount bump), not a
deep copy, and it's safe specifically because the underlying data can't change out from under a
closure except through an explicit rebind the closure never observes. The persistent
representation and by-value capture were quietly supporting each other before either was named
that way.

**Call-site rule for parameters:** any parameter may be passed positionally (in declared order) or
by name — not a separately declared "named-only" category, just how any parameter may be called.
Once a named argument appears in a call, everything after it must also be named (Python's rule) —
avoids ambiguity from interleaving positional and named arguments arbitrarily.

**Line structure:** newline terminates a statement; `;` allowed for multiple statements on one
line. A line beginning with `|` continues the previous line's pipeline — codifying the convention
already used by hand in every multi-line example in this document:

```
ls --long
  | sort size
  | take 5
```

### 9e. Null handling

Closes the hazard opened by if-without-else (§9a): a false condition with no `else` produces
`Null`, and without a defined nullable story that value could silently propagate.

**Unified rather than left as two unrelated-looking mechanisms.** "This field might not be
present" (`size?: Int` in a record shape) and "this value might be `Value::Null`" are the same
underlying concept — a present-but-absent column reads back as `Value::Null` either way.
`type_expr` gets a nullable suffix (already reflected in §9c's grammar): `Int?`, `Table<{...}>?`
are real standalone types, and `size?: Int` is sugar for `size: Int?`. Both spellings are kept
deliberately — `field?: T` reads better describing a schema, `T?` reads better when nullability is
about the value itself.

**Ascription does the actual defusing.** A non-nullable annotation rejects `Null` outright,
fail-loud, same as any other shape mismatch (§6):

```
let x: Int = if cond { 5 }         # cond false → Null → TypeError, caught immediately
let x: Int? = if cond { 5 }        # cond false → Null → fine, x is genuinely optional
```

If-without-else stays exactly as legal as decided in §9a — the mistake this catches is a single,
localized, fail-loud one (forgot to mark a binding nullable), not silent multi-step propagation.

**Two operators for working with a `T?`**, both established, boring precedent (C#/Kotlin/
Swift/JS), not new invention:

- **`?.`** — safe navigation. `row?.field` short-circuits to `Null` if `row` is `Null`; chains:
  `a?.b?.c`.
- **`??`** — null-coalescing. `x ?? default` evaluates to `x` unless `x` is `Null`, else `default`.

```
let name = row?.name ?? "unknown"
```

**Unifying note:** `?` now consistently means "handle the empty/absent case" everywhere it
appears — bare `?` for Result-propagation (§2), `T?`/`field?:` for nullable shape, `?.`/`??` for
consuming a nullable value. One glyph, one consistent idea, several positions.

### 9f. Pattern matching

`match` is an expression, following the same rule as `if`/`for` (§9a): the value is whichever
arm's body ran. Same ambiguity as §9b applies to the scrutinee too — `match ls | count { ... }`
would be as ambiguous as the `if`/`for` case — so the scrutinee is `or_expr`, not `pipeline`; a
piped scrutinee needs parens: `match (files | count) { ... }`.

```
match_expr  := "match" or_expr "{" match_arm+ "}"
match_arm   := pattern ("if" or_expr)? "=>" (expr | block)

pattern     := IDENT                                       # catch-all binding (lowercase)
             | UPPER_IDENT ("(" pattern ("," pattern)* ")")?  # variant test (capitalized)
             | "{" pat_field ("," pat_field)* "}"           # record pattern, subset-match
             | "_"                                          # wildcard
             | expr ".." "="? expr                          # range pattern
             | IDENT "@" pattern                            # capture-while-testing
             | pattern ("|" pattern)+                        # or-pattern
pat_field   := IDENT (":" pattern)?                          # `{ name }` shorthand
```

**Variant patterns reuse the exact type vocabulary from ascription (§6)** — `Int`, `String`,
`Table`, `Record`, etc. already mean something precise; patterns test against that same
vocabulary in a new grammatical position, not a separately-invented name for the same thing.

**Capitalized vs. lowercase resolves binding vs. type-test for free**, formalizing a convention
this document has used by hand throughout: type names are capitalized, variables/params are
lowercase. So `Capitalized(...)` tests a variant; a bare lowercase identifier is a catch-all
binding (matches anything, binds the whole value to that name).

**Record patterns get subset-match for free from §6, not a new default to decide** — a bare `{...}`
pattern tests "is this a `Record` with at least these fields," extra fields ignored, exactly like
ascription's default:
```
match row {
    { name, size } if size > 1000 => format("{} is large", name)
    { name }                      => format("{} (no size)", name)
    _                              => "unrecognized"
}
```

**Pattern-level `|` never collides with pipe-level `|`**, since `pattern` and `expr` are separate
grammar productions — `match_arm` calls into `pattern`, never into `expr`'s pipeline rule. Same
disambiguation-by-grammatical-context move as restricting `:` to fixed positions (§8a).

**Capture-while-testing**, e.g. `x @ Int(n) if n > 0 => ...` — binds the whole matched value to
`x` while also destructuring it.

**Range patterns** — plug directly into the range grammar added in §8c:
```
match n {
    0..10   => "small"
    10..100 => "medium"
    _       => "large"
}
```

**No static exhaustiveness checking** — same fail-loud default used throughout, applied at match
time rather than compile time (there's no compiler pass to enforce it even if wanted — §6 already
made this call for the type system generally). A value hitting no arm and no wildcard produces a
runtime `MatchError`, styled like the existing `TypeError` schema-diff messages, rather than
silently falling through.

**Composes with `try`/`catch` for free** — zero new grammar needed, the payoff of treating `match`
as an ordinary expression:
```
try {
    open ./data.csv | validate_schema
} catch (err) {
    match err {
        { kind: "NotFound" }           => print "file missing"
        { kind: "TypeError", message } => print(format("bad shape: {}", message))
        _                               => print "unknown error"
    }
}
```

### 9g. Function keyword: `def`, not `fn`

Confirmed `def` over `fn` deliberately, not by default. The Rust inspiration in this language has
been about *mechanics* (`?`-propagation, capture-by-value closures, `Result`-shaped errors), not
surface branding. `fn` visually promises a Rust-adjacent reading experience this language can't
actually deliver — it's dynamically typed, fully interpreted, runtime-checked. `def` matches the
languages this one actually resembles when read top to bottom (Python, Ruby, nushell) and avoids a
reader assuming static/compiled semantics the syntax doesn't have.

### 9h. Modules and imports

Rejected ambient path-search resolution (a `PATH`-like or `node_modules`-like search list that
`use "utils"` silently walks to find a file) — the same shape of problem as every other
boundary-crossing decision this session, and every one of those has come down on the side of
explicit: ambient env vars, ambient `$?`, implicit closure capture, ambient keyword-collision
resolution. A module import crossing a file boundary gets the same treatment.

```
use "./lib/utils.nx" { helper, other_fn }
use "./lib/utils.nx" as utils              # utils.helper(...)

pub def helper(x: Int) -> Int { x + 1 }    # exported
def internal_only() { ... }                # file-private by default
```

Explicit relative/absolute path only, no search algorithm. A bare `use "path"` with no selector
isn't legal — either name exactly what's being imported, or bind the whole module to a namespace.
No wildcard "dump everything into scope" form, for the same reason record patterns don't silently
ignore fields you didn't ask about (§9f).

**A relative path is relative to the file the `use` is written in** (v1.3), as Python's `import`
and Node's `require` resolve against the importing file. bash's `source` resolves against the
working directory instead, which is why bash scripts carry `$(dirname "${BASH_SOURCE[0]}")`.

- **Lexically**: a `use` inside a `def` resolves against the `def`'s file, wherever it is called
  from.
- **At the prompt and with `-c`** there is no file, so it resolves against `PWD`, and `.` and `..`
  mean what they mean everywhere else.
- **The directory is fixed when the file is read**, so a `cd` in a script moves nothing a `use`
  sees.
- **A file already being loaded is refused**, the error naming the chain from the script down. A
  module that fails leaves the chain on its way out, so a failed `use` can be tried again.

**`pub` for exports, not everything-public-by-default** — the one place reusing a real Rust
keyword is justified on principle rather than convenience (contrast the `def`-not-`fn` call in
§9g): the underlying idea — a name crossing a file boundary should be visible at its declaration,
not implicit — is the same recurring rule as env vars crossing a process boundary or data crossing
IPC, not a branding echo.

**The file extension is `.nx`** — settled 2026-09-09, having been a placeholder since this
document was written. M14 Part G forced it: a syntax highlighter picks a language from a file's
extension, and it cannot dispatch on a placeholder. Decided deliberately here rather than by
whatever string the first `match` arm happened to contain.

Why this one:

- **Not `.sh`.** This is not a POSIX shell and does not accept one's scripts. A file that says
  `.sh` and is not is a file another system will run with the wrong interpreter.
- **Not `.nxsh`.** It names the interpreter rather than the language, and every script would
  carry the program's name in its own filename. `nxsh` is what *runs* `.nx`, the way `bash` is
  not `.bash`.
- **`.nx` is what this document's examples already say**, so settling on it makes them correct
  rather than starting a rename.

**The extension is for tools, not for the loader.** Nothing about running a script depends on it:
a file is executable because of how it is invoked, not because of what it is called, and a script
with no extension runs exactly as one with it. What an extension buys is that a *program looking
at a file it did not open* — a highlighter, a listing, a future `file` — can guess what is in it
without reading it. Making it load-bearing would be a naming convention pretending to be a type
system.

**Deliberately left open, not decided here:**
- This is deliberately the small, file-level answer only. A real package system (versioned,
  shared, content-addressed) would naturally build on the NixOS/Guix-store influence already
  referenced elsewhere in the OS design — but that's a system-level concern bigger than shell
  grammar, not something to decide as a side effect of this pass.

## 10. Coreutils scope

### 10a. Sorting the classic Unix set

The dividing rule that resolves every case cleanly, rather than needing a judgment call per tool:
**does it define its own schema from a live external source, or actually mutate something outside
the shell's own data flow?** If not, it's not a separate program — it's a gap in the existing
generic-operator set, and belongs there instead.

**Dissolves into an existing or near-trivial generic operator — no separate program:**

| Classic tool | Dissolves into |
|---|---|
| `cat` | `open`'s multi-path form (§4) |
| `find` | `list --recursive` gaining a filter, i.e. `list --recursive \| filter ...` |
| `grep` | `filter` + a new `~=` regex-match operator (§10b) |
| `tail` / `head -n -N` | new `last`/`skip` generic operators (§10b) |
| `uniq` | new `dedupe` generic operator (§10b) — same generic-row-equality shape as `sort`/`filter` |

**Deliberately not scoped now, flagged rather than answered:**
- **Process management (`ps`, `kill`)** — `kill` specifically doesn't map onto the system's
  no-signals design. Terminating an arbitrary process needs a capability-gated handle to it, which
  raises a real open question (how does a shell command legitimately *acquire* a handle to a
  process it didn't spawn?) deserving its own design pass, not a rushed answer here.
- **Networking tools** — excluded entirely; the network stack itself is already marked deferred in
  the OS design doc, so tooling for it is premature.
- **User-definable aliases with baked-in default arguments** (`alias ll = 'list --long'`) — a
  genuinely different feature from the name-only aliasing in §10e, would need its own design (does
  it interact with `^`, §8a? is it `def`-level or its own construct?). Flagged, not solved here.

### 10b. New generic-operator additions

**The operators are one table**, `userspace/nxsh/src/operators.rs`: each one's name, how its
arguments read, its signature, a line saying what it does, and an example with what it prints. The
parser asks it how an operator reads, `help NAME` prints an entry at the prompt, and
`shell-operators(7)` is the table as a page. A host test holds the page to the table, another runs
every example, and a third holds that the evaluator dispatches each name and no other. What follows
is why each operator is as it is.

- **`ask [PROMPT]`** (v1.6) — the input `display` answers: a line typed after PROMPT, its argument
  or the value piped to it, never both and never two, read with the prompt's own editor, so the
  keys are the prompt's. A `\n` in PROMPT starts a row, as a raw terminal needs, at its column 0.
  Enter ends the line whatever it holds, and it goes into no history; Tab and `Ctrl-R` do nothing.
  Its value is the line, a `String`, as `open`'s is a file's.
  - **When there is no line**: `Ctrl-C` is `interrupted`, `Ctrl-D` on an empty line ends the row
    and is `` `ask`: the input ended ``, and a shell with no terminal says `` `ask` has no terminal
    to ask on ``: each an error `try` catches. A request to stop, as at a shutdown, is
    `interrupted` and sticks. **A terminal that closes while it asks ends the script**, status 1,
    past any `catch`, as the prompt leaves when its terminal goes: no one is left to answer, and a
    `catch` around `ask` in a loop would otherwise spin on it.
  - **What is typed after the answer's Enter is the next reader's**: the next `ask`, the prompt, or
    a stage. `ask` reads its terminal a byte at a time, as the pager does, so what follows stays
    queued in the tty server; and the prompt hands a line's `ask` what it read past that line, so
    an answer pasted with its line answers it. What the prompt read past a line that runs a
    **script** stays the prompt's, run after the script, as a stage is a process of its own
    (`TODO(prompt-type-ahead)`).

  A program can ask through `libprompt`, but no command exposed that to a script. Echo off, for a
  password, is not yet: a string in the shell is never scrubbed (`TODO(ask-secret)`).
- **`last N` / `skip N`** — tail/head-from-end and offset-skip, siblings to the existing `take`.
- **`dedupe`** — row-equality-based deduplication, same generic-dispatch shape as `sort`/`filter`
  (§5c) — no schema of its own, just generic access to whatever rows show up.
- **`~=`** — regex match operator, added to the precedence table (§8a) at the equality tier
  alongside `==`/`!=`. `ls | filter name ~= /\.rs$/` covers `grep`'s job entirely — the gap was a
  missing *operator*, not a missing *program*.

#### The v1.2 families

§10a's dividing rule sends every one of these here rather than to a program: none defines a schema
from a live external source, none mutates anything outside the shell's own data flow. What they
have in common is the shape of the gap they close — **the v1.1 set could narrow a stream
(`filter`/`take`/`select`/`dedupe`) and display it, but could not summarise one or take a value
apart.**

**1. Sequences generalise: a `String` and a `Range` are sequences.** A String's elements are its
characters, a Range's are its values, so `count`, `take`, `skip`, `last`, `filter`, `map`, `dedupe`
and `sort` all accept them. This is where length, substring and slicing come from — without a
second vocabulary for strings and a third for ranges:

```
name | count                  # length
path | take 3                 # first three characters
line | skip 2 | take 5        # the substring [2, 7)
0..10 | filter { |it| it % 2 == 0 } | sum
```

The rebuild rule is the one already in force: **the result comes back in the shape it went in.**
Filtering a String yields a String; mapping one to non-Strings yields a List, the same fallback a
ragged Table already takes. `select` on either is an error, since it names fields and there are
none. **A `Record` is still not a sequence** — "its keys or its pairs?" has no obviously right
answer, and `keys`/`values` below answer both without the operator guessing. A Range materialises
under the same iteration cap `for` uses, and remains language-only (§8c): it cannot cross a pipe to
a program.

**2. Reduction — `sum`, `min`, `max`, `avg`, `reduce`.** `count` was the only reducer in v1.1, so
"the total size of these files" required a `mut` and a `for` loop — the exact shape a pipeline
language exists to remove.

```
ls | sum size                 # column form on a Table: the `sort size` reading of a bareword
[1, 2, 3] | sum               # argument-free on a List of numbers
ls | filter kind == "file" | max modified
lines | reduce { |acc, it| acc ++ ", " ++ it }
lines | reduce --from "" { |acc, it| acc ++ it }
```

- `min`/`max` order Strings lexicographically, exactly as `<` does. **Mixed types are an error**,
  not an ordering invented at the point of comparison.
- `avg` yields a `Float` even for `Int` input. The alternative truncates silently.
- **Empty input is where these differ, and each answer is forced**: `sum` of nothing is `0`;
  `min`/`max`/`avg` of nothing are errors, because there is no minimum of an empty set and no
  average without a divisor — the same refusal to fabricate a value that §8a makes for division by
  zero.
- `reduce` has two forms because they differ *precisely* on the empty case: the bare form seeds
  from the first row and errors on empty input, while `--from` supplies a seed and returns it
  unchanged.

**3. Strings — `split`, `join`, `trim`, `replace`, `upper`, `lower`.** v1.1 could *test* text with
`~=` and never take it apart; with `parse` also missing, text that arrived as text stayed that way
forever. `split SEP` (String → `List<String>`) and `join SEP` (List → String) are the inverse pair;
`trim` removes leading and trailing whitespace and is what makes `parse`'s strictness (§6)
workable. `replace FROM TO` is **literal, not regex** — pattern replacement is a different verb and
waits on the engine work in item 6. `upper`/`lower` are ASCII-only, said plainly rather than
implied: full case folding needs Unicode tables this system does not carry, and a `lower` that
quietly mangles non-ASCII is worse than one that documents its range.

**4. Records — `keys`, `values`, `merge`.** A Record was constructible and readable by known field
name only, so no script could walk a record it did not itself write — which also blocks any generic
handling of a schema that arrived at runtime. `keys` and `values` return Lists in schema order (the
schema *is* the order). `merge` takes two Records; the right operand wins a conflict and the result
schema is the union.

**5. Numbers — `round`, `floor`, `ceil`, `trunc`, `abs`.** The `Float` → `Int` direction, named by
*which way* it loses information (§6). `round` is half-away-from-zero — stated because
half-to-even is the other defensible answer, and leaving it unsaid would make it a coin flip
settled by whoever writes the code.

**6. `capture /pattern/` — regex submatches.** `~=` answers yes or no and the engine exposes
nothing else, so text that matched could not be taken apart. `capture` returns a `List<String>`:
element 0 is the whole match, then one element per group, with `null` for a group that did not
participate — and `null` overall when there is no match, which `??` and `== null` already handle
(§9e).

```
let g = line | capture /(\d+)-(\d+)/
if g != null { let lo = g[1] | parse Int }
```

Named groups are deferred — they need a name table threaded through the compiler, and the
positional form already covers what §10a's `grep` replacement asks for. **This is the only item in
the list with real engine work behind it** (submatch slots in the Pike VM), which is why it is
sequenced on its own rather than folded in with the string operators.

**7. Membership is `in` (§8a), not an operator here.** The pipeline spelling (`xs | contains x`)
would be a second way to say one thing, and the infix form is the one that reads correctly where
the question is actually asked — inside an `if`.

**8. Two corrections to operators that already exist.**

- **`sort` uses every key it is given**: `sort dept name` sorts by department, then by name within
  it. It took the first and silently discarded the rest — which is neither of the two acceptable
  behaviours (sort by all of them, or refuse the extras).
- **`format` in stage position formats its operand**: `… | format("{}")`. It ignored the value
  arriving from the left and then reported the template's own `{}` as a missing argument.

### 10c. Final external program scope and naming

```
list, copy, move, remove, mkdir, touch, rename
date, sleep, whoami
```

**Naming departs from GNU/Unix names deliberately, following PowerShell's actual convention where
it applies rather than either camp uninspected:**
- **`list`**, not `ls` — initially looked like the odd one out for having no explicit object
  (`copy`/`move`/`remove` all read fine standing alone because the path argument supplies the
  object), but on reflection this isn't unusual in a shell where "the current thing being operated
  on" is already an established idiom — `sort`/`filter`/`count` (§3) already read fine standing
  alone for the same reason. Kept as `list`.
- **`copy`, `move`** — unchanged, already read correctly as bare transitive verbs.
- **`remove`, not `delete`** — matches PowerShell's actual `Remove-Item` (not `Delete-Item`),
  precedent rather than a coin flip.
- **`mkdir`** — kept verbatim. Not an arbitrary Unix abbreviation the way `ls`/`cp`/`mv`/`rm` are;
  "make dir" reads directly off the letters, nothing to fix.
- **`touch`** — kept verbatim, deliberately not renamed to `create`/`mkfile`. Its real contract is
  "ensure this file exists and its modification time is now," covering both empty-file creation
  *and* updating mtime on an existing file — load-bearing for build systems that lean on exactly
  this to force a rebuild. `create` would have to either drop that behavior or misdescribe it.
- **`rename`** — new addition: Unix's `rename(2)` as a command, `mv` that never copies. OLD and
  NEW are paths, resolved against `PWD` like every operand, so `rename dir/a.txt dir/b.txt`
  renames in place and `rename dir/a.txt other/b.txt` moves the file to another directory, on the
  same mount. **It re-points a name at the same file and never copies**, which is what sets it
  apart from `move`: across mounts it is a fail-loud error, where `move` falls back to a copy.
  This was first written after PowerShell's `Rename-Item`, a bare new name in the source's own
  directory; the program took a path from the start, and the maintainer kept that (v1.3).

### 10d. Requirements (behavioral scope only — implementation deferred to build time)

| Program | Operates on | Requirements |
|---|---|---|
| `list` | directory (default: cwd) | Emits `Table<{name, size, kind, modified}>`, one row per entry. `--recursive` walks subdirectories (absorbs `find`, §10a). |
| `copy` | source path(s) → dest | Duplicates file or directory; recursive by nature for directories (no separate recursive flag needed the way `remove` requires one — copying a directory has no destructive-by-default hazard). Fail loud if destination exists, unless `--force`. |
| `move` | source path(s) → dest | Relocates within or across directories and mounts. Destination-is-a-directory moves *into* it; destination-is-a-name renames as a side effect — distinct from `rename`, which never copies. |
| `remove` | path(s) | Deletes. **Requires `--recursive` for non-empty directories** — refusing by default is a deliberate safety rail, not an oversight, consistent with fail-loud elsewhere. |
| `mkdir` | path | Creates a directory. `--parents` creates intermediate directories. |
| `touch` | path | Creates an empty file if absent; updates modified-time if present (§10c). |
| `rename` | path → new path | Re-points the name on the same mount, never copying; across mounts it is a fail-loud error (§10c). Both paths resolve against `PWD`. |
| `date` | the wall clock | Emits `Table<{unix, year, month, day, hour, minute, second}>`, one row, in UTC; `--unix` narrows it to `unix`. No format spec: there is no timezone database or locale behind one. `--set TIME` first sets the clock and the machine's hardware clock to `TIME` — UTC, exactly as `2026-09-28T14:30:00Z`, from 2000 to 2099 — which needs the `clock` grant (`with admin date --set …`), and then emits the time as read after the set; a hardware clock that did not take the time is said on stderr, since it then lasts until the next boot (administration Part E.5). |
| `sleep` | duration | Suspends the calling pipeline stage for the given duration; not schema-producing. |
| `whoami` | — | Emits current user identity as a value. |
| `terminal` | the stage's terminal | Emits `Table<{columns: Int?, rows: Int?}>`, one row: what is known of the terminal the stage was handed, its size as its window last said (`Tty::Size`, pre-Phase-7 Part G.2), null where it cannot say, as on a serial line. Fails only with no terminal. **The shape it grows by**, the maintainer's call: one command where Unix has three (`tty`, `stty`, `tput`). A query is the record, which gains a column per thing learned, so a pipeline reading `columns` keeps working. A setting is an option, one per thing set (`--title TEXT`, say), that asks the **window** and emits the record after, as `disk --mount` emits its row; not the terminal's own state, as a stage's terminal is a sibling of the shell's, with its own echo and line, and a setting there would end with the stage. No setting is built yet. |
| `man` | the manual | `man [SECTION] NAME` prints a page as text, as wide as the terminal; `man` emits `Table<{name, section, summary}>`; `--keyword WORD` the pages whose name or summary holds it (pre-Phase-7 Part G.1, `man(1)`). Where the shell shows its output at the prompt and one screen cannot hold it, it pages it, as `page` does (Part G.3). |
| `page` | the stage's terminal | Its input a page at a time on the terminal, drawn as the shell draws it, where the shell would show it there: the last stage of a line typed at the prompt, told so by the setup message's `shown` ([`pipeline-stdio.md`](pipeline-stdio.md) § Payload). Space and `b` turn the page, `j` and `k` a line, `g` and `G` go to the ends, `/word` and `n` find a line, `q` leaves; on the alternate screen, so leaving puts back the screen. Anywhere else, and when one page holds it, the input passes on unchanged (pre-Phase-7 Part G.3, `page(1)`). |
| `disk` | block devices and mounted filesystems | `--list` emits the storage service's `Table<{name, kind, description, size, filesystem, label, mounted, by, mode, clean, removable, note}>`, from any session — `note` saying why a filesystem found is not mounted (Phase 6 Part G), or why a mounted one is only read (pre-Phase-7 Part D). `--mount DEVICE [LABEL]` and `--unmount LABEL` each emit a one-row table, `--mount`'s with its `mode` and, when it mounted read-only because the filesystem's server would only read it, that server's reason in its `note`, and need the view broker's `storage` grant: without it they fail naming `with` (administration Part C.7, [`storage.md`](../architecture/storage.md)). `--eject NAME` needs none (Phase 6 Part F): it unmounts every filesystem on the removable drive holding `/storage/NAME` — the `mounted` column's name, not the `label` — writing back every file and flushing the drive, and emits `Table<{name, ejected}>` with a row per filesystem it unmounted; an internal disk's is refused, naming `with admin disk --unmount`, as is a drive a file on which is still open, and with every media session in use it says to try again ([`rsproto-storage-ops.md`](rsproto-storage-ops.md)). **`--partition DISK [--mbr\|--gpt]` and `--format DEVICE fat\|ext4 [LABEL] [--mbr\|--gpt]`** (Phase 6 Part G) need both the `disks` and the `storage` grant — `with admin`: the first writes one partition spanning a removable disk from 1 MiB, typed for FAT; the second makes a FAT or an ext4 on a partition, or on a whole removable disk writes the default table first — an MBR for `fat`, a GPT for `ext4`, a GPT for either from 2 TiB, where `--mbr` is refused. Each refuses before writing anything: a device on the disk the machine started from, anything on a RAM disk, a table on a disk not removable, a mounted device (named, to unmount first), a filesystem too small for its partition, a label it cannot hold (a FAT's 11 characters, uppercased; an ext4's 16) or that could not name its mount (one beginning with `.` or a space, or ending with a space). Default labels are `NITROX` and `nitrox`. It then asks the storage service to read the device again, waits for a disk's new partition, and emits `Table<{device, table, filesystem, partition, mounted, note}>`: what it wrote, the new partition's name, and where it was mounted or why not ([`storage.md`](../architecture/storage.md) §8b). |
| `account` | the accounts | `--list` emits `Table<{name, home, sessions, administers}>`, from any session: the view broker's `Accounts`. `--password` changes the person's own, asking for the current one and then a new one twice, on the stage's terminal with echo off, through the session's `/dev/views`. `--add NAME`, `--remove NAME [--home]` and `--password NAME` need the broker's `accounts` grant: without it they fail naming `with`. `--password NAME --users FILE` edits a users file directly, with no service, for recovery from the live image. Each change says what happened as a sentence, the broker's own, on `stderr` and the console; a password is never read from a stream, echoed, or logged (administration Part D.4, [`rsproto-views-ops.md`](rsproto-views-ops.md)). |
| `service` | the system's services | `--list` emits `service-mgr`'s `Table<{name, state, restarts}>`, from any session: `/dev/services/all.tsm`. `--start`, `--stop` and `--restart NAME` each wait for it to have happened and emit a one-row `Table<{name, state}>`, and need the view broker's `services` grant: without it they fail naming `with`; an `essential` service's stop and restart are refused whoever asks (administration Part E.2, [`rsproto-services-ops.md`](rsproto-services-ops.md)). |
| `shutdown` | stopping the machine | Stops every session and service, writes back and unmounts every filesystem, and halts, saying when it is safe to turn the machine off; `--reboot` restarts it instead. Emits nothing: its line goes to the terminal and the console, and the session ends with the machine. Needs the view broker's `power` grant, which the seeded policy gives everyone for it: `with power shutdown`. Without it, fails naming `with` (administration Part E.4, [`power.md`](../architecture/power.md)). |
| `log` | the system's logs | `log [PRINCIPAL]` emits `Table<{sequence, time, principal, tier, level, message}>`, oldest first: every record the logging service still keeps, or `PRINCIPAL`'s and its named sources' (`heartbeat.worker`). `time` is Unix epoch seconds as `list`'s `modified` is, and null for a record taken while the clock was not set; `sequence` is the order, since the clock can be set. Needs the `logs` grant (`with admin log …`); that the oldest records are no longer kept is said on stderr, and so are any the ring dropped while it was read (administration Part E.6). Not `/dev/log`, the kernel's own log. **`log --kernel`** (Phase 6 Part B.7) emits the same table for the kernel's log, a row a line: `principal` `kernel`, `sequence` the line's place, and `time`, `tier` and `level` null, which the kernel's lines do not carry — so `tier` and `level` are nullable for every source. It needs the `kernel-log` grant, and the service log the `logs` grant: `with admin log --kernel | last 20`. A source is an option: `--service` and `--application` are to come, when what tells them apart in the service log is designed. |

### 10e. Aliasing — namespace binding, not a new shell feature

`ls`/`cp`/`mv`/`rm` as familiar short names for `list`/`copy`/`move`/`remove` don't need a shell
aliasing mechanism at all — an alias here is just "one program, multiple names," which is exactly
what Plan 9-style namespace binding already provides as a first-class OS primitive (see companion
doc, §2). Ship the friendly names as the real programs; the Unix-familiar short names are namespace
binds pointing at the same underlying program. The "alias" is namespace setup data, not new
grammar or new shell machinery. (Baked-in-argument user aliases are a different, deferred feature —
§10a.)

### 10f. Flag conventions

Adopts actual GNU conventions as baseline, not just the general shape: long-form `--flag`, short
`-f`, `--` to end option parsing, `--help` on every program in `/bin`, and `--version` on every
coreutil; `nxsh`, `nxinstall` and the applications have no `--version`. **They are on `stdout`, as
text** (the laptop polish's Part E): the answer to what was typed, not a diagnostic, so they are
not drawn as one and can be piped. `nxsh` keeps no streams and writes its usage on its terminal
instead ([`pipeline-stdio.md`](pipeline-stdio.md) § *A diagnostic, and its level*). **`--help` is
a short overview**, a usage line, a sentence and the options, and **a coreutil's options are one
table** (`coreutils::usage`), which it parses its command line with and prints its `--help` from,
so a flag is described once. `with` is the exception: it reads its options by hand, the first word
deciding, and a test holds its table to the arms that read them. A program's page in section 1 is
the long form, and a test gives every flag in a table its own entry in the page's Options. The
applications answer `--help` before they open a window. One deliberate deviation,
flagged so it isn't mistaken for an oversight: GNU's bare `-` argument meaning "read from stdin"
(`cat -`) has no equivalent here — piping is structural in this design (a stage's input *is* its
stdin stream, not a flag-selected mode), so that specific idiom doesn't carry over.

## 11. REPL / interactive shell behavior

**The banner names the build** (2026-10-01, the laptop polish's Part D): `nxsh: interactive shell,
Nitrox <commit> (Ctrl-D or `exit` to leave)`, the commit the system was built from, so a terminal
says which system it is.

### 11a. Prompt

Shows the current namespace position (the `cd`-tracked equivalent of cwd) plus a status glyph
reflecting the last pipeline's `PipelineStatus` (§1) — distinguishing "last thing failed
outright" from "last thing partially failed" from "clean" in the prompt itself, a direct payoff
of having a real composite status object rather than a bash-style scalar.

### 11b. Multi-line continuation

**Genuinely REPL-specific, not a grammar problem** — a whole script file parses multi-line
pipelines (leading-`|` style included) completely unambiguously, since the parser sees the entire
file at once. The ambiguity only exists in the REPL's line-by-line, decide-after-each-Enter model.

**Automatic continuation** — exact, not heuristic, covers states the parser can prove are
incomplete:
- **Unclosed brace/paren/bracket.**
- **A trailing `|` at end of line** — real, established precedent (bash's own `PS2` continuation
  triggers on a trailing `|`/`&&`/`\` for the same reason: the parser is demonstrably mid-way
  through `pipeline_stage`, not a guess).

**Shift-Enter — manual override for everything else**, including the genuinely ambiguous case: a
line ending in a complete, valid, executable statement, where the *next* line would begin with
`|` (leading-pipe style). That specific case has a real one-bit ambiguity no grammar refinement
can resolve — only the person typing knows whether they're done. Owning the terminal stack
end-to-end (local console driver and compositor terminal window, not constrained by a third-party
VT100/terminfo-limited emulator) makes a genuinely distinct Shift-Enter sequence a real, reliable
design choice here rather than a hopeful one. Leading-pipe style stays fully valid to write — used
throughout this document — it just needs the explicit keystroke interactively; a script file never
faces this regardless of which style it uses.

### 11c. History and completion

Persistent history across sessions, up/down navigation, incremental reverse-search
(`Ctrl-R`-equivalent). Tab completion baseline: command names across all four categories (§3),
file paths, and flag names where a program's flags are introspectable.

**Built 2026-09-10, minus the flags.** Tab completes command names at the head of a stage —
keywords, shell-state builtins, generic operators, `def`s, and the programs the host can name —
and paths everywhere else, including at a stage head when the word contains a `/`, since
`./script.nx` is a command written as a path. A directory candidate keeps its trailing slash so
a second Tab descends, and `.` and `..` complete as the directories they name — they are path
syntax rather than entries, so they are offered for a dotted fragment and not as contents. One
answer is typed for you, with a trailing space unless it is a directory. Several take two
presses: the first types the part they all agree on, and a second lists the choice once there is
nothing left to add. A word that matches nothing is left exactly as typed. **Flag names are not done and need no design work, only a mechanism**: a
program's flags are not introspectable, because nothing in the RS protocol asks a program what
it accepts. That is the trigger.

**History is not yet persistent across sessions** — it is a ring in the running shell, so a new
login starts empty.

**Flagged as a future nice-to-have, not scoped now:** schema-aware field completion (`filter
siz<TAB>` → `size`, using an upstream pipeline's known `Table` shape). Plausible since shape is
often statically knowable from ascriptions, but needs real design — does it require speculatively
executing upstream stages, or only work when ascription made the shape explicit — not solved as a
side effect here.

### 11c-1. Editing keys

The line being typed has a cursor (v1.3), as readline's does. Each key acts at it:

| Key | Does |
|---|---|
| Left, Right | Move the cursor a character. |
| Home, End | Move it to the line's start or end. Terminals send these several ways (`ESC [ H`, `ESC [ 1 ~`, `ESC [ 7 ~`, `ESC O H`; the `F`, `4~` and `8~` forms for End), and each is read. |
| Backspace | Erase the character before the cursor. |
| Delete | Erase the character under it. |
| `Ctrl-U` | Erase everything before it. |
| `Ctrl-W` | Erase the word before it, and the spaces before that. |
| Up, Down | An older or a newer history entry, the cursor at its end. |
| Tab | Complete what is before the cursor (§11c), keeping what follows. |
| `Ctrl-R` | Search back through history. In a search, typing narrows it, `Ctrl-R` steps to an older match, Backspace widens it, Enter runs the match, `Esc` or a cursor key ends it with the match on the line to edit (a bare `Esc` takes no key with it), and `Ctrl-G` restores the line. |
| Enter | Submit the whole line, wherever the cursor is. |
| `Ctrl-D` | At an empty line, leave (§11f); mid-line, nothing. |
| `Ctrl-C` | Discard the line (§11h). |

- **A prompt a program asks through has no cursor.** A program's line is read in the terminal
  server's canonical mode, the login's and `with`'s password among them. Canonical mode keeps
  only Backspace, `Ctrl-U` and `Ctrl-W`, as Linux's does.
- **Where the terminal says its width**, as a window does, the redraw moves the cursor by row and
  column, so a line wider than its row is edited across the wrap. The shell asks the width after
  every read and at `Ctrl-C`, so a window refitted mid-line is drawn to its new width from the next
  key. Tab's listing goes below the line's end, wherever the cursor is in it. A line taller than
  the window is edited short of its rows (`TODO(tall-line)`).
- **Where it cannot**, as a serial line cannot, the redraw is Backspace and text, which works on
  any terminal, the framebuffer console's included, and draws a line that fills its row wrong
  (`TODO(serial-size)`).
- **A recalled statement of several lines is edited on its last line.**

### 11d. `$last` — resolves an ambiguity left open in §2

§2 said pipelines evaluate to "a value" and separately that `PipelineStatus` is "the real answer"
to status, without nailing down whether those are the same thing. They aren't, and shouldn't be
conflated: `let x = pipeline` binds the actual **data** value — what feeds into the next
function — while `PipelineStatus` is orthogonal execution metadata. The REPL convenience binding
(§2's `$last`, name now settled) is a small `Record` holding both:
```
$last: { value: Value, status: PipelineStatus }
```
`$last.value` for "what I just computed," `$last.status` for "did that succeed." Doesn't touch
`let`/`mut`/`const` semantics for real code at all — those still bind only the data value, exactly
as already settled (§9d). Purely REPL bookkeeping, scoped only to the interactive session per §2's
original rule.

**What a program paged is not kept.** A stage told its output is shown
([`pipeline-stdio.md`](pipeline-stdio.md) § Payload), as `man` and `page` are, draws a long output
on the terminal a page at a time and writes nothing, so `$last.value` is null after it, as after a
program that writes nothing. What one screen holds it writes as ever, and that is kept.

**`$last` is the last line that succeeded**, bound whole once the line has, so its value and its
status are one line's: `status` is that line's pipelines', and null when it ran none, where it had
kept an earlier line's. A failed line leaves `$last` as it was; its stages reach a `catch` as
`e.stages` (§2).

### 11e. Top-level auto-display — deliberately different defaults in REPL vs. script

**REPL:** a top-level pipeline that isn't assigned (`let`/`mut`/`const`) and doesn't already end in
a terminal generic operator implicitly gets `| display` appended — standard REPL ergonomics
(Python, nushell, PowerShell all do some version of this).

**How `display` draws a table** (2026-10-01, the laptop polish's Part B): its columns aligned
under a header row, and **a cell whose value is `null` drawn blank** — the header already says
what is missing, and a column of `null` reads as data. Only the cell: a `null` nested in a cell's
list is still `[null]`, and a bare `null` is still displayed as `null`, since there it is the
answer. A row ends at its last non-blank cell.

**Script:** the opposite default — an unassigned bare expression statement evaluates and its
result is silently discarded, not auto-displayed. A script with many bare invocations for side
effects (`remove`, `move`) would otherwise flood output unpredictably. Consistent with the
fail-loud-but-explicit posture used throughout: a script that wants output says so (`display`)
rather than getting it as an ambient default.

### 11f. Exit behavior

`exit` is already a shell-state builtin (§3) — nothing new needed for the mechanism, just its REPL
usage: `Ctrl-D` at an empty prompt is treated identically to typing `exit` (universal convention).
With running background jobs (§11g), warn once rather than block — matches actual bash/zsh
behavior, and avoids silently discarding state without being obstructive about it.

**`exit` takes a status (clarified in v1.2): `exit` or `exit N`, defaulting to `0`.** In a script
that status is the process's; at a prompt it ends the session. This needed saying because the
implementation had no way to express it: the interactive driver compared the input line against the
literal string `"exit"`, so `exit 1` missed the comparison, reached the interpreter, and came back
as "`exit` is handled by the shell's driver" — a script could not set its own exit status at all.
**`exit` is a builtin (§3), which means it is a control outcome of evaluation, not a string the
REPL loop watches for.** A special case in the driver is a second implementation of the language,
and this one had already produced a bug of exactly that shape (`cd`, guarded in the loop long after
the interpreter implemented it).

### 11g. Job control — included, minus the one piece that doesn't fit this system

`&` suffix to background a pipeline (`long_task | save ./out.tsm &`), `jobs` to list running
background pipelines, `fg <id>` to bring one to the foreground. All three map onto primitives
already established: the shell already holds process handles for everything it spawns (§1);
backgrounding is just "don't await this pipeline's `PipelineStatus` before returning to the
prompt"; `fg` is "start awaiting it now."

**Deliberately excluded: `Ctrl-Z`-style suspend/resume (`bg`, job stopping).** Not a gap — a
structural mismatch. Suspending a running process relies on signal delivery (`SIGTSTP`) in every
shell that has it, and this system has no signals by design. A job here is either running or
finished; there's no "paused" state to reach for, and inventing one just to complete the bash
feature set would cut against the no-signals commitment for no real benefit — bash's own suspend
often pauses execution at a moment the user didn't actually intend or expect anyway.

### 11h. Interrupting — the question §11g didn't ask

§11g settled job control and excluded `Ctrl-Z` with a structural argument: suspend rests on
`SIGTSTP`, and this system has no signals. **`Ctrl-C` is not mentioned anywhere in v1.1** — and it
is the one every user reaches for. Everywhere else it is `SIGINT`; here there is no `SIGINT` and
nothing was put in its place. Without one, an accidental `while true { }` at a prompt was
unrecoverable short of a reboot, and a runaway external stage could not be stopped at all.

**The answer is the one the system already gives for every asynchronous event — a notification, not
a signal** (`docs/rationale/why-no-signals.md`). An interrupt here is *data on a channel* plus *a
capability the shell already holds*, in four steps:

1. **The tty server recognises `0x03` in its line discipline** and, instead of doing something to a
   process, delivers an out-of-band **interrupt event** to the terminal's current owner. Who that
   is remains the terminal's business; nothing else in the system learns a key was pressed.
2. **At an idle prompt**, the shell discards the line being edited and redraws — bash's behaviour,
   and the case that is pure line discipline.
3. **While evaluating in-process**, the shell checks for a pending interrupt *between statements
   and between loop iterations*. Finding one, the evaluation unwinds as an ordinary error with
   `kind: "Interrupted"` (§2) — so `try`/`catch` can still clean up, and the REPL prints one line
   and returns to the prompt. Checking on statement boundaries is what makes it cheap and what
   guarantees it can never tear an assignment in half.
4. **While a pipeline runs**, the shell terminates the stages it spawned. This is the step that
   needs nothing new architecturally, and it is the reason `Ctrl-C` is tractable here at all:
   §10a's hard question — how does a command legitimately acquire a capability handle to a process
   it did not spawn — **does not arise**, because the shell *did* spawn them and is already holding
   a `Process` handle with `Rights::TERMINATE` for each.

**Each piece is built:**

- **`sys_process_terminate`** consumes `Rights::TERMINATE` on a `Process` handle: it *asks* the
  process to exit, by a notification on its own channel ([`syscall-abi.md`](syscall-abi.md)).
- **The tty protocol's interrupt event**, `OP_TTY_INTERRUPT`, which the server sends unasked
  ([`rsproto-tty-ops.md`](rsproto-tty-ops.md#interrupt-0x0b05)).
- **The evaluator's checkpoint**, `interrupted` on the `Host` trait, so it stays host-testable like
  the rest of the library half.

**It is also what makes `strict` real.** §1 says a failed stage under `strict` *terminates* the
stages after it: the shell asks them to stop with the same call, and labels them "cancelled".

### 11i. A script's terminal (v1.6)

**A script keeps the terminal it is handed**: a sibling on its parent's window, as every stage's
is (`console-and-tty.md`). Its `display`, its diagnostics and its `ask` go there, `Ctrl-C` is
noticed between its statements as at the prompt, and the stages it runs are given siblings of it,
so `with` can ask for a password. It holds it from its first word: an `nxsh FILE` that cannot read
FILE says so there. What it displays is styled as the prompt's is; its diagnostics are plain. A
script handed none, run where no terminal is, writes to the kernel log, as every script did until
v1.6: on a serial line that reached a person, and in a window no one.

## 12. Open questions carried forward

Added in v1.2 — each one deferred with its trigger named, so the next pass finds a decision rather
than a rediscovery:

- **Bitwise operators and the `0o` literal (§8e)** — deferred, not undecided: every conventional
  symbol is taken, the answer would be named operators, and no value in the system is a bit field
  yet. Trigger: the first one that is (file modes on `list --long`, or a rights word made visible).
- **Labelled `break`/`continue` (§9c)** — no label grammar until scripts show up with loops nested
  deeply enough to need one.
- **Named regex capture groups (§10b)** — positional `capture` first; names need a table threaded
  through the compiler.
- **Regex-pattern replacement (§10b)** — `replace` is literal; the pattern form is a separate verb
  and waits on `capture`'s engine work.
- **Unicode case folding (§10b)** — `upper`/`lower` are ASCII-only until the system carries the
  tables to do better honestly.
- **`.csv` / `.json` for `save`/`open` (§4)** — §4 promises format inference from the extension;
  only `.tsm` and `.txt` are built.

Carried forward from v1.1:

- Schema-aware tab completion (§11c) — flagged as a future nice-to-have, not designed.
- Process management / how a shell command legitimately acquires a capability handle to a process
  it didn't spawn (§10a) — needs its own design pass.
- User-definable aliases with baked-in default arguments (§10a) — deferred, distinct from the
  name-only aliasing already settled in §10e.
- Package system beyond single-file `use` (§9h) — explicitly deferred, larger than shell grammar.
- From the earlier session: does "windows/widgets as namespace-resident resources" (see companion
  doc) overload namespace semantics past what they're meant for? Still flagged, not resolved.
