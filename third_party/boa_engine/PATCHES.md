# boa_engine 0.22.0, vendored with our changes

This directory is **boa_engine 0.22.0 as crates.io published it**, then each change below as a
commit of its own. Phase 9 Part G of Nitrox's plan says why it is vendored, and the decision log's
entries of 2026-12-17.

- **The published crate**: `boa_engine-0.22.0.crate`, 944,056 bytes, SHA-256
  `5d6aaf7fdc4299df68adb67e1a5440a51d34630a1f5271b9698fd74bc97b60d9`, the value crates.io's
  index gives. Its `.cargo_vcs_info.json` names upstream's commit `337a3668`.
- **Every file of it is here, unchanged but by the commits below.** `git log -p --
  third_party/boa_engine` shows each change.
- **It publishes no licence file.** The texts the image ships are in
  `assets/licenses/boa_engine`, from Boa's repository at the published version.

| Change | The test |
|---|---|
| **ICU 2.4**, in `Cargo.toml`: `icu_normalizer` at `~2.4`, where Boa pins `~2.3`. Parley 0.14 takes ICU 2.4, and Cargo holds one 2.x of a crate, so Boa as published does not resolve beside Blitz; Blitz's own workspace takes an unpublished fork of Boa for this | The ports' lock: with the pin as published, Cargo fails to select `icu_normalizer` |
| **A deadline**, in `src/vm/runtime_limits.rs`, `src/vm/mod.rs`, `src/error/mod.rs` and `src/vm/opcode/iteration/loop_ops.rs`: `RuntimeLimits::set_deadline`, a time the host sets, past which a script stops with `RuntimeLimitError::Deadline`, which no script can catch, as Boa's other limits. `check_runtime_limits`, which every call runs, and the loop opcode read the clock every `DEADLINE_STRIDE`, 1,024, steps while one is set. Boa's own loop limit counts one call's turns, so a loop calling a looping function multiplies it, and a built-in calling back is not counted; a built-in running long without calling back is not stopped by either | The layer's `tests/runtime_limits.rs`: `a_deadline_passed_stops_a_loop_uncaught_and_its_finally_unrun`, `a_deadline_passed_stops_a_loop_of_calls_to_a_loop`, `a_deadline_passed_stops_calls_with_no_loop` and `a_deadline_to_come_stops_nothing`. Without the loop opcode's read, the first holds its thread; without the calls', the third |
| **A module stopped by a limit ends as a module that threw**, in `src/module/source.rs`: `execute_async` returns its synchronous part's error to its two callers, which take it as `execute`'s. Its `.expect("async modules cannot directly throw")` held for a body's own errors, which reject its promise, and not for a runtime limit, which nothing catches: a module that looped before its top-level `await`, stopped by the deadline, or recursed past the recursion limit, ended the program, as the ports build with `panic = abort` | The layer's `tests/runtime_limits.rs`: `a_module_stopped_before_its_await_is_a_script_error` and `a_module_past_the_recursion_limit_before_its_await_is_a_script_error`, which panic at the `.expect` without it |
| **A regular expression reads the deadline**, in `src/builtins/regexp/mod.rs`: before each match, `regress::set_deadline` with the deadline the host set, and after it, `RuntimeLimitError::Deadline` if `regress` gave up. Every regular expression a script runs goes through this one match, the string methods' among them | The layer's `a_deadline_passed_stops_a_backtracking_expression_uncaught`, which fails without the error, the match then reporting none |
| **A failing promise job lets the others wait**, in `src/job.rs`: `SimpleJobExecutor` cleared every queue at one job's error, so a job stopped by a limit threw away every reaction and `await` queued beside it, a framework's render among them. Now the failing job alone is let go, and the jobs after it wait at the front of the queue; and past the host's deadline no promise job starts, the rest waiting for the next drain. Generic, async and timed jobs keep upstream's clearing: nothing here enqueues the first, a module's load answers its own failures, and the host registers no timers of Boa's | The layer's `past_the_deadline_no_queued_job_starts_and_the_others_wait`, which fails with a job let start past the deadline, or with the queue cleared; and `a_job_past_the_recursion_limit_lets_the_others_run`, which fails with the queue cleared |
