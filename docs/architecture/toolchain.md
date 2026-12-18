# The userspace toolchain

**Status:** Built. Userspace builds on the pinned nightly. Programs that use `std` build on our own
toolchain, `nitrox`, which `cargo xtask toolchain` has assembled since 2026-12-02 (Phase 7 Part
B.1). Its `std` builds for `x86_64-unknown-nitrox`, and a program links with it, since 2026-12-03
(Part B.2), and since 2026-12-03 (Part B.3) such a program starts, prints, ends, and crashes as a
crash, which boot-probe runs four of to see. Since 2026-12-03 (Part C) its threads run, and its locks
wait in the kernel, and `Instant` reads the monotonic clock. Since 2026-12-04 (Part D.1 to D.5) it
has files and directories, stdin, the working directory, the wall clock and random bytes, and since
2026-12-04 (Part D.6) it starts children and waits on them, as the shell starts stages. Since
2026-12-07 (Part F) it builds ripgrep 16.0.0, one dependency patched, which every image carries as
`/bin/rg`. Since 2026-12-12 (Phase 8 Part D.3) it has `std::net`, over `netstack`. Since
2026-12-16 (Phase 9 Part D) it builds Blitz, HTML and CSS rendered on the CPU, whose picture on the
guest `test-qemu` holds to the host's.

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
- **`std` depends on seven of our crates**, `libkern`, `libheap`, `libos`, `librsproto`, `libfs`,
  `libstream` and `libnet`, each built with its `rustc-dep-of-std` feature. The assembly copies them from `userspace/` into
  the library's `nitrox/`, where the patched manifest names them, and `std`'s build resolves them
  with no change to its lockfile (`userspace/CLAUDE.md`, *What `std` stands on*).
- **`cargo xtask toolchain`** assembles `tools/build-cache/toolchain/`, checks it, and links it
  with rustup as `nitrox`:
  - **The stock nightly's `bin`, `lib`, `libexec` and `etc` are hard-linked**, each file copied
    where a link is refused (another filesystem). Its `share`, 921 MB of documentation, is left out.
    **On macOS they are copied instead**, every one, and must be: see the measurement below.
  - **`lib/rustlib/src` is copied** (82 MB) and then patched, as `tools/std/library/`'s files are
    written over it in place, which through a hard link would rewrite the stock toolchain's file
    too. (`git apply` replaces a file rather than writing it.)
  - **Every file a patch names must change.** `tools/build-cache` is inside this repository, where
    `git apply` takes a patch's paths from the repository's root, applies nothing and succeeds, as
    it does when `GIT_DIR` names a repository. Git runs without `GIT_DIR` and `GIT_WORK_TREE`, and
    with `GIT_CEILING_DIRECTORIES` so it finds none; the files are the proof. A patch with no
    `diff --git` header names no file, and is refused.
  - **A stamp of what it is made from**: the channel, the stock toolchain's installed components,
    `toolchain.rs` itself, every file in `tools/std/`, and the seven crates'. A run with none changed
    does nothing more than check and link. An assembly is built beside the last and swapped in by renames, so
    `toolchain` is always one whole assembly, or for an instant none; what a killed run left is
    cleared first.
  - **Its `rustc` must report its own sysroot** before it is linked, asked without the inherited
    library path: rustup sets that to the lib of the toolchain `cargo` runs under, and the
    stock nightly's has a driver library of the same name, which would be loaded instead of ours.
    Every name a loader reads is cleared, `LD_LIBRARY_PATH` and the two `DYLD_` ones macOS uses.
  - **`nitrox` is one name per machine, never taken from another checkout**: it is linked when
    unlinked, or when the assembly it names is gone, and otherwise left, with the command that
    takes it printed. A worktree that took it would leave it dangling when removed.
- **Measured (2026-12-02):** `rustc` finds its sysroot from where its driver library was loaded,
  which through symbolic links is the stock toolchain and through hard links is ours. On one
  filesystem the links cost nothing, and the whole assembly takes under a second.
- **Measured again (2026-12-10), on macOS: through hard links it is ours or the stock one at
  random**, so there the files are copied. dyld resolves the driver library's `@executable_path`
  through the kernel's lookup of the executable's vnode, and a hard-linked inode answers with
  whichever of its names that lookup finds — the stock toolchain's as readily as ours, and which
  one it was changes between runs of the same binary. The symptom is a `nitrox` that builds `std`
  from the *stock* library, or the sysroot check refusing an assembly that is sound; a copy gives
  every file a path of its own. It costs what the links did, APFS cloning them: 520 MB in 6 s.
