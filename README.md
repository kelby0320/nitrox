# Nitrox

Nitrox is a hobby operating system written in Rust, for x86_64 machines that boot by UEFI. It is
the successor to [Latte](https://github.com/kelby0320/latte), an earlier Unix-like system in C.

## What it is, and what it rejects

Nitrox keeps what Unix got right: composable pipelines, system state as named resources, and a
powerful shell. It rebuilds them without Unix's weaker patterns:

- **No ambient authority.** Authority is a handle a process holds, never an identity it runs as:
  the kernel has no users, no UID or GID, and no root to become.
- **Per-process namespaces.** Each process sees its own tree of names. A sandbox is built by leaving
  things out of it, not by refusing access to them.
- **Asynchronous system calls.** Anything that can block returns a pending operation, and a thread
  waits on `sys_wait`, never inside another call.
- **No signals.** Events arrive on a notification queue.
- **No POSIX.** Filesystems are userspace servers, and the shell, `nxsh`, passes typed values
  rather than bytes.

The result is closer in spirit to Plan 9, Fuchsia and seL4's capabilities than to Linux or the
BSDs. aarch64 is designed in through the kernel's architecture layer, and not yet implemented.

## Where it stands

**Pre-v0.1.** Phases 0–9 are built:
- the kernel and its capability substrate;
- the services;
- a windowed desktop, with a graphical greeter, a compositor, a terminal, a file manager and an
  editor;
- ext4 and FAT, read and written, each by a server of its own;
- bare metal: the target laptop boots from its own disk, installed from a live USB stick;
- USB keyboards, mice and sticks;
- Rust's `std`, on which programs built from their published source run: ripgrep is `/bin/rg`;
- networking: QEMU's e1000e and the laptop's Realtek, a TCP/IP server, sockets that are
  capabilities, `std::net`, and `fetch`, over HTTPS;
- a browser, `nxweb`, on Blitz: real pages over HTTPS, with their scripts.

The system call ABI, the wire formats and the kernel's internals are not yet stable. The plan is in
[`implementation-plan.md`](docs/planning/implementation-plan.md): every phase it sets out is built,
the browser last.

## Building it

It builds on a Linux or a macOS host, Apple Silicon included: the guest is x86_64 either way, and
everything the build produces is cross-compiled to it. **One thing is bound to the host**, and is
skipped elsewhere with a reason — the kernel's own *host* unit tests, which need an x86_64 Linux
host (below). The package names below are Debian's and Ubuntu's, with Homebrew's after them.

**Rust, by [rustup](https://rustup.rs).** The kernel and the tools build on an exact stable;
userspace builds on an exact nightly, used only to rebuild the standard library for its hard-float
target (`-Z build-std`), `core` and `alloc`, and `std`, patched, for the programs ported to it;
never for a nightly language feature. Each is pinned in a `rust-toolchain.toml`, and `rustup
toolchain install`, run once in the repository's root and once in `userspace/`, installs the one
pinned there. An image's first build fetches ripgrep, and `fetch`'s crates, from crates.io.

**The image tools and QEMU**, as CI installs them:

```
sudo apt install qemu-system-x86 ovmf gdisk mtools dosfstools e2fsprogs
brew install qemu gptfdisk mtools dosfstools e2fsprogs util-linux    # macOS
```

`test-qemu` needs QEMU's `user` network, which Ubuntu's package has; a QEMU built from source needs
libslirp. A test image's build and `test-qemu` need the `openssl` command line, which makes and
serves the HTTPS gate's certificates; Ubuntu and macOS have one. `curl` fetches the pinned [Limine](https://github.com/limine-bootloader/limine) release
the first time an image is built. QEMU's UEFI firmware is looked for where the common distributions
and Homebrew put it; `NITROX_OVMF` names it otherwise. **`--kvm` is worth having**: it is faster,
and needed with a QEMU older than 9.0, whose software emulation lacks the x2APIC the kernel
requires.

**On macOS it is TCG throughout** — there is no KVM, and no hardware virtualisation of an x86_64
guest on an Apple Silicon host at all, so leave `--kvm` off. Homebrew's QEMU is ≥ 9.0 and carries
the firmware. Two differences follow from the host rather than from choice: `e2fsprogs` and
`util-linux` are keg-only there, so `xtask` adds their `sbin` to the PATH it gives its children,
and QEMU has no GTK backend, so `--grab` asks Cocoa for `full-grab` instead: click in the window to
take the pointer, and `Ctrl-Opt-G` releases it where Linux uses `Ctrl-Alt-G`. How much of the
keyboard that wins is **not** established here — Cocoa's capture of the system chords is reported
to need Accessibility permission for QEMU, and to hold only while the pointer is grabbed, where
GTK's `grab-on-hover` needs no click. The integration suite passes: `cargo xtask test-qemu` boots
in about 80 s emulated.

**The kernel's host unit tests cannot run** off an x86_64 Linux host: `crate::arch` has one arm, and
the Limine requests' `link_section`s are ELF names that a Mach-O target rejects outright — so an
Intel Mac is as unable as an Apple Silicon one. `cargo xtask test` and `cargo xtask miri` both skip
that step saying why; `test-qemu` exercises the kernel as it really runs.

**One host test fails there, for a reason outside this repository.** Homebrew's `mcopy` writes a
long name's comma as `_` non-deterministically — six runs in eight, from an unchanged command in an
unchanged directory — so the fixture
`fs-server-fat`'s `a_long_name_with_a_part_out_of_place_is_dropped` asks for is not the one it
gets, and the test says so on its control assertion. A comma is legal in a long name and Linux's
mtools writes it, so the test is right and the tool is wrong; it has not been loosened to suit it.

**Mind what that costs**, because `cargo xtask test` stops at the first step that fails: with
`fs-server-fat` failing, the fifteen userspace packages after it and smoltcp's suite never run on
that invocation. Until the host tool is fixed, reach them directly — `cargo test -p <name> --lib
--target "$(rustc -vV | sed -n 's/^host: //p')"` from `userspace/`.

## Running it

Every command runs from the repository's root:

```
cargo xtask build          # the kernel
cargo xtask image          # the UEFI-bootable disk image
cargo xtask qemu --kvm     # boot it under QEMU (--grab hands it the pointer and keyboard)
cargo xtask image --live   # the live image, for a USB stick: it can install to a disk
cargo xtask help           # every command
```

The image boots to a graphical greeter. The build seeds an account, `alice`, whose password is
`DEMO_PASSWORD` in `tools/xtask/src/main.rs`. In a terminal, `man intro` is where the manual
starts, and `man shell` is a tour of the shell.

## Testing it

```
cargo xtask test           # the host-side unit tests (the kernel's need an x86_64 Linux host)
cargo xtask test-qemu      # boot a self-test image headless; pass or fail by its exit code
cargo xtask test-interactive   # boot the release image and drive a login and a shell
```

Beyond those, the `check-*` gates boot an image and drive it as a person would: typing, clicking,
plugging a stick in, and reading the screen and the disk afterwards. What each holds is in
[`qemu-integration-tests.md`](docs/conventions/qemu-integration-tests.md).

## The documentation

Start with [`overview.md`](docs/architecture/overview.md), which is meant to be read in one sitting.
Then:
- `docs/architecture/` describes each subsystem as built;
- `docs/spec/` holds the exact contracts;
- `docs/rationale/` explains why things are the way they are;
- [`decision-log.md`](docs/decision-log.md) records each decision as it was made.

The project is developed with Claude Code. The rules its sessions work by are in the `CLAUDE.md`
files, beginning at the root.

## Licence

Nitrox is under the [MIT licence](LICENSE), all of it, the default wallpaper's photograph
included, except these, which keep their own:

- **The fonts in [`assets/fonts`](assets/fonts)**:
  - DejaVu, under Bitstream Vera's terms. Its notice travels with the faces into the image, at
    `/system/fonts`.
  - Terminus Font, under the SIL Open Font License 1.1. The kernel embeds it, and its notice sits
    beside the kernel on the boot partition.
- **The crates.io crates userspace links**, each under its own licence. The image carries their
  texts at `/system/licenses`, from [`assets/licenses`](assets/licenses/README.md), and
  `cargo xtask test` fails when a crate has none there. The build tools' crates run only on the
  build machine and ship nothing.
- **Limine**, the bootloader, under its BSD 2-clause licence, fetched from its release at build
  time. Its licence goes on the boot partition with it, at `/boot/limine/LICENSE`.
