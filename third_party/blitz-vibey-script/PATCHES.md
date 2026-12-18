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

| Change | The test |
|---|---|