- **A build `xtask` runs names this checkout's assembly by its path**, as `cargo +<path>`, never by
  the name. Through rustup, so `LD_LIBRARY_PATH` is the assembly's own.
- **CI assembles it on every run**, uncached, as that costs less than restoring a cache.
- **The assembled toolchain is never edited**: its files are the stock toolchain's.

## The platform layer

`std` picks each `sys` module's implementation by OS. The patch puts `nitrox` in these arms
(`tools/std/patches/`), and the new files are under `tools/std/library/std/src/sys/`:

| Module | `nitrox`'s | Through |
|---|---|---|
| `pal` | `pal/nitrox/`: `_start` (`start.rs`, below), and `abort_internal` a crash | `libos::crash(CRASH_ABORTED)`: a panic's end too |
| `sync`: mutex, condvar, rwlock, once, thread parking | `std`'s futex arms | `pal/nitrox/futex.rs`: `libos::word::{wait, wake}` (A.2) |
| `thread` | `thread/nitrox.rs`: each thread a `libos::thread::Detachable`, its stack 2 MiB unless asked otherwise, and 64 KiB at least, taken as touched; its run ends with its thread-locals' destructors and `rt::thread_cleanup`, as Hermit's does | `sleep` to the clock's tick; `yield_now` the kernel's; `available_parallelism` from `/proc/cpus` in the program's namespace; names `std`'s alone |
| `fs` | `fs/nitrox.rs`: a path in the program's namespace, a relative one against `PWD` (`pal/nitrox/names.rs`). A file is read and written through `sys_io_submit`, 64 KiB at most a call by way of a thread's bounce buffer, a memory object kept for the thread's life; a write past its end grows it first. It is grown, cut and made exclusively by resolves of the path it was opened by, which it keeps; a cut's size is read back (`libfs::cut`), a failed write cut back to the length it had, and its own handle kept, so a file moved or replaced while open fails the write rather than follow its old name (`TODO(file-resize-by-handle)`). A memory object, as the kernel's synthetic files are, is read as copied when opened; a directory opens, and is not read | `libos::fs`, `libfs`'s listing and copy, `librsproto`'s directory sessions; times from the parent's listing, on asking |
| `paths` | `paths/nitrox.rs`: the working directory is `PWD`, which `set_current_dir` sets to a directory it has found; `:` joins a list, as `PATH` reads | `std::env`'s copy of the environment; `temp_dir` is `TMPDIR`'s or `/tmp`, `home_dir` `HOME`'s, `current_exe` `Unsupported` |
| `time` | `time/nitrox.rs`: `Instant`, and `SystemTime` | `libos::time::now`, the monotonic clock, and `libos::time::wall`; the epoch on a machine whose wall clock could not be read |
| `alloc` | `alloc/nitrox.rs` | `libheap::LazyHeap`, the engine every program's heap is, over lazy anonymous mappings: 1 MiB arenas and classes to 64 KiB |
| `io::error` | `io/error/nitrox.rs`: a code is a `KError`'s wire value | its kind is `libos::Error::kind()`'s |
| `thread_local` | native TLS (`has-thread-local` in the spec); the guard arm Hermit's and Xous's share, `enable() {}` | a spawned thread's run ends with them |
| `random` | `random/nitrox.rs` | `libos::entropy`, the `/dev/entropy` the namespace binds, waiting while the generator is unseeded; with none, `fill_bytes` panics and `HashMap`'s keys are addresses, as `unsupported`'s are |
| `os` | `os/nitrox/`, marked stable, so a crate asks with no `#![feature]`: `std::os::nitrox::random::fill`, the generator's bytes or why there are none (`NotFound` with no generator), which `getrandom`'s arm for Nitrox calls (`third_party/getrandom`), as `std::fs` cannot read the generator, a device node, and would take its empty answer while unseeded for an end of file; and `namespace::root`, the raw handle of the namespace the program resolves names in, for a port's own `libos` (§ *A port beside our crates*) | `random`'s `fill`; `start.rs`'s `ROOT` |
| `args`, `env` | `args/nitrox.rs`, `env/nitrox.rs` | the setup message's `argv` and environment, as strings (`libstream::setup::environment_strings`); `set_var` changes this copy |
| `stdio` | `stdio/nitrox.rs`: raw bytes; stdin a message at a time from the channel the stage is fed, else a line at a time from its terminal (`ReadLine`, its newline put back, `Ctrl-D` its end, and a read `Ctrl-C` cut short read again, the stop being the shell's to ask); stdout and stderr a message a write | the stage's channels, as `pipe::Stream`s; a panic's message on stderr; one request at a time on the terminal |
| `pipe` | `pipe/nitrox.rs`: a pipe is one end of an IPC channel, raw bytes a message a write, an empty message read past and the stream ended by its last message or its close; `io::pipe` a channel's two ends | `libstream`'s `IpcPort` |
| `process` | `process/nitrox.rs`: a child spawned by path, or by name through its `PATH`, or ours if it has none, with a copy of its parent's namespace (`TODO(std-narrower-namespace)`), and its arguments, environment, streams and, when it inherits a stdin its parent reads from the terminal, a sibling terminal if the terminal gives one, in a setup message checked before it starts (`ArgumentListTooLong` past one), as the shell starts a stage. Its working directory is `current_dir`'s, else its `PWD`, else ours. Its environment is `std`'s strings, a variable unchanged keeping the type it came with and one `std` cannot read passed on unless removed (`libstream::setup::environment_record`). `kill` asks it to stop, as no process is stopped from outside; a program asked to stop, faulting or aborting asks its children too. A stream the program could not keep a second handle to is refused to one | its handle's stat says its pid; the runtime thread keeps each `ChildExited` by pid for the `Child` that waits, without allocating, and each child's handle (`pal/nitrox/children.rs`); `process::id` is `/proc/self/status`'s, or `0` where the namespace binds none |
| `io::is_terminal` | `io/is_terminal/nitrox.rs` | the setup message, kept at the start, so the question never waits on a read: stdin when it reads the terminal, stdout when the shell shows it; stderr and a file never |
| `exit` | `libos::exit` | `std::process::exit`, and `main`'s return |
| `net` | `net/connection/nitrox.rs`: `TcpStream`, `TcpListener`, `UdpSocket` and `lookup_host` over `netstack`'s protocol, by `libnet`; the stack found at `/dev/net` where the namespace binds it, else `/svc/net`. Timeouts end a wait `TimedOut`, and nonblocking a wait of 5 ms for the stack's answer, `WouldBlock`; **a write or a datagram cut short is withdrawn**, so the error means nothing was sent, else its count is returned; a listener binds an address, port 0 the stack's pick; `shutdown(Read)` is the program's own; a connected UDP socket's peer is `std`'s, others' datagrams dropped. **A socket two threads share is handed over on a doorbell**: one thread waits on its channel, rung to let another ask without waiting, and the others on a condition variable it wakes when their reply is kept. IPv6, `ttl`, `linger`, `keepalive` and multicast are `Unsupported` ([`networking.md`](networking.md)) | `libnet::Socket` |

Every other module takes `std`'s catch-all, `unsupported`, `hostname` among them. A futex wait whose deadline cannot be read times
out; one the kernel refuses reads as a wake, so the lock looks at its word again.

### A program's start

The target's link script makes `_start` the entry, and `std` defines it (`pal/nitrox/start.rs`):

1. **A runtime thread**, first, so a fault in anything after it ends the program; one that cannot
   start, or cannot wait, ends it crashed. It is the notification queue's one reader
   (`libos::Notice`): asked to stop, it ends the process `Normal` `0`, as a native stage asked to
   stop does; told one of its threads faulted, which leaves that thread suspended, it ends the
   process `Crashed`, the exception's kind its code, each after asking the program's children to
   stop; told a child ended, it keeps the end by its pid for the `Child` that waits on it. It has
   no TLS block, and runs only what reads none: `libos`, and `pal/nitrox/children.rs`, which takes
   `std`'s raw lock, as a `Mutex` asks whether its thread is panicking. **It never allocates**, a
   start reserving its child's entry, so a thread faulting with the heap's lock held cannot keep
   it from the fault.
2. **The main thread's TLS block**, made by `libos::tls` from the program's `PT_TLS`, which the
   program headers loaded at `__ehdr_start` name: the template copied to end `size`, rounded up to
   its alignment, below the thread pointer, where the linker reaches it, the rest zero, and at the
   pointer a word holding itself, as x86-64 lays a block out. The block lives as long as the process.
3. **The setup message**, when `arg0` says one is pending: its arguments, environment, streams and
   terminal, and whether stdout is shown, kept for the arms above; the environment as it came,
   typed, and a second handle to each stream, for a child that inherits one. One that cannot be read ends the
   program crashed. Then the program's namespace, `rsi`'s at entry, which every path resolves in.
4. **`main`**, rustc's around the program's `fn main`, whose return is the exit.

Every program `std` links carries the `stdio: bytes` note ([`program-notes.md`](../spec/program-notes.md)),
read once from `_start` so it is linked. **The shell reads it at launch** (`libstream::notes`) and places
an adapter, `lines` or `text`, where such a program meets a native one, feeding it text and taking
its output as lines at its own ends of a pipeline ([`pipeline-stdio.md`](../spec/pipeline-stdio.md)
§ Two kinds of stream).

## Ports

`ports/` is a workspace of programs that use `std`, each a directory holding one program of its
name. **It carries no build flags of ours**, as a crate from crates.io would not. What its manifest
adds is a `[patch]` for each crate vendored with an arm for Nitrox, `getrandom`'s
(`third_party/getrandom/PATCHES.md`). `cargo xtask ports` builds it with our toolchain by its path, `-Z build-std=std,panic_abort` and the target
spec, then reads each binary and requires it to link as a Nitrox program must: `ET_EXEC` for
x86_64 with no interpreter; segments the kernel's loader maps, each page-congruent with its offset,
within the user half and clear of its stack, sharing no page, claiming 16 MiB at most in an image a
spawn takes; its entry in an executable segment's file bytes; its ELF and program headers in the
first loaded segment (where `__ehdr_start` points); and a non-empty `PT_TLS` whose template lies in
a segment's file bytes, at its own offset. The loader's bounds are mirrored in `ports.rs`, and a
test holds them to the kernel's source. The ports are the workspace's `members`. CI runs it after
the toolchain step; from a clean target it takes about three minutes, most of them Blitz's.

It also requires the `stdio: bytes` note of each. **Without an entry, lld keeps nothing**: a `std`
program with no `_start` linked to an empty image, `std` and its crates collected away.

**What the ports link from outside their workspace is held**: `cargo tree -e normal` for our target
to `ports::CRATES`, as `rg`'s is to its list, and the image's licence check takes that list. Their
lockfile names more, for other systems, which nothing builds.

### A port beside our crates

**A port may take our crates from `userspace/` by path**, as `std-window` takes `libui`, so a `std`
program opens a window as a native one does. Its program then holds two copies of `libkern` and
`libos`: `std`'s, built with `rustc-dep-of-std`, and its own. Cargo builds the two apart: `std`'s
from the toolchain's library by `-Z build-std`, in a resolve of its own that a port's features never
reach, and the port's by path.
- **`libkern`'s `beside-std` feature leaves out its `mem*`**, which `std`'s copy provides: with both,
  the link fails on four symbols defined twice. It removes rather than adds, as features unify:
  `libui` and `libsurface` take `libkern` with its defaults. **Every port that reaches `libkern`
  names it**, as `cargo xtask ports` builds the workspace whole and one port's would cover another's
  omission, **and no native crate does**: a program without `libkern`'s `mem*` links
  `compiler_builtins`' weak ones, which this target misplaces, and fails at its first copy. A host
  test in xtask holds both: no native crate's manifest names the feature, and each port its
  lockfile shows reaching `libkern` names it on that dependency. CI lints `libkern` without the
  feature too.
- **The namespace is `std::os::nitrox::namespace::root()`**, held by `std` for the program's life,
  its right `LOOKUP`. A port borrows it: `unsafe { Ref::<Namespace, NsReadOnly>::from_raw(RawHandle(raw),
  Rights::LOOKUP) }`, never a `Handle`, which would close it. A handle passes between the two copies
  only as a raw value, as their types are distinct.
- **The copies keep no state apart**: `libos`'s count of polls for `block_on` is each copy's own and
  read only by it, and the crates of ours a port takes hold no other state in a static: a host test
  reads every `static` in each one the ports' lockfile names, against a list of those that may stay.
  The runtime thread and the heap stay `std`'s; the port's crates reach `LazyHeap` through `alloc`.
- **The licence check leaves our own crates out**, by their path under `userspace/`, and keeps
  `third_party/`'s, whose licences ship. `ports/Cargo.lock` holds the crates they bring at
  `userspace/Cargo.lock`'s versions.

**The test ports**, `std-hello`, `std-panic`, `std-overflow`, `std-stop`, `std-threads`, `std-files`,
`std-stdin`, `std-env`, `std-clock`, `std-random`, `std-child`, `std-process`, `std-net`, `std-big`, `std-window` and `blitz-render`, are staged into the test image's `test` package (`TEST_PORTS` in `build.rs`), and a test image's build runs `cargo xtask
ports` first. boot-probe runs each as a stage (`std_programs.rs`): `std-hello` prints its arguments,
its environment and a thread-local starting at 100, then returns 72 from `main`; `std-panic` says
why on stderr and ends `Crashed` with `CRASH_ABORTED`; `std-overflow` runs into its stack's guard and
ends `Crashed` on the segment fault, which is how the kernel reports every page fault; and
`std-stop`, parked for ever, ends `Normal` `0` once asked to stop. `std-threads` runs threads
contending a `Mutex`, a `Condvar` ping-pong, `RwLock` readers and a writer, a `Once`, a timed wait
and a sleep held to their length by `Instant`, named threads, eight at once on 192 MiB stacks in a
256 MiB machine, one asked for no stack, a thread-local per thread whose
`Drop` is counted at its thread's end, and threads detached while they run and after; boot-probe
holds its output, its `0`, and the kernel's count of blocked word waits and of the waiters wakes
ended during its run to a floor of 1000 each, which a lock that spun in place of waiting misses.

The I/O ports run from `std_io.rs`, each matched line by line and required to end `0`. `std-files`
makes, writes, reads, seeks, appends to, cuts and grows a file under `/system`, writes 300,000
bytes and 100,000 more from past its end, is refused `create_new` on a taken name, renames,
copies, lists, states and removes. `std-stdin` reads a stream fed in four messages, one empty,
ended by its last message and then by its close; then a terminal boot-probe plays, one read cut
short by `Ctrl-C`, until `Ctrl-D`, a thread asking meanwhile whether stdin is a terminal; and says
which of its streams is a terminal. `std-env` prints its arguments and environment and
moves through the working directory. `std-clock` sleeps 30 ms on an `Instant` and prints the wall
clock, held within 5 s of boot-probe's. `std-random` runs twice, and must hash one string
differently each time; it fills two buffers through `getrandom`, which must differ from each other
and from the other run's, neither all zeros. Run in a namespace with no generator, `getrandom` must
refuse it, `NotFound`, read back as `std` reads the code. `std-big` loads a 6 MiB table in its
text and 32 MiB of `.bss`, grows a 40 MiB vector in place and frees it, and makes a 64 MiB zeroed
one; boot-probe holds what `/proc/self/status` says it held to the memory each should cost.

`std-process` starts `std-child` by name through `PATH` and by path, reads its output, feeds its
stdin and reads its stdout and stderr, passes it an environment and a directory, lets it inherit
its stdout, waits on two at once from two threads, the one that ends first waited on second, and
starts one that crashes, one asked to stop, one that prints its pid and one writing into a pipe of
its own. It starts one with its environment cleared, one with `PWD`
removed, and one whose setup would not fit. Run again, it gives a child a terminal of its own and
then runs one the terminal refuses; is asked to stop while waiting on a child that holds its stdout,
which must close; holds its allocator while a child ends and then faults, and must end crashed; and
is handed a stderr it cannot duplicate, which a child must be refused. The terminal `std-stdin`
reads sends each answer after the last one's again, which a read must not take.

`std-net` looks `gate.nitrox.test` up through the server the test image's `network.toml` names,
and a name it has not; connects to the host's echo server, a line there and back, a read timed out
and one that would block, and its end after ours; is refused a port nothing listens on; listens on
`127.0.0.1:0` and is connected to from a thread, a line each way; **reads on one thread with no
timeout while another writes what the peer waits for before it answers**, which a socket held by
one lock would wait on for good; reads through a clone; sends, peeks and receives UDP over
loopback, a connected socket's stray dropped; and is refused IPv6.

`std-window` opens a `libui` window through `namespace::root`: a swatch, a button and a close button,
whose screen centres it prints. A click on the button turns the swatch green and a key blue, each
said once its frame is committed, and the close button ends it. `check-terminal` runs it from a
shell, and it carries the test package's launcher entry, "Port Window".

`blitz-render` paints a page with Blitz, below, and boot-probe runs it on its own page
(`page.rs`).

### ripgrep

**`rg` is ripgrep 16.0.0 built from its published package**, the phase's proof
(`tools/xtask/src/ports/ripgrep.rs`), **with one change of ours**, `ports/ripgrep/ignore.diff`.
`cargo xtask ports` builds it after the workspace, and an image built without the test ports builds
it and `fetch` alone, with our toolchain by its path, `-Z build-std=std,panic_abort` and the target spec.

- **The change is to `ignore` 0.4.35**, which ripgrep walks directories with: on a system neither
  Unix nor Windows its parallel walk's two constructors of an entry were stubs that failed, so
  every directory searched on more than one thread failed `unsupported platform`. Its sequential
  walk, through `walkdir`, whose arm there is real, was whole. The diff gives the two the bodies
  `walkdir`'s have. It is ours and kept here, not sent upstream (the maintainer's call).
