# Namespaces and Resource Servers

**Status:** Implemented — `kernel/src/object/namespace.rs`, with userspace resource servers
(fs-server, profile-server, auth, tty) bound by supervisors. Deferrals are marked inline.
Verified 2026-08-05; copying (`sys_ns_create(from)`) added and the `BIND_NAMESPACE` gate corrected
to "enforced" 2026-09-23; a server minting a narrower endpoint on request (the device manager's
info-only one) described 2026-09-24; a resolve continued in a namespace a server hands back
(`OBJECT_KIND_SUBNAMESPACE`) built with administration Part C.4, 2026-09-24; a direct-handle bind
needing `TRANSFER`, 2026-09-29.

Nitrox has **no global filesystem tree, no mount table, no VFS**. What it has
instead is the **per-process namespace**: a private map from paths to resources.
Looking up `/store/config` is meaningful only relative to *your* namespace; there
is no system-wide namespace that all processes share. A resource your namespace
does not bind simply does not exist for you — a lookup returns *not found*, not
*permission denied*. Sandboxing is by **construction** (what a supervisor chose to
bind into your namespace), not by permission checks layered over a shared tree.

This document is the design for the namespace substrate and the resource-server
model that rides on it. It is the contract `docs/rationale/why-supervisor-registration.md`,
`docs/architecture/ipc.md`, and the storage/fs slices refer to. Exact ABIs (the
`sys_ns_*` signatures, the rsproto wire format) live in `docs/spec/`; this is the
*why* and the *shape*.

> **Implementation phasing.** This doc designs the whole model, but it lands in
> three waves (the slice-3/slice-7 split was decided 2026-06-22 — see the decision
> log). **Slice 1 (the namespace substrate)** builds the `Namespace` object,
> resolution, the four `sys_ns_*` syscalls, and **direct-handle** bindings.
> **Slice 3 (in-kernel resource servers)** adds the **in-kernel** server framework —
> the `KernelServer` binding target, the synchronous `OpStatus` dispatch (no IPC),
> the registry, and the first servers (`/dev/entropy`, `/proc/self`) bound at boot.
> **Slice 7 (userspace resource servers, with the fs-server)** adds the
> **IPC-forwarded** path — the `UserspaceServer` binding target, the reply's completion of
> the caller's lookup, `librsproto`, and the Ready handshake — built when the fs-server, the
> first userspace RS, consumes it. Each section below marks which wave it belongs to.
> The async lookup *contract* is fixed in slice 1 (see "Lookup is asynchronous")
> precisely so slices 3 and 7 need no ABI change.

## The Namespace object

A `Namespace` is a kernel object (`KObjectType::Namespace`), reached through a
handle like everything else, and **per-process**: each process holds a handle to
the namespace it resolves names against (`Process::namespace`). A namespace is an
ordered set of **bindings**, each:

```
Binding { path, target, rights }
```

- **`path`** — the absolute path prefix this binding owns (e.g. `/dev/log`).
- **`target`** — what the path resolves to (see "Binding targets").
- **`rights`** — the maximum rights a lookup through this binding may obtain. The
  supervisor that created the binding chose them; a lookup can only *attenuate*.

A namespace is **not a filesystem** — it is a *view*. It holds no inodes, no
blocks, no directory contents; it maps name prefixes to the resources (kernel
objects or resource-server endpoints) that *do* hold those things. Two processes
with different namespaces resolving the same path reach different resources, or
one reaches a resource and the other reaches nothing.

There is deliberately **no global namespace, no global mount table, no global
dentry/inode cache** in the kernel (see `docs/rationale/why-no-global-vfs` in
`deferred-decisions.md` non-goals). The only namespace state the kernel holds is
the set of per-process `Namespace` objects (plus, in slice 3, a flat resource-server
registry).

## Path grammar

Paths cross the syscall boundary as **bytes + length** (`UserPtr<u8>, len`), not
NUL-terminated C strings — consistent with the rest of the syscall ABI. A path is:

- **Absolute** — begins with `/`. (There is no per-process "current directory" in
  the kernel; a userspace cwd, if any, is resolved to an absolute path before the
  syscall.)
- **`/`-separated** into components. The empty path is invalid; `/` is the root.
- **Bounded** — at most `NS_PATH_MAX` bytes (**1024** in v1). Longer → rejected
  (`InvalidArgument`).
- **Normalized by the caller** — v1 rejects `.`, `..`, empty (`//`), and trailing
  `/` (except root) components rather than normalizing them in the kernel. Path
  traversal tricks therefore cannot exist: a path is a literal sequence of
  components. (Normalization/`..` handling, if ever wanted, is a userspace concern
  layered above, never a kernel one — it would reintroduce the ambient-authority
  hazards namespaces exist to avoid.)

Paths are **byte strings**, not required to be UTF-8 at the kernel level (the
kernel compares bytes); userspace conventions may restrict them further.

## Resolution

A lookup resolves a path against the namespace by **longest-prefix match**: the
binding whose `path` is the longest prefix of the looked-up path (on component
boundaries) wins. Resolution yields:

```
(binding, suffix)
```

