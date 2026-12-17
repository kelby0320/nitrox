# userspace/CLAUDE.md

Userspace workspace constraints. Loaded when Claude Code reads files under `userspace/`.

## Build environment

- **Target: `x86_64-unknown-nitrox`** — the custom spec at
  `userspace/x86_64-unknown-nitrox.json`, landed 2026-07-21. Freestanding ELF like the
  old `x86_64-unknown-none`, but with a **hard-float ABI** (SSE2 baseline, `target_os =
  "nitrox"`). **The spec carries the link**: static and non-PIE, as the kernel's ELF loader
  requires (it rejects `ET_DYN` and dynamic interpreters), with its script inline; each bin
  crate's `.cargo/config.toml` only names the target, and no crate passes a `-T` of its own
  ([`userspace-build.md`](../docs/conventions/userspace-build.md)). Build through `cargo xtask`,
  which passes the `-Z build-std` the custom spec needs; a bare `cargo build` here will fail
  without it.
- **AVX2 is opt-in per function**, not a baseline. The target compiles to SSE2 so the
  binaries run on any x86_64; reach wider vectors with `#[target_feature(enable =
  "avx2")]` guarded by a runtime CPUID check, the way ecosystem crates do. (The kernel
  saves AVX state whenever the CPU has it, independent of what userspace was built for.)
- **`#![no_std]` + `alloc`** is the typical configuration. Userspace runs without the Rust standard library; `alloc` is available via the kernel-provided allocator interface in `libkern`.
- **No nightly language or library features.** The toolchain here *is* a pinned nightly
  (`rust-toolchain.toml`), but solely so `-Z build-std` can rebuild `core`/`alloc` for
  the custom target. `#![feature(...)]` is forbidden and CI fails on it
  (`cargo xtask check-nightly`). If you want a nightly feature, the answer is no —
  see the decision log, 2026-07-21.
- **`std` builds, for the programs in `ports/`**, on our toolchain, `nitrox`, from `tools/std/`
  ([`toolchain.md`](../docs/architecture/toolchain.md)). Every crate here stays `no_std`-with-alloc.

## External dependencies

**Userspace may take external crates. The kernel may not.** Root `CLAUDE.md`'s forbidden list
says "external crates *in the kernel*", and userspace having none until 2026-08-11 was a state
rather than a rule — one that read like a prohibition because nothing said otherwise. This
section says otherwise.

Every dependency must clear all of:

- **Pure Rust.** No C, no build script that compiles native code, no `bindgen`. There is no
  libc here and no linker beyond `rust-lld`.
- **`no_std`, with `alloc` at most.** Anything reaching for `std` will not build here. A ported
  program, under `ports/`, is the exception: it uses `std`, built on our toolchain.
- **It builds for `x86_64-unknown-nitrox`** under `-Z build-std` — *verified by building it*,
  not by reading the crate's `no_std` badge. The first two candidates both needed a
  non-obvious feature flag to work (`ab_glyph` wants `libm`; `fontdue` wants `hashbrown`) and
  both failed with misleading errors without it.
- **Permissive licence** — MIT, Apache-2.0, BSD, Zlib, Unicode-3.0 or similar. **Its text ships
  with the distribution**: `cargo xtask licences` copies the crate's `LICENSE*`, `COPYING*` and
  `NOTICE*` files into `assets/licenses/<crate>/`, which the image stages at `/system/licenses`;
  `cargo xtask test` fails while `Cargo.lock` names a crate with none there. Apache-2.0 §4(d) adds
  a `NOTICE` to that, and §4(b) bites only if we vendor and patch.
- **MPL-2.0 for Blitz's engine alone, by name**: Stylo's crates, `cssparser`, `selectors` and
  their kin, `licences::MPL_CRATES` in xtask (decision log, 2026-12-16). Copyleft file by file, so
  each one's directory holds a `SOURCE` note naming its version and where its source is, and the
  image build fails an MPL text in any other crate's. Another MPL crate is a new decision.