- **How it is built from the package**: a dry `cargo install --locked` fetches the package and
  what it builds from for our target, checked against the registry's index, and builds nothing.
  The package is copied to `tools/build-cache/ripgrep/src/`, `ignore` beside it with the diff
  applied, and the copy's lockfile is the published one with `ignore`'s source and checksum gone,
  as cargo writes a `[patch]` that names a path. Then `cargo build --locked` with that `[patch]`.
  The copy is made once a version and diff, and the tools workspace excludes `build-cache`, or
  cargo would take the copy for its member. `-Z build-std` resolves `std`'s workspace with the same
  `[patch]`, so cargo warns that it was not used: there, it was not.
- **Git finds no repository above the copy**: ripgrep's build script asks it for a commit to put
  in `--version`, and in this checkout would take its commit for ripgrep's.
- **The profile is `release-lto`**, which its manifest defines: no debug information, symbols
  stripped, one codegen unit. `release`, cargo's default, keeps line tables: 28 MB, where a spawn
  takes an image of at most 16 MiB (`MAX_IMAGE_BYTES`), 4 MiB less a page when it was chosen.
  `release-lto`'s is 3.4 MiB.
- **What it is built from is held**: the published lockfile to `ports/ripgrep/Cargo.lock`, a copy,
  which also keys CI's cache; the copy's to that, unpinned at `ignore` alone; and `cargo tree -e
  normal` for our target to `ripgrep::CRATES`, the 37 crates `rg` links, whose licences are in
  `assets/licenses`. Its lockfile names 59, the rest optional or for other systems. Its link is
  checked as a port's is.