where `suffix` is the remainder of the looked-up path after the binding's prefix.
For a **direct-handle** binding the suffix must be empty (a direct handle is a
leaf — it has no sub-paths); a non-empty suffix is *not found*. For a
**resource-server** binding (slice 3) the suffix is what the kernel forwards to
the server ("you own `/store`; the client wants `/store` + `config`").

Examples (bindings `/dev` → devfs RS, `/dev/log` → logd RS, `/store` → a
`MemoryObject`):

| Looked-up path | Resolves to | Suffix |
|---|---|---|
| `/dev/log` | `/dev/log` (logd) — longest prefix | `` |
| `/dev/tty0` | `/dev` (devfs) | `tty0` |
| `/store` | `/store` (the MemoryObject, direct) | `` |
| `/store/x` | `/store` direct binding, non-empty suffix → **not found** | — |
| `/net/...` | no covering binding → **not found** | — |

**Rights attenuation.** A lookup requests at most some `rights`; the resolved
handle's rights are `requested ∩ binding.rights`. A binding can only *reduce* what
its subtree grants; a client can only *reduce* further. Authority never amplifies
through resolution — the core capability invariant (`docs/rationale/why-capabilities.md`).

The slice-1 store is a small per-namespace list scanned for the longest match
(bindings are few — a handful per namespace). A prefix trie is a later
optimization if a namespace ever grows large enough to matter; the resolution
*contract* (longest-prefix, suffix, attenuation) is independent of the structure.

### Subtree scoping (userspace-server bindings)

By default a resource-server binding forwards the bare `suffix`, so it exposes the
server's *whole* tree from the server's root. A **userspace-server** binding may
additionally carry a **base path** — a scoping prefix the kernel prepends to the
suffix before forwarding — so the binding exposes only a *sub-tree* of the server:

```
binding /home → fs-server, base "/home/alice"
lookup  /home/notes   →  suffix "notes"  →  forwarded as  home/alice/notes
lookup  /home         →  suffix ""        →  forwarded as  home/alice
```

