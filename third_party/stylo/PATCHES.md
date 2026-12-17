# stylo 0.25.0, vendored with our arm

This directory is **stylo 0.25.0 as crates.io published it**, then each change below as a commit of
its own. Phase 9 Part D of Nitrox's plan says why it is vendored, and the decision log's entries of
2026-12-16.

- **The published crate**: `stylo-0.25.0.crate`, 1,136,397 bytes, SHA-256
  `3b42955722cdfe8a394830450cb4087403e9e2fa00ec6148f8de599d56499fb3`, the value crates.io's API
  gives. Its `.cargo_vcs_info.json` names upstream's commit `aa6c7fb3`.
- **Every file of it is here, unchanged but by the commits below.** `git log -p --
  third_party/stylo` shows each change.
- **It is MPL-2.0, file by file.** A file we change keeps its licence, and its source as we ship it
  is this directory, which `assets/licenses/stylo/SOURCE` names.

| Change | The test |
|---|---|
| **A thread handle for a target that is not Unix, Windows or wasm32**, in `global_style_data.rs`: such a target takes wasm32's `DummyThreadHandle`. 0.25.0 names no `PlatformThreadHandle` for it, and fails to build. The type is only what `get_thread_handles` reports of the pool's threads, which nothing in Blitz calls; the pool joins its threads through `std`'s handles | `cargo xtask ports`: `blitz-render`'s build for our target, which fails on `PlatformThreadHandle` with the change reverted |
