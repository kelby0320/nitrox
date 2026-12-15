# Building and embedding a userspace program

How a userspace binary is built and loaded by the kernel.

## The program

A standalone userspace program that the kernel loads is `#![no_std]` +
`#![no_main]` with a hand-rolled `_start` (no crt0; the kernel sets the user
stack and jumps to the ELF entry). It issues syscalls via inline `asm!`
(`rax` = number, `rdi`/`rsi`/… = args; `syscall` clobbers `rcx`/`r11`). It
needs a `#[panic_handler]`.

## It must be a static, non-PIE `ET_EXEC`

The kernel ELF loader (`kernel/src/mm/elf.rs`) accepts only `ET_EXEC`
(rejects PIE/`ET_DYN`), with no `PT_INTERP`, and page-aligned `PT_LOAD`
segments (`p_vaddr % PAGE == p_offset % PAGE`), all below `USER_MAP_END` — a page under
`USER_VIRT_END`, the top page of the user half never mapped — claiming 256 MiB at most in all, at
most 64 of them, their file bytes filling no more pages than the image holds and one a segment,
with an entry point in the user half, in an image of 16 MiB at most.
**The target spec carries all of it**, `userspace/x86_64-unknown-nitrox.json`, for every program,
native or ported (since 2026-12-03): `relocation-model` static, `code-model` small, no PIE, a page
size of 4 KiB, native thread-locals, and the link script itself (`link-script`). The script puts
the program at `0x400000` with page-aligned segments, the ELF and program headers loaded with the
text (so `__ehdr_start` is the image's base), the TLS template in `PT_TLS`, and notes kept, in a
`PT_NOTE` ([`program-notes.md`](../spec/program-notes.md)). A program without thread-locals or notes carries those two headers empty.

- **A crate names the target and nothing else**: its `.cargo/config.toml` holds `[build] target`,
  for a `cargo build` in its directory; `cargo xtask` passes `--target` itself.
- **Never pass a second script with `-T`.** lld takes both and merges them, with no error, into a
  layout neither describes: a native `user.ld` on top of the target's gave a second `PT_LOAD` below
  the first (measured 2026-12-03).

Verify the output: `readelf -h <elf>` → `Type: EXEC`; `readelf -l <elf>` → no `INTERP`, the first
`LOAD` at offset 0, each `LOAD` with `VirtAddr % 0x1000 == Offset % 0x1000`. `cargo xtask ports`
checks this, and the TLS template, of every program that uses `std`.

## Build ordering, the store, and the initramfs

Programs are **not embedded in the kernel**. `cargo xtask build` builds each userspace
program for the custom target;
`cargo xtask image` then places the built ELFs. Because the kernel no longer
`include_bytes!`s userspace artifacts, its compile no longer depends on them — but always
build via `cargo xtask` so the ELFs exist before the image is assembled.

Where a program is placed is the part that matters, and there are two answers.

**Almost everything goes in the content-addressed store**, at
`/store/<hash>-<package>-<version>/bin/<name>` on the ext4 root, and is projected into `/bin`
by the profile server. A spawner resolves `/bin/<name>` → a readable `MemoryObject` →
`sys_process_spawn` (see the SpawnArgs spec).

**The initramfs holds only what cannot come from a filesystem** — today `init`,
`fs-server-ext4`, `eshell` and `profile-server`, at `sbin/<name>`. The kernel boot-loads
`/sbin/init` from it. This list has drifted twice (2026-08-03 and again by 2026-08-11), both
times because adding a name to a list of names is a one-word change, so it is now a list of
`(program, why it cannot come from the filesystem)` pairs with a size ceiling behind it.

**To make a new program spawnable**, in order of what to try:

1. Add it to a store package — `SYSTEM_SERVICES` for a service, `COREUTILS` for a user
   program, `TEST_PROGRAMS` for a gate — in `tools/xtask/src/build.rs`, and have its spawner
   resolve `/bin/<name>`. This is the answer unless the next point applies.
2. Only if it must run *before there is a filesystem to read it from*: add it to
   `INITRAMFS_PROGRAMS` **with the reason**, raise `INITRAMFS_MAX_BYTES`, and resolve
   `/initramfs/sbin/<name>`. If you cannot write a reason, it is not this case.

Init's boot order follows from the same split: anything spawned from `/bin` must come up
after `bind_profile_server`, which is what provides `/bin`.
