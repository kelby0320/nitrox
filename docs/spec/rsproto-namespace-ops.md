# Resource Server Protocol — Namespace operations

The `Namespace` category (`op = 0x01xx`) of the resource-server protocol
([rsproto-wire-format.md](rsproto-wire-format.md)). These operations let a
resource server answer **namespace resolution** forwarded to it by the kernel: a
client's `sys_ns_lookup` of a path bound to a `UserspaceServer` is forwarded by
the kernel as a `Namespace::Resolve` request, and the server's reply carries the
resolved resource (Phase 2: a file's content as a `MemoryObject`).

**Status:** Pre-stabilization. Introduced with Phase 2 slice 7 (the first
userspace resource server, `fs-server-ext4`). This is a **kernel↔server ABI** —
the kernel hand-codes the request/reply; `librsproto` carries the userspace
mirror. Only `Resolve` is defined; `Enumerate` and others land with their
consumers.

## Resolve (`op = 0x0100`)

Resolve a path suffix to a resource. The kernel sends this on a client's behalf
when the client looks up a path under a `UserspaceServer` mount; the `suffix` is
the path past the binding prefix (leading `/` stripped — exactly the suffix
`Namespace::resolve` yields). The server resolves it and replies with the
resource handle in `IpcMsg.handles[0]`.

### Request body

```rust
#[repr(C, packed)]
pub struct ResolveRequest {
    pub requested_rights: u64,   // offset 0  — the lookup's requested Rights bits
    pub flags: u32,              // offset 8  — RESOLVE_* flags
    pub suffix_len: u16,         // offset 12 — length of the suffix that follows
    pub _reserved: u16,          // offset 14
    // followed by `suffix` (UTF-8, suffix_len bytes; no leading '/')
}
```

`handle_count = 0`. Body length = `16 + suffix_len`.

**Flags:**

| Flag | Value | Meaning |
|---|---|---|
| `RESOLVE_FILE_AS_MEMOBJ` | `1 << 0` | Slice-7 mode: a regular file resolves to a read-only `MemoryObject` holding its content, materialised eagerly. |
| `RESOLVE_FILE_LAZY` | `1 << 1` | Slice-8 mode: a regular file resolves to a lazily page-cache-filled `File` (`OBJECT_KIND_FILE`); the reply carries the file **size**, not its bytes, and the kernel fills pages on demand via `File::ReadRange` ([rsproto-file-ops.md](rsproto-file-ops.md)). |
| `RESOLVE_GROW` | `1 << 2` | **Grow** the file to the `new_size` appended after the suffix (allocate blocks, extend the extent tree) before replying its map. For a resolve carrying `RESOLVE_OP_GROW`. `new_size` is 32 bits on the wire: the syscall refuses a larger size `TooLarge` rather than send it cut down, as for create and truncate. |
| `RESOLVE_CREATE` | `1 << 3` | **Create** the file in its parent directory if absent, before growing. Combined with `RESOLVE_GROW`. For a resolve carrying `RESOLVE_OP_CREATE`. |
| `RESOLVE_TRUNCATE` | `1 << 4` | **Shrink** the file to the `new_size` appended after the suffix, freeing the blocks past the new end, before replying its map. For a resolve carrying `RESOLVE_OP_TRUNCATE`. |
| `RESOLVE_RENAME` | `1 << 5` | **Rename** the resolved path to a second path carried after the suffix, and reply status-only (`OBJECT_KIND_NONE`) rather than an object. For a resolve carrying `RESOLVE_OP_RENAME`. |
| `RESOLVE_EXCLUSIVE` | `1 << 6` | With `RESOLVE_CREATE`, **refuse a taken name** `AlreadyExists`: a create that made nothing, as an entry of any kind holds the name, or the path is the mount's root, rather than resolve what is there. For a resolve carrying `RESOLVE_OP_CREATE_NEW`. Such a resolve never opens a directory session, and the create itself is the look (`libfsserver::serve::apply_size`). |

With `RESOLVE_FILE_LAZY` the server reports the file size and does not materialise
content up front; pages are pulled later by `File::ReadRange`. Without it the
server must materialise the content eagerly.

### Size-changing resolves

`RESOLVE_GROW`, `RESOLVE_CREATE` and `RESOLVE_TRUNCATE` append the target size as a
**`u32` immediately after the suffix**, and the server applies the change *before*
replying — so the reply's `content_len` is the file's new size and the kernel builds a
page-cache object of exactly that size. **A create or a grow that fails fails the resolve**, with
the error it met (`libfsserver::serve::apply_size`): each gives back what it took, so the kernel's
map still holds. Until pre-Phase-7 Part D only a read-only mount's refusal was answered, and any
other failure was served as the file at its old size, which the kernel installed as the size asked
for. **A truncate that fails is served as the file now is**: it may have cut the file already,
freeing blocks the kernel's map of it still names, and only a reply carrying the new map makes the
kernel let them go. Its read-only refusal, which changes nothing, fails it.

`GROW` and `TRUNCATE` are **mutually exclusive**: they move the block allocator in
opposite directions, and a caller that asked for one must never silently get the other.
A shrink is a distinct flag rather than "grow to a smaller size" for that reason.

These live on the resolve path — rather than on the directory session, where the other
name-addressed mutations live — because **the kernel owns the page cache**. A size change
the kernel never observed would leave it holding a stale size and stale pages for the
file.

### Renaming resolves

`RESOLVE_RENAME` appends, immediately after the suffix, a `dest_len: u16`, a `flags: u16`,
and `dest_len` bytes of destination suffix. `flags` currently defines one bit —
`RENAME_REPLACE` (`1 << 0`), permitting an existing destination to be unlinked as part of
the rename; without it an occupied destination fails.

**Both suffixes are mount-relative, and the kernel has already established that they share
one binding.** A destination on a different binding — or either end not on a userspace
filesystem at all — is refused by the kernel with `Unsupported` and never reaches a server,
so a server may assume the two paths are its own. `Unsupported` is also the signal a caller
needs to fall back to copy + unlink (POSIX spells this case `EXDEV`).

Rename is the one resolve that mutates the tree and returns **no object**: the success reply
is `OBJECT_KIND_NONE` with no transferred handle, and the kernel completes the caller's
`PendingOperation` with status `0` and a null result. It sits on the resolve path rather
than the directory session because it names **two** directories, and a session is scoped to
exactly one inode by construction — expressing a cross-directory move over sessions would
require holding two and correlating them, which is precisely the confinement the session
design is there to provide.

Like the size-changing resolves, a rename must be observed by the kernel: it owns the page
cache keyed to the resolved file, and a path re-pointed behind its back would leave a stale
mapping reachable under the old name.

### Reply body (success)

`RsFlags::REPLY` set, `handle_count = 1` (the resource in `IpcMsg.handles[0]`):

```rust
#[repr(C, packed)]
pub struct ResolveReply {
    pub object_kind: u16,        // offset 0  — see below
    pub _reserved: u16,          // offset 2
    pub content_len: u32,        // offset 4  — exact resource length in bytes
                                 //   (a MemoryObject may zero-pad the tail)
}
```

Body length = 8.

**`object_kind`:**

| Kind | Value | `handles[0]` | Phase 2 |
|---|---|---|---|
| `NONE` | `0` | **none** — the request mutated the filesystem and resolves to no object (`RESOLVE_RENAME`). `content_len` is unused. | ✅ |
| `MEMOBJ` | `1` | a read-only `MemoryObject` of the file content | ✅ |
| `DIRECTORY` | `2` | reserved — an open directory is answered as `CHANNEL` | — |
| `SUBNAMESPACE` | `3` | a `Namespace` the server holds `LOOKUP` on — **continue the resolve there** (§ *The `SUBNAMESPACE` body*) | ✅ (administration Part C.4) |
| `FILE` | `4` | **none** — `content_len` is the total file size; the kernel builds a page-cache object filled via `File::ReadRange`. Paired with `RESOLVE_FILE_LAZY`. | ✅ (slice 8) |
| `CHANNEL` | `5` | a live `IpcChannel` — a connection to the resolving server: a directory session, a per-principal log channel, a subscription. `content_len` is unused. | ✅ |
| `FILE_BLOCKS` | `6` | the **block device** — a Model A file: `content_len` is the file size, and the body carries the block map below. The kernel fills each page zero-copy from the device. | ✅ (Phase 3) |

These two rows were missing until the administration Part C detail pass (2026-09-24), which extends
`FILE_BLOCKS`; the kinds were in use from their slices.

For `MEMOBJ`, `content_len` is the exact byte length, so the client can trim the
`MemoryObject`'s zero-padded tail precisely. Phase 2 caps the content at **64
KiB**; a larger file replies with the error `TooLarge` (the page cache, slice 8,
lifts the cap with lazy faulting).

#### The `FILE_BLOCKS` body

The 8-byte `ResolveReply` above, then:

| Offset | Size | Field |
|---|---|---|
| 8 | 4 | `block_size` — the unit of the runs, in bytes: ext4's block, or FAT's 512-byte sector. **A power of two from 512 to a page**, else the kernel refuses the reply (below) |
| 12 | 4 | `run_count` |
| 16 | 8 | `file_id` — **the file's identity on its server**, stable for the file's life: its inode number, for ext4; its first cluster, for FAT, which has no inode — so an empty FAT file has none and replies `0`, and a truncate to zero ends its id, which its server forgets as for a removal. The kernel keeps one page-cache object per id per registration, and names the file by it in `File::Touch`; a server names the file by it in `File::Forget` before freeing it. `0` means none: the kernel gives such a file an object of its own, uncached |
| 24 | 4 | `flags` — `FILE_BLOCKS_READ_ONLY` (`1 << 0`): the file may not be written — a read-only mount's, or one a writable mount resolves once it refuses changes ([`fat-fs-server.md`](../architecture/fat-fs-server.md) § 6); the kernel installs it without `MAP_WRITE` whatever the lookup asked for. **So does a server's device handle without `WRITE`**: the kernel writes the file back to that device. Without `READ` the reply is refused `NoAccess`, as the kernel fills the file from it |
| 28 | 4 | reserved, zero |
| 32 | 24 × `run_count` | the file's `BlockRun`s, each `file_block: u64`, `device_lba: u64` (`0` = a hole), `length: u32`, `flags: u32` ([`rsproto-block-ops.md`](rsproto-block-ops.md) § `BlockRun`) |

`file_id` and `flags` arrived with administration Part C.1 (2026-09-24), moving the runs from
offset 16 to 32. Both sides are in-tree and pre-stabilization, so this was a flag-day change
(`librsproto::namespace::file_blocks_prefix` writes it, `kernel/src/rsproto.rs` reads it). Every
resolve of a file with an id, a grow, create and truncate included, updates the one object to the
size and map its reply carries.

**A reply for a cached file in another block size is refused** too, `KernelError` (PR #365 review,
finding 3): its runs were checked against its own block size, and the object the kernel caches for
the id keeps the one it was made with, so they would be used against a size nothing checked them
for. A file's block size is its filesystem's, and does not change. **So is one naming another
device**, `KernelError`: the cached object reads and writes back the device it was made with, and
`MAP_WRITE` would be decided by a device the writes never reach. A server sends one device each
time, a duplicate of its own handle, so the object is the same.

**A map the kernel cannot use is refused** (Phase 6 Part E.4): a `block_size` that is not a power of
two from 512 to a page, or a run whose ends — `file_block + length`, `device_lba + length`, and that
times `block_size` — do not fit a `u64`. The resolve fails `KernelError`, as for a body too short
for its runs. The page cache divides by the block size and multiplies a device block by it, and a
second server is one more process whose reply reaches that arithmetic. **A page must lie within one
run**, since the kernel fills and writes it as one device range, so a run that does not begin and
end on a page boundary fails the resolve `KernelError` too. FAT's server never sends one, and ext4's
only with blocks smaller than a page (`TODO(ext4-subpage-runs)`; `filesystem-data-path.md` § *A
page within one run*).

#### The `SUBNAMESPACE` body

*(Administration Part C.4, 2026-09-24.)* The 8-byte `ResolveReply` (`content_len` unused), then:

| Offset | Size | Field |
|---|---|---|
| 8 | 2 | `consumed` — how many bytes of the request's suffix the server answered for |
| 10 | 2 | `base_len` |
| 12 | `base_len` | `base` — the absolute path in the replied namespace that those bytes stand for |

`librsproto::namespace::subnamespace_reply` writes it, and `kernel/src/rsproto.rs` reads it.

**The kernel continues the resolve in the namespace, at `base` joined with what is left of the
suffix**, with the same operation, rights, caller and `PendingOperation`. So a server answering
for `fs/nitrox-root/home/a` with `consumed` 14 and `base` `/` sends the resolve on to `/home/a`.
- **`consumed` must end a component** of the suffix, and the joined path must be valid, else
  `InvalidArgument`: a server's protocol error. The handle must be a `Namespace` with `LOOKUP`,
  else `Unsupported`.
- **A rename's destination continues too**, and must begin with the same `consumed` bytes, else
  `Unsupported`, the cross-filesystem answer. `Unsupported` also answers a continuation that
  resolves to a kernel server: it runs in the replying server's syscall, where `/proc/self` would
  answer for the server.
- **At most four continuations**; a fifth `SUBNAMESPACE` reply is `TooLarge`.

### Reply body (error)

`RsFlags::REPLY | RsFlags::ERROR` set, `handle_count = 0`, body is the standard
[`ErrorBody`](rsproto-wire-format.md#error-replies): `kerror` is a `KError`
discriminant (`NotFound` for a missing path, `TooLarge` past the cap,
`Unsupported` for an unhandled kind / flag / a non-regular-file).

## How the kernel uses this (the forwarded lookup)

1. A client `sys_ns_lookup(path)` resolves to a `UserspaceServer` binding with
   `suffix`. The kernel builds a `Resolve` request (`requested_rights` = the
   lookup's rights, `RESOLVE_FILE_AS_MEMOBJ`, the `suffix`), assigns a
   `request_id`, and sends it to the server's kernel-held endpoint. The lookup's
   `PendingOperation` stays **pending**.
2. The server resolves the suffix, reads the file, and replies — transferring the
   `MemoryObject` in `handles[0]` (success) or an `ErrorBody` (failure).
3. The kernel parks the transferred `MemoryObject` in the lookup PO and signals it.
   The client's `sys_wait` installs it in the client's table and returns
   `IoResult { status: 0, result: <the installed handle> }`, or `status: <kerror>` on
   error. A PO the client closed first releases the object instead.

   **Installed rights = `requested ∩ (the rights the server granted on the
   transferred handle)`.** Unlike a Kernel Server / direct-handle binding — whose
   bound object's rights are a sensible cap on what a lookup yields — a Userspace
   Server binding's bound object is the *IPC endpoint*, whose rights (`SEND`/`RECV`/
   …) are not a meaningful cap on a returned `MemoryObject`. The meaningful cap is
   what the (trusted) server granted on the object it transfers (read-only content
   ⇒ `MAP_READ`); the binding's role is gating *whether* the client may resolve
   through the mount, which the namespace handle's `LOOKUP` right already enforces.
   The server is responsible for attenuating the transferred handle to the rights
   the content should carry. *(Recorded in the decision log, 2026-06-25; refines the
   earlier `requested ∩ binding.rights` wording, which fits the in-kernel paths.)*

The client then `sys_memory_map`s the `MemoryObject` `MAP_READ` and reads — the
identical flow it uses against the in-kernel `/initramfs` server today.

## Where to read more

- [rsproto wire format](rsproto-wire-format.md)
- [Namespaces and resource servers](../architecture/namespace-and-resource-servers.md)
- [Why supervisor-mediated registration](../rationale/why-supervisor-registration.md)