Nothing above `/home/alice` is nameable through this binding — the isolation is
structural (this is how a session manager scopes a login to its user's home; see
[session-and-auth](session-and-auth.md)). The base is set at bind time
(`sys_ns_bind`'s `base` argument) and validated like any binding path — no `.`/`..`
components — so, combined with the lookup path itself being validated, a forwarded
path can never escape the subtree. The wire protocol is unchanged: the server
receives one server-relative path and resolves it, unaware a base was prepended. An
empty base is the original whole-tree behaviour.

> **One server, many bindings (bind-mount).** Subtree scoping is a property of the
> *binding*, so the same server is exposed through several bindings — whole-tree at
> one path, a scoped sub-tree at another, in different namespaces. Binding the same
> server endpoint again **shares its registration** (the kernel's per-connection
> bookkeeping) rather than minting a rival: one connection, many names, each carrying
> its own base + rights. This is exactly a Linux **bind mount** — the registration is
> the shared "superblock," a binding is a (bind-)mount of it. Sharing keeps reply
> routing correct (the endpoint→registration back-pointer stays a single consistent
> target) and is efficient at scale — a handful of supervisors and every session view
> reach one fs-server over one connection, not N. The registration tracks several
> outstanding forwarded requests at once (correlated by `request_id`); its refcount
> keeps it alive while any binding references it. A separate per-binding channel
> (server-side multiplexing) is deliberately *not* used — it buys no real parallelism
> against a single-threaded server and costs a channel + serve-loop slot per view.

## Binding targets

A binding's `target` is one of:

| Target | Meaning | Lands |
|---|---|---|
| **`DirectHandle`** | A bound kernel-object `ObjectRef` (a `MemoryObject`, a `DeviceNode`, …). Lookup returns the object directly. The leaf case. | **slice 1** |
| **`KernelServer`** | A **Kernel Server**: a dispatch id/function the kernel calls during lookup. The server *computes* a handle synchronously (no IPC). Backs `/proc/self`, `/dev/entropy`, … | **slice 3** |
| **`UserspaceServer`** | An IPC endpoint to a **Userspace Server**. Lookup forwards the suffix over IPC; the server answers with a handle. | slice 7 |
| **`SubNamespace`** | Another `Namespace`, overlaid at the prefix — composition. Lookup recurses into it with the suffix. | later |
| **`Rewrite`** | Rewrite the prefix and re-resolve — aliasing/redirection. | later |

Slice 1 implemented only `DirectHandle` (the `target` field was a bare `ObjectRef`).
Slice 3 introduces the `BindingTarget` **enum** with the `KernelServer` variant
(`DirectHandle` + `KernelServer`); `UserspaceServer` (IPC) lands in slice 7,
`SubNamespace`/`Rewrite` later.

### The kind is chosen by the kernel, from the resource's type

You do not select a target. `sys_ns_bind` takes a resource handle and decides:

> **An `IpcChannel` binds as a `UserspaceServer`. Every other object type binds as a
> `DirectHandle`.**

That is the whole rule, and it is worth stating because the table above reads as a menu.
There is no way to bind a channel as a plain resource, and none is wanted — but the
consequence catches people:

**A channel has two roles, and they are indistinguishable by type.** A *forwarding
endpoint* is the channel the kernel sends `Namespace::Resolve` down; a *client channel*,
minted by a server in reply to such a resolve, speaks that server's own protocol. Binding
the second one is silently wrong: the kernel adopts it as a server, so the path exists and
every lookup through it comes back `Unsupported` from a peer that has never heard of
`Namespace::Resolve`. The fix is always to bind the forwarding endpoint — see
[console-and-tty.md](console-and-tty.md), where getting this backwards produced a
`/dev/tty` that could not be opened.

A **direct handle** is a supervisor binding a concrete object — a `MemoryObject` at
`/store`, the console `DeviceNode` at `/dev/console` — that lookup
returns (rights-attenuated). A **`KernelServer`** is the answer for resources that must be
*computed per lookup* (e.g. `/proc/self/process`, which depends on *who* is asking)
without spinning up a userspace process — see "In-kernel resource servers" below.

## A directory handle is a session, and the server decides

There is **no "open directory" syscall**. A directory handle is an IPC **session channel**
the owning server mints and transfers, returned from an ordinary `sys_ns_lookup`.
`librsproto::session::Dir::resolve` is nothing but a lookup; the endpoint it gets back speaks
`OP_FILE_READ_DIR`, `OP_FILE_MKDIR`, `OP_FILE_UNLINK` and friends.

**The server chooses object-or-session, from what the path denotes** — not the kernel, and
not the requested rights. The fs-server runs `ext4::resolve_dir` on the suffix first: a
suffix naming a directory inode gets a session (`OBJECT_KIND_CHANNEL`, the channel in
`handles[0]`); one naming no directory (`NotFound`) falls through to the file path and gets a
`FileObject`. **Any other failure of the walk is the answer** (pre-Phase-7 Part H.4): a directory
read as a file is `NotFound`, so an `Io` on the way would have said it was not there.

The client's requested rights are a *separate* axis. `DIR_SESSION_RIGHTS`
(`SEND | RECV | WAIT`) are the rights appropriate to a channel, and the returned handle is
attenuated to them — but asking for them does not *make* the answer a session, and a
server that returns an object regardless is not violating anything the kernel enforces.

Two consequences worth stating, because both have already bitten:

- **Answering resolves is not enough to make your subtree listable.** A server that only
  handles the object case leaves `Dir::resolve` failing at the transport level, and every
  listing of its subtree reports the filesystem as unreachable. That is exactly what the
  profile server does at `/bin` today.
- **Ordering between the two paths matters.** The fs-server checks `rename` *before* the
  directory-session path, because that path infers "this is a directory" from the same
  resolve — without the ordering, `move` on a directory would silently open a session
  instead of renaming.

## A listing is the union of two sources

No single component knows what is "in" a path, because two different things put names
there. A listing is therefore the union of:

1. **The bindings beneath the path** — `sys_ns_enumerate` walks the caller's own
   namespace. Local and cheap: no IPC, the kernel is reading a list it already holds.
2. **The filesystem under the path** — `Dir::resolve` + `OP_FILE_READ_DIR` to whichever
   server owns it.

Bindings **shadow** same-named filesystem entries, exactly as a mount point shadows the
directory it covers.

This is why `/` genuinely needs both (the root filesystem's own entries *plus* `/dev`,
`/bin`, `/log` alongside them), while `/dev` is all bindings and no filesystem, and
`/system` is the other way round. A path with neither is a real error; a path with only
bindings is an ordinary kernel-served directory, not a failure.

A caller that asks only one source gets a confidently wrong answer rather than an error,
which is why the coreutils merge both and why `libfs`'s private `children` — used by the
recursive tree walks — deliberately uses **filesystem entries only**: descending into a
binding would walk out of the tree being copied or removed.

## Lookup is asynchronous

`sys_ns_lookup` returns a **`PendingOperation`** (`docs/architecture/`… the
async-I/O primitive), not a handle directly. The completion delivers either the
resolved resource handle or an error.

This is because the *general* lookup blocks: resolving through a `UserspaceServer`
binding is `syscall → kernel resolves → IPC round-trip to the server → server
returns a handle`. A blocking operation must return a `PendingOperation` and have
the caller block in `sys_wait` — never block inside the syscall (the async-first
rule, `docs/rationale/why-async-syscalls.md`). We commit to that shape **from
slice 1** so the syscall ABI never has to change when forwarding arrives.

**Delivering a handle through a completion.** A `PendingOperation` today completes
with only an `i32` status — it cannot carry a 64-bit handle. So this slice grows
the completion record: `IoResult` gains a **`result: u64`** word (16 → 24 bytes,
`result` at offset 16; existing offsets unchanged — exactly the growth
`docs/spec/` reserved for "richer waitables that report payloads"). A `sys_wait`
on a completed lookup PO returns `IoResult { handle: <the PO>, status: 0,
result: <the resolved handle> }`; on error, `status` is the negative `KError` and
`result` is 0. Edge-style waitables (timers, channels) report `result = 0`.

**Where the resolved handle is installed: by the read.** However a lookup resolves, its
PO completes with the resolved object and rights **parked in it**, and no handle yet. The
handle is made when `sys_wait` reports the completion, into the reader's table, and is
every later read's `result`.
- **Slice 1 (direct handles)** and **slice 3 (in-kernel servers):** the lookup
  resolves entirely in the caller's syscall context (no IPC), and returns a
  **pre-signalled** PO. The caller's `sys_wait` returns immediately: the full async
  result path, synchronously, without IPC.
- **Slice 7 (userspace servers):** the lookup forwards over IPC and returns a
  *pending* PO, which the server's reply completes.

**A PO closed before it is read releases its object, and leaves no handle.** Until
2026-10-28 the reply installed the handle in the original caller's table at once, so a
client that gave up on a slow server, at a deadline or by dropping a future, was left a
handle whose value it never learnt (safety survey rt-d6, and sup-d4: two late answers
used up device-mgr's info endpoints). The userspace contract is unchanged:
`lookup → PO → sys_wait → IoResult.result`.

## The capability model

Three handle rights govern a `Namespace` (already defined in
`kernel/src/libkern/handle.rs`; principal mask `LOOKUP | BIND` in
`handle/type_rights.rs`):

- **`LOOKUP`** — resolve names. A client process holds a `LOOKUP`-only handle to
  its namespace.
- **`BIND`** — add a binding.
- **`UNBIND`** — remove a binding.

A handle's rights bound what `sys_ns_*` it may call: `sys_ns_lookup` needs
`LOOKUP`, `sys_ns_bind` needs `BIND`, `sys_ns_unbind` needs `UNBIND`. Because
authority is the handle, **you can only bind into a namespace you hold a
`BIND`-righted handle to** — and supervisors hand clients `LOOKUP`-only handles.
This is the capability-correct gate, and it is what slice 1 enforces.

**`BIND_NAMESPACE` (a system capability) is an *additional* gate**, above the
handle right, and `sys_ns_bind` enforces both. It concentrates *all* namespace
mutation in a few coordination roles (init, service-mgr, the session supervisors,
`desktop-shell`) so namespace policy has a chokepoint that can be audited — see
`docs/rationale/why-supervisor-registration.md` and [syscaps](syscaps.md).
**Unbinding is not gated by it**: `sys_ns_unbind` needs only the `UNBIND` right.
(This paragraph described the syscap as future work until 2026-09-23; it had been
enforced since Phase 3 slice 6 Part C, 2026-07-14.)

**Removing a binding can widen what a namespace reaches**, not only narrow it.
Resolution is longest-prefix, so a path under a removed binding falls to the next
shorter one: with `/` bound to a filesystem and `/home` to alice's subtree of it,
`/home/bob/x` resolves through `/home` and stays in alice's; unbind `/home` and it
resolves through `/`, to bob's. Since a namespace can be copied (below), **any holder of a
namespace can make a copy it may unbind in**, so this is a rule for whoever builds
one:

> **A narrower binding must never be what hides part of a broader one.** If a path
> under a binding must be out of reach, the broader binding must not reach it —
> bind a subtree base, or bind less — rather than covering it with a narrower
> binding a copy can remove.

No namespace built to confine depends on covering (checked 2026-09-23). A
session's and an application's — both built by `libsession::build_namespace` since administration Part
F.1, an application's from `desktop-shell` — bind subtrees — `/home`, `/bin`, `/applications`,
`/system/fonts`, `/system/manual`, `/system/tls`, `/dev/…` — with nothing narrower beneath any of them that hides
part of it, and a view adds only `/dev/blk/<n>` and its `info`, the same server's
two names for one disk. Services share `init`'s root, which binds the whole root
filesystem at `/` and so confines nothing to begin with. The kernel test
`unbinding_a_narrower_binding_in_a_copy_exposes_the_broader_one`
(`kernel/src/object/namespace.rs`) pins the behaviour.

**Copying a namespace** (`sys_ns_create(from)`) copies every binding of one the caller can
`LOOKUP` into a new namespace it holds with full rights. The copy is a
**snapshot** — the targets are shared (a registration stays alive while either binds it), but a
later bind or unbind in one does not reach the other — so a copy can be sent, pruned, or have
bindings added by a holder of `BIND_NAMESPACE`, and the source is untouched. It exists for the view
broker, which runs a program in its caller's namespace plus a profile's grants: the caller sends a
copy, and the broker copies *that* again before binding anything, since whoever sent a namespace may
still hold a handle to it (`docs/planning/administration.md` § Part A).

**Supervisor-mediated binding.** Resource servers never bind themselves; a
supervisor holding the binding authority does it on their behalf after a Ready
handshake. That protocol is in "Resource servers" below and in the rationale doc.

## The lookup cache

Resolution is a hot path (every open, every fault-in on a file mapping). Each
`Namespace` keeps a small, bounded, pre-reserved **cache of recently-resolved
paths → (binding, attenuated rights)**. A cache entry is invalidated when a bind
or unbind touches a path that could change that entry's resolution (conservatively:
any unbind/bind on the namespace flushes affected entries; v1 may flush the whole
cache on any mutation — mutations are rare, lookups are frequent). The cache is an
optimization with no semantic effect; it is the last code part of slice 1 and can
be added without changing the resolver's contract.

## Resource servers

**Resource server** is the **umbrella** term: anything that owns a namespace subtree
and answers lookups for it by returning an `OpStatus`:

- **`Completed(handle)`** — the answer is ready now (a handle to the resolved
  resource).
- **`Rejected(error)`** — the request is refused.
- **`Pending`** — the answer arrives asynchronously (slice 7; see below).

That umbrella has exactly **two kinds** (children), which share the contract above
but differ in *where the server lives* and *how it is dispatched*:

```
            Resource Server            (umbrella: lookup → OpStatus)
            /                \
   Kernel Server        Userspace Server
   (in-kernel,           (separate process,
    direct dispatch,      over IPC,
    binding target        binding target
    `KernelServer`)       `UserspaceServer`)
       slice 3                 slice 7
```

- A **Kernel Server** (**slice 3**) is a kernel module reached by a **direct function
  call** during lookup. No IPC; answers `Completed`/`Rejected` synchronously. Bound
  by the kernel at boot. Backs `/proc/self`, `/dev/entropy`, the `/dev` stub.
- A **Userspace Server** (**slice 7**) is a separate process reached over **IPC**.
  The normal case for filesystems/devices; inherently async (`Pending`). Bound by a
  supervisor after the Ready handshake.

The two binding-target variants (`KernelServer`, `UserspaceServer`) name the two
children; "resource server" (lowercase) is the umbrella, never a binding kind.

The umbrella earns its keep through **substitutability**: because both children
answer the identical `lookup(suffix, rights) → OpStatus` contract, a path served by a
Kernel Server today can be re-bound to a Userspace Server at the same path tomorrow
with **zero client change** — the caller's `sys_ns_lookup` is unaffected by which kind
sits behind the binding. This is how a facility can graduate from an in-kernel
bring-up implementation to a userspace one (or be sandboxed by swapping in a
restricted server) without touching any consumer.

### Kernel Servers (slice 3)

The slice-3 framework is small because it reuses the slice-1 lookup machinery
end-to-end. A `KernelServer` binding holds a dispatch id into a small kernel
**registry** of server functions:

```
fn lookup(suffix: &[u8], requested: Rights) -> OpStatus   // Completed(handle) | Rejected(err)
```

`sys_ns_lookup` resolves the path to the binding as in slice 1; for a `KernelServer`
target it **calls the server function in the caller's syscall context**, gets an
object (or error), and **pre-signals the lookup's `PendingOperation`** with it,
rights-attenuated and parked for the read (§ "Where the resolved handle is
installed") — exactly the path slice-1 direct handles already take. So an in-kernel
lookup is synchronous: the caller's `sys_wait` returns immediately with the handle in
`IoResult.result`. No IPC, no new ABI. (`OpStatus::Pending` is **reserved** for
slice 7 — an in-kernel server never returns it.)

**The content model: a lookup yields a handle to a kernel object.** An in-kernel
server's job is to *produce the right handle* for `suffix`:

- `/dev/entropy` → the CSPRNG's char `DeviceNode` (the caller then reads it with `sys_io_submit`).
- `/proc/self/process` → the caller's own `Process` handle; `/proc/self/status` → a
  freshly-synthesized read-only `MemoryObject` snapshot; etc.
- `/proc/cmdline`, `/proc/cpus`, `/proc/memory` and `/proc/sched/stats` → snapshots of facts about
  the machine, the same for every reader: the boot's command line, how many CPUs are online (one
  decimal line), the memory the kernel manages and how much is free (`total=` and `free=`, in
  bytes), and the scheduler's counters. Sessions and applications hold `/proc/cpus` alone, which `libsession`
  binds as the snapshot it resolved from the root: a session and the applications it starts read the
  count of the session's build, though a CPU park for good later.
- `/dev/registry` → a snapshot of the whole device table, `/dev/registry/<id>` → that
  device's `DeviceNode` (administration Part B; the layout is
  [`device-node.md`](../spec/device-node.md) § "The registry"), `NotFound` once it has departed,
  and `/dev/registry/changes` → the change node, a `Read` on which waits for the table's next
  change (Phase 6 Part C). One server, three leaves.