- **Pinned, not floating**, for the same reason the toolchain is: an unpinned version makes
  every build a fresh roll of the dice.
- **A crate we must patch is vendored**, in `third_party/<crate>/`, exactly as crates.io published
  it, with each change a commit of its own on top, listed in `third_party/<crate>/PATCHES.md` with
  the test that holds it; `[patch.crates-io]` in `userspace/Cargo.toml` points at it (decision log, 2026-12-09),
  or in `ports/Cargo.toml` for a port's. smoltcp is the first; `getrandom` and `ureq`, the ports', follow.
- **The whole transitive tree clears the same bar.** Count it before agreeing to it — one
  crate can bring six.

**Prefer a first-party crate when the thing is small or when the seam matters.** The argument
that carried `ab_glyph` over `fontdue` was not licence or benchmark, it was that its
per-pixel `draw` callback is the right shape for a damage-driven blitter, where the
alternative imposes a glyph cache we would have had to work around. A dependency you have to
work around is worse than code you own.

## Crate layering

The userspace runtime is layered. Don't reach below your layer:

```
Application                              ← user code
  ↓
libviews   libnet                        ← the view broker's client; netstack's (sockets, names)
  ↓
libprompt  libfs                         ← asking at a terminal; whole-file + path helpers
  ↓
libstream  librsproto                    ← typed I/O, RS protocol
  ↓
libos                                    ← typed Handle<T, M>, async executor, block_on
  ↓
libkern    libheap                       ← raw syscall wrappers; the #[global_allocator]
  ↓
syscall instruction
```

`libfs` is above `librsproto` because it *uses* it — `session::Dir` is the directory half —
while owning no wire format itself: a file resolves to a page-cache object the process maps, so
its operations are namespace and memory syscalls. It was `coreutils::fs` until M10 Part A and
moved down when a second consumer arrived, which is the rule to apply generally: **a helper with
one consumer belongs to that consumer; a helper with two belongs below both.** An application
reaching into another application's crate to borrow one is the shape that rule exists to catch.

`libviews` is the same rule applied again (administration Part F.3): the request that asks the view
broker to run a program in a view was `with`'s until the desktop's Restart and Shut down had to make
it too. `with`, `account` and `desktop-shell` use it. It owns no wire format — the codec is
`librsproto::views` — and it asks no person anything.

`libnet` is netstack's client: a socket a channel, looked up by path, and a name's table. It is
built on `libkern`, `libos`, `librsproto` and `libstream` alone, and takes no external crate, to join the
crates `std` depends on for `std::net`. It owns no wire format — the codec is `librsproto::net`.
`connect`, `lookup`, `ping` and `boot-probe` use it.

`libprompt` is the rule a third time (administration Part G.2): asking a person on the terminal
their program was handed — a line, a password, a new password twice — was `coreutils::prompt`
until `nxinstall`, which is not a coreutil and never talks to the broker, needed it for the first
account. The channel plumbing a password crosses, scrubbed after every send, moved with it from
`libviews`, which speaks through it. It sits beside `libfs` rather than above it since pre-Phase-7
Part E.2, when its lookup moved onto libos.
**Which question to ask, and when, stays with each caller**; how a question is put to a terminal is
`libprompt`'s.

**`nxinstall` takes the `view-broker` crate, and that is deliberate** (administration Part G.2): an
application depending on another's crate is the shape the rule above catches, but what it takes is
`view_broker::policy::seed`, the policy a machine starts with — the broker's own file, not a helper.
The seed lives beside `Policy::parse` because the two have to agree, and one host test there holds
what the build and the installer write to what the broker reads. Should a third writer appear, the
format moves below all of them, as the user database's did into `libusers`.

