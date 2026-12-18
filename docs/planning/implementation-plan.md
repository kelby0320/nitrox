# Nitrox Implementation Plan

Working document tracking implementation progress. Updated as work proceeds — this is meant to be edited freely, not preserved as a snapshot.

This file is the **index**. Each phase's detailed checklist lives in its own file (see the
phase table below); this page holds the current status, the phase map, and the cross-cutting
workstreams that span all phases.

## How to use this document

- Each phase has a goal, a checklist of work items, and a milestone definition ("how do I know this phase is done?").
- Check items off (`- [x]`) as they're completed.
- Items can be reordered within a phase if dependencies allow. The order shown is a suggested execution order, not a strict requirement.
- Add sub-items under any task if it grows complex enough to need breakdown.
- When deviating from the plan, note it inline (`Note: ...`) rather than rewriting silently — the reasons matter later.
- Phases overlap in practice. "Phase 1" being the focus doesn't mean nothing from Phase 2 can be touched; it means Phase 1's milestone is the next target.
- **The phase detail is split across files.** Edit the phase file, not this index, for checklist changes; update the Current status here when a phase's headline changes.

## Cross-references

Throughout the phase documents, links to `docs/architecture/`, `docs/spec/`, and `docs/rationale/` point to specific documents that contain the design and rationale. The architecture overview at `docs/architecture/overview.md` is the recommended entry point if context is needed.

## Phases