- **A current build costs well under a second; from nothing, about 70 seconds.**
- **The image stages it as the store package `ripgrep-16.0.0`**, which the system profile names
  beside `coreutils`, so `/bin/rg` is in every session. `rg(1)` says what it cannot do yet here.

### fetch

**`fetch` is a port of our own** (`ports/fetch`, [`fetch(1)`](../manual/1/fetch.md)), a member of the
workspace: a `GET` over HTTPS or HTTP through `ureq` 3.6.0, rustls 0.23.49 with `rustls-graviola`
0.4.6's crypto, and Mozilla's roots as `webpki-root-certs`' certificates, beside the authorities in
`/system/tls` ([`tls-authorities.md`](../spec/tls-authorities.md)).
- **Two crates it stands on are vendored**, as smoltcp is, a `[patch]` of the workspace's naming each:
  `getrandom` 0.4.4, with an arm for Nitrox over `std::os::nitrox::random::fill`, which graviola
  draws its bytes through; and `ureq` 3.6.0, where a body the connection's close ends is not ended
  by a reset, an abort or a TLS close with no `close_notify`, each of which may cut it short
  (`third_party/<crate>/PATCHES.md`).
- **Its profile is the workspace's `release-small`**: opt-level `"s"`, LTO, one codegen unit,
  stripped, 2.2 MB. At `release` it was 3.9 MB of the 4 MiB a spawn then took; graviola's work is in
  its assembly, which the level does not touch. `cargo xtask ports` builds the other members at
  `release` and it here (`ports::SMALL`).