**Registration is by the kernel at boot, not a handshake.** In-kernel servers are
always present, so the kernel binds them into **pid 1's root namespace** during
boot (a `KernelServer` binding per server) — no Ready handshake, no `BIND_NAMESPACE`
holder needed (that machinery is for *userspace* servers, slice 7). Children inherit
these bindings through the normal namespace inheritance (slice 1, Part D).

### `/proc/self` — self-reference, not ambient authority

`/proc/self/*` is an in-kernel server that resolves to the **caller's own**
resources, derived from the calling syscall context:

| Path | Resolves to | Status |
|---|---|---|
| `/proc/self/process` | the caller's own `Process` handle | **slice 3** |
| `/proc/self/thread` | the calling `Thread` handle | **slice 3** |
| `/proc/self/namespace` | the caller's root-namespace handle | **slice 3** |
| `/proc/self/status` | a read-only snapshot: `pid=`, `tid=`, and the caller's own memory, `resident=` and `peak=`, in bytes | built |

Each shipped leaf is its **own** `KernelServer` binding with **type-correct rights**
(`process`/`thread` → `SIGNAL | TERMINATE` + generic band; `namespace` → `LOOKUP` +
generic, no `BIND`) — not one `/proc/self` prefix binding, because the returned types
carry disjoint principal rights and a lookup installs `requested ∩ binding.rights`,
which must be valid for the resolved type. The binding is a dispatch id; the *answer*
is the looking-up thread's own object, so one binding is shared by all callers.

