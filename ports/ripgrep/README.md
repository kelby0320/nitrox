# ripgrep

`rg` is not a member of the `ports` workspace: it is built from ripgrep 16.0.0's package on
crates.io by `cargo xtask ports`, and by every image's build
(`tools/xtask/src/ports/ripgrep.rs`). Two files here say what it is built from:

- **`Cargo.lock`**, a copy of the lockfile the package publishes. The build is held to it, and it
  keys CI's cache.
- **`ignore.diff`**, the one change of ours, to the `ignore` crate's parallel walk, whose two arms
  for a system neither Unix nor Windows were stubs that failed. It is applied to a copy of
  `ignore` 0.4.35, which the build uses in place of the registry's.

How, and why: [`toolchain.md`](../../docs/architecture/toolchain.md) § ripgrep.
