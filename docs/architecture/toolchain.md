# The userspace toolchain

**Status:** Built. Userspace builds on the pinned nightly. Programs that use `std` build on our own
toolchain, `nitrox`, which `cargo xtask toolchain` has assembled since 2026-12-02 (Phase 7 Part
B.1). Its `std` builds for `x86_64-unknown-nitrox`, and a program links with it, since 2026-12-03
(Part B.2); no program using it starts yet, which is Part B.3's.

## What builds what

- **The kernel and the tools**: the exact stable in the root `rust-toolchain.toml`.
- **Userspace**: the exact nightly in `userspace/rust-toolchain.toml`, solely to rebuild `core` and
  `alloc` with `-Z build-std` for `x86_64-unknown-nitrox`, a custom hard-float target (decision
  log, 2026-07-21). No crate uses a nightly feature: `cargo xtask check-nightly` holds that.
- **A ported program**, one that uses `std`: ours, `cargo +nitrox` by hand and by its path from
  `xtask`. Ports live in `ports/`, built by `cargo xtask ports`. **A hand build takes the toolchain
  as it was last assembled**, its copies of `libkern` and the rest the checkout's as they were
  then: `cargo xtask toolchain` brings it up to date, and `ports` runs that first.
  `abi-sync-check` holds `userspace/libkern` to the kernel, not the copy.
- **One target spec for all of them**, `userspace/x86_64-unknown-nitrox.json`, carrying the link
  and its script ([`userspace-build.md`](../conventions/userspace-build.md)), so a port needs no
  build configuration of ours.

## `nitrox`

`std` builds unrestricted only for an operating system on its `build.rs`'s list. For any other it
is `restricted_std`, which every crate using it would have to name in a `#![feature]`. And each of
its `sys` modules picks an implementation per OS, with no arm for one it does not know. So ported
programs build on the pinned nightly with its `rust-src` library patched.

- **`tools/std/`** holds the patch. Under `patches/` is one `git diff` per change against the pinned
  nightly's `library/`, applied in order of name. Under `library/` are new files, copied whole over
  the library after the diffs: the platform layer (below).
- **`std` depends on five of our crates**, `libkern`, `libheap`, `libos`, `librsproto` and `libfs`,
  each built with its `rustc-dep-of-std` feature. The assembly copies them from `userspace/` into
  the library's `nitrox/`, where the patched manifest names them, and `std`'s build resolves them
  with no change to its lockfile (`userspace/CLAUDE.md`, *What `std` stands on*).
- **`cargo xtask toolchain`** assembles `tools/build-cache/toolchain/`, checks it, and links it
  with rustup as `nitrox`:
  - **The stock nightly's `bin`, `lib`, `libexec` and `etc` are hard-linked**, each file copied
    where a link is refused (another filesystem). Its `share`, 921 MB of documentation, is left out.
  - **`lib/rustlib/src` is copied** (82 MB) and then patched, as `tools/std/library/`'s files are
    written over it in place, which through a hard link would rewrite the stock toolchain's file
    too. (`git apply` replaces a file rather than writing it.)
  - **Every file a patch names must change.** `tools/build-cache` is inside this repository, where
    `git apply` takes a patch's paths from the repository's root, applies nothing and succeeds, as
    it does when `GIT_DIR` names a repository. Git runs without `GIT_DIR` and `GIT_WORK_TREE`, and
    with `GIT_CEILING_DIRECTORIES` so it finds none; the files are the proof. A patch with no
    `diff --git` header names no file, and is refused.
  - **A stamp of what it is made from**: the channel, the stock toolchain's installed components,
    `toolchain.rs` itself, every file in `tools/std/`, and the five crates'. A run with none changed
    does nothing
    more than check and link. An assembly is built beside the last and swapped in by renames, so
    `toolchain` is always one whole assembly, or for an instant none; what a killed run left is
    cleared first.
  - **Its `rustc` must report its own sysroot** before it is linked, asked without the inherited
    `LD_LIBRARY_PATH`: rustup sets that to the lib of the toolchain `cargo` runs under, and the
    stock nightly's has a driver library of the same name, which would be loaded instead of ours.
  - **`nitrox` is one name per machine, never taken from another checkout**: it is linked when
    unlinked, or when the assembly it names is gone, and otherwise left, with the command that
    takes it printed. A worktree that took it would leave it dangling when removed.
- **Measured (2026-12-02):** `rustc` finds its sysroot from where its driver library was loaded,
  which through symbolic links is the stock toolchain and through hard links is ours. On one
  filesystem the links cost nothing, and the whole assembly takes under a second.
- **A build `xtask` runs names this checkout's assembly by its path**, as `cargo +<path>`, never by
  the name. Through rustup, so `LD_LIBRARY_PATH` is the assembly's own.
- **CI assembles it on every run**, uncached, as that costs less than restoring a cache.
- **The assembled toolchain is never edited**: its files are the stock toolchain's.

## The platform layer

`std` picks each `sys` module's implementation by OS. The patch puts `nitrox` in these arms
(`tools/std/patches/`), and the new files are under `tools/std/library/std/src/sys/`:

| Module | `nitrox`'s | Through |
|---|---|---|
| `pal` | `pal/nitrox/`: `init`, `cleanup`, `abort_internal`, `unsupported` | no start yet: `TODO(std-start)` |
| `sync`: mutex, condvar, rwlock, once, thread parking | `std`'s futex arms | `pal/nitrox/futex.rs`: `libos::word::{wait, wake}` (A.2) |
| `alloc` | `alloc/nitrox.rs` | `libheap::Heap`, the engine every program's heap is |
| `io::error` | `io/error/nitrox.rs`: a code is a `KError`'s wire value | its kind is `libos::Error::kind()`'s |
| `thread_local` | native TLS (`has-thread-local` in the spec); the guard arm Hermit's and Xous's share, `enable() {}` | the thread's end will run the destructors |
| `random` | `std`'s `unsupported` arm | `fill_bytes` panics: `TODO(std-random)` |

Every other module takes `std`'s catch-all, `unsupported`: files, processes, stdio, arguments, the
environment and time answer `Unsupported`, or nothing, until Parts B.3 and D. A futex wait whose
deadline cannot be read times out; one the kernel refuses reads as a wake, so the lock looks at its
word again.

## Ports

`ports/` is a workspace of programs that use `std`, each a directory holding one program of its
name. **It carries no build configuration of ours**, as a crate from crates.io would not: `cargo
xtask ports` builds it with our toolchain by its path, `-Z build-std=std,panic_abort` and the target
spec, then reads each binary and requires it to link as a Nitrox program must: `ET_EXEC` for
x86_64 with no interpreter; segments the kernel's loader maps, each page-congruent with its offset,
within the user half and clear of its stack, sharing no page, claiming 16 MiB at most in an image a
spawn takes; its entry in an executable segment's file bytes; its ELF and program headers in the
first loaded segment (where `__ehdr_start` points); and a non-empty `PT_TLS` whose template lies in
a segment's file bytes, at its own offset. The loader's bounds are mirrored in `ports.rs`, and a
test holds them to the kernel's source. The ports are the workspace's `members`. CI runs it after
the toolchain step; from a clean target it takes about twenty seconds.

**Without an entry, lld keeps nothing**: a `std` program with no `_start` linked to an empty image,
`std` and its crates collected away, so `ports/hello` declares its own `_start` until the platform
layer starts programs (`TODO(std-start)`). It counts a thread-local and prints a line, and is linked,
not run.