A crate can depend on anything below it but not above. `libstream` can use `libos`; `libos` cannot use `libstream`. Cyclic dependencies are not allowed and are caught by Cargo. `libheap` (the freeing heap that backs `alloc`) is a foundation alongside `libkern`: it depends only on `libkern` + `core`, and the top-level binary registers it as the `#[global_allocator]`.

There is **no `librt` crate** — the Go-style fiber scheduler and a standalone sync-wrapper crate were cut (see the 2026-07-13 decision log). In-process concurrency is `async` tasks on the libos executor; blocking convenience for sequential callers is a small `block_on` in libos.

`libcrypto` (hand-rolled SHA-256 / HMAC / PBKDF2) is an off-to-the-side foundation like `libheap`: `core`-only, no `alloc`, depends on nothing (not even `libkern` — it touches no syscalls), so it slots in beside `libkern` at the bottom. Consumers link it directly (auth-service; later the audit subsystem). See `userspace/libcrypto/CLAUDE.md`.

`libinittoml` (the `init.toml` schema and the minimal TOML reader under it) is another: `alloc` only, depending on nothing. `init` and the storage service both read `init.toml`, so the parser moved out of `init` into a crate below both when the second arrived (administration Part C.5), which is the rule above applied.

`libusers` (the user database's format, its rules and its edits) is a third: `core` only, over `libcrypto`. `auth-service`, which must stay free of `alloc`, writes the file with it; so do `xtask`'s seeder and, since Part D.4, `account`'s offline mode (administration Part D.1). The view broker checks a name and a password with its rules before either reaches `auth-service`, a path or a log line (Part D.3).

`libline` (the line discipline: what a byte does to a line being typed, and what to write so the screen keeps up) is a fourth: `alloc` only, depending on nothing. `tty-server` drives it in canonical mode, `nxsh` reads raw and drives it to edit its own prompt, and the coreutils pager decodes the keys it reads with `Keys`. It was `tty-server`'s library half until the shell called more of it than the server did (pre-Phase-7 Part C.2), which is the rule above applied again. `eshell` keeps its own copy: it has no `alloc`.

**`libos` is to be every userspace crate's syscall layer** (the decision log, 2026-10-27), and this is the rule the transition works toward: code reaches the kernel through libos, or through a library built on it, and a raw `libkern` syscall outside `libkern` and `libos` is an exception the maintainer agrees to. Three are agreed: `eshell`, the recovery shell, and `libheap`, the allocator under everything, both on `libkern` by choice; and the test harness's refusals, a call that passes what a safe wrapper cannot express, as there the call is the test. The libraries make none since pre-Phase-7 Part E.2, the system's servers and supervisors none since E.3, nor the desktop and the programs since E.4, nor the test harness since E.5 but for its refusals, which live in modules named `refused` (35 of the other 47 link libos directly): **`cargo xtask check-syscalls` holds each crate or module to its count** in `tools/xtask/raw-syscalls.toml`, failing a rise, so new code reaches the kernel through libos. libos keeps what makes it safe for supervisors and PID 1: `no_std` with an alloc-free core, `libkern` its only dependency, and nothing to start up. **The holes in libos that the decision log listed, the condition for any crate moving onto it, are fixed** (pre-Phase-7 Part I, group R): `block_on` no longer spins on a wait that keeps failing, an `Op` reads no waker but `block_on`'s, and a dropped I/O waits out its device before the buffer it borrowed is the caller's again.

## What `std` stands on

**`libkern`, `libheap`, `libos`, `librsproto`, `libfs`, `libstream` and `libnet` are dependencies of
`std`** on Nitrox: `cargo xtask toolchain` copies the seven into our toolchain's library, where `std`'s patched manifest
names them, each with its `rustc-dep-of-std` feature. That feature takes `core` and `alloc` as
`std`'s workspace provides them, under the names `rustc-std-workspace-core` and `-alloc`; here, where
nothing builds `std`, `std-workspace/` stands in for both through the workspace's `[patch.crates-io]`.
So, of the seven:

- **None takes an external crate**: `std` builds offline, from the crates its source vendors.
- **None depends on a crate outside the seven**: only the seven are copied. Another is added to
  `CRATES` in `tools/xtask/src/toolchain.rs` and to the patch's manifest together.
- **`cargo xtask ports` is the proof** that they still build as `std`'s: it builds `std`, and a
  program with it, on every run of CI.
- **A change to one reaches `std` when the toolchain is next assembled**, by `cargo xtask
  toolchain` or `ports`, which runs it. A hand `cargo +nitrox` builds with the last assembly's copy,
  which `abi-sync-check` does not read.

**A port may also take our crates by path, beside `std`'s copies**, as `std-window` takes
`libui`: [`toolchain.md`](../docs/architecture/toolchain.md) § *A port beside
our crates*. So, for every crate a port may take:
- **No state in a static** but `libos`'s count for `block_on`: a port holds two copies, and state in
  one is not in the other. A host test in xtask reads every `static` in each crate of ours the
  ports' lockfile names, against a list of those that may stay.
- **A port names `libkern`'s `beside-std`, and no crate here does**, which a host test holds.
- **A port reaches the namespace through `std::os::nitrox::namespace::root()`**, borrowed as a
  `libos` `Ref`.

## Async-first

Every potentially-blocking syscall returns a `PendingOperation` handle. The thread blocks via `sys_wait` on a list of waitable handles, never inside another syscall.

In practice:

- `libos::read()` is `async fn`, internally `sys_io_submit` → executor `await` on `sys_wait`
- `libos::block_on(fut)` drives one future to completion for sequential callers: same internal mechanism, but the thread blocks on `sys_wait` for a single handle
- Code at the syscall-wrapper level in `libkern` exposes the raw `sys_io_submit` + `sys_wait` directly

Don't write code that calls a syscall and "expects to block." That's the Unix model and it's not how this system works. If your code looks like `let result = some_syscall(); /* assumes blocking */`, you've misunderstood the model.

## Capability discipline

The kernel enforces capabilities. Userspace code should be capability-correct in addition:

- Don't pass handles around with more rights than necessary. Use `sys_handle_restrict` / `Handle::without_*` to attenuate before transferring.
- A handle granted to a child process should have the minimum rights the child needs.
- Resource servers don't hold `BIND_NAMESPACE`. Coordination supervisors (init, service-mgr,
  session-mgr) do. **Three processes do both**, and the reconciliation is the same for each:
  they hold the capability to *construct namespaces*, which is their job, rather than to register
  themselves — and none registers itself.
  - **`desktop-shell`** builds application namespaces continuously, and serves `/dev/desktop` by
    binding its endpoint into the namespaces it builds, never into one a supervisor owns. See
    [`graphical-session.md`](../docs/architecture/graphical-session.md) §3.
  - **`view-broker`** (administration Part A) binds a profile's grants into the views it builds —
    each a copy it made itself of the namespace its caller sent — and is registered at
    `/svc/views` by `service-mgr`, like any server. See
    [`rsproto-views-ops.md`](../docs/spec/rsproto-views-ops.md).
  - **`storage-service`** (administration Part C.5b) builds a namespace for each filesystem it
    mounts, binding that filesystem's server at its `/`, and hands the namespace on in a
    `SUBNAMESPACE` reply. It binds into nothing it did not create, and is registered at
    `/svc/storage` by `service-mgr`. See [`storage.md`](../docs/architecture/storage.md).

  Read §3 before copying the pattern: the trusted set widens when a process does both, and that
  cost is named there.

