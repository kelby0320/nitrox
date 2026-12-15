# Nitrox Implementation Plan — Phase 9 — The browser

Part of the [Nitrox Implementation Plan index](implementation-plan.md), which holds the
current status, the full phase list, and the cross-cutting workstreams. This phase is
**planned, not built** — nothing below describes current behaviour.

**Status: agreed 2026-08-25; detailed 2026-12-14, on `main` at #506's merge (`6940a3a8`): eight
parts, A–H, a PR each, G a stretch.**

---

## Phase 9: The browser

**Goal:** the second north star — a web browser running on Nitrox.

**Agreed 2026-08-25 as "Phase 7"** and renumbered (decision log, 2026-09-10).

**It is a capstone, which is to say it is an integration test with a user interface.** A
browser exercises networking, TLS, threads, floating point and SIMD, graphics, fonts, memory
pressure and `std` simultaneously, which is why it was chosen as the thing to aim at: it is
hard to pass by accident. Everything it needs is built by Phases 5–8, and this phase is where
that claim gets tested.

### The calls (2026-12-14, the maintainer's)

1. **The engine is Blitz**, DioxusLabs' HTML and CSS engine, at 0.3.0-beta.6 (2026-11-27), dual
   MIT and Apache-2.0. It parses with `html5ever`, styles with **Stylo**, the style engine Firefox
   and Servo run, lays out with **Taffy** (block, flex, grid) and **Parley** (text), and paints on
   the CPU with **`vello_cpu`**. It is the strategy of 2026-07-20 kept, pure-Rust crates in place
   of a port of Servo, with its line moved up: that plan reused `html5ever`, `cssparser` and
   `selectors` and wrote the cascade, layout, text and painting itself, which is most of an
   engine. Blitz builds on those same three.
   - **Servo** is an embeddable crate since 0.1.0 (2026-04), but still runs SpiderMonkey, which is
     C++, and paints through WebRender, which wants a GPU. **Ladybird** is C++ and **NetSurf** C:
     each would need the POSIX C shim first.
   - **Our program is our own**: Blitz's browser is a Dioxus application on winit and tokio. Ours
     is a `libui` window around Blitz's document, with our network, our input and our clipboard.
2. **JavaScript is a stretch goal, the last part (G)**, through Blitz's own Boa layer,
   `blitz-vibey-script`, with a switch to turn it off. The phase is complete without it. Boa
   0.22 is an interpreter, about 94–96 % of test262 by its releases: the gain is lightly
   scripted pages, not applications, and a page whose script stops at an interface we lack can
   render worse than with scripts off.
3. **A `std` program reaches our native crates beside `std`.** `libkern`'s `mem*` exports go
   behind a feature a port's copy leaves off, and `std::os::nitrox` gives the namespace and raw
   handles, so a port links `libsurface` and `libui` as a native program does. The browser's
   toolbar is `libui`; its page is a `libui` custom node, as `nxterm`'s grid is. Any port may
   then open a window.
4. **The 16 MiB caps lift with lazy memory, and per-process memory limits stay deferred.**
   Memory objects, `libheap` and a program's image are allocated eagerly today, in 16 MiB pieces
   at most. The deferral reads "lifting `MAX_SIZE` *requires*" limits, but an anonymous mapping
   is already lazy and 256 MiB, with no count bound, so a process can already touch all memory:
   a lazy object adds no exposure. The entry is updated with this when Part A lands.
5. **Readiness is one general call, for any waitable, one-shot**: a handle a server arms posts a
   notification carrying the server's key when it is next signalled, and is armed again by the
   server once it has drained it. netstack is its first user (Part B).

### Where things stand

Measured on `main` at `6940a3a8`, by reading the source:
- **A program image is at most 4 MiB less a page** (`MAX_IMAGE_BYTES`, `kernel/src/mm/elf.rs`):
  `sys_process_spawn` copies the image's `MemoryObject` into one contiguous `KVec`, and a buddy
  block is 4 MiB. libos reads the file into a `MemoryObject` first (`read_image`,
  `libos/src/process.rs`), itself capped at 16 MiB and one read at `MAX_USER_COPY_SIZE`, 16 MiB.
  A spawn holds the image about four times: page cache, memory object, `KVec`, segments.