- **It asks for graviola's CPU features first** (`libhttps::cpu`, which `nxweb` asks too), AES,
  PCLMULQDQ, BMI1, BMI2, ADX, AVX and AVX2, and names those missing, rather than meet graviola's
  panic or an invalid opcode: graviola asserts six, and its P-256 code runs BMI2's `mulx` without
  asking.
- **What it links is in `ports::CRATES`**, 22 crates with `getrandom`'s `cfg-if`, held by `cargo tree`.
- **Its command line is a table**, `args::FLAGS`, that parses it and prints `--help`, which fetch(1)
  is held to name: `-o FILE`, `-O`, `-q`, `--timeout SECONDS`, `--help` and `--version`, as every
  program here takes. A URL with no scheme is HTTPS's. **It gives up on a step making no progress**
  for the timeout, ureq's `timeout_per_read`, `_per_write`, `_connect` and `_resolve`; nothing
  limits the whole fetch.
- **Host-tested**, `cargo test -p fetch` in `cargo xtask test`, against servers of its own, plain and
  TLS: every framing of a body cut short, the redirect limit, a refusal's status, an unknown
  issuer, a stall and a slow body and `-o`; and the binary itself (`tests/command_line.rs`):
  `--help` and its exits, `-O`, and what it says. The client's own tests are `libhttps`'s
  (`cargo test -p libhttps`): redirects by status, the trust list's refusals, the CPU check, the
  words for a failure and the cookie jar.
