# smoltcp 0.14.0, vendored with our fixes

This directory is **smoltcp 0.14.0 as crates.io published it**, then each change below as a commit
of its own. Phase 8 Part B.1 of Nitrox's plan says why it is vendored, and the decision log's entry
of 2026-12-09.

- **The published crate**: `smoltcp-0.14.0.crate`, 379,536 bytes, SHA-256
  `b6f8b28ad56c6e35524a37dd492af5d1a47e31e1a4d175cd12f89c075f01980f`, the value crates.io's API and
  its index both give. Its `.cargo_vcs_info.json` names upstream's commit `cbfe05f8`, the `v0.14.0`
  tag.
- **Every file of it is here, unchanged but by the commits below**, its `.gitignore`'s `Cargo.lock`
  among them. `git log -p -- third_party/smoltcp` shows each change.
- **Upstream closes a pull request with LLM-written content** (its template, 2026-11-13), and
  Nitrox's code is written that way, so these fixes stay here.
- **Each change is held by a test in `userspace/netstack`**, at smoltcp's public API, which fails
  without it.

| Change | Upstream | The test |
|---|---|---|
