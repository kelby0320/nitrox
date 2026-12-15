# Boot Flow

**Status:** Current (last checked 2026-10-02, when `drivers::probe` began claiming the USB host
controller — Phase 6 Part A.1 — `usb=off` joined the command line, and the boot began waiting for
the USB hub thread's first round before the report — Part A.2; before that 2026-10-01,
when the boot began by naming the commit it was built from — the laptop polish's Part D; before that 2026-09-30, when administration Part G.1 gave the
install entry
a third module, `install-root.img`, the pristine root the installer copies, and G.2 had the installer
make the new machine's own first account; before that 2026-09-28, when administration Part E.1a moved the nine system
servers from `init` to `service-mgr` (steps 5 and 6), and E.1c their declarations and the profile
manifest from the initramfs to the root; before that 2026-09-25, when administration Part C.8 added the test live image `check-storage` boots; earlier that day, when Part C.5a added `storage-service` to init's bindings, straight after `device-mgr`; before that 2026-09-24, when administration Part B.2 added `device-mgr` to init's bindings and the overview's list of them — which still showed `auth-service` under `service-mgr` — was matched to init; before that 2026-09-17, when Phase 5 Part H.1 gave the live image a third menu entry and a fourth thing in its ESP — the installable ESP an installed machine boots from; before that 2026-09-14, when the framebuffer console took the first line of `kernel_main` and Part D made every boot log its handoff and CPU). Describes the boot as it runs today — UEFI →
Limine → kernel → `init` → fs-server → `service-mgr` → `auth-service` → `session-mgr` → login →
`nxsh`, and in a release image on to the graphical session (Phases 0–4 complete, Phase 4 closed
2026-09-10). Every stage below is exercised on each CI run by
`cargo xtask test-qemu` (headless, adjudicated by `isa-debug-exit`) and
`cargo xtask test-interactive` (expect-driven over the serial console).
Verified against source 2026-08-24, when the demo chain and the graphical clients became service declarations and §5 was rewritten (the display arm's position in § 5 changed that day).

## Overview

```
UEFI firmware (OVMF under QEMU)
  └─► Limine (BOOTX64.EFI) — reads limine.conf, loads kernel + initramfs module
        └─► kernel _start → kernel_main
              ├─ serial console, GDT/TSS/IDT
              ├─ buddy + slab allocators, paging, HHDM
              ├─ initramfs module registered
              ├─ platform discovery (ACPI: PCIe ECAM, interrupt routing)
              ├─ local APIC (x2APIC), TSC + LAPIC timer calibration
              ├─ interrupt router (IOAPIC)
              ├─ global handle table
              ├─ scheduler, then AP bring-up (SMP)
              └─► first userspace process
                    └─► init (pid 1)
                          ├─ read /initramfs/etc/init.toml
                          ├─ mount critical path (spawn fs-server per mount)
                          ├─ bind profile-server at /bin
                          └─► service-mgr
                                ├─ read /system/services.toml
                                ├─ auth-service       /svc/auth
                                ├─ logging-service    /log
                                ├─ tty-server         /dev/tty
                                ├─ clipboard-server   /dev/clipboard
                                ├─ view-broker        /svc/views
                                ├─ device-mgr         /svc/devices
                                ├─ storage-service    /svc/storage
                                ├─ netstack           /svc/net
                                ├─ input-server       /dev/input/new
                                ├─ compositor         /dev/draw
                                └─► session-mgr ─► login ─► nxsh
```

Each server `service-mgr` starts is bound in its registry, and at its path in the root to
`service-mgr` itself (§6).

Failure on the critical path drops to `eshell`, the emergency shell (see § "The
emergency path").

---

## 1. Firmware: UEFI loads Limine

QEMU is launched with OVMF as `pflash`. UEFI scans removable media, finds the EFI System
Partition (GPT type `EF00`) on the virtual disk, and loads `EFI/BOOT/BOOTX64.EFI` from the
FAT32 inside. That binary is Limine's UEFI loader, vendored under
`tools/build-cache/limine/` by `tools/xtask`.

Disk image layout (built by `cargo xtask image`; sizes are `IMAGE_SIZE_MIB` and
`ESP_SIZE_MIB` in `tools/xtask/src/main.rs`):

```
nitrox.hdd (128 MiB raw, GPT — two partitions)
├── partition 1 (EFI System, FAT32, 48 MiB, "NITROX_ESP", type ef00)
│   ├── /EFI/BOOT/BOOTX64.EFI         ← Limine v12.2.0
│   ├── /boot/limine/limine.conf      ← vendored from boot/limine.conf
│   ├── /boot/limine/LICENSE          ← Limine's, from its release tarball
│   ├── /boot/kernel                  ← our ELF
│   ├── /boot/LICENSE-Terminus.txt    ← the console font's, which the kernel embeds
│   └── /boot/initramfs               ← cpio; the boot-critical closure
└── partition 2 (ext4, "nitrox-root", type 8300, rest of disk)
    └── the root filesystem: /system, /home, /store; /system/licenses holds the
        project's licence and those of the crates its programs link
```

**The live image** (`cargo xtask image --live`, Phase 5 Part C) is the same boot with its root in
RAM, for a machine whose storage the kernel cannot reach — a USB stick, before there is a USB
storage driver (the host controller has one since Phase 6 Part A; mass storage is its Part D):

```
nitrox-live.img (GPT — one partition)
└── partition 1 (EFI System, FAT32, "NITROX_ESP")
    ├── /EFI/BOOT/BOOTX64.EFI, /boot/kernel, /boot/LICENSE-Terminus.txt   ← as above
    ├── /boot/limine/limine.conf      ← the release one, with a menu of three entries
    ├── /boot/limine/LICENSE          ← as above
    ├── /boot/initramfs               ← the release one, but init.toml names nitrox-live
    ├── /boot/root.img                ← GPT image, one ext4 partition "nitrox-live":
    │                                     the release root, built by the same staging
    ├── /boot/install-esp.img         ← FAT32 image: the ESP an *installed* machine boots
    │                                     from. The release menu, and the release
    │                                     initramfs, which names nitrox-root
    └── /boot/install-root.img        ← GPT image, one ext4 partition "nitrox-source":
                                          the release root again, pristine — what the
                                          installer copies (administration Part G.1)
```

**Which modules a boot loads depends on the entry chosen**, because Limine loads what the entry
names. All three load the initramfs and `root.img`; only `Nitrox — install to this machine` also
loads `install-esp.img` and `install-root.img`, so an ordinary live boot does not read a further
50 MiB off the stick, hold it for the session, or publish block devices no session on that boot
could use. The kernel publishes every module after the initramfs as a RAM-backed block device
(`kernel/src/io/ramdisk.rs`); `init` mounts `root.img`'s partition as it would a disk, and the
installer reads both its sources — `install-esp.img` and `install-root.img` — as ordinary devices.

**The installer copies `install-root.img`, not `root.img`** (administration Part G.1). The live root
is written by the session and mounted by `init`, so a copy of it carries the session's writes and
can tear; `install-root.img` is the same staged tree, never mounted and never written. Its partition
is named `nitrox-source` — `libgpt::INSTALL_SOURCE_LABEL`, which the storage service passes over
when it auto-mounts — and it carries none of the live root's slack, about 16 MiB today.

`cargo xtask check-images` holds four things: the live initramfs to the release one but for
`etc/init.toml`, the filesystems inside `root.img` and inside `install-root.img`'s `nitrox-source`
to the release root partition's, and the filesystem inside `install-esp.img` to the **release
image's own ESP**, file for file. The third
is what catches a module built with the live `limine.conf` or the live initramfs — an installed
machine that mounts the stick it was installed from, which boots once, on the desk, and never
again.

**A test live image** (`cargo xtask image --live --selftest`, administration Part C.8) is the same
stick built with the test data a `--selftest` image carries: its kernel, its initramfs and a root
with the test packages. `check-storage` boots it. `check-images` holds its first two claims to a
`--selftest` image; the third is the release stick's alone, since nobody installs from a test one.

The initramfs holds **four programs and one manifest**, `init.toml`, and the rule is narrow: a
program is in the boot image only if it cannot come from a filesystem. `init` (the kernel boot-loads
it), `fs-server-ext4` (it *is* the root mount), `eshell` (the recovery path *for a failed mount*),
and `profile-server` (`/bin` does not exist until it runs). Everything else — the services, the
coreutils, the display arm, the test programs — lives in the content-addressed store and is
projected into `/bin`. The list is the same in every build mode, so the boot path a test exercises
is the boot path that ships. See `tools/xtask/src/image.rs`'s `INITRAMFS_PROGRAMS`, which pairs each
entry with its reason, and the ceiling that fails the build if the list grows.

**The service declarations and the profile manifest are on the root** (administration Part E.1c,
2026-09-28): `/system/services.toml`, which `service-mgr` reads, and `/system/profiles/system.toml`,
which the profile server reads. Both are read after `init` has mounted the root, so neither had a
bootstrap reason to be in the boot image, and there they can be edited. `check-images` holds a
test root to a release one the way it holds the initramfs: they may differ in those two files, the
test package, and `nxterm` — built with `test-harness` in a test image, to report its rows for
`check-terminal` — and nothing else.

The second partition rides the same boot disk on purpose: the GPT driver enumerates every
non-empty entry and binds `/dev/disk/by-partlabel/nitrox-root`, so no separate QEMU drive
is needed.

## 2. Limine reads `limine.conf` and finds the kernel

`boot/limine.conf` names one entry pointing at `boot():/boot/kernel`, with
`module_path: boot():/boot/initramfs`. Timeout is 0 so the entry boots immediately. **A test
image's copy loads one more module**, `boot():/boot/scratch.img`, which the kernel publishes as a
RAM disk for the storage service to mount (administration Part C.5b;
[`qemu-integration-tests.md`](../conventions/qemu-integration-tests.md)).

**The live image's copy has a menu**, generated by `cargo xtask image --live` from this one:
`timeout: 5`, the entry above first — so the countdown boots it — then `Nitrox — hardware report`,
identical but for `cmdline: hwreport` (Phase 5 Part D), and `Nitrox — install to this machine`,
identical but for two more modules, the installable ESP and the pristine root (Parts H.1 and
administration G.1). Only the live image carries them, because it is the stick a person boots an
unfamiliar machine with; no other image pays for a countdown. **The install entry carries modules,
not authority** (administration Part G.3): until then it passed `cmdline: install`, which made its
sessions hold every disk. Its sessions are ordinary now, and the installer reaches a disk through
the view broker's `disks` grant.

Limine loads the kernel ELF, scans it for our request statics (the `.limine_requests`
bracketed region — see `kernel/linker.ld` and `kernel/src/main.rs`), and sets up:

- 64-bit long mode, with 4-level paging
- A higher-half kernel mapping anchored at `0xffffffff80000000`
- A higher-half direct map of physical memory (HHDM)
- The framebuffer (linear, 32 bpp, driven by Limine's response struct), mapped in the higher
  half — the console draws through that mapping from the first line of `kernel_main`
- A 64 KiB stack in bootloader-reclaimable memory
- A bootloader GDT with `CS=0x28`, `DS=0x30`
- `RFLAGS.IF = 0` (interrupts disabled)

…and jumps to our ELF entry, `_start`. Per the Limine protocol the return address pushed
onto the stack is zero; the kernel must not return.

**The Limine bindings are hand-rolled** `#[repr(C)]` types in `kernel/src/limine.rs`, not
the `limine` crate — the kernel takes no external crates. Bump `LIMINE_VERSION` in `xtask`
and the bindings together.

## 3. Kernel `_start` → `kernel_main`

`kernel/src/main.rs` declares ten request statics plus the two bracketing markers, linked
into `.limine_requests*` by `kernel/linker.ld` (the ACPI RSDP request is the arch layer's, in
`kernel/src/arch/x86_64/acpi.rs`, and the linker collects it all the same):

- `BASE_REVISION` — `BaseRevision::new(6)`, the protocol revision we require. Checked
  before anything else is trusted.
- `FRAMEBUFFER_REQUEST`, `MEMMAP_REQUEST`, `HHDM_REQUEST`, `MODULE_REQUEST`, `SMP_REQUEST`
- `BOOTLOADER_INFO_REQUEST`, `FIRMWARE_TYPE_REQUEST`, `DATE_AT_BOOT_REQUEST`, `CMDLINE_REQUEST`
  — facts the boot reports (step 3) and nothing else reads.
- `REQUESTS_START` / `REQUESTS_END` — mandatory under base revision 6.

All but `BASE_REVISION` are a `limine::Request`, a plain `static`. Limine writes the
`response` field after the binary is loaded, so `Request::response` reads it volatile: any
other load of a static the program never writes, atomic or not, folds to the null it started
as. The response types' accessors walk Limine's arrays to their counts and cut its strings at a
bound. What the kernel keeps past boot is copied out of Limine's memory: the command line (up
to 1024 bytes, `cmdline::record`), the module paths and the framebuffer's layout. Three things
still live there: the page tables Limine built, which the kernel still runs on and whose upper
half every address space shares; the stack each processor started on, where its boot or idle
thread still runs; and the APs past `MAX_CPUS`, parked on Limine's `goto_address`.

`kernel_main` then brings the system up in this order — the ordering is load-bearing, and
each step's rationale is in the source comments:

1. **CPU tables** — GDT + TSS, then IDT (`arch::Cpu::init_tables`), and the syscall entry
   (`arch::init_syscall_entry`), each on the CPU a pin keeps the boot on: interrupts are masked
   and nothing is scheduled yet. First because it prints nothing and needs nothing, and
   everything after it can fault: with the IDT live, a bad framebuffer descriptor produces a
   register dump rather than a silent triple fault.
2. **The screen, then serial.** Neither needs anything but what Limine handed over, so every
   later step can report progress *and failure*. The screen goes first so that the first line is
   on it: `fbcon::init` takes Limine's framebuffer and draws everything COM1 receives from here
   until a client is handed `/dev/framebuffer`, which on a machine with no serial port is the only
   diagnosis there is. See [the framebuffer console](framebuffer-console.md). (Serial came first,
   before the CPU tables, until Phase 5 Part B, 2026-09-14.)
3. **What was handed over, and what this CPU is** (Phase 5 Part D, 2026-09-14). First, **which
   build this is**: `nitrox: built from <commit>`, the commit `xtask` built from, with `-dirty` for
   a tree with changes (the laptop polish's Part D, 2026-10-01) — the first line of the hardware
   report's first page, and named again in every shell's banner. Then `log_handoff`
   prints the bootloader and its version, the firmware type and base revision, the HHDM offset,
   the firmware's date, the boot entry's command line, and the memory map summed by kind; the
   command line is then parsed (`kernel/src/cmdline.rs`) — its flags are `hwreport[=<seconds>]`
   and, since Phase 6 Part A, `usb=off`, which leaves the USB host controller to no driver — and a
   word it does not know is **passed on**, not ignored: the whole line is served at
   `/proc/cmdline`, where `install` reached `libsession` from Part H.1 until administration Part
   G.3 — no program reads a word there today. Never fatal;
   `arch::Cpu::log_identity` prints the vendor, family/model/stepping and brand, and the
   features the kernel requires, uses when present, and warns about, each `+` or `-`. Both only
   read, and both run before the step that panics on a missing required feature
   (`init_protections`), so the line naming what is missing is on the screen first. Later steps
   add their own facts the same way — every ACPI table and MADT entry, the FADT's flags, reset
   register, century register and 8042 (administration Part E.3), each PCI function's capabilities
   and what its driver did with it, the framebuffer's row padding, whether a UART answers at COM1 —
   so every boot's log is a hardware report of the machine it ran on. The RTC reads its century
   from the FADT's century register when there is one, and guesses 20 when there is not.
4. **Memory** — walk Limine's memory map, bring up the buddy allocator and the slab over
   it. This is the first code to walk firmware structures and the first place a fault can
   happen, which is why the IDT is already live.
5. **Paging** — `paging_init` enables NX and captures the kernel-half PML4 template every
   future `AddressSpace::new` inherits. Must precede any address-space construction.
6. **initramfs** — register the first Limine module so the `/initramfs` resource server
   can serve it, and record every further module as a disk to publish at device probe (the live
   image's `root.img`). Needs the HHDM.
7. **Platform discovery** — ACPI on x86_64: the PCIe ECAM window and the interrupt-routing
   topology. Missing or malformed tables are logged, not fatal.
8. **Local APIC** (x2APIC), then **TSC + LAPIC timer calibration** against the legacy PIT.
9. **The interrupt router** (IOAPIC). The DPC queue it reaches needs no setup: it is a static.
10. **Global handle table.**
11. **Scheduler** (`sched_bringup`), then **AP bring-up** (`bring_up_aps`) via Limine's SMP
    response — capped at `MAX_CPUS`, extras left parked (a supported configuration, not a
    failure). Absent an SMP response the system stays single-CPU. **Fatal** since 2026-08-19
    if a CPU we launched fails to come online within 5 s, whether it faulted on the way in or
    never reached our code: the kernel's view of the machine must match the machine, so it
    stops rather than booting a topology nobody chose. See `docs/decision-log.md`. Then
    **`drivers::start`** spawns the USB hub thread, when a controller was claimed (Phase 6 Part
    A.2): after the APs, not during their bring-up, the scheduler's most delicate moment.
12. **Display aperture** — record Limine's framebuffer (physical base, geometry, channel
    layout) so `/dev/framebuffer` can serve it. Must precede the first userspace process, which
    binds that path into init's namespace. A depth other than 32 bpp, an address outside the
    HHDM or a base inside a page is refused, the reason logged, and `/dev/framebuffer` is absent.
13. **`drivers::settle`** waits, up to two seconds, for the hub thread's first round, so the report
    below lists what USB has attached and a device present at boot is in the registry before
    userspace reads it (Phase 6 Part A.3). On a machine with nothing attached it costs the
    debounce, 100 ms; a bound that passes is logged, and the boot goes on.

    **The hardware report**, only on a command line with `hwreport` (`kernel/src/report.rs`). Here
    because every fact it shows now exists — drivers bound, CPUs up, the aperture recorded — and no
    userspace does. It copies the kernel log out of the ring, holds the framebuffer console
    (writes still reach the grid and COM1, and none is drawn over the page), and shows the log a
    page at a time, each with a `— page 2/3 — any key —` prompt, turning on a key press from any
    keyboard — the i8042's, or a USB one the hub thread's first round bound (Phase 6 Part B.2). No
    key within the bound (120 s, or `hwreport=<seconds>`) ends the whole report rather than the
    page; no keyboard, or no console on the screen, and nothing is held. The keys that turned the
    pages are drained from every keyboard's ring before the next step.
14. **The first userspace process**, then the boot thread retires. (A boot banner was drawn
    here until Phase 5 Part B, clearing the screen with nothing ordering it against the first
    client's frame.)

## 4. The first userspace process

`run_first_userspace` builds pid 1 by hand — this is the one process nothing else can
construct:

- Allocate an address space; load `/sbin/init` from the initramfs (halt if absent).
- Allocate the process and a notification channel, and a handle to it.
- Allocate a namespace and bind the initial set: `/dev/entropy`, `/dev/console`,
  `/dev/log`, `/proc/self/*`, `/proc/cmdline`, `/proc/cpus`, `/proc/memory`, `/proc/sched/stats`, `/initramfs`,
  `/dev/blk` (whole disks, their partitions and any module RAM disk, each with an `info` leaf),
  `/dev/input/raw` (the i8042's keyboard and mouse), `/dev/registry` (the whole device table —
  `docs/spec/device-node.md`), each partition's `/dev/disk/by-partuuid/*` and `by-partlabel/*`
  name, and `/dev/framebuffer` (the display aperture, plus its `info` leaf — recorded at step 12
  of § 3).
- Make the **power node** — the capability to stop the machine, a char `DeviceNode` — and a handle
  to it with `WRITE` and `INSPECT` and neither `DUPLICATE` nor `TRANSFER` (administration Part
  E.3, [`power.md`](power.md)).
- Make the **clock node** — the capability to set the wall clock, a char `DeviceNode` — and a
  handle to it with `WRITE`, `INSPECT`, `TRANSFER` and `DUPLICATE` (`kernel/src/clock.rs`;
  [`io-operation.md`](../spec/io-operation.md)).
- Spawn with exactly four handles — the notification channel in `rdi`, the namespace root in
  `rsi`, the power node in `rdx`, and the clock node in `rcx`.

**init receives four handles and no more.** Everything else it obtains, it obtains by
lookup in the namespace it was given, which is the capability model's opening move rather
than an implementation detail. The last two are what a lookup must never yield: nothing binds
either at boot. `init` cannot give the power node away; **it moves the clock node on** to
`service-mgr`, as the fourth handoff of step 4, and holds it no longer.

## 5. init (pid 1)

`_start(notif, root_ns, power, clock, …)` in `userspace/init/src/main.rs`, which first checks that
`rdx` holds a `DeviceNode` with `WRITE` and keeps it, saying `init: holds the power node`, then:

1. **Read the manifest** — `/initramfs/etc/init.toml`, the whole object to its first NUL, as the
   storage service reads it (`libinittoml::manifest::text`), parsed into an ordered list of
   mounts (shallowest first). Unreadable, unparseable or non-UTF-8 → the emergency path.
2. **Mount the critical path.** Per entry: resolve the device, spawn the fs-server (closing its
   process handle at once, as for every child `init` starts, so its exit frees it), hand
   over the device handle — with `WRITE` only for an `"rw"` mount, and for a `"ro"` one the
   read-only flag too (`init::device_rights`) — wait for its `Ready`
   message carrying the server's endpoint, and bind that endpoint at the mount point, **keeping the
   server's control channel** for the unmount a shutdown ends with (administration Part E.4). A
   writable server records the filesystem mounted before it answers, and reports one it finds
   was not cleanly unmounted (administration Part C.3). Any failure → the emergency path. The
   server reads the superblock and the root directory **before** it answers, and a device
   it cannot serve gets a refusal instead, which init prints:
   `init: fs-server-ext4 for / on gpt-partlabel:nitrox-live refused: no ext4 filesystem: …`.
3. **Bind the profile server at `/bin`**, by the same spawn → `Ready` → bind handshake, projecting
   the store. Critical-path: `service-mgr` and every server are spawned from `/bin`.
4. **Hand off** to `service-mgr` — a root handle with `init`'s own rights and the root filesystem's
   and profile server's endpoints, and then the clock node, down a channel `init` then keeps as the
   **terminal channel** — and stay resident, reaping.

**The servers are `service-mgr`'s, since administration Part E.1a (2026-09-28).** `init` used to
start nine more here, between the profile server and the hand-off: `auth-service`,
`logging-service`, `tty-server`, `clipboard-server`, the view broker, `device-mgr`,
`storage-service`, `input-server` and the compositor. They are declarations now, started in that
order (§6), with `netstack` between the storage service and the input server since Phase 8. `init` starts only what it takes to reach `service-mgr`, which is what
[`service-manager.md`](service-manager.md) has said since Phase 3.

**Its two critical-path servers keep the backstop.** A boot without `auth-service` or
`logging-service` dropped to the emergency shell here; they are `critical` declarations now, and
`service-mgr` asks for the shell over the terminal channel if one does not come up. **`init` no
longer restarts `service-mgr`**: its death, learned from the terminal channel closing, is reported,
and the machine needs a restart ([`service-manager.md`](service-manager.md) § *Capability
posture*).

**`init` runs the same code in both images**, bar one namespace binding (retrofit Part C1
2026-08-21, Part C2 2026-08-24). The demo chain, the display self-test, `nxterm` and the two graphical test
clients used to be spawned here under `selftest`; they are **service declarations** now,
started by `service-mgr` from `/system/services.toml` on the root, which carries them only in a
test image. Their order is the file's order, and `after` holds `boot-probe` until the demo
chain has exited — the sequencing this function used to enforce by running the chain
synchronously.

Step 4 is therefore unconditional: spawn `service-mgr` and supervise it. That branch was
`#[cfg(not(feature = "selftest"))]`, so a test image reaped the demo `parent` as its primary
child instead and PID 1's restart-on-death was code no gate could reach.

**The filesystem checks are no longer init's** (retrofit Part C1, 2026-08-21): the large-file
read, overwrite, grow, create and subtree-bind checks moved to `boot-probe`, a declared
service `service-mgr` starts, so they run *after* the step-4 handoff rather than between
steps 2 and 3. They also gate the boot verdict now, which they never did here — every failure
path in init was a bare `return` after a `FAIL` print. The one thing they need from init — a
second name on the root, `/subtreetest` scoped to `/system` — is data too since Phase 5 Part C.1:
a `[[bind]]` in the test image's `init.toml`, where it was `init`'s last build-mode `cfg`.

**Who fires the verdict** is `boot-probe`, not init; init only ever fires FAIL, and now only
for a critical-path boot failure — a demo chain that dies partway is caught by `test-qemu`'s
transcript check rather than by init reading an exit code. See
[`qemu-integration-tests.md`](../conventions/qemu-integration-tests.md).

## 6. service-mgr → the servers → session-mgr → login

`service-mgr` reads service declarations, spawns each and supervises it. **The servers come
first** (administration Part E.1a): each is a declaration with an `endpoint`, started in `init`'s
old order — `auth-service`, `logging-service`, `tty-server`, `clipboard-server`, the view broker,
`device-mgr`, `storage-service`, `input-server`, the compositor — and each `Meta::Ready` is awaited
before the next. The orders that mattered under `init` still hold: the broker after the log it
audits to, the device manager before the storage service and the input server, and **the input
server before the compositor**, which resolves `/dev/input/new` during its own startup.

Each server's endpoint is bound in `service-mgr`'s **registry**, and its path in the root to the
server's **route** — an endpoint of `service-mgr`'s own, one per server — so a resolve there
continues into whichever server is bound now, and a restart reaches every binding
([`service-manager.md`](service-manager.md) § *Servers, and the registry*).

**Then the login chain**, after the last server and before any other declaration:

1. **`session-mgr`** — spawned with re-delegated `BIND_NAMESPACE`, then handed the fs-server's
   and profile server's endpoints and **the routes** a session binds: to the terminal server, the
   clipboard, the view broker, the device manager's info-only endpoint and the storage service's
   session endpoint (administration Part E.1b; the servers' own endpoints until then). It
   resolves `/svc/auth` itself.
2. **`desktop-session-mgr`** — the same, with its own duplicates, and the compositor's route too.
   Non-fatal if it fails: a machine with a serial login is degraded, one with neither is
   unreachable.

Each supervisor presents a login, authenticates against `auth-service`, constructs a session
namespace and spawns a leader into it with empty syscaps: `nxsh` for the serial column
(**the login leaf** as of 2026-07-31; the throwaway `usersh` is gone) and `desktop-shell` for
the graphical one. **Two sessions run concurrently and neither arbitrates** (M7 Part D), which
is what keeps serial the recovery path by construction.

**Servers never register themselves.** In every handshake above, a supervisor holding
`BIND_NAMESPACE` does the binding — see
[why supervisor registration](../rationale/why-supervisor-registration.md).

## The emergency path

Failure on the critical path — no usable manifest, a mount that will not come up, the profile
server, or a `critical` server `service-mgr` cannot bring up — or a declarations file that has lost
its critical servers — which it tells `init` over the terminal channel — drops to `eshell`, a
minimal interactive shell bundled in the initramfs that can only look: `lsblk`, `mounts`, `cat`,
`echo` and `help`. It changes nothing and cannot reboot; `init.toml` is in the initramfs, which is
read-only, and the way out is the machine's power or reset.

`eshell` deliberately keeps `kprint` and talks to the raw console device rather than the
tty server: its whole precondition is that the normal path failed. See
[console and tty](console-and-tty.md) § "`eshell` is separate, and has to be".

## Where this is verified

| | What it proves |
|---|---|
| `cargo xtask test-qemu` | The whole boot to userspace, headless; the guest writes a verdict to `isa-debug-exit` and a hang is caught by a wall-clock timeout. Runs under **KVM** — the kernel is x2APIC-only and QEMU 8.2's TCG does not emulate x2APIC. |
| `cargo xtask test-interactive` | The login chain end to end over the serial console, expect-driven: the login prompt, a rejected password, a successful login, and shell behaviour after it. |
| `cargo xtask check-fbcon` | The same boot with **no serial port at all** (`-serial none`), read back off the screen: the kernel's first and last lines, userspace's up to the compositor, the hand-over, and a panic taking the screen back. |
| `cargo xtask check-live` | The **live image** booted as a USB stick with no disk: the menu's countdown boots its default entry with no command line, the root module becomes a RAM disk, `init` mounts and reads through it, the greeter comes up within a bound a tick-bound RAM disk cannot meet, and a serial login writes under `/home`. |
| `cargo xtask check-install` | The live image's **installer entry**, on demand rather than in CI: Limine's menu found and its *third* entry chosen, the `install-esp.img` and `install-root.img` modules that entry alone loads becoming block devices, the disk identifying itself, the storage service leaving `nitrox-source` unmounted as the installer's source, a graphical login, a terminal from the Applications menu, and **no disk handed to any namespace** until `with admin nxinstall` is typed at the shell in it. It is **a reinstall** (administration Part G.3): the disk is a copy of the release disk, grown, so its older install is auto-mounted read-only and the installer refuses it as in use until `with admin disk --unmount nitrox-root` frees it, and refuses the pristine root as a RAM disk. Named the freed disk, it asks before going ahead — a `no` writes nothing, a `yes` goes on — and asks for the new machine's first account — then **that disk booted on its own**, mounting `gpt-partlabel:nitrox-root` and reaching a greeter with no stick attached, which refuses the stick's `alice` and logs the new account in (administration Part G.2). |
| `cargo xtask check-report` | The live image's **hardware report**, with no serial port: Limine's menu found and its second entry chosen, each report page read off the screen and a key pressed for the next, the facts that machine has asserted from the pages — a declined AHCI controller, the module disk, no UART — and the boot going on to the hand-over. `test-qemu` asserts the facts its own boot has from the transcript: the tables, CPUs and IOAPIC, a claimed AHCI controller, COM1 present. |

See [qemu integration tests](../conventions/qemu-integration-tests.md).

## History

This document previously described the boot as a four-phase plan with Phases 1–3 unbuilt.
Those phases are complete; the plan itself is preserved in
[`docs/planning/`](../planning/implementation-plan.md) (`phase-0-foundation.md` through
`phase-3-service-ecosystem.md`), which is where the historical sequencing belongs. The
decision log records the reasoning behind individual steps.