**`/proc/self/status`** is a synthesized read-only `MemoryObject` snapshot of lines a reader
finds by key: the caller's `pid=` and `tid=`, then its own memory, the frames its anonymous
mappings and loaded segments hold (`resident=`) and the most they have held (`peak=`), in bytes;
the memory objects and files it maps are their owners'.

This is **not** ambient authority, on two independent axes:

1. **Reachability is by namespace construction.** `/proc/self` resolves only if a
   supervisor bound it into your namespace; a sandbox may omit it. It is *not* a
   kernel-forced universal — the kernel binds it into pid 1's root by default, and
   normal supervisors propagate it, but a locked-down namespace need not.
2. **It is strictly self-reference.** The server reads the *current* process/thread
   from the calling context — there is **no pid parameter to forge**, so it grants
   nothing about any other process (and returned handles are still owner-pid-checked
   on use, per `handle-encoding.md`).

**Cross-process introspection** (`/proc/<pid>`, enumeration) is a **separate,
narrowly-bound** capability — a distinct server with its own global process registry,
bound only into privileged (init/admin) namespaces, scoped (a "filtered" server sees
only your subtree; a "full" server sees all). It is **deferred** (it needs the
registry and is the ambient-authority-sensitive surface); slice 3 ships only
`/proc/self`. See `os-design-v5.1.md` §"Synthetic /proc/self" + the
namespace-composition examples (standard user → filtered `/proc`; admin → full
`/proc`; sandbox → none).