- **The image stages it as the store package `fetch-0.1.0`**, beside `ripgrep`, so `/bin/fetch` is
  in every session.
- **`test-qemu` fetches with it** from three `openssl s_server`s on the host, xtask's
  (`tls_peers.rs`): TLS 1.3, TLS 1.2, and a leaf from an authority no image trusts, for
  `https.nitrox.test`, which the gate's DNS server answers. The test package carries the gate's
  authority as `tls/nitrox-test.pem`. boot-probe runs it in a copy of the root with `/system/tls`
  bound, as a session binds it, and in a namespace `libsession` builds, from the profile server's
  endpoint and `netstack`'s route its declaration's `profile` and `routes` hand it. A fourth port
  on the host takes a connection and never answers, for `--timeout`, beside an address on the
  first NIC's network no host holds.

### Blitz

**Blitz is the engine `nxweb` draws pages with**: DioxusLabs' HTML and CSS engine, at
0.3.0-beta.7, its crates from crates.io pinned with `=`. It parses with `html5ever`, styles with
Stylo, lays out with Taffy and Parley, and paints on the CPU with `vello_cpu`, through `anyrender`.
`blitz-render`, a test port, paints a page with it to a picture, with no window and no network;
`nxweb`, the browser, shows pages with it in a window ([`browser.md`](browser.md)).
- **`libpage` holds Blitz as the ports configure it**, below both: the faces, the SIMD level, one
  `Painter`, a page rendered whole from files, and `file:` and `data:`. So a page `nxweb` shows and
  `blitz-render`'s render of it are painted by the same code. Its feature `scripts` gives a page
  whose scripts run, through Blitz's script layer on Boa, which `nxweb` turns on and `blitz-render`
  offers for the host's build alone. **`libhttps` holds `fetch`'s client**,
  below `fetch` and `nxweb`: `ureq` on rustls and graviola, the trust, the words for a failure,
  redirects followed there, a body to a limit, and a cookie jar.