## Per-crate notes

Each crate has its own `CLAUDE.md` for crate-specific guidance:

- `userspace/libkern/CLAUDE.md` — the syscall layer, no_alloc
- `userspace/libheap/CLAUDE.md` — the freeing heap / `#[global_allocator]`
- `userspace/libcrypto/CLAUDE.md` — hand-rolled SHA-256 / HMAC / PBKDF2, no_alloc
- `userspace/init/CLAUDE.md` — PID 1, critical-path constraints
- `userspace/eshell/CLAUDE.md` — emergency shell constraints (similar to init)
- `userspace/libfsserver/CLAUDE.md` — the filesystem-server protocol, shared by both servers
- `userspace/fs-server-ext4/CLAUDE.md` — filesystem driver
- `userspace/fs-server-fat/CLAUDE.md` — FAT's filesystem server, the second on `libfsserver`
- `userspace/service-mgr/CLAUDE.md` — service supervisor
- `userspace/auth-service/CLAUDE.md` — credential oracle (auth + session-mgr)
- `userspace/session-mgr/CLAUDE.md` — session supervisor (login, per-user namespaces)
- `userspace/nxsh/CLAUDE.md` — the Nitrox shell; the login leaf since 2026-07-31

`libfs` has no `CLAUDE.md`: it is one module of plain functions with its rules in its own crate
doc, and a rules file that repeated them would be the thing that outlives the rule.

