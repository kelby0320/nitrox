# ureq 3.6.0, vendored with our fix

This directory is **ureq 3.6.0 as crates.io published it**, then each change below as a commit of
its own. Phase 8 Part E.2 of Nitrox's plan says why it is vendored, and the decision log's entry of
2026-12-13.

- **The published crate**: `ureq-3.6.0.crate`, 191,311 bytes, SHA-256
  `d14ef2a0a9a4a8ae4425f87bf7e33a29dcbb7ccfa382d5becaae62dca7e588a4`, the value crates.io's API and
  its index both give. Its `.cargo_vcs_info.json` names upstream's commit `3334a226`.
- **Every file of it is here, unchanged but by the commits below.** `git log -p --
  third_party/ureq` shows each change.
- **A body cut short must be an error**, and ureq took a body with no length, cut by a reset, an
  abort, or a TLS close with no `close_notify`, for whole.

| Change | The test |
|---|---|