- **Its features**: `blitz-dom` without its defaults, with `svg`, `woff` and `floats`; `blitz-paint`
  with `svg`. System fonts, accessibility and ICU's case mapping are off.
- **Seven crates are vendored, with changes of ours** (`third_party/<crate>/PATCHES.md`):
  - **`blitz-dom` 0.3.0-beta.7**, with two. Its tables gain the anonymous rows and cells CSS wraps
    around what a table holds that is not a row or a cell, and their captions: Blitz dropped both,
    so a picture in a box styled `display: table`, as MediaWiki styles every thumbnail, was not
    drawn. And an image that arrives late no longer leaves text under a float: one not yet loaded
    takes its `width` and `height` as its size, and one arriving at another size, on a page with a
    float, has the page laid out whole again.
  - **Stylo 0.25.0**, where a target that is not Unix, Windows or wasm32 takes wasm32's
    `DummyThreadHandle`. The type is only what `get_thread_handles` reports of the pool's threads,
    for a profiler, and nothing here calls it. The pool joins its threads through `std`'s handles,
    which ours has, so a document styled in parallel would be safe too.
  - **`anyrender_vello_cpu` 0.20.0**, which gains `with_settings`: a renderer whose painters, a
    pattern tile's among them, take `vello_cpu`'s settings, its SIMD level among them. Without it
    `vello_cpu` detects the level itself.
  - **`blitz-vibey-script`, Blitz's script layer**, unpublished, from the commit Blitz 0.3.0-beta.7
    was published from, `ac3527439a63`, with Preact's TodoMVC beside it. A member of the ports'
    workspace, so its own suite runs on their lock, an empty `rustfmt.toml` keeping it to upstream's
    style. Ours: its manifest written out; a deadline a turn; `fetch()` asynchronous, through a
    hook, held to the page's origin; `document.cookie` and storage through the embedder; another
    origin's errors muted; and more ([`browser.md`](browser.md) § *Scripts*).
  - **Boa's `boa_engine` and `boa_parser` 0.22.0, and `regress` 0.12.0**, its regular expressions.
    Each of Boa's pins ICU at `~2.3`, where Parley takes 2.4, and Cargo holds one 2.x of a crate:
    the pins move. The engine takes a deadline, read at calls and loop turns, and `regress` one,
    read in its backtracking; a module a limit stops ends as one that threw; and a failing promise
    job lets the others wait. Blitz's own workspace takes an unpublished fork of Boa for the pins.