- **A program's segments are at most 16 MiB** (`MAX_LOAD_BYTES`), every page allocated and zeroed
  eagerly under the address-space lock, then copied in. Only the 8 MiB main stack is lazy. No text
  is shared: B4a, shared read-only text, was deferred in Phase 4 with measured triggers.
- **Memory objects are eager and at most 16 MiB** (`MemoryObject::MAX_SIZE`), a guard the process
  memory model's deferral calls "a DoS guard, not a designed ceiling". Anonymous mappings are
  lazy, at most 256 MiB each (`ANONYMOUS_MAX`), with no bound on their count.
- **`libheap` takes every byte from eager memory objects**: 64 KiB arenas for sizes to 2 KiB, a
  memory object of its own for each larger allocation, refused past 16 MiB (`MEMOBJ_MAX_SIZE`),
  which `std` turns into an abort. Arenas are never given back. A 150 MB heap would be about
  2,400 objects and mappings, and the free-range search is linear.
- **Nothing says how much memory is free**: the buddy keeps no count, and `/proc` has no memory
  table. The gates' machines have 256 MiB (`tools/xtask/src/qemu.rs`). A process out of frames
  faults, and a `std` program crashes.
- **netstack serves 20 sockets, machine-wide** (`MAX_SOCKETS`, `netstack/src/main.rs`): its
  32-handle `sys_wait` (`MAX_WAIT_HANDLES`) less its endpoints, control channel, subscription and
  two operations for each of 4 NICs. The width cannot pass 49 without larger kernel stacks: the
  wait keeps arrays of it on a 16 KiB stack (`kernel/src/object/thread.rs`). `std` has no `poll`,
  and a nonblocking call costs 5 ms, so a program with many sockets runs a thread for each.
- **The notification queue is the natural base**: one per process, 64 records, with
  `KIND_NOTIFICATIONS_DROPPED` on overflow; only the kernel posts to it today
  ([`notifications.md`](../architecture/notifications.md)). An IPC channel already wakes its
  receivers at an empty-to-non-empty edge.
