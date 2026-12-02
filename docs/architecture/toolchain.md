# The userspace toolchain

**Status:** Built. Userspace builds on the pinned nightly. Ported programs are to build on our own
toolchain, `nitrox`, which `cargo xtask toolchain` has assembled since 2026-12-02 (Phase 7 Part
B.1). Its `std` is patched out of `restricted_std`, but does not build yet: the platform layer it
needs is Part B.2's.

## What builds what

- **The kernel and the tools**: the exact stable in the root `rust-toolchain.toml`.
- **Userspace**: the exact nightly in `userspace/rust-toolchain.toml`, solely to rebuild `core` and
  `alloc` with `-Z build-std` for `x86_64-unknown-nitrox`, a custom hard-float target (decision
  log, 2026-07-21). No crate uses a nightly feature: `cargo xtask check-nightly` holds that.
- **A ported program**, one that uses `std`: `cargo +nitrox`, ours.

## `nitrox`

`std` builds unrestricted only for an operating system on its `build.rs`'s list. For any other it
is `restricted_std`, which every crate using it would have to name in a `#![feature]`. And each of
its `sys` modules picks an implementation per OS, with no arm for one it does not know. So ported
programs build on the pinned nightly with its `rust-src` library patched.

- **`tools/std/`** holds the patch. Under `patches/` is one `git diff` per change against the pinned
  nightly's `library/`, applied in order of name. Under `library/` are new files, copied whole over
  the library after the diffs. None yet.
- **`cargo xtask toolchain`** assembles `tools/build-cache/toolchain/` and links it with rustup as
  `nitrox`:
  - **The stock nightly's `bin`, `lib`, `libexec` and `etc` are hard-linked**, each file copied
    where a link is refused (another filesystem). Its `share`, 921 MB of documentation, is left out.
  - **`lib/rustlib/src` is copied** (82 MB) and then patched, as a patch written through a hard link
    would change the stock toolchain's file too.
  - **Every file a patch names must change.** `tools/build-cache` is inside this repository, where
    `git apply` takes a patch's paths from the repository's root, applies nothing and succeeds.
    `GIT_CEILING_DIRECTORIES` keeps it from finding the repository, and the files are the proof.
  - **A stamp of the channel and of every file in `tools/std/`**: a run with neither changed does
    nothing. An assembly is built beside the last and renamed into place, so one that fails leaves
    the last as it was.
- **Measured (2026-12-02):** `rustc` finds its sysroot from where its driver library was loaded,
  which through symbolic links is the stock toolchain and through hard links is ours. On one
  filesystem the links cost nothing, and the whole assembly takes under a second.
- **CI assembles it on every run**, uncached, as that costs less than restoring a cache.
- **The assembled toolchain is never edited**: its files are the stock toolchain's.

## What `std` still needs

With `nitrox` on the list, `std` stops at its `sys` modules: the locks (on A.2's waits), the
allocator, randomness, I/O errors, and thread-local keys (native TLS, in the target spec). That is
Part B.2's platform layer. Until it lands, `std` does not build for the target.
