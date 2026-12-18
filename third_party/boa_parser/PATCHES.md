# boa_parser 0.22.0, vendored with our changes

This directory is **boa_parser 0.22.0 as crates.io published it**, then each change below as a
commit of its own. Phase 9 Part G of Nitrox's plan says why it is vendored, and the decision log's
entries of 2026-12-17.

- **The published crate**: `boa_parser-0.22.0.crate`, 131,884 bytes, SHA-256
  `641e81b3c8cbb7a2140547fb3ea534e9edf210b4e8c920b5fa864a919e11fbcf`, the value crates.io's
  index gives. Its `.cargo_vcs_info.json` names upstream's commit `337a3668`.
- **Every file of it is here, unchanged but by the commits below.** `git log -p --
  third_party/boa_parser` shows each change.
- **It publishes no licence file.** The texts the image ships are in
  `assets/licenses/boa_parser`, from Boa's repository at the published version.

| Change | The test |
|---|---|
| **ICU 2.4**, in `Cargo.toml`: `icu_properties` at `~2.4`, where Boa pins `~2.3`, for the reason `boa_engine`'s first change gives | The ports' lock: with the pin as published, Cargo fails to select `icu_properties` |