| Phase | Detail | Status |
|---|---|---|
| 0 — Foundation | [phase-0-foundation.md](phase-0-foundation.md) | ✅ complete |
| 1 — Kernel substrate | [phase-1-kernel-substrate.md](phase-1-kernel-substrate.md) | ✅ complete |
| 2 — Filesystem and namespace | [phase-2-filesystem-namespace.md](phase-2-filesystem-namespace.md) | ✅ complete (2026-06-26) |
| 3 — Service ecosystem | [phase-3-service-ecosystem.md](phase-3-service-ecosystem.md) | ✅ complete (2026-07-21) |
| 4 — A usable windowed desktop | [phase-4-desktop.md](phase-4-desktop.md) | ✅ complete (2026-09-10) |
| 5 — Bare metal | [phase-5-bare-metal.md](phase-5-bare-metal.md) | ✅ complete (2026-09-17) |
| — The desktop refresh | [desktop-refresh.md](desktop-refresh.md) | ✅ complete 2026-09-22 — all eleven parts (A–K) built |
| — Administration | [administration.md](administration.md) | **complete 2026-09-30** — seven parts (A–G); **Part A complete 2026-09-23** (views, the broker and `with`); **Part B detailed 2026-09-23** and **complete 2026-09-24** (the device manager: `/dev/registry`, `device-mgr`, `input-server` from the manager, `/dev/devices` in every session, the probes, and [`device-manager.md`](../architecture/device-manager.md)); **Part C detailed 2026-09-24** (storage); **C.1 complete 2026-09-24** (one page-cache object per file, dirty ones kept, `sys_ns_sync`, `File::Forget`); **C.2 complete 2026-09-24** (`IoOpcode::Flush`, AHCI's `FLUSH CACHE EXT`); **C.3 complete 2026-09-24** (read-only mounts, `s_state`, `Meta::Unmount`); **C.4 complete 2026-09-24** (`OBJECT_KIND_SUBNAMESPACE`); **C.5a complete 2026-09-25** (`storage-service` owns `block`, reports what each disk holds and which are `init`'s, and serves the table; [`storage.md`](../architecture/storage.md)); **C.5b complete 2026-09-25** (auto-mount, labels, a namespace per mount, `SUBNAMESPACE` through the service, the session endpoint, and a scratch disk in every test image); **C.5 complete 2026-09-25** with C.5c (the admin endpoint, `Storage` — `Mount`, `Unmount`, `InUse` — the unmount chain, and `sys_ns_held`); **C.6 complete 2026-09-25** (`/storage` and `/dev/storage` in every session and application; the `storage` grant; `disks` withholding what is in use); **C.7 complete 2026-09-25** (`disk`: `--list` from any session, `--mount` and `--unmount` through the `storage` grant); **Part C complete 2026-09-25** with C.8 (`check-storage`: the test live image beside a copy of the release disk, a file written through a mapping without a sync, unmounted, and checked on the host); **Part D detailed 2026-09-25** (accounts); **D.1 complete 2026-09-25** (`libusers`, and `auth-service`'s admin session: `List`, `Add`, `Remove`, `SetPassword`, written atomically); **D.2 complete 2026-09-25** (the `views` grant and the policy endpoint: `with --show`, `with --install`, and an administrator as whoever can use `views` for every program); **D.3 complete 2026-09-25** (the broker fronts accounts: the `accounts` grant's `AddAccount`, `RemoveAccount` and `SetPassword`, homes made with their folders, `Accounts` and a paced `ChangePassword` for every session, and removal waiting for logout and an administrator); **D.4 complete 2026-09-25** (`account`: the list and your own password from any session, adding, removing and setting passwords through the `accounts` grant, and an offline mode on a users file for recovery); **Part D complete 2026-09-25** with D.5 (`check-recovery`: a password reset from the live image on an installed disk, which then logs in with it); **Part E detailed 2026-09-28** (`service-mgr` starting the servers `init` starts today; `service`; the system-control object, FADT and `shutdown`; the clock; the log); **E.1a complete 2026-09-28** (`service-mgr` starts the nine servers from declarations, each bound in its registry and reached at its root path through its own endpoint; `init` keeps its mounts, `/bin`, `service-mgr` and the emergency shell); **E.1b complete 2026-09-28** (sessions and applications bind `service-mgr`'s route to each server — one endpoint per server, and one each for the device manager's and the storage service's session endpoints — so a restarted server is reached from every binding); **E.1c complete 2026-09-28, and with it E.1** (the declarations and the profile manifest on the root at `/system`; `heartbeat` a test image's only; `check-images` holds the test and release roots to each other, which found `nxterm`'s test-harness build); **E.2a complete 2026-09-28** (`/svc/services`: the list as a table, and `Start`, `Stop` and `Restart` on an admin session, each answered once done; the terminal server, clipboard, input server and compositor exit when asked); **E.2b complete 2026-09-28, and with it E.2** (`/dev/services` in every session and application, the `services` grant, and `service`; a clipboard restarted from a session is still reached from it); **E.3a complete 2026-09-28** (the FADT: flags, reset register, century register and the 8042 in the hardware report, and the RTC's century from it); **E.3b complete 2026-09-28, and with it E.3** (the system-control object, `init`'s alone, and `sys_power`: every disk flushed, every processor stopped, then the message or the reset chain; [`power.md`](../architecture/power.md)); **E.4a complete 2026-09-29** (every server exits when asked, the storage service unmounting everything first, and `init` finishes a shutdown: its mounts, then `sys_power`); **E.4b complete 2026-09-29** (`service-mgr`'s power endpoint and `Shutdown`, and the sequence: sessions, the services last first, then `init`); **E.4c complete 2026-09-29** (the login supervisors, `nxsh` and `desktop-shell` end their sessions when a shutdown asks); **E.4d complete 2026-09-29, and with it E.4** (the `power` grant, a `power` view for everyone, `shutdown [--reboot]`, and `check-shutdown` in CI); **E.5 complete 2026-09-29** (`sys_clock_set` behind `SYSTEM_CLOCK`, the RTC written and read back, the `clock` grant and `date --set`; `check-shutdown`'s reboot keeps the time set); **E.6 complete 2026-09-29, and with it Part E** (the logging service's read endpoint and `Read`, a ring bounded by a megabyte, the `logs` grant and `log`); **Part F detailed 2026-09-29** (one namespace builder for sessions and applications; a power menu — Log out, Restart, Shut down — that closes a session's windows first; the graphical prompt written down); **F.1 complete 2026-09-29** (applications' namespaces from `libsession::build`, with `/session/user`); **F.2 complete 2026-09-29** (the power menu and Log out, closing a session's windows first, and `check-logout` in CI); **F.3 complete 2026-09-29** (Restart and Shut down through the view broker, refused before any window closes when the listing says so; `libviews`); **F.4 complete 2026-09-29, and with it Part F** (the graphical prompt designed, in `docs/design/graphical-prompt.md`; applications covering the bars recorded as its first piece); **Part G detailed 2026-09-30** (an ordinary session installs with `with admin nxinstall`, from a pristine copy of the root the install entry loads; a disk in use named with the command that frees it; the first account asked on the terminal); **G.1 complete 2026-09-30** (the pristine root, `install-root.img`, on the install entry; the storage service passes it over); **G.2 complete 2026-09-30** (`with admin nxinstall` names a disk in use and asks for the first account; the installed root holds it alone, with the seeded policy and its home; `libprompt`); **G.3 complete 2026-09-30, and with it Part G and the phase** (every session ordinary; `check-install` a reinstall onto a disk holding an install) |
| — Polish from the laptop install | [laptop-polish.md](laptop-polish.md) | **scoped 2026-10-01**; **Part A complete 2026-10-01** (a password remembered per session, terminal and view; `Tty::Token`; `with --forget`); **Part B complete 2026-10-01** (an empty table cell drawn blank); **Part C complete 2026-10-01** (a disk's model and serial in `disk --list`); **Part D complete 2026-10-01** (the build's commit at boot and in the shell's banner); **Part E complete 2026-10-02** (a level on every `stderr` message; `--help` on `stdout`) — **complete** — five parts (A–E): a grace period for `with` keyed on the session and the terminal, blank table cells, the disk's model in `disk --list`, the build's commit on the screen, and a level on every `stderr` message |
| 6 — USB | [phase-6-usb.md](phase-6-usb.md) | ✅ **complete 2026-10-13** — eight parts (A–H) and B.7; the laptop confirmed the stick through Files, a USB mouse, and a USB keyboard typing at its greeter plugged in before boot and after; **scoped 2026-10-01**; **Part A detailed 2026-10-02** (the xHCI's bring-up in `probe`, a hub thread enumerating after the APs, the boot waiting for its first round, `UsbDevice` records); **A.1 built 2026-10-02** (the controller claimed over MSI, its rings proved by a No Op; `usb=off`); **A.2 built 2026-10-02** (the hub thread enumerates at boot and on hot-plug; the boot waits for its first round); **A.3 built 2026-10-02** (`UsbDevice` records under the controller; `device-mgr`'s `usb-<id>`) — **Part A complete**; **Part B detailed 2026-10-03** (every boot HID interface bound in enumeration, polled by the DPC; a mouse's wheel through its report descriptor; Caps Lock and Num Lock as locks with their lights, and the keypad mapped, for both keyboards; a shared input node moved out of PS/2; three `--usb` gates on a machine with no i8042); **B.1 built 2026-10-05** (`drivers::input`, shared by PS/2 and the USB HID to come); **B.2–B.4 built 2026-10-05** (boot keyboards and mice bound and polled by the DPC, a mouse's wheel through its report descriptor, and `check-input`, `check-login` and `check-report --usb` on a machine with no i8042); **B.5 built 2026-10-05** (Caps Lock and Num Lock as locks, the keypad mapped, and both keyboards' lights set from the compositor's locks) — **Part B complete**; **B.7 built 2026-10-13** (a keyboard read by its report descriptor: a Corsair K70 sends its NKRO bitmap whatever protocol it is asked for; then, the K70 typing plugged in before boot and not after, a bind as Linux's and `with admin log --kernel` to read it by; then, the log showing the K70's descriptor short by a packet, a short read seen and asked again); **Part C detailed 2026-10-05** (departed records and a generation in the registry, `/dev/registry/changes` as the event source, agreed with the maintainer, the manager following the table, a departed keyboard's held keys released, USB node slots given back); **Part C built 2026-10-05** (`check-input --usb` unplugs its keyboard, types on another, and sees a held key released when that one is unplugged) — **Part C complete**; **Part D detailed 2026-10-06** (bulk-only storage bound in enumeration, its I/O driven by the controller's DPC and its recovery by the hub thread; GPT and MBR read where a disk arrives; the boot medium flagged from Limine's record and refused by `nxinstall`; the storage service mounting arrivals and tearing down departures; `check-storage` plugging sticks in and pulling one out); **Part D built 2026-10-06** (a stick a disk under its device, MBR and whole-disk tables, the boot medium passed over and refused, a mount torn down when its stick is pulled; `check-storage` ejects one and pulls another while mounted) — **Part D complete**; **Part E detailed 2026-10-06** (the protocol out of `fs-server-ext4` into `libfsserver`; a FAT library and server on it, files mapped in sectors and named by their first cluster, the write path batched; servers spawned by kind; FAT auto-mounted on removable disks only; clusters under 4 KiB refused); **Part E built 2026-10-06** (`libfsserver`, both servers on it; `fs-server-fat` read-write with long names, FAT32 by its boot sector, a 1 MiB grow in 19 writes; the kernel refusing a map it cannot use; the storage service spawning by kind and mounting FAT on removable disks alone; `check-storage` writes a FAT32 stick whose data is off a 4 KiB boundary and the host reads it back) — **Part E complete**; **Part F detailed 2026-10-07** (a stick writable on any boot; one media channel at `/dev/storage/media` carrying `Eject` and a watch of pings, Files re-reading the table; `disk --eject`; Files' Drives, every mount under `/storage` with eject buttons on sticks; a new desktop gate, `check-media`, on the live image); **Part F built 2026-10-07** (a media session for `Eject` and a watch outside the wait set; the `removable` column; `disk --eject`; Files' Drives with the toolkit's `RowButton`, which fixed a click lost across a repaint in list rows and tabs; `check-media` saves onto a stick from the editor and ejects it from Files) — **Part F complete**; **Part G detailed 2026-10-07** (`disk --partition` and `--format` through the `disks` grant, the storage service reading a device again and mounting it; a kernel rescan of a USB disk whose table changed; GPT beside MBR, the default following the filesystem; the sixteen-byte SCSI commands for drives of 2 TiB or more; a `note` column); **Part G built 2026-10-07** (the sixteen-byte commands and a USB disk's rescan, retiring its partitions' windows; a FAT formatter and an MBR builder; `Reread` and the `note` column; `disk --partition` and `disk --format`; `test-qemu` writes past 2 TiB on a 3 TiB drive, and `check-storage` formats a blank stick ext4, partitions it MBR and formats that FAT) — **Part G complete**; **Part H detailed 2026-10-08** (extent trees in `fs-server-ext4` first, after the PR #370 review; `time` and I/O counters; the laptop measured beside Linux on the same machine; fix what dominates and measure again; below the syscall surface, the 8 MiB copy limit left to the consolidation); **H.1 built 2026-10-08** (extent trees at any depth in `fs-server-ext4`; an extent's length as ext4 defines it; a failed grow, create, `mkdir` or rename gives back what it took); **H.2 built 2026-10-08** (`nxsh`'s `time`; the disks' and the page cache's counters at `/dev/registry/io` and `/dev/devices/io.tsm`; `cargo xtask throughput-stick`); **H.3 measured 2026-10-09** (fifteen runs on the laptop beside Linux on the same machine: 6.66 times its time, device-bound, 4 KiB a command); **H.4 built** (2026-10-09: ext4 allocates and frees in runs; a grow's blocks are not read back; each server caches its metadata; the laptop again at 1.53 times Linux; then more than a page a command — write-back in runs, read-ahead, ext4's zeroes 64 KiB a write; the laptop again at 0.73 times Linux, 1.35 by the runs' geometric mean); **H.5 2026-10-13** (the number set as the laptop measured it, copying to the stick within its ratios to Linux; the zeroes and ext4's per-file metadata filed for later) — **Part H complete** — eight parts (A–H): xHCI and enumeration, HID keyboard and mouse, arrivals and departures, mass storage, `fs-server-fat`, removable media, formatting, and copy throughput; **no kernel modules** (the maintainer's call); five small items from the laptop install come first |
| — Before Phase 7 | [pre-phase-7.md](pre-phase-7.md) | ✅ **done 2026-11-24**; **planned 2026-10-13** (the maintainer's call): seven parts, A–G, ten since Parts H, I and J were added (2026-10-22 and 2026-10-27) — a review run from the author's session by up to ten agents, checks on comments and file size; `rustfmt`, `clippy`, CI in parallel, comments cut to 0.15 of code, the long files split; small fixes and two bugs from the laptop; the syscall surface as Part E; context menus; a manual. **Part A detailed 2026-10-14**, **A.1 and A.2 built 2026-10-14** (the review workflow, `/pr-review-solo`, `/address-review`); **A.6 added and built 2026-10-14** (Opus authors, a Sonnet `implementer` takes bounded work; the review split by model); **Part D became a bug bash 2026-10-14**, with A.7 its workflow: two PRs, the review workflow and its author's side first, then the two checks and a shorter `CLAUDE.md` as the workflow's first review; **A.3, A.4, A.5 and A.7 built 2026-10-14** (`check-comments` and its edit hook, `check-size` and its baseline, a root `CLAUDE.md` of 196 lines held at 200 and indexing every other, `/bug-bash`) — **Part A built**; **Part B detailed 2026-10-14** (the reformat, `clippy` with its errors fixed, CI in parallel, the long files split, the comments cut); **B.1 built 2026-10-15** (the kernel and tools on an exact stable; `rustfmt` adopted, its check in CI); **B.2's first PR built 2026-10-15** (`clippy`'s errors fixed, 24 of `sched`'s entry points made `unsafe fn`; a `SAFETY` comment on each of 231 `unsafe` blocks; CI denies both); **B.2 built 2026-10-16** (every `clippy` warning fixed, or allowed on its item with its reason; test code linted; CI denies every warning); **B.5's first PR built 2026-10-16** (xtask's `main.rs` into 51 modules, a move a commit held by `check-moves`; `check-login` and `test-interactive` split into steps first); **B.5 built 2026-10-16** (libui's `widget.rs`, `nxfiles`, `boot-probe`, `desktop-shell` and `sched.rs` split; no file over 5,000 lines); **B.3 built 2026-10-16** (measured on CI's runners first; the QEMU job as five groups, each building its own images; every xtask command timed; the gate audit; the build job's redundant build dropped); **B.4 built 2026-10-17** (every crate's comments cut, 75,605 lines to 36,374; 48 of 50 crates within 0.15 of their code on top of their required docs, the kernel and xtask over by the maintainer's call) — **Part B built**; **Part C detailed 2026-10-19** (the shell's paths, `use` against its own file, `~` as `HOME`, and a program or script run by its path with `$args`; Left, Right, Home, End and Delete at the prompt; `nxterm` shorter and the top edge maximizing; an ejected stick stopped by a fifth `IoOpcode`; a README and the MIT licence); **C.1 built 2026-10-19** (`use` against its own file, `~` as `HOME`, a program or script run by its path with `$args`, paths quoted in errors; `rename` and a directory named as a program fixed on the way); **C.2 built 2026-10-19** (a cursor in the line discipline; Left, Right, Home, End and Delete at the shell's prompt, canonical mode unchanged; `ESC` ending a search with its match); **C.3 built 2026-10-19** (`nxterm` at 20 rows; the cascade wrapping on the window in the work area; a drop on the top bar maximising, the shell telling a window its state, `DragEnded` carrying where the window began); **C.4 built 2026-10-19** (`IoOpcode::Eject = 4`: an ejected stick sent `START STOP UNIT` and refused everything after, the storage service reading it no more; whether the light goes out is the laptop's to say); **C.5 built 2026-10-20** (a README and the MIT licence; the image carrying its crates' licences at `/system/licenses` and Limine's on the ESP) — **Part C built**; **the stick's light confirmed on the laptop 2026-10-20** — **Part C complete**; **Part D's bash run 2026-10-20 and triaged 2026-10-22**: what breaks a boundary fixed in Part D, four findings to Part E, the rest to **Part H, added 2026-10-22** (the maintainer's call); **the Definition of done checked 2026-11-24**: sup-1 and laptop-3 fixed, gate-2 and drv-17 found fixed, gate-1, laptop-1, laptop-2 and CI's six minutes deferred past Phase 7, and the comment ratio a guideline (the maintainer's calls) |
| — The syscall surface | [syscall-surface.md](syscall-surface.md) | **planned 2026-10-08, detailed 2026-11-02**, for between Phases 6 and 7 (the maintainer's call): eleven sub-parts in two halves with Part J between them — libos and every crate on it, with the wire formats, then the surface from forty-two calls to twenty-eight: a resolve that carries its operation, flushes through a `PendingOperation`, files as `sys_io_submit` resources with a copy that ends the 8 MiB limit, and entropy, the clock and power as char nodes; **E.1 built 2026-11-03** (libos's safe layer, every class P7 lists; `check-syscalls`, a ratchet on raw syscalls, at 2,262; `syscall-counts`, the probe kept); **E.2 built 2026-11-03** (the nine libraries on libos, their raw forms kept as shims; the ratchet at 2,087; librsproto's bounded `Reader`, its constants held to the kernel's, and `librsproto::server`; an operation under `block_on` one wait); **E.3 built 2026-11-04** (the thirteen servers and supervisors on libos, `init` among them; the ratchet at 1,556; `service-mgr` reads only what its wait says); **E.4 built 2026-11-04** (the desktop and the programs on libos; the ratchet at 912, the test harness's and the two agreed; a shared buffer read only by copying); **E.5 built 2026-11-05** (the test harness on libos, its refusals kept raw in modules of their own, and the filesystem servers' entry; the ratchet at 64; the raw shims gone); **E.6 built 2026-11-13** (the mapping path: `memory_map` takes an offset; a placement found under the insert's hold, a page kept unmapped below an anywhere mapping and the one above; a filled page installed only where its mapping still puts it; a kernel copy's fault served where nothing waits, and no copy under a lock); **E.7 built 2026-11-13** (a resolve carries its operation, seven syscalls gone; a flush on a kernel thread of its own, sixteen a mount; a file's flush an `io_submit`; supervisors flush by a deadline, and `init` marks nothing clean after a flush that did not finish); **E.8 built 2026-11-13** (a file's `Read` and `Write`, a copy a `Write` from another file, `IO_NOCACHE` and a copy bounded by the wire, not memory, with `check-copy`; spawn from a memory object alone); **E.9 built 2026-11-13** (entropy a char node every namespace binds, `ns_create(from)`, `ns_enumerate` a batch, a direct bind asks `DUPLICATE`, `thread_set_affinity` and `io_cancel` gone); **E.10 built 2026-11-15** (one authority model: the power node and the clock node, each a `Write`; `SystemControl`, `sys_power`, `sys_clock_set` and `SYSTEM_CLOCK` gone); **E.11 built 2026-11-15** (the numbers `0` to `27`, dense and in family order, `SYSCALLS` held by `abi-sync-check`; the docs that describe today name no removed call); **the whole suite under Miri 2026-11-15**, after E.11: one undefined behaviour, in `libos`'s model of the kernel, fixed; its casts Part J's 38; Part E's condition met; **Part E done 2026-11-16**, #444 merged |
| — The kernel's typed layers | [typed-layers.md](typed-layers.md) | **added 2026-10-27, detailed 2026-11-05**: Part J of the work before Phase 7, between Part E's two halves (the maintainer's call), the safety survey's six kernel layers in fifteen sub-parts — the `unsafe` that needs none, and `check-unsafe`, a ratchet on the kernel's; a typed kernel object, handles that hold their references, the scheduler's plumbing once, its calls typed and its state behind its lock as a type, the thread split; a bounded view of a frame's bytes and an owned frame; typed page tables; per-CPU state behind a pin; DMA memory bounded and owned, registers in a window, an I/O request in flight as a token, the hub's waits and the DPC's hand-offs; **J.1 built 2026-11-06** (`check-unsafe` in CI, from 1,113 `unsafe` blocks and 348 `unsafe fn`s; eighteen ring-0 `unsafe fn`s made safe or removed, to 1,094 and 330); **J.2 built 2026-11-06** (the typed kernel object: no hand-written downcast of an `ObjectRef` left, to 954 blocks and 327 `unsafe fn`s); **J.3 built 2026-11-06** (a handle holds its reference: `install`, `Closed` and `Installed<N>`, no hand rollback left, to 931 blocks); **J.4 built 2026-11-06** (the scheduler's plumbing once: `wake_all`, a `Deferred<N>` bag for what a SCHED hold lets go of, `switch_away`, typed deadlines, to 915 blocks); **J.5 built 2026-11-06** (typed scheduler calls: every entry point but the drop hooks takes its object borrowed, to 829 blocks and 299 `unsafe fn`s); **J.6 built 2026-11-10** (what SCHED guards, as a type: a `SchedCell` per object, `Weak` back-pointers, a closing before the box is rebuilt, to 685 blocks and 233 `unsafe fn`s); **J.7 built 2026-11-10** (the thread, split: what SCHED guards a `SchedCell`, its parked context reached by address, `Ref<Thread>` in the scheduler's lists, to 571 blocks and 188 `unsafe fn`s); **J.8 built 2026-11-10** (a frame's bytes through a view its owner lends, copied in atomic words, and Miri sees frames, to 559 blocks and 189 `unsafe fn`s); **J.9 built 2026-11-11** (an owned frame: `Frame` and `FrameBlock` freed as they drop, the buddy's frees `unsafe`, to 567 blocks and 195 `unsafe fn`s); **J.10 built 2026-11-11** (typed page tables: `KernelTables` and `UserTables`, a root bare only where a CPU loads it, a user half refusing the kernel's, to 566 blocks and 197 `unsafe fn`s); **J.11 built 2026-11-11** (per-CPU state under a pin: `CpuIndex`, `PerCpu` and `cpu_local!`, five `static mut`s gone, to 568 blocks and 198 `unsafe fn`s); **J.12 built 2026-11-12** (DMA memory bounded and owned: `DmaBuffer`'s volatile accessors, a USB class's buffers its table entry's while bound, to 545 blocks and 197 `unsafe fn`s); **J.13 built 2026-11-12** (registers in a window: `Mmio`, the xHCI's held to BAR0 and an Enable Slot to MaxSlots; a vector pool that answers `PoolFull` and a `DeviceVector` kept only while it may be raised, to 541 blocks and 198 `unsafe fn`s); **J.14 built 2026-11-12** (an I/O request in flight as a token: a block backend's context typed by `BlockBackend::new`, an `InFlight` minted at dispatch and completed or kept, no `*mut Irp` left in a driver, to 518 blocks and 199 `unsafe fn`s); **J.15 built 2026-11-12** (the hub's waits armed, a `Completer` the DPC spends and one record armed at a time; one `Handoff` for what a DPC must not drop, the console on `input::Reader`; to 515 blocks); **the whole suite under Miri 2026-11-12**, after J.15: no undefined behaviour in either model, its integer-to-pointer casts at 62 sites triaged; **Part J done 2026-11-13**, #438 merged |
| — Context menus | [context-menus.md](context-menus.md) | **detailed 2026-11-16**: Part F of the work before Phase 7, five sub-parts — a click made the left button's, a right press and a middle click their own handlers; a popup the compositor keeps inside the work area when it asks, flipped about the cursor for a context menu; one menu window in the toolkit for the three applications' copies; Files' menus; the editor's and the terminal's. No desktop menu and no window menu yet (the maintainer's calls); **F.1 built 2026-11-16** (a click the left button's, a right press `on_context` at the press, a middle click `on_middle`; a scrollbar the left button's); **F.2 built 2026-11-16** (a popup's aux16 its placement: as asked, inside the work area, or flipped about a point, the compositor placing it at creation and again when its size changes); **F.3 built 2026-11-16** (`menu::Host`, every application's menu window; `MenuState` holding a context menu, one menu shown at a time; a click on an open menu's own word closing it); **F.4 built 2026-11-16** (Files' menus: a row's, the folder's and a drive's on the right button, the Menu key and `Shift+F10`; `list_view_with_menus`); **F.5 built 2026-11-16** (the editor's and the terminal's menus, opened by their own pointer handlers and at the caret or the cursor by the keyboard; a context menu's rows taken from its bar for all three); **Miri at Part F's end 2026-11-17**, clean: `compositor`, `librsproto`, `libsurface`, `desktop-shell` and `libui`; **Part F done 2026-11-17**, #450 merged |
| — A manual | [manual.md](manual.md) | **detailed 2026-11-17**: Part G of the work before Phase 7, seven sub-parts — the page format and `man`; the terminal's size on the tty protocol; a pager; the shell's operators in one table, with `help`; a shell guide whose examples are run; a page for every command, its `--help` a short overview whose options come from the program's own flag table; and pages for the system, the boot services, the desktop and a programmer, the specs staged as they are. Terminal only (the maintainer's call); **G.1 built 2026-11-17** (`man`, its renderer in the coreutils library, and 33 pages in the coreutils package, which the profile server projects read-only at `/system/manual` in every session and application); **G.2 built 2026-11-17** (`Tty::Size` and `Tty::Resize`, a window's grid answered to every terminal on it, and the shell's line editing by row and column where the width is known, kept through a refit by `libterm`'s reflow); **G.3 built 2026-11-17** (a pager, `page`, and `man` through it, on the alternate screen, where the shell shows a stage's output); **G.4 built 2026-11-18** (the shell's operators in one table, which the parser asks; `help`, a builtin; and `shell-operators(7)`, the table as a page, its every example run); **G.5 built 2026-11-18** (`shell(7)`, a tour of the shell whose every example is run); **G.6 built 2026-11-18** (a page in section 1 for every program in `/bin`, and `--help` printed from each coreutil's own table, its flags held to its page); **G.7 built 2026-11-19** (where to start, the boot, the services and the desktop as pages, the services' held to the image and the desktop's chords to the shell's one table); **Miri at Part G's end 2026-11-19**, over the thirteen of the job's targets Part G changed: no undefined behaviour; one test's ten-second guard, which the interpreter overran, skipped under Miri for its time; **Part G done 2026-11-19**, #457 merged |
| — What the bash left | [what-the-bash-left.md](what-the-bash-left.md) | **detailed 2026-11-19**: Part H of the work before Phase 7, the bug bash's later findings checked against `main` at #458's merge — four of fifty-one fixed by later work and ticked, fifteen defects and thirty-two test gaps left — in ten sub-parts: ext4's wedged directory growth and extents over metadata; service-mgr's backoff, duplicate declarations, exit-code grace, unbounded drains and late route copies; one reading of a GPT, the kernel recording each partition's GUID (the maintainer's call), a rate-limited re-probe and a view's grants; every server the sessions share held to a share a session, in two (the maintainer's call, reversed 2026-11-23: the slots stay the machine's, `TODO(server-fanout)`); the shell's `$env` written through (the maintainer's call) and `cd` and `exit` taking one argument; then the kernel's, the drivers', the parsers' and the filesystems' guards, each held by a test that kills its mutation; the kernel's per-process quotas stay deferred (the maintainer's call); **H.1 built 2026-11-20** (a directory whose growth lost its size write grows again; no extent, free or allocation over the filesystem's own blocks, and a layout that check does not cover mounted read-only; an unmount records clean only what its mount found clean and nothing failed on); **H.2 built 2026-11-20** (service-mgr's backoff saturating, a name decided by its first block, the exit-code grace waiting its length, a bound on the requests a pass takes, a route handed to the sessions before its server is up; `init`'s unmount answer held to its request; the test gaps beside them); **H.3 built 2026-11-20** (a partition's record carrying its GUID, which the storage service matches `gpt-partuuid:` on, the test image's root named by it; a table's resolve probing at most a fifth of the time, and once in two seconds; a grant in a view made from a view binding the broker's endpoint; the storage service's unmount answer held to its request; the probe's test gaps); **H.4 rescoped and built 2026-11-23** (a profile index kept only once every package read; a media session closed once answered; H.5 folded in); **H.6 built 2026-11-23** (`$env` written through: an assignment changes what programs, `cd` and `~` see, judged whole; `cd` and `exit` taking one argument); **H.7 built 2026-11-23** (the kernel's guards held: a duplicate's rights, each syscall's own run as a user, a spawned child's syscaps, a fresh object's zeroes, the mapping window, the codec's bounds, a poll; each test's pid its own); **H.8 built 2026-11-23** (the drivers' guards held: a GPT's entry size and count, a partition window's overflows, short USB and HID descriptors, PCI's multifunction header and BAR masks, a key array's minimum; USB storage refusing a request past its fragments rather than clamping it); **H.9 built 2026-11-23** (the parsers' and the credential path's guards held: a resealed GPT header, a count of four billion, every `librsproto` length cap, a stream's unknown bit and record tag, a compare's every bit, an empty password, SHA-256's padding and HMAC's key boundaries, the user database's fields, a password's scrubs; a leftover `users.new`'s tail failing the install); **H.10 built 2026-11-24** (the filesystems' guards held: a suffix's limit on each path that copies it, a forget's ragged end, a truncate's forget then release, FAT's write count, label, run limit, long-name parts, rewrite reach, next-free hint, reserved bits and DEL; a failed change's FAT cache held to the device; the numeric tail searched to a full directory); **Miri at Part H's end 2026-11-24**, over the kernel and the nineteen of the job's targets Part H changed: no undefined behaviour in either model, and Part H's new `unsafe` all in tests; **Part H done 2026-11-24**, #468 merged |
| 7 — The portable runtime | [phase-7-portable-runtime.md](phase-7-portable-runtime.md) | ✅ **complete 2026-12-08**; **detailed 2026-11-24**: eight parts, A–H — the kernel's threads ready for `std` (`sys_thread_set_tls`, a wait on an address through `sys_wait` with `sys_wake`, a thread's end waitable, the CPU count); our toolchain, the pinned nightly with `std` patched, and a first `std` program; threads and locks on `std`'s own futex code; `std`'s I/O; the shell meeting ported programs, which speak bytes, through adapter stages; ripgrep 16.0.0 built unmodified; dynamic linking last, which may be deferred; Miri at the end. Panics abort; a Nitrox program on Linux dropped (the maintainer's calls); **A.1 built 2026-11-30** (`sys_thread_set_tls`: a thread's TLS base, loaded at every switch to it); **A.2 built 2026-12-01** (`sys_wait` on a word of memory, read under the lock that blocks the thread, and `sys_wake`); **A.3 built 2026-12-02** (a `Thread` handle signaled once its thread has ended, where it leaves its CPU, so a joiner may unmap its stack at once); **A.4 built 2026-12-02** (`/proc/cpus`, the online CPU count, bound into every session and application by `libsession`) — **Part A built**; **B.1 built 2026-12-02** (`cargo xtask toolchain`: `nitrox`, the pinned nightly with `std`'s source patched from `tools/std/`); **B.2 built 2026-12-03** (one link script for every program, the target spec's, with `PT_TLS` and the headers loaded; `std` building on libkern, libheap, libos, librsproto and libfs; the platform layer's locks, allocator, I/O errors and thread-local guard; `ports/` and `cargo xtask ports`); **B.3 built 2026-12-03** (a `std` program starts, prints, ends, and crashes as a crash: `sys_process_exit` taking a kind, `_start` building the main thread's TLS block, a runtime thread owning the notification queue, the `stdio: bytes` note; four ports run by boot-probe) — **Part B built**; **Part C built 2026-12-03** (`std::thread` on a mapping a thread, its stack demand-paged and given back by its join or, detached, by the thread as it ends; `sys_memory_map` of no object; `sys_thread_yield`; `std-threads` on four CPUs under KVM, the kernel's word waits and wakes each past a floor); **D.1 to D.5 built 2026-12-04** (`std`'s files through `sys_io_submit`, grown by path, `create_new` exclusive in the protocol; stdin fed or from the terminal, and `is_terminal`; the working directory as `PWD`; `SystemTime`; random bytes from `/dev/entropy`; five test ports, each failing under its own mutation; D.6 a PR of its own, the maintainer's call); **D.6 built 2026-12-04** (`std::process`: a child started as a stage, its end found by the pid its handle's stat now says; two at once from two threads each getting its own) — **Part D built**; **Part E detailed 2026-12-04** (the adapters two coreutils in `/bin`, `lines` and `text`, the `stdio` note saying which stream is bytes, the maintainer's call); **E.1 built 2026-12-04** (`nxsh::notes`: the program headers and each `PT_NOTE` read where the ELF header says, past the head); **E.2 built 2026-12-04** (`libstream::adapt`, and `lines` and `text` in `/bin`, each converting as its input comes, with their pages); **E.3 built 2026-12-04** (the shell places the adapters, converts at its own ends, gives bytes stages a stderr of their own, and pairs each exit with its stage by pid); **E.4 built 2026-12-04** (the specs) — **Part E built**; **Part F detailed 2026-12-07** (ripgrep fetched from crates.io, not vendored, the maintainer's call; `ignore`'s parallel walk patched here, not upstream, the maintainer's call); **F.1 to F.4 built 2026-12-07** (`rg` built from the package with `ignore.diff`, `/bin/rg` in every image, `test-interactive` over `/system/manual` on four threads with `Ctrl-C`, `rg(1)`); **F.5 built 2026-12-07** (`with`'s note says `as-program`, a note saying so the maintainer's call, so the shell adapts the program it runs in a view; `libstream::notes`) — **Part F built**; **Part G deferred 2026-12-07** (the maintainer's call: about 0.6 MB of toolkit code to share on a 256 MB machine; its entry holds the triggers); **Part H's Miri run triaged 2026-12-07** (the kernel and the job's thirty-four userspace targets: no undefined behaviour in either model; `word_waits`' word with no waiter its own, which had failed two nightly runs; the word table keeping a thread's address alone, as it only compares it); **the Definition of Done checked 2026-12-08**, on `main` at #486's merge: `rg` on 4 threads, `std`'s areas, pipes both ways and a stop, each in a gate — **Phase 7 complete** |
| — Script input | [script-input.md](script-input.md) | **detailed 2026-12-10**, between Phase 8's B.1 and B.2, one PR: `ask PROMPT`, an operator in the shell beside `display`, reading a line with the shell's own editor; a script's shell keeping the terminal it is handed, so its `display`, its diagnostics and its `ask` reach the window; `ask --secret` deferred (the maintainer's calls: an operator, built now); **built 2026-12-10** (`ask` in the shell, v1.6, its value the line its answering editor ends; a script's `display`, diagnostics and `ask` in the window it was run from; `test-interactive` asking at the prompt and in a script, `check-terminal` a script in `nxterm`) |
| 8 — Networking | [phase-8-networking.md](phase-8-networking.md) | ✅ **complete 2026-12-14**; **detailed 2026-12-08**: seven parts, A–G — the e1000e, QEMU's default NIC, and `DeviceClass::Net`, frames to userspace; a netstack server on smoltcp 0.14.0, patched here and vendored with our fixes, with DHCP; sockets as capabilities, a protocol entirely ours, and DNS; `std::net`; HTTPS by rustls with `rustls-graviola` and `webpki-roots`, and a gate fetching from the host; the laptop's RTL8411B; Miri at the end. virtio-net and our own TCP engine deferred (the maintainer's calls); **Part A detailed 2026-12-08** (a `Net` node of frame and state records, `IoOpcode::Query`, a read nobody can collect taken over; one driver for the 82574L and 82540EM, MSI and INTx both booted, the device vector pool to 16; the local QEMU rebuilt with slirp, the maintainer's call); **A.1 built 2026-12-08** (a `Net` node, `DeviceClass` 3 and kind `Network`, its records drained in place into the reader's buffer; `IoOpcode::Query`; a read or write no one can collect taken over, input nodes and the console's too; `input-server` asking a refused read again); **A.2 to A.4 built 2026-12-09** (the e1000 for the 82574L and 82540EM; `drivers::signal`, AHCI's install shared; sixteen device vectors; the `pci` line's revision; `test-qemu` with an e1000e over MSI and an e1000 over INTx, each answered by QEMU's network through its interrupt) — **Part A built**; **Part B detailed 2026-12-09** (smoltcp vendored at `third_party/smoltcp/` with our fixes to its remote panics and hang, and the server driving every NIC, the maintainer's calls; device-mgr's `net` class; a lease on each NIC, readable in `/svc/net/interfaces.tsm`; Part A's raw checks moved onto the server, a restart taking its NICs over); **B.1 built 2026-12-10** (smoltcp 0.14.0 vendored as published, its SHA-256 checked; #1266's three and #1225's two fixes carried, each held by a test at smoltcp's API in `netstack`; #1223 and #1261 unreachable once those are in, not carried; the checks of our code passing over `third_party/`, and its licence shipped); **B.2 and B.3 built 2026-12-10** (`netstack` at `/svc/net`, owning device-mgr's `net` class, an interface and a DHCP lease on each NIC, `interfaces.tsm`; `test-qemu`'s NIC checks on the server, a restart leasing both again, links read down and up past the retries) — **Part B built**; **Part C detailed 2026-12-11** (a socket its own channel, answered at once with its outcome its first message, 20 at once until `TODO(server-fanout)`, now Phase 9's; sockets and names as paths under `/dev/net`, a name a TSM1 table; a session connects out, listening the `net-listen` grant; our own resolver; `libnet` and four commands; the gate against an echo server, a DNS server and a forwarded port on the host); **C.1 built 2026-12-11** (`rsproto-net-ops.md`, `0x12xx`; `netstack`'s sockets, a channel each, 20 at most, a held request's answer offered until sent; `libnet`, moved up from C.3; `test-qemu` connecting to an echo server, listening for the host through a forwarded port, refused `REFUSED`, capped `TOO_MANY`); **C.2 built 2026-12-11** (`dns/<name>.tsm` and `dns-via/`, held at most 6 s across the lease's servers, a TCP retry, aliases, a cache of 64; answers parsed by smoltcp's DNS wire types; `test-qemu` resolving through the host's DNS server, the TCP retry booted); **C.3 built 2026-12-11** (a session's `/dev/net`, `netstack`'s session endpoint derived and minted before its NICs; the `net-listen` grant binding the route `service-mgr` now hands the broker, a declaration's `routes`; `net`, `lookup`, `ping` and `connect`; `test-interactive` in a session, a restart included) — **Part C built**; **Part D detailed 2026-12-12** (`std::net` over Part C's protocol, `libnet` the seventh crate `std` stands on; a socket two threads share handed over on a doorbell; a loopback interface, `127/8` never sent by a NIC, a listener on one address and port 0; name servers in netstack's `/system/network.toml`, the test image's naming the gate's; the gate a `std-net` test port, the maintainer's calls); **D.1 built 2026-12-12** (a loopback interface at `127.0.0.1/8`, a `Nic` whose port hands its frames back, `127/8` never sent by a NIC; `tcp-listen` and `udp-bind` on one address, and port 0; `/system/network.toml`'s `[[dns]]` asked before the leases', the test image's naming the gate's; boot-probe over loopback and through a plain `dns/`); **D.2 and D.3 built 2026-12-12** (`libnet` the seventh crate `std` stands on, a doorbell ending a held request's wait, a reply kept for another's ending it too, `Error::LATE`, a held write asked again only by its own bytes, peeks; `std::net`'s `TcpStream`, `TcpListener`, `UdpSocket` and `lookup_host`, a socket two threads share led by one and followed by the others; the `std-net` test port in `test-qemu`) — **Part D built**; **Part E detailed 2026-12-13** (`fetch`, a port of our own on `ureq` 3 over `std::net`, rustls 0.23 with `rustls-graviola` and Mozilla's roots as `webpki-root-certs`; `getrandom` 0.4.4 vendored with an arm over `std::os::nitrox::random::fill`, which our `std` gains; added authorities projected read-only into `/system/tls` from the packages' `tls/`, the test package's the gate's; `ureq` vendored so a body cut short is an error; the gate three `openssl s_server`s on the host, TLS 1.3, TLS 1.2 and an authority no image trusts, and a fetch in a session's namespace; the maintainer's calls, three made again after the review); **E.1 built 2026-12-13** (`getrandom` 0.4.4 vendored with an arm over `std::os::nitrox::random::fill`, new in our `std`; `std-random` holding it, two buffers and a refusal with no generator; what the ports link held to `ports::CRATES` for the licence check); **E.2 built 2026-12-13** (`fetch`, 2.2 MB at the ports' `release-small`, in every image; `ureq` vendored, a body cut short refused; `/system/tls` profile-server's fourth projection, bound wherever the manual is; host tests against servers of their own); **E.3 built 2026-12-13** (`test-qemu` fetching from three `openssl s_server`s, TLS 1.3, 1.2 and an untrusted authority, by name and refused by address, `-o`, and from a `libsession` namespace; boot-probe handed the profile server's endpoint by a new `profile` key, the root left without `/system/tls`, the maintainer's call; `test-interactive`'s session lists `/system/tls`) — **Part E built**; **Part F detailed 2026-12-13** (the laptop's chip read under FreeBSD, `10ec:8168` rev `0x12`, XID `5c8`, MSI beside MSI-X; a clean room, the maintainer's call: an agent's description of the chip from Linux's and FreeBSD's drivers, `docs/reference/rtl8411b.md`, the driver written from it alone, Linux's microcontroller program left out; FreeBSD's bring-up only, Linux's steps added one build at a time if the laptop needs them, the maintainer's call; a Tier 1 `rtl8168` driver on plain MSI, every step that can fail before the chip is started, a watch thread, its bring-up host-tested as a script; F.4's next step chosen by what the log says); **F.3 built 2026-12-13** (`kernel/src/drivers/rtl8168/`, from the clean room's description alone; attach failing first, FreeBSD's start order, MSI masked while handled and the status read again at the unmask, a watch thread; `Mmio`'s byte and halfword accesses, PCI's link power saving and read request; host-tested, 25 controls); **F.4 done 2026-12-14** (the laptop booted the live stick, claimed the RTL8411B over MSI, took a link and a lease, and fetched `www.google.com` over HTTPS, on the first stick; the chip's open questions it answered written back into `rtl8411b.md`) — **Part F built**; **Part G's Miri run triaged 2026-12-14** (the kernel and the job's thirty-four userspace targets: no undefined behaviour in either model; `memory_object`'s freed-frame test, which had failed a nightly run on Miri's reuse of an address by chance, ignored under Miri; the kernel's integer-to-pointer casts at Phase 7's 41); **the Definition of Done checked 2026-12-14**: the laptop's fetch, the same fetch and `std::net` in `test-qemu`, and Miri — **Phase 8 complete** |
| 9 — The browser | [phase-9-browser.md](phase-9-browser.md) | ✅ **complete 2026-12-18**; **detailed 2026-12-14**: eight parts, A–H — programs and heaps past their limits, a loader that reads the image where it lies and a `std` program's heap on lazy anonymous memory, memory objects staying committed; waits past the wait width, a readiness call for any waitable, one-shot, with netstack its first user; a window for a `std` program, our native crates linked beside `std`; Blitz on Nitrox, Stylo vendored with its arm, the fonts gaining serif and oblique faces; the browser, `nxweb`, a `libui` window around Blitz's document with our HTTPS client and navigation, held by a gate against a site on the host; the laptop; JavaScript through Blitz's Boa layer, a stretch; Miri at the end. Blitz over the 2026-07-20 plan's own layout engine, JavaScript a stretch, native crates beside `std`, memory objects committed with a `std` heap lazy and per-process limits deferred, and readiness for any waitable (the maintainer's calls); **Part A detailed 2026-12-14** (`/proc/memory` and a process's own peak; a loader reading through an interface, each segment lazy past its file bytes, the `KVec` gone; the file pages made at load bounded by the image; `libheap`'s lazy source for `std`, size classes to 64 KiB, zeroed allocations unwritten, growth in place above the classes, an anonymous unmap never refused for memory; `std-big` in `test-qemu`); **Part A built 2026-12-14** (`/proc/memory` and a process's peak, the gates' machine 110 MiB free; the loader through `Image`, segments lazy past their file bytes, at most 64 `PT_LOAD`s, spawns 30 % faster; an anonymous unmap in batches of 64, `libheap`'s lazy source for `std`; `std-big` and eight controls, a boot each); **Part B detailed 2026-12-15** (`sys_handle_watch`, a one-shot watch in its object's wait queue posting `Ready` with the server's key, ended with its handle, an eviction counted a drop; netstack's sockets watched, 128 of them at about 200 KiB each; `libnet`'s open retrying the kernel's refusal of a ninth forwarded lookup, its name lookup for 12 s; 100 connections at once in `std-net`, and the test kernel dropping every 16th `Ready`); **Part B built 2026-12-15** (`sys_handle_watch` and `Ready`, a watch named by its handle and ended by its `Closed`, an eviction counted a drop; netstack on its queue with 128 sockets; `libnet` retrying a refused lookup; 100 connections at once in `std-net`, boot-probe's watches, six controls over five boots); **Part C detailed 2026-12-15** (`libkern`'s `beside-std` feature leaving its `mem*` to `std`'s copy, which only a port may name; `std::os::nitrox::namespace::root()`, borrowed as a `libos` `Ref`; each launcher entry staged in the package that ships its program; `std-window`, a test port's `libui` window, run from the shell in `check-terminal` and sampled from a screendump); **Part C built 2026-12-15** (`beside-std` and `std::os::nitrox::namespace::root()`; each launcher entry in its program's package; `std-window` drawing, taking a click and a key and closing in `check-terminal`; four boots and eight other controls); **Part D detailed 2026-12-16** (Blitz 0.3.0-beta.7 pinned; Stylo and `anyrender_vello_cpu` vendored, the render pinned to AVX2; fourteen MPL-2.0 crates by name; seven DejaVu faces, every bold a face and every face staged; the test live root's own ceiling of 80 MiB; `blitz-render`'s page in `test-qemu`, its hash the host's, as the spike found on the guest); **Part D built 2026-12-16** (Stylo and `anyrender_vello_cpu` vendored with a change each; Blitz 0.3.0-beta.7 and 233 crates for the ports, 14 MPL-2.0 by name with their notes; `cargo xtask licences`; ten DejaVu faces in `/system/fonts`; `blitz-render`'s page in `test-qemu`, the guest's hash the host's at AVX2, three boots, a fourth measuring the levels, and eight other controls); **Part E detailed 2026-12-16** (`nxweb`, a `libui` window around Blitz's document, seven fetching threads ringing its loop, six for a page's resources, a cache, a history and a cookie jar of its own for the window's life; `libhttps` and `libpage` moved below `fetch`, `blitz-render` and `nxweb`; no crate added; the desktop's scrollbar; `check-web`, boot-probe running `nxweb` against a site on the host, each page held to the host's render, a link through a redirect, a scroll, Back, and a form posted once over HTTP with its cookies, the maintainer's calls); **Part E built 2026-12-16** (`libhttps` and `libpage` moved and grown, `ureq`'s second change reverted; `nxweb`, 10.8 MB, in every image with a launcher entry; `check-web`, each page the host's render by hash and on the screen, fifteen controls a boot each; the live roots 56 and 75 MiB); **Part F done 2026-12-17** (the live stick on the laptop: everything on the list held, but Blitz dropped a picture in a `display: table` box, as MediaWiki places its diagrams and every thumbnail; `blitz-dom` vendored with anonymous table rows and cells and captions, the maintainer's call; a second stick found text under floated pictures that came late, fixed in `blitz-dom` too; Wikipedia's *Appearance* menu is its scripts'); **Part G detailed 2026-12-17** (Blitz's script layer from the commit beta.7 was published from, Boa's engine, parser and `regress` vendored with ICU's pins moved and a deadline; scripts on by default behind a `JS` switch, 2 s a script, `fetch()` asynchronous and held to the page's origin, `document.cookie` without `HttpOnly`, and storage for the window's life, the maintainer's calls; `check-web` holding a page its scripts build, a looping script stopped, and Preact's TodoMVC with a todo typed; the test live root's ceiling 88 MiB; after review, `fetch()` held to the origin at every redirect, one deadline a turn of the window's loop); **Part G built 2026-12-17** (Boa with a deadline, `regress` reading it, a stopped module a throw; the layer's `fetch()` asynchronous and held to the origin, `document.cookie`, storage, muted errors; `nxweb` 15.97 MB with scripts on behind its `JS` switch, a page waiting for its scripts as its navigation; `check-web` holding a scripted page, the switch, a script and a module stopped, and the TodoMVC with a todo typed, six controls a boot each; the ports at 312 crates; the live roots 62 and 82 MiB); **Part H's Miri run triaged 2026-12-18** (the kernel and the job's thirty-four userspace targets, and under Tree Borrows the kernel, `libheap`, `libos` and `libkern`: no undefined behaviour in either model, no test ignored in the phase; the kernel's integer-to-pointer casts at Phase 8's 41; `libnet`'s tests' `unsafe` run by name, and the job's reason for leaving it out corrected); **the Definition of Done checked 2026-12-18**: the laptop's pages, `check-web` under KVM, and Miri — **Phase 9 complete** |

**Phases 5–9 were shaped in two passes.** The 2026-08-25 pass split what remained of Phase 4's
open-ended list into a portable runtime, networking, and the browser. The 2026-09-10 pass put
**bare metal and USB in front of them**, because everything built so far has only ever run
under an emulator and every later phase inherits that ambiguity — a `std::thread` bug and an
interrupt-routing bug look identical from userspace. See the decision log for both.

**Two items sit between Phase 5 and Phase 6, and they are not renumbered** (2026-09-17). The
phase numbers appear throughout the decision log, which is append-only, so shifting USB to 7
would make every historical reference wrong to save a tidier table. The order is what matters and
the table states it:

1. **The desktop refresh.** A polished UI was designed outside the codebase
   ([`docs/design/nitrox-shell/`](../design/nitrox-shell/)) and
   [desktop-refresh.md](desktop-refresh.md) adopts it. **Its own document rather than a
   milestone of the display arm**, which is complete at M15: appending live work to 5,300 lines
   of ticked boxes buries the one thing still owed. **It comes first
   because the administration tools are UI surfaces**, and building them against the old look to
   restyle them afterwards is the thing this project's standing rule forbids — the admin phase
   also contains an unanswered display question of its own (a prompt the compositor trusts).
2. **Administration** — views (running a program with more, or later less, visibility than its
   session), a general device manager, storage, accounts, services, power, and the log.
   [`administration.md`](administration.md) was scoped on 2026-09-22; its closing slice is the
   installer becoming the broker's first client, because a broker with no consumer is the state
   Part H.1 was fairly criticised for.

Then Phase 6. The signal that would reorder this: if the admin work turns out to need frequent
iteration on real hardware, USB is what makes that cheap — the laptop has no network and no USB,
so today the only way to get anything onto it is a reinstall from a stick.

**Before Phase 6 is built, five small items** (2026-10-01, the maintainer's direction): the grace
period for `with`, blank table cells for `null`, a model and serial column in `disk --list`, the
build's commit shown at boot, and which output is a diagnostic. They came out of installing on the
laptop, and [`laptop-polish.md`](laptop-polish.md) plans them, with a part and a gate each. **All
five are built** (2026-10-02).

**Written down so it is not lost** (the first of these is now scheduled; see the table):

- [administration.md](administration.md) — views and the `with` command (the capability-system
  answer to `sudo`: a program run in a namespace with more visibility, never "as" another user), a
  general device manager with coldplug, `/storage` and auto-mount, accounts, services, an orderly
  shutdown, the clock and the log. **Scoped** on 2026-09-22 into seven parts,
  A–G, and next after the desktop refresh. It exists because Phase 5 Part H's installer is its
  first client, and an installer built without a destination is one that gets replaced.

**Subproject plans** (detailed breakdowns that hang off a phase):

- [shell-coreutils-plan.md](shell-coreutils-plan.md) — the typed shell + coreutils (a Phase 4
  subproject; assumes the Phase 4 CLI substrate prereqs are built first).
- [display-arm-plan.md](display-arm-plan.md) — the compositor, toolkit and applications
  (a Phase 4 subproject; Milestones 1–15, complete).

## Current status

- **Phase 0 (Foundation):** ✅ complete — kernel boots under QEMU+OVMF and renders a framebuffer
  boot screen. See the Phase 0 deviation notes.
- **Phase 1 (Kernel substrate):** ✅ complete — memory foundation, kernel diagnostics, paging +
  `AddressSpace`, the ELF loader, user-memory-access discipline, the handle table, the
  kernel-object substrate, threading + the context switch, the syscall fast path, the first
  userspace process, and the full syscall surface (handles, memory objects, clocks/timers,
  `sys_wait`, notifications, IPC with handle transfer, spawn + lifecycle, `sys_thread_create` +
  supervised exception suspend/resume).
- **Phase 2 (Filesystem and namespace):** ✅ complete (2026-06-26) — boots Limine → kernel/PCI →
  init → ext4 mount (userspace fs-server) → demand-paged reads → a live `eshell>`. Slice 10 (FAT,
  read-only) deferred to Phase 4.
- **Phase 3 (Service ecosystem):** ✅ complete (2026-07-21) — the kernel-first and userspace-runtime
  bands, the service-ecosystem machinery (service-mgr + supervision, RS startup protocol,
  path-based ELF spawn, RW ext4, the auth/session login chain, logging + profile servers), and the
  Definition-of-Done clauses (libstream + typed-log demo; the `/proc` scheduler-stats surface). The
  remaining backlog services are consumer-driven and defer to Phase 4. `std` is a serious
  compatibility target (2026-07-20 std stance).
- **Phase 4 (a usable windowed desktop):** ✅ **complete (2026-09-10)** — a release image
  reaches a graphical greeter, a login starts a session, and `nxterm`, `nxfiles` and `nxedit`
  run with menus, dialogs, a file chooser, syntax highlighting, scrollbars and a clipboard
  between them, held by six gates. The Definition of Done was written on the day it closed and
  is in [phase-4-desktop.md](phase-4-desktop.md); the phase's title used to end "→ browser,
  networking, sysadmin", and those three are now Phases 7–9.
  - **Substrate hardening** (the concurrency-review gate into Phase 4) — ✅ done (Parts A–F, F1–F12
    fixed; decision log 2026-07-21).
  - **Floating-point + SIMD enablement** — ✅ done (Parts A–D; per-thread XSAVE, hard-float userspace
    target `x86_64-unknown-nitrox`, proven in ring 3; decision log 2026-07-21, PR #110).
  - **CLI substrate prereqs** — directory ops, `Value` collection types, and the stdio/pipe
    convention (plus the `parent`/`child` retirement into a conforming test harness) — ✅ done
    (2026-07-23/24). See [phase-4-desktop.md](phase-4-desktop.md) → "CLI substrate prereqs".
  - **The typed shell + coreutils subproject** — ✅ complete, from 2026-07-24. **Milestones 1,
    2, 3 and 3.5 complete**: the coreutils, the `nxsh` interpreter, and the shell as the
    login leaf (2026-07-31). **Milestone 4 — language completeness — planned 2026-08-04**
    from an audit of the built language against the design doc (now v1.2); it carries one
    kernel item, `sys_process_terminate`. **Milestone 5 — what using it asked for —
    2026-09-10**: a call can be an argument (`shell-nested-call` resolved, and with it a
    precedence bug in argument lists nobody had found), and §11c's tab-completion baseline is
    built. Tracked in [shell-coreutils-plan.md](shell-coreutils-plan.md).
  - **Substrate gaps it surfaced** — exit-time handle reclamation, the wall clock, and file
    truncate — all ✅ (2026-07-24). See [phase-4-desktop.md](phase-4-desktop.md) → "Substrate
    gaps surfaced by the coreutils subproject".
  - **The display arm** — ✅ **complete (Milestones 1–15, 2026-09-10)**. (**M1–M4**: pixels + the gate 2026-08-05,
    a client with a surface 2026-08-06, input end to end 2026-08-10, the widget toolkit
    2026-08-11. **M5 — the GUI terminal — ✅ complete (2026-08-13)**: Part A (terminal semantics —
    `libterm`'s parser, grid, render and encoder, plus the blend that unblocked antialiasing)
    and Part B (`nxterm` itself: window, chrome, scrollback, key repeat, and the display gate's
    third region) both landed 2026-08-12, and Part C — the tty server's second backend, with
    `nxterm` hosting a real `nxsh` — on 2026-08-13, closing M5. **M6 — window management — ✅
    complete (2026-08-20)**: Part A (placement, restacking, move damage and the initial-configure
    handshake), Part B (the manager seam and four of its five events), Part C (popups positioned
    by their creator and clipped to the screen) and Part D (the spec). **M7 — the graphical
    session — ✅ complete (2026-08-25)**: Part A (text field and list view, window titles), Part B
    (`libsession`, the session core both columns share), Part C (`auth-service` at `/svc/auth`),
    Part D (`desktop-session-mgr`, the greeter, and `check-login`), Part E (`desktop-shell` — top
    bar, applications modal, per-application namespaces, window management) and Part F (`nxterm`
    launchable, with an environment). Its prerequisite outside the display arm,
    [test-path-retrofit.md](test-path-retrofit.md), landed first — which is why the whole
    milestone is proved on a **release** image by `cargo xtask check-login` rather than by a
    harness build.)
    **Re-scoped 2026-08-12** after a gap surfaced while planning Part C: nothing said who logs a
    *graphical* user in or spawns the desktop shell. That column is specified now in
    [docs/architecture/graphical-session.md](../architecture/graphical-session.md), and the milestones above
    M5 changed shape — M6 is window management, **M7 is the graphical session** (new), M8 is
    desktops and the overview — **detail-passed 2026-08-26**, six parts plus minimize, with the
    desktop lifecycle, sticky windows and windows-on-no-desktop settled. **M9 (new, 2026-08-26)
    is window decorations and interaction** — drag-to-move, maximize, snap to edge and corner —
    inserted ahead of applications because an interactive drag needs somebody to own a grab
    region, so decorations are snap's prerequisite rather than polish after it.
    **Detail-passed 2026-08-27**, six parts, with five governing decisions settled: decorations
    are **client-side** in `libui` (server-side would make "the window's rectangle" stop meaning
    "the client's committed buffer" everywhere geometry is computed), the compositor owns the
    drag and the shell owns what a drag *means*, resize **commits on release** rather than per
    motion, close asks the client and the shell can insist through a new `Manage::Close`, and
    `nxterm`'s `Configure` brings **real scrollback reflow**. **M10 is applications and
    drag-and-drop between them** — detail-passed 2026-08-30, six parts, with five governing
    decisions settled: a drop carries a **path** rather than a handle (a refused handle transfer
    has no clean owner, and a consumer that cannot open a path reports its own error), the
    acceptors a window declares are **ports in waiting** so a future port is a second carrier
    rather than a second feature, drop *regions* are the client's and cost nothing in the
    protocol, the match is **declared rather than queried** (superseding the composition model's
    live `QueryCaps`), and both applications ship **thin**, with M12 named to hold the rest. M11
    is themes and visual polish; **M12 is applications, deepened** — tabs, undo, find, file
    operations.
    **Built since: M8 — ✅ complete (2026-08-26)**, desktops, the overview and the bottom bar;
    **M9 — ✅ complete (2026-08-28)**, client-side decorations, interactive move, close,
    `Configure` with real reflow, edge resize and snap. **M10 — ✅ complete (2026-09-01)**, in five parts:
    `libfs` (A), the file browser `nxfiles` (B), the text area the toolkit had deferred four
    times (C), the editor `nxedit` with `Desktop::Open` (D) — a client naming a *path* for the
    shell to open, because an application holds no authority to spawn — and **drag-and-drop
    between the two (E)**: `DeclareAcceptor`, `StartDrag`, `Dropped`, and a compositor that
    highlights what would take a payload.
    **There is no Part F**: the details pass counted six, and the sixth — graduating
    `display-substrate.md` — was retired as "not a part" and paid off under M9's account on
    2026-08-30, where the debt belonged.
    **M11 — ✅ complete (2026-09-01), in five parts**: `xtask preview`, which renders the
    toolkit's reference on the host so a judgement about how something looks costs a second
    rather than a boot (A); one `Theme` in `libdraw`, where the compositor and the toolkit can
    both reach it (B); that theme read from `/home/theme.toml` and handed to each application on
    the setup record it already gets (C); **the UI font stopping being a terminal font** (D) — two
    font roles, a proportional face for every label and the fixed-advance one kept for the grid;
    and **the polish passes** (E) — ten batches over three rounds of maintainer feedback, from a
    light palette measured off a reference desktop to desktop previews in the overview. **Part F,
    the control panel, was not built** — the list finished and it had not started, and a settings
    application arriving instead of a finished polish list was named as the wrong trade before
    either existed. It is **trigger-gated** rather than rescheduled; see below.

    **What the polish passes actually found**: most of rounds two and three were *defects*, not
    taste — an applications menu whose rows could not be clicked, a scrollbar built with no
    pointer handler, an editor that exited when launched from the menu, a window that had no way
    to ask where it should appear. Polish is the first time a system is used the way a person
    would use it, and that is what surfaces those.

    **M12 and M13 were scoped 2026-09-01**, when M11's list emptied into things that were not
    polish. **M12 — applications, deepened**: application depth (tabs, undo/redo, find, file
    operations and the confirmation dialogs that make it the first *application* to create a
    `Role::Dialog` — **Part A landed 2026-09-01**: `nxedit` asks before discarding, `libui`
    grew `window::Child` for the windows an application opens beside its main one, the shell
    places dialogs, and the taskbar's insist became a second click rather than a two-second
    timer, because a client asking its user a question is indistinguishable from a wedged one;
    **Part B landed 2026-09-02**: `nxfiles` grew File and Edit menus over five operations, a
    prompt shared by the four that need a name, a delete that asks first, and drag-and-drop
    *within* the window — which the compositor could not have carried, since it skips the source
    window when it looks for a drop target. Cut and paste are filed for Part E rather than built,
    because a pair that holds something between two gestures is a clipboard; **Part C landed
    2026-09-02**: undo and redo grouped by word, line, deletion run, movement and save — the
    grouping being the decision rather than the stack — plus find, sharing the very field the
    save-as prompt uses; **Part D landed 2026-09-02**: a `tab_strip` widget both applications
    wanted at once, and the line each had to draw between what a window holds and what a buffer
    or a pane does),
    **copy and paste** — a clipboard *resource server* whose endpoint is a namespace binding,
    because "anything running may read what you last copied" is ambient authority; **Part E
    landed 2026-09-02**: `clipboard-server` holds a kill ring, `/dev/clipboard` is bound into
    both session columns and into every application namespace the shell builds, `libterm` grew
    the selection M5 deferred — a pair of absolute positions that follows a rewrap through the
    same map the cursor does — and `clip` puts the ring either side of a pipe, which is what
    caught `StreamFlags::TEXT_FALLBACK` having been written for four milestones and read by
    nothing — and
    **images**, decoding PNG in the guest so that a wallpaper is a file a person supplies rather
    than one the build ships; **Part F landed 2026-09-02**: `libdraw::png` decodes every colour
    type at depth 8 and refuses the rest by name, inflate is `miniz_oxide` — taken by the
    procedure the plan named, building it for the custom target before agreeing to it — and the
    wallpaper is a `Role::Panel` with a zero reservation, which is bottom-most, unfocusable and
    claims no work area without any protocol change. **M12 is complete.** **M13 — the compositor's feel**: the shadow buffer first (with a
    measurement in front of it), then alpha, then the drop shadows and translucency that both
    wait on it. **Part A is done** (2026-09-03): the measurement it opened with disproved its own
    rationale twice — the aperture is not uncached, and the background fill was not where a frame's
    time went — and the second wrong answer led to the one that was, a row-wise `memcpy` in
    `blit_clipped` where the two formats match. Composing off-screen now *also* runs 3.7× faster
    than painting the aperture did, by a mechanism the plan never named. **Part B is done** too
    (2026-09-03): `libdraw` has an alpha channel, opt-in as `ARGB8888`, after the two cheaper
    answers were tried — shadows need no substrate, and per-surface opacity dims a panel's text
    along with its ground. Opaque surfaces keep Part A's row copy. **Part C closes the milestone**
    the same day: windows and menus cast shadows, and the overview is a translucent surface over
    the live desktop rather than an opaque one redrawing it. **M13 is complete.** The order is load-bearing — the shadow buffer makes alpha cheap, and shadows
    without it would enlarge the flicker they sit on.
    **M14 — the applications, and what a menu is** — detail-passed 2026-09-03 from the
    maintainer's list after living with the desktop, with the north star stated as a comparison:
    the three applications should be about equivalent to the versions of GNOME Terminal, Text
    Editor and Files that ship, which is a bar anyone can check against a machine they own. **Nine**
    parts, built F, H, A, B, C, D, E, I, G — H split out of F when costing showed desktop entries
    cross the namespace, and I split out of E on 2026-09-09 because "the scroll wheel" reads like
    a terminal feature and is a vertical slice through the input path. Five governing decisions — an
    application is a thing that *says* it is one (desktop entries, because "is this graphical?"
    cannot be read off a binary), an accelerator is declared once so its label and its binding
    cannot drift, the file chooser is a widget over a listing rather than a browser inside a
    toolkit that may not make syscalls, Quit means every window, and a single click selects while
    a double click opens. **Part F is done** (2026-09-03): the three labels capitalised — the capital
    in `desktop_label`'s *fallback*, because a desktop can be renamed and title-casing a name a
    person chose would be the shell editing their text — and the cursor's tail redrawn against
    MATE's pointer, measured off a screenshot rather than argued about, after three attempts that
    changed the wrong thing. **Part H is done** (2026-09-04): the applications modal lists desktop entries — a
    package declaring which of its programs are applications and what to call them — projected at
    `/applications` by the profile server the way `bin/` is projected at `/bin`, because "is this
    graphical?" cannot be read off a binary. **Part A is done** (2026-09-04): a drop-down menu is
    a value in `libui` — items with chords, separators, per-item availability and the arrow keys —
    and all three applications took it, the editor gaining a menu bar it had never had, above its
    tab strip. Decision 2 became true rather than aspirational in the same change: `accel_match`
    routes a chord through the table the popup draws, so a label and its binding are one
    statement. The smaller half is that rows which used to be refused *after* being chosen are
    greyed before. **Part B is done** (2026-09-04): `nxterm` grows tabs, each with its own
    grid, scrollback and shell, opened with `Ctrl+Shift+T`; then all three applications open second
    top-level windows, which the protocol has allowed since M2 and nothing had done — the "shape of
    every `main`" conversion the toolkit doc has had a trigger for since M12 Part A, done uniformly
    because a first window kept as the loop's own would take the rest with it when closed. Quit
    means every window, asking each exactly as its own close button asks. The same change turned up
    a real drag bug that had been dismissed as a gate flake twice. **Part D is done** (2026-09-08) in eight batches: the browser sorts and hides
    (and `libui`'s menus learned to show what they are set to), a single click selects while a
    double opens per decision 5, a typeable location bar, one dialog slot in place of a copy of
    the hosting code per dialog, Properties, a sidebar of common locations, and finally
    multi-select with cut, copy and paste over a new `CLIP_KIND_PATH` — whose **verb rides on the
    wire**, because a browser remembering its own pending cut would move files for itself and copy
    them for every other window. Two of the eight were not on the list: a delete confirmation that
    turned out to have existed since M12, and a listing row that lit whichever chrome shared its
    number. **Part C is done** (2026-09-04):
    a file chooser in `libui`, one tree for both Open File and Save As, rendering over a listing the
    application read — decision 3 held without an exception, so `libfs` grew the sort that keeps two
    directory views from disagreeing about what "newest" means. Save As changes what the buffer
    *is* rather than prompting for a destination, which is what makes the tab's label, the unsaved
    marker and the next `Ctrl+S` follow it. **Part E is done** (2026-09-09): Find and Clear Scrollback in the terminal,
    Select All in both, Replace and Go to Line in the editor, and double- and triple-click
    selection through the click tracker Part D built. Two of its seven boxes were not what they
    read as — an unsaved-changes prompt that had existed since M12, and "the scroll wheel", which
    turned out to be a wire-format change and left as Part I. **Part I is done** (2026-09-09): the
    input path grew an axis and a clock in one widening of `PointerEvent` — the IntelliMouse knock
    in the PS/2 driver, a `Logical::Wheel`, `POINTER_WHEEL` records routed to the window under the
    pointer, and `libui::Element::on_wheel`, which is a handler of its own precisely so a widget
    that merely tracks the cursor cannot swallow a scroll it has no opinion about. Two deferrals
    closed with it: `press-time` (the kernel's interrupt stamp now reaches a client, so nobody
    reads a clock at delivery) and `scroll-grab` (taking hold of a scrollbar thumb no longer moves
    it). **Part G is done** (2026-09-09), and with it **M14 is complete**: syntax
    highlighting, wanted as a stretch and promoted the same day it was costed, because reusing
    `nxsh`'s lexer does not work (it is fallible, and parser-mode-driven, while a highlighter must
    be total over text that is not a program yet) and the table-driven scanner that replaces it
    makes each further language a table rather than code — nxsh, TOML, Markdown and Rust. Its
    enabling half was worth having alone: `libui` could draw text in exactly one colour before
    this, so `Node::Ink` is a wrapper that colours a whole subtree, and `Theme` grew six
    `syntax_*` entries — the one place M11's "not a colour of its own" rule does not apply, since
    a keyword and a comment cannot be derived from a window's ground. It also settled `.nx`, which
    `shell-language.md` had called "a placeholder, not a real decision" since it was written. **The control panel is trigger-gated**
    rather than scheduled: when settings outgrow a hand-edited file. (Desktops and the applications milestone — M8, and what is now M10 — were
    rescoped 2026-08-21 when durable window-to-window wiring was cut; the milestone numbered 9 on
    that date is today's M10. See the decision log.)
    Design in
    [docs/architecture/display-substrate.md](../architecture/display-substrate.md) +
    [docs/architecture/ui-composition-model.md](../architecture/ui-composition-model.md);
    build order in [display-arm-plan.md](display-arm-plan.md). Milestone 1 is the test
    gate: the compositor composites a known scene and host and guest agree on the hash.
  - **Pre-CLI substrate hardening** (the deferral audit, 2026-07-24) — ✅ done: trustworthy
    deferral docs + CI running the QEMU gate; the demand-fault path (fill cookie, read-ahead,
    blocking second faulter, shared file-backed text); fs/ext4 completeness for M2; and the
    now-triggered hygiene items.
    See [phase-4-desktop.md](phase-4-desktop.md) → "Pre-CLI substrate hardening".

- **Phase 5 (Bare metal):** ✅ **complete (2026-09-17)** — the first phase whose goal is a
  machine rather than a feature. Target: an Acer Aspire A315-51 (i5-7200U, 6 GB, 1 TB SATA),
  whose hardware was surveyed before the plan was written; the details and what each row means
  for Nitrox are in [phase-5-bare-metal.md](phase-5-bare-metal.md).
  - The order is **MSI → an on-screen kernel console → a live image → a hardware report → the
    laptop's own resolution → the first boot → cache attributes → the installer**, and all but
    the last three land under existing gates before the machine is plugged in.
  - **Part A (MSI) is complete, 2026-09-11.** AHCI acquires its interrupt over MSI with INTx
    kept as the fallback; `install_pci_irq` became the `ArchIrqInstall` trait at its second
    consumer; PCI gained a capability walk, a config-space window that outlives enumeration,
    and the bus-master and INTx-disable bits nothing had ever set. `test-qemu` adjudicates
    which path the driver took, because the boot passes either way.
  - **Part B (the on-screen console) is complete, 2026-09-14.** Everything COM1 receives —
    `kprint` and `sys_kprint` alike — is drawn on the framebuffer from the first line of
    `kernel_main`, in an embedded Terminus face, until the first `/dev/framebuffer` handout; a
    panic or fatal fault takes the screen back. `cargo xtask check-fbcon` boots with
    `-serial none` and reads the boot, the hand-over and a panic back off the screen as text.
  - **Part C (the live image) is complete, 2026-09-14.** `init.toml` grew `[[bind]]`, which took
    the last build-mode `cfg` out of `init` and closed the test-path retrofit; a Limine module after
    the initramfs is a RAM-backed block device with its own completion interrupt; and
    `cargo xtask image --live` carries the release root as `root.img`, mounted by the same
    `fs-server-ext4`. `check-live` boots it as a USB stick with no disk; `check-images` holds it to
    the release image but for one manifest line.
  - **Part D (the hardware report) is complete, 2026-09-14.** Every boot logs what it found — the
    bootloader handoff, the CPU, every ACPI table and MADT entry (type-9 CPUs now counted), each
    PCI function's capabilities, and one line per function saying whether a driver claimed it,
    declined it and why, or none matched — and says `console: no UART at COM1` rather than failing
    a self-test. The live image's menu has a report entry whose `cmdline: hwreport` holds the log on
    the screen a page per key before `init`. `test-qemu` asserts QEMU's answers; `check-report`
    chooses the entry with no serial port and reads the pages.
  - **Part E (the laptop's resolution) is complete, 2026-09-15.** The desktop takes its size from
    the screen: a `/dev/draw/screen` leaf, the shell and the greeter sized and centred from it, and
    the wallpaper filling a 16:9 screen. Every gate that boots a screen boots 1360×768 — QEMU shears
    the laptop's 1366 — while `test-qemu` keeps 1280×800, and `check-resolutions` runs the display
    gates at five sizes on demand. A padded stride stays with the host tests.
  - **Part F (the first boot) booted on 2026-09-15**, at the first attempt and with no change to
    the image: the report's four pages read off the laptop's own screen, a login, and a desktop.
    Every fact the plan said to compare matched, including the padded pitch and AHCI over MSI with a
    real disk behind it. Two surprises: the trackpad works (the firmware puts it on the i8042's
    auxiliary port, so the PS/2 driver drives it — the plan had said Phase 6), and **redrawing the
    whole screen is slow**, in proportion to area, which is Part G's trigger firing. **Part F closed
    2026-09-16**, once Part G made the screen fast: the desktop runs on the laptop from a USB stick,
    with a login from its own keyboard, `Super+A`, and `nxterm` running a shell — the phase's
    definition of done but for the disk it boots from, which is Part H.
  - **Part G (framebuffer cache attributes) is complete, 2026-09-16: 54 MiB/s → 2451.**
    The kernel programs its own cache-policy table on every CPU; `mm::Caching` travels from the
    object through the VMA to the page flags; the framebuffer aperture records write-combining
    once, so `/dev/framebuffer` mappings ask for it as the bootloader's mapping always did; and a
    compositor with no shadow buffer refuses to serve, because composing into write-combining
    memory reads it back. QEMU shows the configuration and cannot show the cost, so the laptop
    judged it: a full screen in 1632 us where it took 72930, within 1.2x of the bootloader's own
    mapping, and a desktop that is no longer painful.
  - **Phase 5 closed 2026-09-17.** The laptop boots Nitrox from its own internal disk, installed
    by `nxinstall` from a live stick, to a greeter and a terminal — every clause of the phase's
    Definition of Done. Six things the machine found that QEMU could not are listed in
    [phase-5-bare-metal.md](phase-5-bare-metal.md); three are left open and recorded rather than
    fixed, the largest being that `copy` and `remove` are slower on real storage than the disk
    accounts for (`TODO(fs-throughput)`, undiagnosed — the measurement comes first, as it did in
    Part G where the plausible explanation was wrong).
  - **Part H.2 (a filesystem the size of the disk) is complete, 2026-09-17.** Allocation reaches
    every block group, `fs-server-ext4::mkfs` lays out a filesystem for the partition, and
    `nxinstall` fills it file by file rather than copying sectors. Confirmed on the laptop by
    writing about 180 MB where the old install held 112 MiB.
  - **Part H.1 (the installer) is complete, 2026-09-16: the system installs itself.** The live
    image carries the ESP an installed machine boots from as a module on its installer entry
    alone, `libgpt` writes the target's table, and `nxinstall` — an ordinary Nitrox program with
    no authority of its own — refuses anything that is not a whole disk, requires the disk's
    identity typed back as an *argument* (nothing in this system reads a terminal), and copies the
    two sources it finds by what they contain. `cargo xtask check-install` drives the whole path a
    person takes on the laptop and then boots the written disk alone to a greeter. H.2 owes the
    filesystem the size of the disk: what is copied today is the live root, and the ext4 writer
    still allocates in block group 0 only.
  - **The laptop boots Nitrox from its own disk, 2026-09-17** — the phase's definition of done.
    `nxinstall` wrote the internal disk from the live stick and the machine came up on it with the
    stick removed, which also answered the UEFI question the plan had flagged: this firmware does
    reach `\EFI\BOOT\BOOTX64.EFI` on a fixed disk, so an NVRAM writer stays deferred. One
    machine's answer, not a general one. What is left under Part H is H.2 — the filesystem is the
    live root's 24 MiB inside a whole-disk partition, so the machine has about 112 MiB until
    cross-group allocation lands.
  - Two deferrals name "real hardware" as their trigger and this phase fires both — shared
    INTx and framebuffer cache attributes. A third, `_PRT`/MSI routing, is *reclassified* here:
    it sits under MSI/MSI-X, filed as performance work, and Part A argues it is a correctness
    unblocker.
- **Phase 6 (USB):** ✅ **complete (2026-10-13)** — [phase-6-usb.md](phase-6-usb.md).
- **Before Phase 7:** ✅ **done (2026-11-24)**, its Definition of done checked and its gaps fixed
  or deferred — [pre-phase-7.md](pre-phase-7.md).
- **Phase 7 (The portable runtime):** ✅ **complete (2026-12-08)**, its Definition of Done checked
  against `main` — [phase-7-portable-runtime.md](phase-7-portable-runtime.md).
- **Phase 8 (Networking):** ✅ **complete (2026-12-14)**, its Definition of Done checked —
  [phase-8-networking.md](phase-8-networking.md).
- **Phase 9 (The browser):** ✅ **complete (2026-12-18)**, its Definition of Done checked —
  [phase-9-browser.md](phase-9-browser.md).

---

## Cross-cutting workstreams

Things that need ongoing attention across all phases, not phase-specific:

### Testing

- [x] Host-side unit tests for everything that doesn't require the kernel runtime (allocators, parsers, data structures, ABI encoding) — 784 and growing, via `cargo xtask test`
- [x] QEMU integration tests via `isa-debug-exit` for everything that does — `cargo xtask test-qemu` adjudicates the whole boot (`docs/conventions/qemu-integration-tests.md`)
- [x] CI runs both on every push (2026-07-24, PR #120) — a second job builds the image and runs `test-qemu` under `--kvm`, since the kernel is x2APIC-only and the runner's QEMU predates TCG x2APIC support
- [x] Add a test for any non-trivial bug fix — established practice; each fix lands with the test that fails without it, and the boot-loop campaigns cover what unit tests structurally cannot

### Documentation

- [ ] Architecture deep-dive docs in `docs/architecture/` written alongside the corresponding implementation
- [ ] Reference catalogues (`docs/reference/`) — kernel objects, syscalls, error codes, syscaps, rights — grown as the kernel grows
- [ ] Convention docs (`docs/conventions/`) — code style, unsafe policy, testing — written from observed patterns

### Decision log

- [ ] `docs/decision-log.md` updated whenever a significant decision is made during implementation — what was decided, why, what alternatives were considered

### Conventions enforcement

- [ ] `unsafe` blocks have SAFETY comments (clippy lint where possible)
- [ ] No external crate dependencies introduced into the kernel
- [ ] Lock ordering documented in `kernel/docs/lock-ordering.md` updated as new locks are added

---

## Where this document lives

Recommended location: `docs/planning/implementation-plan.md` or `IMPLEMENTATION.md` at the repo root. <!-- check-docs: allow-missing --> The repo root has the advantage of being easy to find; `docs/planning/` keeps the docs tree tidy. Either is fine — pick one and stick with it.
