# blitz-vibey-script at Blitz 0.3.0-beta.7, vendored with our changes

This directory is **Blitz's `packages/blitz-vibey-script` at upstream's commit `ac352743`**, then
each change below as a commit of its own. Phase 9 Part G of Nitrox's plan says why it is vendored,
and the decision log's entries of 2026-12-17.

- **The commit**: `ac3527439a639a3663edc5d456d4c335951811fe`, *Bump version for 0.3.0-beta.7
  release*, which the `.cargo_vcs_info.json` of each of Blitz's four crates published at
  0.3.0-beta.7 names. Blitz tagged no beta.7, and publishes this crate nowhere.
- **Every file of the package is here, unchanged but by the commits below**, with two from
  elsewhere in the repository at that commit:
  - `LICENSE-MIT` and `LICENSE-APACHE`, from its root: the crate is `MIT OR Apache-2.0`, as
    Blitz's workspace says;
  - `examples/preact`, from `examples/preact`, which its tests read two directories up: Preact
    10.29.4's UMD builds, unmodified, and a TodoMVC on them, which `check-web` serves.

  `git log -p -- third_party/blitz-vibey-script` shows each change.
- **Its manifest names Blitz's workspace**, which is not here, so nothing builds it as it is.
- **Files of ours beside it**: this one; `examples/preact/vendor/LICENSE`, Preact's licence at
  10.29.4 from its repository, as the example ships the builds without it; and an empty
  `rustfmt.toml`, so that `cargo fmt` in the ports, whose workspace this crate is a member of, holds
  it to rustfmt's defaults, as upstream formats it, not to ours.

| Change | The test |
|---|---|
| **Its manifest, written out**, in `Cargo.toml`: each field and dependency Blitz's workspace gave it, as `cargo package` would write them, with Blitz's crates pinned with `=`. Where it departs: Boa from crates.io, not Blitz's fork, and without Temporal, the third of its default features, which takes ICU's calendar at `~2.3`; `boa_runtime` without its `fetch()`, as this crate registers its own | The ports build it, for `x86_64-unknown-nitrox` and for the host |
| **Its `file:` arm**, in `src/fetch.rs`: `Url::to_file_path`, which `url` offers Unix and Windows alone, is the URL's path percent-decoded elsewhere, and `percent-encoding` a dependency | The ports' build for `x86_64-unknown-nitrox`: without it, `to_file_path` is no method of `Url` there |
| **Its own suite in the ports' workspace**, in `Cargo.toml`, `tests/common/mod.rs`, `tests/dom.rs` and `tests/preact.rs`: the crate a member of the ports' workspace, so its dev-dependencies are on their lock and its suite runs in the step of `cargo xtask test` that runs `libpage`'s. Its tests took the system's fonts and ICU's case mapping, which the ports leave off: those that lay text out take DejaVu from `assets/fonts`, and the one of ICU's Greek case mapping, `removed_combining_marks_do_not_consume_the_next_character`, is skipped by name. Its Preact example is read beside the crate | The suite: 60 tests pass. Without DejaVu, `computed_style_used_values`, `input_selection_offsets` and `synthesized_events_inherit_ui_event_timestamp_and_programmatic_uses_frame_time` fail |
| **Tests of Boa's changes**, in `tests/runtime_limits.rs`, beside upstream's: the layer is where Boa's are run, through its document | `third_party/boa_engine/PATCHES.md` names each |
| **Timers due together run in the order they were set**, in `src/timers.rs`, as HTML has them: `take_due` takes them out with `swap_remove`, which reorders them, then sorted them by deadline alone; now by deadline, then by id, which they are given in the order they are set | `tests/dom.rs`'s `timers_due_together_run_in_the_order_they_were_set`: five timers set at 0 ran `one`, `five`, `four`, `three`, `two` without it |
| **One deadline a turn, past which nothing starts**, in `src/document.rs`, `src/runtime.rs`, `src/runtime/events.rs`, `src/runtime/timers.rs` and `src/timers.rs`: `set_deadline`, which an embedder sets at each turn of its loop. Past it, no script of the load starts, each one not run a script error; no listener; no due timer, those due put back for the next poll; and no queued job, which `poll` drains first. A deadline set at each entry would multiply: a thousand looping timers due at once would hold a window for a thousand times the limit. `run_jobs` drains on past a job that failed, until it is done or the deadline has passed | `tests/runtime_limits.rs`: `past_the_deadline_no_queued_job_starts_and_the_others_wait`, `past_the_deadline_no_due_timer_starts_and_the_others_wait`, `past_the_deadline_no_script_of_the_load_starts`, `past_the_deadline_no_listener_starts` and `a_job_past_the_recursion_limit_lets_the_others_run`. Each check left out fails one: the timers', `put_back`'s, the load's, a listener's, `run_jobs`' second drain, and `poll`'s |
| **The bootstrap's own construction by tokens**, in `src/geometry.js` and `src/runtime/bootstrap/stylesheets.js`: `allocate` and `construct` built objects past their classes' constructors by a flag set around `new` and reset in a `finally`, which a script stopped by a time limit skips. Left set, every `DOMRect` and `DOMPoint` after read 0, and a page could construct a `StyleSheetList`. Each is a token private to the bootstrap, handed to the constructor as its argument, so nothing is left set | `tests/runtime_limits.rs`: `a_stop_anywhere_in_building_a_rect_leaves_rects_whole` and `a_stop_anywhere_in_listing_style_sheets_leaves_their_constructors_closed`, which stop a script at each step of the call with a deadline already passed. With the flags, a `DOMRect` read 0 after a stop at 1,015 turns, and a `StyleSheetList` was constructed after one at 1,005 |
| **An error of another origin's script is muted for the page**, in `src/runtime.rs`, `src/runtime/events.rs` and `src/document.rs`: its `error` event and `window.onerror` get `Script error.` and no error, as browsers give them, where an error's message quotes the script's words, which let a page read another site's answer through them. An external classic script is evaluated under its URL, which names its frames, so an error thrown later in its code, by a listener or a timer, is known by `JsError::script_path`; an error of evaluating it, whose parse errors name no frame, by where it came from. The embedder's record keeps the whole | `tests/muted_errors.rs`, four tests: an evaluation's error, a parse error and a listener's later error, each muted, and the page's own errors told. Each part left out fails one: the evaluation's muting, the later one's, the path, and the event's message |
