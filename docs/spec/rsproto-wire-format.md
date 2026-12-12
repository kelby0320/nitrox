# Resource Server Protocol Wire Format

This document specifies the wire format of the resource server protocol — the binary protocol spoken by every userspace resource server over IPC. The protocol rides on top of the [IPC message format](ipc-message-format.md): each protocol message occupies the payload portion of an `IpcMsg`, with handles transferred via the message's handle list.

**Status:** Pre-stabilization. The envelope and Meta operations are committed; per-category operations (Stream, Block, Control, etc.) will be specified as their resource server implementations land. `Auth` and `Surface` have specs.

## Envelope

Every protocol message begins with a `RsMsgHeader`:

```rust
#[repr(C)]
pub struct RsMsgHeader {
    pub magic:        u32,    // 0x52534D47 = "RSMG"; offset 0
    pub version:      u16,    // negotiated per-channel; offset 4
    pub op:           u16,    // operation discriminant; offset 6
    pub request_id:   u64,    // caller-chosen correlation id; offset 8
    pub flags:        u32,    // RsFlags bitfield; offset 16
    pub body_len:     u32,    // bytes of body following header; offset 20
    pub handle_count: u16,    // handles in IpcMsg.handles[]; offset 24
    pub _reserved:    u16,    // must be 0; offset 26
}
```

Total header size: 28 bytes. Aligned to 4 bytes.

The header is followed by `body_len` bytes of operation-specific body data, encoded as a packed C struct with fields specific to the operation. See per-operation specifications below.

**A body is at most `RS_MAX_BODY`, 3,980 bytes**: an IPC message's payload, `IPC_PAYLOAD_SIZE`
(4,008 — the page less its 24-byte header *and the room for eight handles*), less this 28-byte
envelope. `librsproto::encode` refuses a longer one, and every buffer a body is built in is sized
by it. Until Phase 6 Part H (2026-10-08) five were sized by the page instead, and a full one made
a message the kernel refused: a directory listing's reply went nowhere and its client waited for
good.

### Magic value

`0x52534D47` reads as ASCII `"RSMG"` (Resource Server MesSaGe). Any IPC payload not beginning with this magic is rejected by both clients and servers as malformed. The magic catches channel confusion and helps diagnose mis-routed messages.

### Flags bitfield

```rust
bitflags! {
    pub struct RsFlags: u32 {
        const REPLY            = 1 << 0;  // this is a reply, not a request
        const ERROR            = 1 << 1;  // this is an error reply
        const LAST_IN_STREAM   = 1 << 2;  // last message in a streaming response
        // bits 3..31 reserved
    }
}
```

A reply has `REPLY` set and (optionally) `ERROR`. A streaming response has `REPLY` set on each message; the last message also has `LAST_IN_STREAM` set.

**A reply carries its request's `op` and `request_id`, an error reply too.** That is what ties it
to its request: `librsproto::session::exchange` skips a message with another id, which an earlier
call may have left queued, and refuses one with this id and another op. Its wait has no deadline,
so a server that stamps any other id on a reply hangs its client, as one that never answers does.

## Operation discriminant

The 16-bit `op` field decomposes:

```
 15            8 7              0
┌──────────────┬──────────────────┐
│ category (8) │  specific op (8) │
└──────────────┴──────────────────┘
```