- **A `std` program cannot open a window.** `std` keeps the namespace handle private
  (`pal/nitrox/start.rs`'s `ROOT`) and `std::os::nitrox` holds only `random`. A port that links
  `libsurface` fails with duplicate `memcpy`, `memset`, `memcmp` and `memmove`: `std`'s own copy
  of `libkern` exports them too (built, 2026-12-14).
- **A window is shared memory and one damage rectangle a commit**
  ([`rsproto-surface-ops.md`](../spec/rsproto-surface-ops.md)): `XRGB8888`, its bytes B, G, R, X;
  `Release` the only pacing; one arrow cursor; keys as evdev codes, text from
  `libinput::keymap`, US and ASCII alone; a vertical wheel, three buttons.
- **The fonts are DejaVu Sans, Sans Bold and Sans Mono**, 1.8 MB in `/system/fonts`. No serif, no
  italic, no CJK, no emoji. `libdraw` decodes PNG alone, and shapes no text.
- **`/applications` entries come from the coreutils package alone** (`GRAPHICAL_APPLICATIONS`,
  `tools/xtask/src/image.rs`), so a port cannot be launched from the desktop. `Desktop::Open`
  takes absolute paths alone.
- **The live stick's root image is capped at 64 MiB** (`LIVE_ROOT_MAX_MIB`), UEFI reading it whole;
  the release root stages 21 MB today, leaving about 26 MiB.

### What the spike measured (2026-12-14)

Built in the scratchpad, not the repository, for `x86_64-unknown-nitrox` with our toolchain, as
`cargo xtask ports` builds: Blitz's DOM, HTML, paint and traits crates and
`anyrender_vello_cpu`, rendering a page to a picture with DejaVu handed to Parley.
- **It builds with one patch**: Stylo names a thread-handle type for Unix, Windows and wasm32
  alone (`global_style_data.rs`), and a Nitrox arm is wasm32's, a handle that joins nothing.
- **9,973,168 bytes** at `release-small`, 1.8 MB of them the embedded fonts, against `rg`'s
  3.4 MB: past the spawn limit, inside the live stick's room. **214 crates** for the target.
- **With `blitz-vibey-script`, 15,454,008 bytes and 295 crates**, Boa's among them. It builds with
  one more patch: its `file:` arm calls `Url::to_file_path`, which `url` offers Unix and Windows
  alone.
- **On Linux, the same code renders the test page correctly**: flex, grid, a table, shadows and
  rounded corners, bold, synthesised italic and monospace, in 10 ms and a 25 MB peak. With
  scripts, its script ran, wrote a line and added a list item, in 39 ms and 41 MB.
- **A port links `libsurface` beside `std` once `libkern`'s `mem*` are behind a feature**, at
  `release` and at `release-small`, where the duplicate also broke link-time optimisation.

---

## Part A — Programs and heaps past 16 MiB

The process memory model's lazy backing, a loader that reads the image where it lies, and a heap
on lazy memory. The deferral's other parts, copy-on-write data, per-process limits and
grow-down stacks, stay deferred (call 4). Kernel, `libos`, `libheap`.

### A.1 Lazy memory objects

- **A memory object's frames are made at first touch**: a fault through a mapping, or a kernel
  copy into it, takes a zeroed frame into a per-page table. `MemoryObject::MAX_SIZE` rises to the
  anonymous mapping's 256 MiB.
- **Objects a device or the kernel reaches stay eager**: DMA buffers, and whatever the kernel
  lends a driver or reads without a fault. The pass sorts every creator of a memory object.
- **Tests**: a large object touched sparsely holds only its touched frames; its frames freed once
  as it drops; an object mapped twice sees one frame; a kernel copy into an untouched page.

### A.2 Spawn from the image where it lies

- **The loader reads each segment through the image's own frames**, a page at a time, into the
  new address space, as the `spawn-image-kvec` deferral proposed: no `KVec`, no second object.
- **`sys_process_spawn` takes the file's `FileObject`** as well as a memory object, which the
  initramfs's programs are: the kernel already reaches a file's page cache, so libos reads nothing
  into a memory object first.
- **The 4 MiB image limit goes, and the 16 MiB segment limit becomes 256 MiB**, copied in pieces so
  the address-space lock is not held for the whole: the reason `MAX_LOAD_BYTES` exists.
  `SPAWN_IMAGE_MAX`, libos's check and `cargo xtask ports`' checks follow.

### A.3 `libheap` on lazy memory

- **Arenas and large allocations come from lazy memory**, an allocation refused only past 256 MiB.
- **Larger arenas**, so a 150 MB heap is a few hundred mappings, not thousands.
- **A large allocation grows in place** where it can, so a growing buffer is not copied each time.
- Its two hard invariants ([`libheap.md`](../architecture/libheap.md)) hold, and the host tests and
  Miri's model follow.

### A.4 What memory is left

- **The buddy counts its free frames**, and `/proc/memory`, a table bound like `/proc/cpus`, says
  the machine's total and free.
- **The gates' machine is measured**: a desktop session and the browser on a page, and `-m` raised
  where the margin is thin.

### The gate

- **`std-big`**, a test port with more than 16 MiB of initialised data, and a 64 MiB vector it
  fills and checks, spawned by boot-probe in `test-qemu`; a 200 MiB memory object touched at its
  two ends.
- Controls: each old limit put back refuses its step.

---

## Part B — Waits past the wait width

`TODO(server-fanout)`'s readiness mechanism, for netstack first. Kernel, ABI, netstack.

### B.1 Readiness

- **One call arms a waitable handle with a key** (call 5): when the handle is next signalled, or
  at once if it is already, the kernel posts a notification of a new kind carrying the key to the
  caller's queue, and the arm is spent. The server arms it again once it has drained it.
- **Any waitable**: a channel, a pending operation, a timer, a thread.
- **A dropped notification means "look at everything"**, from the start: a server that meets
  `KIND_NOTIFICATIONS_DROPPED` drains and re-arms every handle it holds. A queue of 64 overflows
  under a burst from a hundred sockets, so this path is exercised, not theoretical.
- **An arm ends with its handle**: closing a handle, or its peer closing, posts or drops it, never
  leaves it.
- [`syscall-abi.md`](../spec/syscall-abi.md), the notification format and the ABI hash move.

### B.2 netstack on readiness

- **netstack waits on its fixed handles and its notification queue**, its sockets armed: the wire
  protocol, `libnet` and `std` do not change (Phase 8 Part C's note).
- **Its socket count is set by memory**: 64 KiB of buffers a TCP socket. The pass sets it, with
  the boot-probe check of the cap.
- Other servers bounded by the width keep it until their own trigger; the deferral is updated.

### The gate

- **boot-probe opens 100 connections to the host's echo server at once**, each carrying its own
  bytes, from as many threads.
- Controls: a server that never re-arms stalls; one that ignores a dropped notification stalls;
  an arm left after its handle closed.

---

## Part C — A window for a `std` program

`libkern`, `std`'s patch, `libos`, xtask.

### C.1 Native crates beside `std`

- **`libkern`'s `mem*` behind a feature**, left off in a port's copy: `std`'s copy provides them.
- **`std::os::nitrox` gives the process's namespace handle and raw handles**, in a patch of our
  `std`, stable as `random` is, so a port's `libos` can wrap them.
- **Two copies of `libkern`, `libos` and `librsproto` in one program** is the cost: the pass
  checks what each holds statically. The runtime stays `std`'s (its notification thread, its
  allocator), and a port uses `libos` for handles and waits alone. `userspace/CLAUDE.md`'s
  dependency rules say how a port may take our crates.

### C.2 A port on the desktop

- **A port may carry a launcher entry** in its own package, where today only the coreutils
  package may.
- **`std-window`**, a test port: a `libui` window that draws, answers a click and a key, and
  closes.

### The gate

- `check-input`, or a gate beside it, opens `std-window` and drives it: a click and a key over QMP,
  each answered on the serial line and on the screen.

---

## Part D — Blitz on Nitrox

The engine, built for the target and run there. `ports/`, `third_party/`, the fonts.

### D.1 The crates

- **Blitz's published crates from crates.io, pinned with `=`**: `blitz-dom`, `blitz-html`,
  `blitz-paint`, `blitz-traits`, `anyrender` and `anyrender_vello_cpu`, as Blitz pins them.
- **Stylo vendored in `third_party/stylo`** with its Nitrox arm, listed in its own patch list, as
  getrandom's are. Upstream's rule for Taffy, Parley, anyrender and Stylo is fixes there, not in Blitz; ours
  stay ours, as Phase 7 and 8 kept theirs.
- **Its features**: floats on, which real pages need and Blitz leaves off; SVG and WOFF on; system
  fonts, accessibility and ICU case mapping off.
- **About 214 crates' licences** in `assets/licenses`, and `ports::CRATES`, by a script.

### D.2 Fonts

- **The collection is read from `/system/fonts` at start**, not compiled in.
- **DejaVu Serif, its bold, and the Sans and Mono obliques join the fonts**, under DejaVu's
  licence already shipped, so `serif` and italic are drawn as faces, not synthesised.

### D.3 A page rendered in a gate

- **`blitz-render`, a test port, renders a fixed page to a picture** in `test-qemu`, and the host
  compares it with the same code's render on Linux: the engine is deterministic, and the pass
  pins its SIMD level so the two agree.
- Its time and peak memory are printed, from `/proc/memory`.

---

## Part E — The browser

`nxweb`, a port: a window, a page, the network, navigation. Its pieces are Blitz's providers,
which a program implements: the network, the shell (redraw, title, clipboard) and navigation.

### E.1 The window

- **A `libui` window**: its title bar, a toolbar (back, forward, reload or stop, the address field),
  and the page as a custom node, painted from `vello_cpu`'s buffer, red and blue swapped into
  `XRGB8888`, damage the page's rectangle.
- **Scrolling**: the wheel, the keys (arrows, Page Up and Down, Space, Home, End), and a scrollbar;
  a page's own scroll containers through Blitz.
- **Resize** lays the page out again.

### E.2 Input into the page

- **Pointer and keys into Blitz's events**, the toolbar's height taken off; text from the keymap.
- **Forms**: text fields, check boxes, buttons, submission.
- **The clipboard**: copy and paste of text through `/dev/clipboard`.

### E.3 The network

- **Blitz's `NetProvider` on our HTTPS client**: `ureq` as `fetch` takes it, rustls on graviola,
  `webpki-roots` and `/system/tls`, the connections on worker threads, at most six to a host.
- **Redirects, compressed bodies, and cookies held for the session**; a cache in memory;
  `data:` and `file:` URLs.
- **What a fetch refuses is said**: a name not found, a certificate refused, a status, a timeout.

### E.4 Navigation

- **Links, forms by GET and POST, back, forward and reload**, a history for the window.
- **The address field**: no scheme is HTTPS, as `fetch` takes it.
- **The page's title is the window's**; an error is a page of ours; `about:blank`.

### E.5 On the desktop

- **A launcher entry**, `nxweb URL` from the shell, and `nxweb(1)`.

### The gate

- **A site served from the host** by xtask over HTTPS with the test authority, as Phase 8's gate
  serves its page: an index with a stylesheet, a PNG, a JPEG, a link and a form; a second page.
- **The gate opens `nxweb` on it, compares the page's region of the screen with the host's render
  of the same page, follows the link, compares again, and goes back.**
- Controls: the link not followed; the stylesheet not fetched; the history not kept.

---

## Part F — On the laptop

The maintainer boots the live stick with a cable in, and `nxweb` opens a real page over HTTPS,
follows a link and goes back: Wikipedia's and Hacker News's, which need no scripts. What it does
not render is written down for later.

---

## Part G — JavaScript (stretch)

The phase is complete without it (call 2). If it is not built, it is deferred with its triggers.
- **`blitz-vibey-script` vendored from Blitz's repository** at the pinned tag (it is unpublished),
  with its `file:` arm patched; Boa 0.22 from crates.io; 81 more crates and 5.5 MB.
- **In `nxweb`**: a page's scripts run when scripts are on; external scripts fetched through our
  network; timers driven by the window's loop, without Blitz's timer thread; events through the
  document; the console and script errors to the log.
- **A switch**, scripts on or off for the window, and a run-time limit so a script cannot hold the
  window.
- **The gate**: a page whose content a script builds, and Blitz's Preact TodoMVC example served by
  xtask: a todo typed and listed.
- **On the laptop**: a lightly scripted real page.

---

## Part H — Miri at the phase's end

As Phase 8's Part G: the kernel and the job's targets the phase changed, under both models,
triaged. The ports, `nxweb` among them, are not in the job: their `unsafe` is their crates'.

---

### The parallel track: package management and system administration

**It blocks on nothing and nothing blocks on it**, which is why it is recorded here as an
opportunistic track rather than a phase. Pulled up from the Phase 3 backlog:

- [ ] Package manager daemon (list / add / remove store paths)
- [ ] Generation manifests plus atomic switch and rollback
- [ ] Store GC (mark reachable, sweep unreachable)

The content-addressed store already exists and already projects `/bin`; this is the
administration layer over it, and it becomes worth building the first time installing something
on the laptop is a thing somebody wants to do twice.

### Deferred, with triggers

- **Per-process memory limits**, copy-on-write data and shared text: a program starving the
  machine, or many instances of one program.
- **Cursor shapes** (a hand over a link, an I-beam over text): the compositor's one arrow is met
  first by the browser; a person asking.
- **Text past ASCII, a horizontal wheel, the mouse's back and forward buttons**: the keymap and the
  input drivers.
- **Tabs, bookmarks, history and cookies kept across sessions, downloads**: a person using the
  browser twice.
- **HTTP/2**: `ureq` speaks HTTP/1.1; a page measured slow for it.
- **`Desktop::Open` for URLs**, so the shell opens a link in the browser: a second program that
  shows one.
- **The other servers onto readiness**: each one's own trigger in `TODO(server-fanout)`.

### Definition of Done

- **The browser renders and navigates a real page, over the network, on real hardware** (F).
- **The same in a gate**, against a site on the host, so CI holds everything but the laptop (E).
- **Miri at the phase's end** triaged (H).

### What Phase 9 does not do

A modern web platform. No workers, no WebGL, no video, no extensions — the goal is a browser
that proves the system, not one anybody would switch to. JavaScript is a stretch (G), not a
promise.
