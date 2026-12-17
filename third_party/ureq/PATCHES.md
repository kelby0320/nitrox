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
| **A body the connection's close ends is not ended by a reset, an abort, or a TLS close with no `close_notify`**, in `src/run.rs`: rustls reads the last as `UnexpectedEof`, and ureq took each for the body's end, so a page cut short read as whole. Now each is the body's error; only a clean close ends it. A body with a length or chunks was already refused short, and is unchanged | `fetch`'s host tests (`ports/fetch/src/tests/mod.rs`): `a_body_the_close_ends_is_whole_only_at_a_clean_close`, `over_tls_a_close_with_no_close_notify_cuts_the_body` and `a_failed_fetch_leaves_its_file_and_a_whole_one_replaces_it`, each failing with the change reverted |

**A second change was reverted** (Phase 9 Part E). It let a redirect's body, read only to be
thrown away, end at a reset in `ureq`'s own following of redirects. `libhttps` follows them itself
since, dropping a redirect's body unread, so nothing reaches that code. The host test that held it,
`a_redirect_whose_body_a_reset_cuts_is_followed`, now holds `libhttps`'s drop
(`ports/libhttps/src/tests/client.rs`).