- **The SIMD level is pinned where pictures are compared.** The levels draw a little apart: four
  pixels of `blitz-render`'s page, each one step in one channel, differ between AVX2 and SSE4.2.
  Our kernel enables AVX but not AVX-512 (`arch/x86_64/fpu.rs`), so a host with AVX-512 detects a
  level its guest cannot. `blitz-render --simd avx2` narrows the detected level to AVX2, and is
  refused where the CPU has none.
- **A port reads its fonts at start**, each `.ttf` in the directory it is given, in name order,
  through `fontique`'s `register_fonts`, system fonts off. The generic families map by family name:
  `serif` is DejaVu Serif, `monospace` DejaVu Sans Mono, the rest DejaVu Sans. **Every bold a page
  asks for is a face of its own**, as Blitz never draws a synthesised bold, only a skew: Sans has
  its bold, oblique and bold oblique, Sans Mono the same, and Serif its bold.
- **`blitz-render` is built at `release-small`**, 8.5 MB, in `ports::SMALL_TEST`: by `cargo xtask
  ports` alone, never by a release build. `nxweb`, 16.0 MB, 803 KB under the 16 MiB a spawn takes,
  is in `ports::SMALL` beside `fetch`, so in every image. `blitz-render --size WxH --scroll Y`
  renders a page file at a size and scroll, its resources read beside it, as `check-web` asks of the
  host; with `--scripts` its scripts run, its timers on virtual time, then each `--click X,Y` and
  `--type TEXT` in order, and `--where SELECTOR` says an element's box.
- **What it links is in `ports::CRATES`**, 312 crates with the other ports'. 14 are MPL-2.0,
  accepted by name (`licences::MPL_CRATES`), each with a `SOURCE` note beside its licence;
  `cargo xtask licences` copies the others' texts from Cargo's registry, each version's under its
  own name where two versions' differ, as `rand`'s and `rand_core`'s do.
- **`test-qemu` holds its picture**: boot-probe runs `blitz-render --simd avx2 /system/fonts - -` on
  its own page, which prints the pixels' FNV-1a hash, one for each band of 64 rows, and its times
  and peak. xtask builds it for the host at the same profile, renders the page from `assets/fonts`,
  which `/system/fonts` holds whole, and requires the guest's hash be the host's, naming the bands
  that differ. It refuses faces of which none parses, or lacking a DejaVu family its generics
  name, and a picture of fewer than 64 colours. So a page drawn blank, or without its text, on
  both sides cannot agree with itself. Its own host tests, in `cargo xtask test`, hold both.
