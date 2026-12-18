# regress 0.12.0, vendored with our changes

This directory is **regress 0.12.0 as crates.io published it**, then each change below as a commit
of its own. Phase 9 Part G of Nitrox's plan says why it is vendored, and the decision log's entries
of 2026-12-17.

- **The published crate**: `regress-0.12.0.crate`, 376,723 bytes, SHA-256
  `32eef8b209c3c1c15dbad02c1f30f9539f00dc7253e0cbcdaae442a50a09d7c1`, the value crates.io's
  index gives. Its `.cargo_vcs_info.json` names upstream's commit `aae35dee`.
- **Every file of it is here, unchanged but by the commits below.** `git log -p --
  third_party/regress` shows each change.
- **Its licences are its own**, `LICENSE-MIT` and `LICENSE-APACHE`, which the image ships.

| Change | The test |
|---|---|
| **A deadline its host sets**, in `src/deadline.rs`, `src/lib.rs` and `src/classicalbacktrack.rs`: `set_deadline` and `gave_up`, thread-local, with `std`. The backtracking loop reads the clock every 4,096 backtracks while one is set and, past it, lets its stack go and fails, and so does every attempt after on that thread until the next `set_deadline`. Backtracking is exponential in its input at worst, one call no script can interrupt: `/(a+)+$/` against forty `a`s and a `!` would take hours | The layer's `tests/runtime_limits.rs`: `a_deadline_passed_stops_a_backtracking_expression_uncaught`, which holds its thread without the loop's read, and `expressions_within_their_deadline_answer` |
| **Past the deadline no later start is tried**, in `src/classicalbacktrack.rs`: a match that gave up at one start went on to the next, each scanning forward before its first backtrack gave up, so `/a+$/` against 16,000 `a`s and a `!` held its thread for seconds past the deadline. A start tried counts as a step | The layer's `tests/runtime_limits.rs`: `past_the_deadline_an_expression_tries_no_later_start`, which takes 5 s without the check, and under 1 s with it |
