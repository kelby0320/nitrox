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