### Kernel Server shapes: singleton, self-reference, registry-backed

Kernel Servers come in three shapes, distinguished by *how a lookup's suffix maps
to an answer*:

- **Singleton** (`/dev/entropy`) — one resource; the suffix is empty; every lookup
  returns a handle to the same object.
- **Self-reference** (`/proc/self/*`) — the answer is derived from the *calling
  context*, not stored state; no pid/instance parameter exists to forge.
- **Registry-backed (instance) server** (`/dev/blk`, the storage slice) — one
  binding owns a **subtree**, and the suffix (`0`, `1`, …) indexes a **runtime
  registry** of objects (`DeviceNode`s). This is the first server whose answer set
  is *discovered at runtime*.

The registry-backed shape is what reconciles two facts that look in tension:

- **The set of Kernel Server *implementations* is static** — it is the
  `KernelServerId` enum + `dispatch`, i.e. *kernel code*. A new server *kind* can
  appear only by recompiling the kernel or (later) loading a Tier 2 module. This
  is correct: it enumerates the servers compiled into *this* build.
- **The set of *resources* and *binding points* is fully dynamic** — paths are a
  runtime per-process tree, and a server *computes* its answer per lookup, free to
  consult runtime state.

A registry **bridges** the two: you cannot mint a new enum variant per discovered
disk, so one static variant (`BlockDevice`) owns the `/dev/blk` subtree and
resolves the suffix against a dynamic table. (The alternative — baking an instance
key into each binding, one binding per disk — was rejected because block devices
grow sub-paths: partitions, `/dev/disk/by-partuuid/*`. A server owning a *subtree*
is the on-design match to the umbrella definition above.)

**A registry-backed subtree answers lookups and cannot be listed**: the kernel resolves its
children on demand, and the namespace holds one binding for all of them, so `list /dev/blk` in
the root namespace is empty. The table behind `/dev/blk` is read another way: `/dev/registry` is a
server over the whole device table, in the root namespace, and the device manager serves it to
everyone else as typed tables at `/dev/devices` ([`device-manager.md`](device-manager.md)).
Outside the root namespace the question does not arise — a session or view is handed each device
as a binding of its own, and those list.

### Liveness: what is "live", and what enables it

Until the storage slice every Kernel Server is **unconditionally live** — bound
into pid 1's root at boot, always. As hardware drivers arrive, only *some* servers
matter on a given machine (an AHCI box needs no NVMe support). The enabling logic
splits across three layers, and crucially **drivers, not servers, are what's
conditional**:

1. **Compile-time — Cargo features.** Whether driver/server code is in the binary
   at all (Tier 1 features `ahci`, `nvme`, `gpt`; see `drivers-and-irps.md`).
2. **Runtime, drivers — device matching.** A **driver** (AHCI, NVMe — *not* a
   server; see `drivers-and-irps.md` § "Three concepts, kept distinct") goes live
   when a matching `DeviceNode` appears during enumeration. On an AHCI-only box the
   NVMe driver's match never fires and its code stays cold — **hardware presence
   *is* the enable**; no flag is needed.
3. **Runtime, servers — binding.** A server is "live" when a **supervisor** binds
   it (servers never self-enable — `why-supervisor-registration.md`). Today that
   supervisor is the kernel at boot.