| Category | Range | Meaning |
|---|---|---|
| `Meta` | `0x00xx` | Version handshake, capability query, lifecycle (`Ready`, `Unmount`) |
| `Namespace` | `0x01xx` | Lookup, enumerate, bind-forward |
| `Stream` | `0x02xx` | Read, write, seek (for streamable resources) |
| `Block` | `0x03xx` | Device block-run mapping + allocation (Model A block-fs data path) |
| `Control` | `0x04xx` | Ioctl-style, opaque to the protocol |
| `Power` | `0x05xx` | Suspend, resume, device power |
| `File` | `0x06xx` | Positioned, stateless file-content reads (page-cache fill) |
| `Log` | `0x07xx` | Reading the log back: `Read`, on a read session of the logging service's (`/log/read-endpoint`), since administration Part E.6. See [Log operations spec](rsproto-log-ops.md). The hot append path uses **no** op — see [Log records](#log-records). |
| `Auth` | `0x08xx` | Credential validation (username/password → principal). See [Auth operations spec](rsproto-auth-ops.md). |
| `Surface` | `0x09xx` | Windows, shared buffers, commit/release. See [Surface operations spec](rsproto-surface-ops.md). |
| `Input` | `0x0Axx` | Merged input events from the `input-server`. See [Input operations spec](rsproto-input-ops.md). |
| `Tty` | `0x0Bxx` | Terminal read/write/mode, served by `tty-server` at `/dev/tty`. See [`console-and-tty.md`](../architecture/console-and-tty.md). |
| `Desktop` | `0x0Cxx` | The graphical session's desktops, served by `desktop-shell` at `/dev/desktop`. See [Desktop operations spec](rsproto-desktop-ops.md). |
| `Clipboard` | `0x0Dxx` | The kill ring, served by `clipboard-server` at `/dev/clipboard`. See [`clipboard.md`](../architecture/clipboard.md). |
| `Views` | `0x0Exx` | Running a program in a view, served by `view-broker` at `/svc/views` and a session's `/dev/views`. See [Views operations spec](rsproto-views-ops.md). |
| `Devices` | `0x0Fxx` | Devices handed to the owner of their class, served by `device-mgr` at `/svc/devices`. See [Devices operations spec](rsproto-devices-ops.md). |
| `Storage` | `0x10xx` | Mounting and unmounting, and reading a device again (`Reread`, Phase 6 Part G), on an admin session of the storage service's (`/svc/storage/admin-endpoint`); a session's `Eject`, on a media session, and the service's `Changed`, on a watch (Phase 6 Part F; both through a session endpoint). See [Storage operations spec](rsproto-storage-ops.md). |
| `Services` | `0x11xx` | Starting, stopping and restarting services, on an admin session of `service-mgr`'s (`/svc/services/admin-endpoint`). See [Services operations spec](rsproto-services-ops.md). |
| `Net` | `0x12xx` | Sockets, each a channel, served by `netstack` under `/svc/net`. See [Net operations spec](rsproto-net-ops.md). |
| (reserved) | `0x13xx` – `0xFExx` | Future categories |
| `Vendor` | `0xFFxx` | Server-specific or experimental |

**This table is the allocation, and every category in it must be distinct.** That sounds
obvious and was not enforced: `Tty` took `0x09xx` on 2026-08-03 without adding a row, and
`Surface` was assigned the same range on 2026-08-05 by a registry that had no way to know.
Five ops collided exactly — `OP_TTY_READ_LINE` and `OP_CREATE_WINDOW` were both `0x0900` —
for three days, invisibly, because a channel only ever carries one category's ops and so
disambiguates them on the wire. `Tty` moved to `0x0Bxx` on 2026-08-06, when allocating
`Input` surfaced the clash.

**Add the row in the same change that picks the number.** The collision was not a
disagreement about who should own `0x09xx`; it was one server never writing itself down. A
new category costs a table row, and skipping it makes the next allocation wrong rather than
this one.

A resource server must implement at least the Meta category. Each server declares which other categories it supports via `Meta::QueryCaps`.

## Version negotiation

Every channel begins with a `Meta::Hello` exchange. Until the handshake completes, no other messages may be sent.

### Meta::Hello (`0x0000`)

Request body:
```rust
#[repr(C, packed)]
pub struct HelloRequest {
    pub client_min_version: u16,
    pub client_max_version: u16,
    pub flags: u32,
}
```

Reply body:
```rust
#[repr(C, packed)]
pub struct HelloReply {
    pub agreed_version: u16,    // chosen version, in client's [min, max]
    pub server_caps: u32,       // bitmask of supported categories
    pub server_flags: u32,
}
```

If no version overlap exists, the server replies with `RsFlags::ERROR` and an `ErrorBody` (see below). The channel is unusable thereafter.

The agreed version applies to all subsequent messages on the channel. `libos` caches the negotiated version so applications don't see it.

### Meta::Goodbye (`0x0001`)

Request body: empty (0 bytes).

Reply body: empty.

Either party may send `Goodbye` to indicate intent to close the channel. The receiver responds with a `Goodbye` reply, then both parties may close their channel handles. The control channel between a supervisor and its resource server typically uses this for clean shutdown.

### Meta::QueryCaps (`0x0002`)

Request body: empty.