Read the crate-specific `CLAUDE.md` before significant work in any of these.

## Resource server protocol

Userspace resource servers (`fs-server-*`, `netstack`, profile servers) communicate via IPC using the librsproto wire format. Specifics in `docs/spec/rsproto-wire-format.md`.

The startup protocol for any resource server:

1. Supervisor spawns the RS with control IPC channel
2. RS initializes — and checks it can serve what it was given
3. RS sends `Meta::Ready` on the control channel including its endpoint handle — or, if it
   cannot serve, a refusal with its reason and no handle (`rsproto-wire-format.md` § Meta::Ready)
4. Supervisor calls `sys_ns_bind(target_namespace, path, endpoint, rights)`

Don't have an RS try to register itself. Don't grant `BIND_NAMESPACE` to an RS. See `docs/rationale/why-supervisor-registration.md`.

**A server's replies are `librsproto::server`'s** (its `io` feature): an error sized to its reason,
a handle or a memory object whose failed send is answered with an error, a continuation, a
directory page, and a server's `Meta::Ready` (`server::ready`). A forwarded resolve waits with no
deadline, so a reply that fails and goes unanswered hangs its caller for good. The system's
servers answer through it since pre-Phase-7 Part E.3; the filesystem servers answer through
`libfsserver`, and the compositor moves with E.4.

## Configuration files

User-facing configuration is TOML. Service declarations follow `docs/spec/service-toml-schema.md`. Parsing should be tolerant of unknown fields (forward compatibility) but strict about types and required fields.

Don't introduce YAML, JSON5, or custom parsers. The TOML crate (project-internal, in `libkern` or a userspace utility crate — TBD) handles all configuration parsing.

## Testing

- Unit tests in `#[cfg(test)]` modules where possible.
- Integration tests for services run in QEMU.
- **A path through libos runs on the host against its model of the kernel**: take `libos` among a
  crate's dev-dependencies with `features = ["mock"]`, and drive it with `libos::mock`'s controls.
  A raw `libkern` syscall has no mock: keep that logic free of syscalls, and test the path in a
  QEMU gate.
- `cargo xtask miri` runs the services' unit tests under Miri, nightly in CI, where every syscall is
  refused `Unsupported` and an `exit` fails its test. A test it cannot run or finish says why beside itself, with
  `#[cfg_attr(miri, ignore = "...")]`, and a new crate's target goes on its list or says why not.

## Forbidden patterns

- `Box::leak` to obtain `'static` references
- Mutex over a `RefCell` (use proper synchronization or rethink)
- Calling syscalls "expecting to block"
- Hardcoding paths that should come from the namespace
- Embedded passwords, secrets, or tokens (even in tests — use fixtures or env vars)
- Network code outside `netstack`: the stack is its, and a program reaches it through its socket
  protocol, by `libnet`, never by driving a NIC