For a registry-backed instance server, layer 3 needs **no per-server enable
switch**: bind `/dev/blk` *unconditionally* (uniform with `/dev/entropy`), and let
the **registry carry liveness**. Whichever drivers matched hardware (layer 2)
populate it; `/dev/blk/0` resolves iff a disk is registered, else `NotFound`; if no
block driver matched, the server is bound but inert — harmless. So in Phase 2 the
*only* conditional thing is the driver match. End-state, layers 2–3 graduate to a
userspace **device manager** + supervisors (driver-to-node policy, especially for
Tier 2 where a driver *process* receives a `Handle<DeviceNode>`); substitutability
lets `/dev/blk/0` move from a kernel-served node to a Tier 2 userspace endpoint with
zero client change.

### Userspace Servers (slice 7)

A Userspace Server is a process reached over IPC: a `UserspaceServer` binding points
at its endpoint, lookup **forwards** the suffix over IPC, the server answers with a
handle, and the kernel parks it in the lookup's `PendingOperation`, which the caller's
`sys_wait` installs (the `Pending` path — the PO completes when the server replies).
This is built with the **fs-server** (the first Userspace Server) and needs:
the `UserspaceServer` binding target, IPC-forwarded lookup, the parked result,
the `librsproto` codec (`docs/spec/rsproto-wire-format.md`), and the registration
handshake below. Kernel Servers (slice 3) need **none** of it.

**Registration: the Ready handshake.** Userspace servers **do not register
themselves** (`why-supervisor-registration.md`). A supervisor:

1. spawns the RS with what it needs (a block-device handle, a log channel, a
   minimal own-namespace, and a **control channel**) — but **not** `BIND_NAMESPACE`;
2. the RS initializes, creates its serving endpoint (`sys_channel_create`, keeping
   the receive end), and sends **Ready** (with the endpoint handle) on the control
   channel (`docs/spec/rsproto-wire-format.md` § Ready) — or, if initializing found
   it cannot serve (an fs-server over a device with no filesystem it can read), a
   **refusal** carrying its reason and no handle, and exits; the supervisor reports
   the reason and binds nothing;
3. the supervisor receives Ready and calls `sys_ns_bind(ns, path, endpoint, rights)`
   to bind the endpoint at the chosen path with chosen rights;
4. lookups resolving to `path` are now routed to the endpoint.

The control channel persists as the supervisor↔RS management channel (shutdown,
reload, health, swap-in-place).

**A narrower endpoint, minted on request** (administration Part B.4). A resolve answered with a
channel hands the caller a channel end, and **any channel end binds as a forwarding endpoint** —
`sys_ns_bind` adopts an `IpcChannel` whatever its origin. So a server can mint a second endpoint of
its own and answer a resolve with it: resolves through wherever that is bound arrive on a serving
end the server knows, and it can answer a narrower set there. The device manager is the first. On
the endpoint `/svc/devices` reaches it hands devices to their owners; on the **info-only** endpoint
`service-mgr` resolves at `info-endpoint` and reaches through a route it couriers to the login
supervisors (administration Part E.1b), it answers only its tables. That is **attenuation by
construction**, for authority no right on a handle can express: a process that holds the info-only
endpoint with `BIND_NAMESPACE` can bind it with any base and still reach nothing but the tables. It
is not self-registration — the server mints, and a supervisor still decides where it is bound
([`rsproto-devices-ops.md`](../spec/rsproto-devices-ops.md)).

### A server can hand back a namespace

*(Administration Part C.4, 2026-09-24.)* A userspace server can answer a resolve with
**`OBJECT_KIND_SUBNAMESPACE`**: a `Namespace` it holds `LOOKUP` on, and what the path it was sent
stands for there. The first `consumed` bytes of the suffix stand for `base`
([`rsproto-namespace-ops.md`](../spec/rsproto-namespace-ops.md) § *The `SUBNAMESPACE` body*). The
kernel **continues the resolve** in that namespace, at `base` plus the rest of the suffix. It
carries the same operation (a plain lookup, a size change, a rename), the same requested rights,
the same caller and the same `PendingOperation`, which completes when the resolve ends,
wherever that is.

It is what lets the storage service answer for `/storage/<label>/…` without standing between a
program and the filesystem it names, and since administration Part C.5b it does
([`storage.md`](storage.md) §6). The service replies with the mount's namespace, and the file the
program gets is installed by the mounted server's own reply, into the page cache of that server's
registration. **The namespace handle must carry `TRANSFER`** as well as `LOOKUP`, as every handle a
reply moves must. The storage service's first reply lacked it, the send failed, and the resolve,
which the kernel waits on with no deadline, hung until the service learned to answer a failed send
with an error.

- **Both paths of a rename continue.** The destination must begin with the same `consumed` bytes,
  so that it is under the same answer, else `Unsupported`, the cross-filesystem result a caller
  falls back to copy + unlink on. In the replied namespace both must then land on one server, as
  in any rename.
- **Four deep, then `TooLarge`.** A server answering into itself is bounded.
- **Never onto a kernel server.** A continuation runs in the replying server's
  `sys_channel_send`, and `/proc/self` answers for whoever is calling: continued onto it, the
  caller would receive the *server's* process, thread or namespace. So a continuation that
  resolves to a kernel server is `Unsupported`. A direct binding is installed, and a userspace
  server is sent the request.