Reply body:
```rust
#[repr(C, packed)]
pub struct QueryCapsReply {
    pub supported_categories: u32,  // bitmask: bit N set if category N supported
    pub server_name_len: u16,       // length of server name string
    pub server_version_len: u16,    // length of server version string
    // Followed by server_name (UTF-8) then server_version (UTF-8)
}
```

Returns the list of categories this server supports, plus identifying strings. Used for diagnostics and capability discovery.

### Meta::Ping (`0x0003`)

Request body: 8 bytes of opaque caller-chosen nonce.

Reply body: same 8 bytes echoed back.

Liveness check. Useful for the supervisor's health-check loop.

### Meta::Ready (`0x0004`)

Special: this is the message a resource server sends on its **control channel** (not its data channel) to its supervisor at startup, indicating that the resource server is ready to accept requests. Body:

```rust
#[repr(C, packed)]
pub struct ReadyMessage {
    pub server_name_len: u16,       // length of server name (informational)
    pub _reserved: u16,
    // Followed by server name (UTF-8)
    // The endpoint handle is in IpcMsg.handles[0]
}
```

The supervisor binds `handles[0]` into the appropriate namespace location after receiving this message. See [why-supervisor-registration.md](../rationale/why-supervisor-registration.md).

**A refusal in place of Ready.** A server that cannot serve what it was given — `fs-server-ext4` or `fs-server-fat` over a device holding no filesystem it can read, or one it was asked to serve writable and cannot record mounted, or the storage service with nothing to serve — sends `Meta::Ready` with `RsFlags::ERROR` set, an [`ErrorBody`](#error-replies) in place of the `ReadyMessage`, and **no handle**, then exits. `kerror` is what a request would have failed with for the same reason; `msg` is the reason, in a sentence a supervisor prints beside what only it knows (the device, the mount point). `request_id` is 0 and `RsFlags::REPLY` is clear: the message answers nothing. A supervisor treats a refusal as a failed start and closes any handle that arrived with one. Each supervisor receives them from what it starts: `init` (`userspace/init/src/ready.rs`), `service-mgr`, the storage service's among them (`userspace/service-mgr/src/main.rs`), and the storage service from the filesystem servers (`userspace/storage-service/src/mounting.rs`).


### Meta::Unmount (`0x0005`)

*(Administration Part C.3, 2026-09-24.)* Sent by a supervisor to a **filesystem server** on its
control channel, after `Ready`, to end the mount. Request body: empty. The server records the
filesystem **cleanly unmounted** as its last write — ext4's `s_state` clean bit set, FAT's state
bit cleared — unless the mount found it not clean, or during the mount something failed on the
device or found the filesystem corrupt (for ext4 any write or operation, a read's too; for FAT a
change), when it is left marked for a check: ext4's `s_state` as it was found, error bit and all,
or as the mount left it
([`ext4-fs-server-rw.md`](../architecture/ext4-fs-server-rw.md)), FAT's bit set
([`fat-fs-server.md`](../architecture/fat-fs-server.md) § 6). Then it replies and exits. The reply
is empty on success, or an [`ErrorBody`](#error-replies) if the state could not be written. A read-only mount writes nothing, since it never marked the filesystem
mounted, and replies success.

It is the fourth step of the storage service's unmount chain (administration Part C.5c,
[`rsproto-storage-ops.md`](rsproto-storage-ops.md) § `Unmount`): by then the supervisor has
taken the label out of `fs`, had the kernel write back every dirty file (a resolve carrying
`RESOLVE_OP_FLUSH`), and found nothing still holding a file of it (`RESOLVE_OP_HELD`). After the
reply it flushes the drive (`IoOpcode::Flush`). The storage service is the first sender, and
`boot-probe` drives it on every `test-qemu` run, against the test image's scratch filesystem.

**A filesystem server keeps its control channel after `Ready` for this**, and treats the peer
closing it as ordinary. **`init` keeps its end too**, since administration Part E.4, and is the
second sender: when a shutdown finishes, it flushes each of its own mounts (`RESOLVE_OP_FLUSH`),
last mounted first, and sends it `Meta::Unmount`, **without** the held check, and says what each
answered. **A flush that fails or runs out of time is followed by no `Meta::Unmount`**: the
server would record the filesystem clean over what was not written. It
builds the request and reads the answer by hand (`userspace/init/src/unmount.rs`), as it reads
`Ready`, since `librsproto` is kept out of `init`'s build. The drive's flush is the power write's.

### A filesystem server's setup message

Not rsproto-framed: the first message on a filesystem server's control channel, from its
supervisor, transferring the block device in `handles[0]`. Its payload is **one flags byte**:

| Bit | Name | Meaning |
|---|---|---|
| 0 | `FS_SETUP_READ_ONLY` | Serve the filesystem **read-only**: refuse every mutation with `NoAccess` (reason `read-only mount`), mark every file resolved read-only in its `FILE_BLOCKS` reply, and never write the superblock |

An empty payload is `0`, writable, which is what every setup message said before the flags
existed (administration Part C.3). `librsproto::meta::fs_setup` writes it; `init`, which does not
link `librsproto`, states the byte itself (`Mode::setup_flags`), and a host test holds the two
equal. A writable server records the filesystem mounted — ext4's `s_state` clean bit cleared,
FAT's state bit set — before it answers `Ready`. A server that finds it already so reports that
the filesystem was not cleanly unmounted, and serves it anyway.

## Error replies

Any operation can produce an error reply by setting `RsFlags::ERROR`:

```rust
#[repr(C, packed)]
pub struct ErrorBody {
    pub kerror: i32,         // KError discriminant as i32
    pub server_code: u32,    // server-specific error code, 0 if not applicable
    pub msg_len: u16,        // length of optional UTF-8 human message
    pub _reserved: u16,
    // Followed by msg (UTF-8) of length msg_len
}
```

`kerror` aligns with the system-wide `KError` enum so callers can map errors uniformly. `server_code` lets servers report finer-grained errors when needed.

**A message too long for the sender's buffer is cut, never dropped with its body**
(`librsproto::error::error_body`, PR #369 review): to the room there is, back to a UTF-8 character
boundary. Until then the encoder declined, and a refusal went out flagged an error with an empty
body — its `kerror` lost with its message.

## Body encoding rules

Operation bodies are packed C-style structs (`#[repr(C, packed)]`). Fixed field offsets per operation. No schema in the message — the `op` is the schema discriminant.

Encoding rules:
- Multi-byte integers: little-endian
- Strings: length-prefixed UTF-8, no null terminator
- Arrays: length-prefixed, elements packed
- Optional fields: indicator byte (0 = absent, 1 = present) followed by the value if present

Each operation's body is documented per category. See:
- [Namespace operations spec](rsproto-namespace-ops.md)
- [File operations spec](rsproto-file-ops.md)
- Stream operations spec — **not written.** Lands with the implementing slice.
- [Block operations spec](rsproto-block-ops.md) (`MapRange`/`AllocRange` — Model A)
- [Auth operations spec](rsproto-auth-ops.md) (`Authenticate` — credential validation)

The Meta, Namespace, File, Block, and Auth operations are specified; the rest land
with their consumers.

## Log records

A **log append is not an operation** — it carries no envelope and no `op`. The logging
service hands each emitter a dedicated log channel (obtained by resolving a path under the
logging service; see `docs/architecture/logging.md`), and appending a record is a raw
`sys_channel_send` of a `LogRecord` body on that channel. The channel's identity is the
"op": every message on it is a log record. Append is fire-and-forget — no `request_id`, no
reply — so a slow sink never blocks the emitter beyond channel backpressure.

The body carries only the emitter's **claimed** fields. The logging service supplies the
**trusted** fields (`principal`, `tier`, `timestamp`, `sequence`) from the channel the
record arrived on — they are absent from the wire (an emitter cannot set them):

```rust
#[repr(C, packed)]
pub struct LogAppendHeader {
    pub level:       u8,     // Trace=0 Debug=1 Info=2 Warn=3 Error=4 Critical=5
    pub flags:       u8,     // bit0 has_span, bit1 has_trace, bit2 has_source
    pub field_count: u16,    // structured k/v pairs (0 until typed-I/O lands)
    pub message_len: u32,
    pub span_id:     u64,    // 0 if !has_span
    pub trace_id:    u64,    // 0 if !has_trace
    // Followed by: message (UTF-8, message_len bytes);
    //   if has_source: source_len (u16) + source (UTF-8);
    //   field_count × (key, Value) pairs (absent until typed-I/O lands).
}
```

Encoding follows the [body encoding rules](#body-encoding-rules) (little-endian,
length-prefixed UTF-8). Reply-bearing logging operations take real `op`s in the `Log`
(`0x07xx`) category and use the normal enveloped request/reply: the first, `Read`, reads the
service's ring back (administration Part E.6, [`rsproto-log-ops.md`](rsproto-log-ops.md)).

## Bulk data transfer

Three mechanisms, selected per-operation:

### Inline

For data ≤ ~3500 bytes (after subtracting header and operation-specific body fields). The data is in the `IpcMsg.payload` buffer following the `RsMsgHeader` and operation body.

Used by: small reads, lookup results, metadata responses, error messages.

### Companion MemoryObject

For data up to a few MiB. The client (or the server, depending on direction) allocates a `MemoryObject` of the required size, transfers it via `IpcMsg.handles[]`, and the operation body indicates "the data is in the attached memory object." The receiver maps or reads the memory object.

Used by: medium-size file reads, directory listings for large directories, log streaming.

### IoRing

For continuous high-volume streaming. The client establishes an `IoRing` via `sys_ring_create` and passes the ring handle in a setup message. Subsequent operations submit through the ring, bypassing per-message IPC. The server writes completions into the ring's completion queue.

Used by: high-throughput sockets, tail-style log following, streaming bulk reads.

The choice between mechanisms is per-operation and typically declared in the request body (e.g., a flag indicating "respond inline" vs. "respond via memory object"). Servers may refuse mechanisms they don't support and reply with an error.

## Schema evolution

The protocol versions per channel via `Meta::Hello`. The initial version is `1`, a single `u16`
(`RS_VERSION`). **Until the wire formats are stabilised, at v0.1, it stays `1`**: operations and
whole categories are added without a bump, as every category since the first has been, `Net` among
them. The rules below are for after, and need the minor version the `u16` does not yet carry:

- **Adding a new operation** to an existing category: minor version bump. Older clients ignore the new operation (don't issue it); newer clients can use it.
- **Adding fields to the end of an existing operation's body**: minor version bump. Older clients parsing on the old version see only the original fields; newer clients see all fields.
- **Adding a new category**: minor version bump.
- **Changing existing field semantics or layout**: major version bump. Explicit migration; both old and new servers may need to be supported transitionally.
- **Removing operations**: major version bump.

Major version changes break compatibility. Minor version changes preserve it.

## Tooling

A `librsproto` crate provides client and server utilities:

```rust
// Server side
pub trait RsHandler {
    fn handle_meta(&mut self, op: u16, req: &[u8]) -> Result<Vec<u8>, ErrorBody>;
    fn handle_namespace(&mut self, op: u16, req: &[u8], handles: &[RawHandle]) -> ...;
    // ... per category
}

// Client side
pub struct RsClient {
    channel: Handle<IpcChannel, SendRecv>,
    version: u16,
}

impl RsClient {
    pub async fn hello(&mut self, min: u16, max: u16) -> Result<HelloReply>;
    pub async fn query_caps(&self) -> Result<QueryCapsReply>;
    pub async fn ping(&self, nonce: u64) -> Result<u64>;
    // ... per category
}
```

Application code uses the typed wrapper; it doesn't see wire format directly.

## Validation and security

- **Magic check:** any payload not beginning with `0x52534D47` is rejected. Catches channel confusion.
- **Body length validation:** `body_len` must match the actual body bytes following the header. Bodies extending past the IPC payload are rejected.
- **Operation validation:** the receiver verifies that `op` is recognized and that the body length matches the expected size for that operation. Unknown operations produce an error reply with `KError::Unsupported`.
- **Handle count validation:** `handle_count` in the header must match the actual handle count in `IpcMsg.header.handle_count`. Mismatch is treated as protocol error.
- **No pointers in messages:** all data is inline or via transferred handle. No user pointers cross the channel; the kernel's IPC payload copy semantics handle TOCTOU concerns.

## Endianness and alignment

All multi-byte integers little-endian. `RsMsgHeader` is 4-byte aligned within the IPC payload. Body alignment depends on the operation's struct definition; standard C alignment rules apply with `#[repr(C, packed)]` or `#[repr(C)]` as appropriate per operation.

## Where to read more

- [Resource server model architecture](../architecture/namespace-and-resource-servers.md)
- [IPC message format](ipc-message-format.md)
- [Why supervisor-mediated registration](../rationale/why-supervisor-registration.md)
