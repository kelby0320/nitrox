# getrandom 0.4.4, vendored with our arm

This directory is **getrandom 0.4.4 as crates.io published it**, then each change below as a commit
of its own. Phase 8 Part E.1 of Nitrox's plan says why it is vendored, and the decision log's entry
of 2026-12-13.

- **The published crate**: `getrandom-0.4.4.crate`, 50,582 bytes, SHA-256
  `5f75376cdd048a779756122d303fbc591883b726d51683b0d6f681990d188f3f`, the value crates.io's API and
  its index both give. Its `.cargo_vcs_info.json` names upstream's commit `c825e843`.
- **Every file of it is here, unchanged but by the commits below.** `git log -p --
  third_party/getrandom` shows each change.
- **It refuses to build for an operating system it does not know**, and graviola, which `fetch`'s
  TLS stands on, draws its random bytes through it. Its custom backend and its `rdrand` one each
  need a `--cfg` that every port's build would carry.

| Change | The test |
|---|---|