- **It widens no server's power.** A server that can hand back a namespace could as well have
  resolved the path there itself and handed back what it found.

The continuation is the half of `sys_ns_lookup` after the syscall's own checks
(`resolve_and_start` in `kernel/src/syscall/table.rs`), so a first resolve and a continued one
dispatch identically. A pending lookup keeps what it asked for, the operation and a rename's
destination, since the user pointers they arrived by are gone by the reply.

## Kernel vs userspace split

| Concern | Where |
|---|---|
| `Namespace` object: hold bindings, resolve, attenuate rights, cache | **kernel** (slice 1) |
| `sys_ns_create/bind/unbind/lookup` | **kernel** (slice 1) |
| `KernelServer` binding target + in-kernel dispatch registry | **kernel** (slice 3) |
| In-kernel servers (`/proc/self`, `/dev/entropy`, `/dev` stub) + boot binding | **kernel** (slice 3) |
| Routing a resolved lookup to a server endpoint over IPC; the registry | **kernel** (slice 7) |
| Completing the caller's lookup on an RS response | **kernel** (slice 7) |
| Userspace Server impl: `OpStatus` codec + the rsproto wire format | **userspace** (`librsproto`, slice 7) |
| Deciding *what* to bind *where* (system construction) | **userspace** supervisors (init/service-mgr) |

The boundary is strict: the kernel never touches a server's internal state or
policy; a server never touches namespace bindings.

## The syscalls

Full signatures and error space: `docs/spec/syscall-abi.md`. In brief:

- **`sys_ns_create(from) -> handle`** — a fresh `Namespace` with full namespace
  rights (`LOOKUP | BIND | UNBIND` + generic management): empty if `from` is null, else
  a snapshot copy of `from`'s bindings, which needs `LOOKUP` on `from`.
- **`sys_ns_enumerate(ns, index, out, count) -> n`** — up to `count` bindings from the
  `index`-th, at most 64, written to an array: how many. Needs `LOOKUP`.
- **`sys_ns_bind(ns, path, path_len, resource) -> 0`** — bind `resource` (a direct
  handle in slice 1; a userspace-server endpoint in slice 7) at `path`. Needs `BIND`
  on `ns` and the `BIND_NAMESPACE` syscap, and **a direct handle needs `TRANSFER` and
  `DUPLICATE`**: every resolve of the binding mints a handle to the object, so a bind gives it
  away as a send does (PR #342 review, 2026-09-29), and the binder keeps its own, so it is a
  copy (2026-11-13). In-kernel `KernelServer`
  bindings are made by the kernel at boot, not through this syscall.
- **`sys_ns_unbind(ns, path, path_len) -> 0`** — remove the binding at `path`. Needs
  `UNBIND`.
- **`sys_ns_lookup(ns, path, path_len, rights) -> PendingOperation`** — resolve
  `path`, requesting at most `rights`; the PO completes with the resolved handle
  (`IoResult.result`) or an error (`IoResult.status`). Needs `LOOKUP`.

Their numbers are in [`syscall-abi.md`](../spec/syscall-abi.md#syscall-numbering); pre-stabilization.

## Scope summary

| Item | Slice 1 (substrate) | Slice 3 (in-kernel servers) | Slice 7 (userspace servers) |
|---|---|---|---|
| `Namespace` object + binding store | ✅ | | |
| Longest-prefix resolution + attenuation | ✅ | | |
| `DirectHandle` bindings | ✅ | | |
| `sys_ns_create/bind/unbind/lookup` | ✅ | | |
| Async lookup contract (`PO` + `IoResult.result`) | ✅ (pre-signalled) | (reused, synchronous) | (real forwarding) |
| `BIND` handle-right gate | ✅ | | |
| `BIND_NAMESPACE` syscap gate | (deferred — syscap model) | | |
| Lookup cache | ✅ | | |
| Per-process `Namespace` + spawn inheritance | ✅ | | |
| `BindingTarget` enum + `KernelServer` dispatch + registry | | ✅ | |
| In-kernel servers (`/dev/entropy`, `/proc/self`, `/dev` stub) + boot binding | | ✅ | |
| `OpStatus` (`Completed`/`Rejected`; `Pending` reserved) | | ✅ | (`Pending`) |
| `UserspaceServer` (IPC) target + forwarded lookup + the reply's completion | | | ✅ |
| `librsproto` codec + Ready handshake | | | ✅ |
| Cross-process `/proc` (filtered/full) + process registry | | (deferred) | (deferred) |
| `SubNamespace` / `Rewrite` targets | | | (designed; later) |

## Where to read more

- `docs/rationale/why-supervisor-registration.md` — why supervisors bind, not servers
- `docs/rationale/why-capabilities.md` — the authority model resolution attenuates within
- `docs/architecture/ipc.md` — the channels resource-server forwarding rides on
- `docs/spec/syscall-abi.md` — the `sys_ns_*` ABI and `IoResult`
- `docs/spec/rsproto-wire-format.md` — the resource-server wire format (slice 3)
