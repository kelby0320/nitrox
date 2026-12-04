//! Kernel-side mirror of the `librsproto` wire codec: just enough of it for the
//! **kernel<->userspace-server** ABI the forwarded namespace lookup needs.
//!
//! When a client `sys_ns_lookup`s a path bound to a **Userspace Server**, the kernel speaks the
//! resource-server protocol *on the client's behalf*: it builds a
//! [`Namespace::Resolve`](build_resolve_request) request, sends it to the server's kernel-held
//! endpoint, and later parses the [reply](parse_reply). `librsproto` (`userspace/librsproto/`) is
//! the userspace mirror of the same format; this is a small hand-coded kernel copy because the
//! kernel may not depend on a userspace crate (and `librsproto` pulls in `alloc`). Both sides are
//! pinned by `docs/spec/rsproto-namespace-ops.md` + `rsproto-wire-format.md`; the host tests here
//! round-trip against the documented offsets so the two codecs cannot drift.
//!
//! Only the **server-bound request** (encode) and the **reply** (decode) exist: the kernel is
//! purely the *client* of the forwarded Resolve. All multi-byte integers are little-endian.

#![allow(dead_code, reason = "the constants document the wire format; not all are read")]

use crate::libkern::handle::Rights;

/// Protocol magic: ASCII `"RSMG"`. Every message begins with it.
const RS_MAGIC: u32 = 0x5253_4D47;
/// Wire size of the message envelope (`RsMsgHeader`).
const RS_HEADER_LEN: usize = 28;
/// Protocol version this codec speaks.
const RS_VERSION: u16 = 1;

/// `RsFlags::REPLY` — the message is a reply.
const RS_FLAG_REPLY: u32 = 1 << 0;
/// `RsFlags::ERROR` — an error reply (body is an `ErrorBody`).
const RS_FLAG_ERROR: u32 = 1 << 1;

/// `Namespace::Resolve` operation discriminant (`category 0x01 << 8 | 0x00`).
const OP_NS_RESOLVE: u16 = 0x0100;
/// `File::ReadRange` operation discriminant (`category 0x06 << 8 | 0x00`) — the
/// Model-B page-cache fill (`docs/spec/rsproto-file-ops.md`).
const OP_FILE_READ_RANGE: u16 = 0x0600;

/// `RESOLVE_FILE_AS_MEMOBJ`: resolve a regular file to a read-only `MemoryObject` of its content.
const RESOLVE_FILE_AS_MEMOBJ: u32 = 1 << 0;
/// `RESOLVE_FILE_LAZY`: resolve a regular file to a lazily page-cache-filled `File` resource
/// ([`OBJECT_KIND_FILE`]); the reply carries the file size and the kernel builds the page-cache
/// object. See `build_resolve_request`.
pub const RESOLVE_FILE_LAZY: u32 = 1 << 1;

/// Status-only success: the request mutated the filesystem and produced no object (the
/// mutating resolves, e.g. `RESOLVE_RENAME`). No handle rides the reply.
pub const OBJECT_KIND_NONE: u16 = 0;
/// Reply `object_kind`: `handles[0]` is a read-only `MemoryObject` of file content.
pub const OBJECT_KIND_MEMOBJ: u16 = 1;
/// Reply `object_kind`: **continue the resolve in another namespace**. `handles[0]` is a
/// `Namespace` the server holds `LOOKUP` on, and the body says what the server answered for
/// ([`subnamespace_reply`]): the first `consumed` bytes of the request's suffix stand for `base` in
/// that namespace. The kernel resolves `base` plus the rest of the suffix there and carries the
/// same operation on. `content_len` is unused.
pub const OBJECT_KIND_SUBNAMESPACE: u16 = 3;
/// Reply `object_kind`: a lazily-filled file — `content_len` is the total file
/// size and `handles[0]` is empty; the kernel builds the page-cache object,
/// pointed back at the server, and fills it on demand via `build_read_range_request`.
pub const OBJECT_KIND_FILE: u16 = 4;
/// Reply `object_kind`: `handles[0]` is a live `IpcChannel` endpoint, a connection to the resolving
/// server rather than a file: the general "resolve a service path, get a channel to it" case. The
/// kernel installs the transferred endpoint like any other resolved handle. `content_len` is
/// unused.
pub const OBJECT_KIND_CHANNEL: u16 = 5;
/// Reply `object_kind`: a **Model A** (block-filesystem) lazy file. `content_len` is the
/// file size; `handles[0]` transfers the block **`DeviceNode`**; the reply body carries the
/// filesystem block size + the file's initial `BlockRun` map (below). The kernel builds a
/// page-cache object that fills each page zero-copy from the device via a block IRP. See
/// `docs/architecture/filesystem-data-path.md`, `docs/spec/rsproto-block-ops.md`.
pub const OBJECT_KIND_FILE_BLOCKS: u16 = 6;

/// Model A resolve-reply body prefix: `ResolveReply` (8) + `block_size` (4) + `run_count` (4) +
/// `file_id` (8) + `flags` (4) + reserved (4). The `run_count` `BlockRun`s follow, 24 bytes each.
/// The file id and flags let the page cache keep one object per file.
const FILE_BLOCKS_PREFIX_LEN: usize = 32;
/// Wire length of one `BlockRun` in a Model A resolve reply.
const BLOCK_RUN_WIRE_LEN: usize = 24;

/// The body (after the envelope header) of a reply message `msg`, or `None` if short.
pub fn reply_body(msg: &[u8]) -> Option<&[u8]> {
    if msg.len() < RS_HEADER_LEN {
        return None;
    }
    let body_len = get_u32(msg, 20) as usize;
    let end = RS_HEADER_LEN.checked_add(body_len)?;
    if msg.len() < end {
        return None;
    }
    Some(&msg[RS_HEADER_LEN..end])
}

/// A Model A resolve reply's header, after its `ResolveReply`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FileBlocksHeader {
    /// The filesystem's block size, in bytes.
    pub block_size: u32,
    /// How many `BlockRun`s follow.
    pub run_count: u32,
    /// **The file's identity on its server** — an inode number for ext4. Stable for the file's
    /// life, and what the kernel keeps one page-cache object per. `0` names nothing: such a
    /// file gets an object of its own, uncached.
    pub file_id: u64,
    /// `FILE_BLOCKS_*` bits.
    pub flags: u32,
}

/// [`FileBlocksHeader::flags`]: the file may not be written (a read-only mount's, or one resolved on
/// a mount refusing changes). The kernel installs such a file without `MAP_WRITE`.
pub const FILE_BLOCKS_READ_ONLY: u32 = 1 << 0;

/// The rights a Model A reply's file is installed with: those asked for and `INSPECT`, less
/// `MAP_WRITE` unless the server holds `WRITE` on the device it sent and has not marked the file
/// read-only, since the kernel writes the file back to that device. `None` if the server cannot
/// read the device, which the kernel fills the file from.
pub fn file_blocks_rights(requested: Rights, flags: u32, device: Rights) -> Option<Rights> {
    if !device.contains(Rights::READ) {
        return None;
    }
    let mut rights = requested | Rights::INSPECT;
    if flags & FILE_BLOCKS_READ_ONLY != 0 || !device.contains(Rights::WRITE) {
        rights = rights.difference(Rights::MAP_WRITE);
    }
    Some(rights)
}

/// Parse a Model A resolve reply body's header, or `None` if `body` is short of it or of the
/// `run_count` runs it says follow. `body` is the rsproto message body (after the envelope
/// header).
pub fn file_blocks_reply_header(body: &[u8]) -> Option<FileBlocksHeader> {
    if body.len() < FILE_BLOCKS_PREFIX_LEN {
        return None;
    }
    let run_count = get_u32(body, 12);
    let runs_end = (run_count as usize).checked_mul(BLOCK_RUN_WIRE_LEN)?.checked_add(FILE_BLOCKS_PREFIX_LEN)?;
    if body.len() < runs_end {
        return None;
    }
    Some(FileBlocksHeader {
        block_size: get_u32(body, 8),
        run_count,
        file_id: get_u64(body, 16),
        flags: get_u32(body, 24),
    })
}

/// Bytes of a `SUBNAMESPACE` reply body before `base`: `ResolveReply` (8), `consumed` (2),
/// `base_len` (2).
const SUBNAMESPACE_PREFIX_LEN: usize = 12;

/// A `SUBNAMESPACE` reply body's `(consumed, base)`: how many bytes of the request's suffix the
/// server answered for, and the absolute path in the replied namespace they stand for. `None`
/// if the body is short. Nothing here is validated beyond its length; the caller does that.
pub fn subnamespace_reply(body: &[u8]) -> Option<(u16, &[u8])> {
    if body.len() < SUBNAMESPACE_PREFIX_LEN {
        return None;
    }
    let consumed = get_u16(body, 8);
    let base_len = get_u16(body, 10) as usize;
    let base = body.get(SUBNAMESPACE_PREFIX_LEN..SUBNAMESPACE_PREFIX_LEN.checked_add(base_len)?)?;
    Some((consumed, base))
}

/// Read the `i`-th `BlockRun` from a Model A resolve reply body as
/// `(file_block, device_lba, length, flags)`, or `None` if it would run past `body`.
pub fn file_blocks_run(body: &[u8], i: usize) -> Option<(u64, u64, u32, u32)> {
    let off = i.checked_mul(BLOCK_RUN_WIRE_LEN)?.checked_add(FILE_BLOCKS_PREFIX_LEN)?;
    if body.len() < off.checked_add(BLOCK_RUN_WIRE_LEN)? {
        return None;
    }
    Some((get_u64(body, off), get_u64(body, off + 8), get_u32(body, off + 16), get_u32(body, off + 20)))
}

/// Fixed prefix of a `ResolveRequest` body (before the suffix bytes).
const RESOLVE_REQUEST_PREFIX_LEN: usize = 16;
/// Wire length of a success `ResolveReply` body.
const RESOLVE_REPLY_LEN: usize = 8;
/// Fixed prefix of an `ErrorBody` (before the optional message).
const ERROR_BODY_LEN: usize = 12;

/// Byte offset of the envelope's `request_id` field (a `u64`) within a message: the kernel stamps
/// it *after* building the request, once the
/// [`UserspaceServerReg`](crate::object::UserspaceServerReg) has assigned one under `SCHED`.
pub const REQUEST_ID_OFFSET: usize = 8;

fn put_u16(b: &mut [u8], off: usize, v: u16) {
    b[off..off + 2].copy_from_slice(&v.to_le_bytes());
}
fn put_u32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_u64(b: &mut [u8], off: usize, v: u64) {
    b[off..off + 8].copy_from_slice(&v.to_le_bytes());
}
fn get_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn get_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}
fn get_u64(b: &[u8], off: usize) -> u64 {
    let mut v = [0u8; 8];
    v.copy_from_slice(&b[off..off + 8]);
    u64::from_le_bytes(v)
}

/// `RESOLVE_GROW` — grow the resolved file to the `new_size` appended after the suffix
/// (allocate blocks + extend its extent tree) **before** replying its Model A map. Combined
/// with `RESOLVE_FILE_LAZY`. For `RESOLVE_OP_GROW`. See `docs/architecture/ext4-fs-server-rw.md`.
pub const RESOLVE_GROW: u32 = 1 << 2;
/// `RESOLVE_CREATE` — create the file (in its parent directory) if it does not exist, before
/// growing/mapping. Combined with `RESOLVE_GROW`. For `RESOLVE_OP_CREATE`.
pub const RESOLVE_CREATE: u32 = 1 << 3;
/// `RESOLVE_TRUNCATE`: **shrink** the resolved file to the `new_size` appended after the suffix
/// (free the blocks past the new end) before replying its Model A map. Combined with
/// `RESOLVE_FILE_LAZY`. For `RESOLVE_OP_TRUNCATE`. A separate flag from [`RESOLVE_GROW`]: the two
/// do opposite things to the block allocator and a caller must not get one when it asked for the
/// other.
pub const RESOLVE_TRUNCATE: u32 = 1 << 4;
/// `RESOLVE_RENAME`: rename the resolved path to a second path carried after the suffix, replying
/// status-only (`OBJECT_KIND_NONE`). A rename names two directories, which a directory session
/// cannot express; the namespace is the confinement boundary, and the kernel guarantees both paths
/// share a binding. See the decision log (2026-07-29).
pub const RESOLVE_RENAME: u32 = 1 << 5;
/// `RESOLVE_EXCLUSIVE`: with [`RESOLVE_CREATE`], **fail `AlreadyExists` if the name is taken**, by
/// a file or a directory, rather than resolve what is there. For `RESOLVE_OP_CREATE_NEW`.
pub const RESOLVE_EXCLUSIVE: u32 = 1 << 6;

/// Which size change a resolve carries. The size itself rides after the suffix.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum SizeChange {
    /// Grow the file, allocating blocks (`RESOLVE_OP_GROW`).
    Grow,
    /// Create it if absent, then grow (`RESOLVE_OP_CREATE`).
    Create,
    /// Create it, refused if the name is taken, then grow (`RESOLVE_OP_CREATE_NEW`).
    CreateNew,
    /// Shrink it, freeing blocks past the new end (`RESOLVE_OP_TRUNCATE`).
    Truncate,
}

impl SizeChange {
    /// The resolve flags this change sets, atop `RESOLVE_FILE_LAZY`.
    fn flags(self) -> u32 {
        match self {
            SizeChange::Grow => RESOLVE_FILE_LAZY | RESOLVE_GROW,
            SizeChange::Create => RESOLVE_FILE_LAZY | RESOLVE_GROW | RESOLVE_CREATE,
            SizeChange::CreateNew => RESOLVE_FILE_LAZY | RESOLVE_GROW | RESOLVE_CREATE | RESOLVE_EXCLUSIVE,
            SizeChange::Truncate => RESOLVE_FILE_LAZY | RESOLVE_TRUNCATE,
        }
    }
}

/// Like [`build_resolve_request`] but carries a [`SizeChange`] and appends `new_size` (a
/// `u32` after the suffix): the server applies the change — create+grow, grow, or shrink —
/// before replying the file's Model A map. `handle_count = 0`.
pub fn build_resolve_request_sized(
    out: &mut [u8],
    requested_rights: u64,
    suffix: &[u8],
    new_size: u32,
    change: SizeChange,
) -> Option<usize> {
    if suffix.len() > u16::MAX as usize {
        return None;
    }
    let body_len = RESOLVE_REQUEST_PREFIX_LEN + suffix.len() + 4;
    let total = RS_HEADER_LEN + body_len;
    if out.len() < total {
        return None;
    }
    put_u32(out, 0, RS_MAGIC);
    put_u16(out, 4, RS_VERSION);
    put_u16(out, 6, OP_NS_RESOLVE);
    put_u64(out, REQUEST_ID_OFFSET, 0);
    put_u32(out, 16, 0);
    put_u32(out, 20, body_len as u32);
    put_u16(out, 24, 0);
    put_u16(out, 26, 0);
    let b = RS_HEADER_LEN;
    let flags = change.flags();
    put_u64(out, b, requested_rights);
    put_u32(out, b + 8, flags);
    put_u16(out, b + 12, suffix.len() as u16);
    put_u16(out, b + 14, 0);
    let s = b + RESOLVE_REQUEST_PREFIX_LEN;
    out[s..s + suffix.len()].copy_from_slice(suffix);
    put_u32(out, s + suffix.len(), new_size);
    Some(total)
}

/// Build a `RESOLVE_RENAME` request: the source suffix as usual, then `dest_len: u16`,
/// `flags: u16`, and the destination suffix. Both suffixes are **mount-relative** — the
/// caller has already established that they share a binding.
pub fn build_resolve_request_rename(
    out: &mut [u8],
    requested_rights: u64,
    suffix: &[u8],
    dest: &[u8],
    flags: u16,
) -> Option<usize> {
    if suffix.len() > u16::MAX as usize || dest.len() > u16::MAX as usize {
        return None;
    }
    let body_len = RESOLVE_REQUEST_PREFIX_LEN + suffix.len() + 4 + dest.len();
    let total = RS_HEADER_LEN + body_len;
    if out.len() < total {
        return None;
    }
    put_u32(out, 0, RS_MAGIC);
    put_u16(out, 4, RS_VERSION);
    put_u16(out, 6, OP_NS_RESOLVE);
    put_u64(out, REQUEST_ID_OFFSET, 0);
    put_u32(out, 16, 0);
    put_u32(out, 20, body_len as u32);
    put_u16(out, 24, 0);
    put_u16(out, 26, 0);
    let b = RS_HEADER_LEN;
    put_u64(out, b, requested_rights);
    put_u32(out, b + 8, RESOLVE_FILE_LAZY | RESOLVE_RENAME);
    put_u16(out, b + 12, suffix.len() as u16);
    put_u16(out, b + 14, 0);
    let sfx = b + RESOLVE_REQUEST_PREFIX_LEN;
    out[sfx..sfx + suffix.len()].copy_from_slice(suffix);
    let tail = sfx + suffix.len();
    put_u16(out, tail, dest.len() as u16);
    put_u16(out, tail + 2, flags);
    out[tail + 4..tail + 4 + dest.len()].copy_from_slice(dest);
    Some(total)
}

/// Build a `Namespace::Resolve` request (envelope + body) into `out`, returning the total byte
/// length, or `None` if `out` is too small or `suffix` is longer than `u16::MAX`. The `request_id`
/// is written as `0`; the caller stamps the real id with [`stamp_request_id`]. `requested_rights`
/// is the lookup's requested `Rights` bits; `RESOLVE_FILE_LAZY` is always set. A server that does
/// not honour it replies the eager `OBJECT_KIND_MEMOBJ`, which the kernel still installs; one that
/// does replies `OBJECT_KIND_FILE`. `handle_count = 0` (the request carries no handles).
pub fn build_resolve_request(out: &mut [u8], requested_rights: u64, suffix: &[u8]) -> Option<usize> {
    if suffix.len() > u16::MAX as usize {
        return None;
    }
    let body_len = RESOLVE_REQUEST_PREFIX_LEN + suffix.len();
    let total = RS_HEADER_LEN + body_len;
    if out.len() < total {
        return None;
    }
    put_u32(out, 0, RS_MAGIC);
    put_u16(out, 4, RS_VERSION);
    put_u16(out, 6, OP_NS_RESOLVE);
    put_u64(out, REQUEST_ID_OFFSET, 0); // stamped later
    put_u32(out, 16, 0); // flags: a request (not a reply)
    put_u32(out, 20, body_len as u32);
    put_u16(out, 24, 0); // handle_count
    put_u16(out, 26, 0); // _reserved
    let b = RS_HEADER_LEN;
    put_u64(out, b, requested_rights);
    put_u32(out, b + 8, RESOLVE_FILE_LAZY);
    put_u16(out, b + 12, suffix.len() as u16);
    put_u16(out, b + 14, 0); // _reserved
    out[b + RESOLVE_REQUEST_PREFIX_LEN..total].copy_from_slice(suffix);
    Some(total)
}

/// Overwrite the envelope's `request_id` field in an already-built message.
pub fn stamp_request_id(buf: &mut [u8], request_id: u64) {
    put_u64(buf, REQUEST_ID_OFFSET, request_id);
}

/// A parsed Resolve reply: the correlating `request_id` and the outcome.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ReplyView {
    /// Echoes the request's `request_id` (correlates the reply to its lookup).
    pub request_id: u64,
    /// The reply outcome.
    pub kind: ReplyKind,
}

/// The outcome carried by a Resolve [`ReplyView`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ReplyKind {
    /// Success: the resource rides in `IpcMsg.handles[0]`. `object_kind` is one of
    /// the `OBJECT_KIND_*` values; `content_len` is the exact resource byte length.
    Success { object_kind: u16, content_len: u32 },
    /// Error: the body was an `ErrorBody`; `kerror` is a `KError` discriminant
    /// (negative).
    Error { kerror: i32 },
    /// A well-formed envelope whose body did not parse as a known Resolve reply
    /// (truncated body / unexpected shape). Treated as a protocol error.
    Malformed,
}

/// Parse a resource-server **reply** message (`buf` = the IPC payload bytes). The
/// message must be a reply (`RS_FLAG_REPLY`); a request, bad magic, or a truncated
/// envelope yields `None`. A reply whose *body* is malformed parses to
/// [`ReplyKind::Malformed`] (the envelope, hence the `request_id`, is still
/// recovered so the kernel can fail the right lookup).
pub fn parse_reply(buf: &[u8]) -> Option<ReplyView> {
    if buf.len() < RS_HEADER_LEN || get_u32(buf, 0) != RS_MAGIC {
        return None;
    }
    let flags = get_u32(buf, 16);
    if flags & RS_FLAG_REPLY == 0 {
        return None; // not a reply
    }
    let request_id = get_u64(buf, REQUEST_ID_OFFSET);
    let body_len = get_u32(buf, 20) as usize;
    let end = RS_HEADER_LEN.checked_add(body_len)?;
    if buf.len() < end {
        return None;
    }
    let body = &buf[RS_HEADER_LEN..end];

    let kind = if flags & RS_FLAG_ERROR != 0 {
        if body.len() < ERROR_BODY_LEN {
            ReplyKind::Malformed
        } else {
            ReplyKind::Error { kerror: get_u32(body, 0) as i32 }
        }
    } else if body.len() < RESOLVE_REPLY_LEN {
        ReplyKind::Malformed
    } else {
        ReplyKind::Success { object_kind: get_u16(body, 0), content_len: get_u32(body, 4) }
    };
    Some(ReplyView { request_id, kind })
}

// --- File::ReadRange (the Model-B page-cache fill) --------------------------

/// Fixed prefix of a `ReadRangeRequest` body (before the suffix bytes).
const READ_RANGE_REQUEST_PREFIX_LEN: usize = 16;
/// Wire length of a success `ReadRangeReply` body.
const READ_RANGE_REPLY_LEN: usize = 8;

/// `File::Touch` — stamp the named file's modification time as "now".
const OP_FILE_TOUCH: u16 = 0x0606;
/// `File::Forget` — a server telling the kernel a file is about to be freed.
const OP_FILE_FORGET: u16 = 0x0607;
/// Bytes of a `File::Forget` body: the file id.
const FORGET_LEN: usize = 8;

/// The file id a **`File::Forget`** request names, if `buf` is one: the one message a server sends
/// the kernel that is not a reply. A server sends it on its forwarding endpoint before it frees a
/// file's blocks, and frees them only once the kernel has answered: by then nothing of the file is
/// in flight. `None` for anything else, a reply included, so the caller routes it as before.
pub fn forget_request(buf: &[u8]) -> Option<u64> {
    if buf.len() < RS_HEADER_LEN + FORGET_LEN || get_u32(buf, 0) != RS_MAGIC {
        return None;
    }
    if get_u16(buf, 6) != OP_FILE_FORGET || get_u32(buf, 16) & RS_FLAG_REPLY != 0 {
        return None;
    }
    if (get_u32(buf, 20) as usize) < FORGET_LEN {
        return None;
    }
    Some(get_u64(buf, RS_HEADER_LEN))
}
/// Bytes of a kernel-sent `File::Touch` body: the file id.
const TOUCH_BY_ID_LEN: usize = 8;

/// Build a `File::Touch` request into `out`: the envelope plus the file's **id**, the one its
/// `FILE_BLOCKS` reply gave. By id, not by name: a cached object is written back at a sync or an
/// unmount, long after the resolve that named it, and a rename may have given that name to another
/// file by then.
///
/// Sent by the kernel after flushing a Model A file's pages, because that write is otherwise
/// **invisible** to the server: an in-place, same-length overwrite goes from the page cache to the
/// device with no resolve and no IPC, so nothing would move the inode's `mtime`.
///
/// Deliberately carries **no timestamp**: the server reads its own clock, since a time supplied by
/// the writer is one the writer could choose (decision log 2026-07-22).
///
/// Expects **no reply**: `request_id` stays `0` and nothing is registered as pending, which keeps
/// a file's flush off a second blocking round trip. Ordering holds where it matters: the request
/// goes into the same endpoint ring as forwarded resolves.
pub fn build_touch_request(out: &mut [u8], file_id: u64) -> Option<usize> {
    let body_len = TOUCH_BY_ID_LEN;
    let total = RS_HEADER_LEN + body_len;
    if out.len() < total {
        return None;
    }
    put_u32(out, 0, RS_MAGIC);
    put_u16(out, 4, RS_VERSION);
    put_u16(out, 6, OP_FILE_TOUCH);
    put_u64(out, REQUEST_ID_OFFSET, 0); // no reply is correlated
    put_u32(out, 16, 0); // flags: a request
    put_u32(out, 20, body_len as u32);
    put_u16(out, 24, 0); // handle_count
    put_u16(out, 26, 0); // _reserved
    put_u64(out, RS_HEADER_LEN, file_id);
    Some(total)
}

/// Build a `File::ReadRange` request (envelope + body) into `out`, returning the total byte length,
/// or `None` if `out` is too small or `suffix` exceeds `u16::MAX`. The kernel sends this to fill
/// one page of a lazily-resolved file: `offset` is the (page-aligned) file offset, `len` the byte
/// count (at most one page), `suffix` the path naming the file (the fill is stateless). The
/// `request_id` is written `0`; the caller stamps it. The filled bytes come back in the reply's
/// `handles[0]` (a `MemoryObject`).
pub fn build_read_range_request(out: &mut [u8], offset: u64, len: u32, suffix: &[u8]) -> Option<usize> {
    if suffix.len() > u16::MAX as usize {
        return None;
    }
    let body_len = READ_RANGE_REQUEST_PREFIX_LEN + suffix.len();
    let total = RS_HEADER_LEN + body_len;
    if out.len() < total {
        return None;
    }
    put_u32(out, 0, RS_MAGIC);
    put_u16(out, 4, RS_VERSION);
    put_u16(out, 6, OP_FILE_READ_RANGE);
    put_u64(out, REQUEST_ID_OFFSET, 0); // stamped later
    put_u32(out, 16, 0); // flags: a request
    put_u32(out, 20, body_len as u32);
    put_u16(out, 24, 0); // handle_count
    put_u16(out, 26, 0); // _reserved
    let b = RS_HEADER_LEN;
    put_u64(out, b, offset);
    put_u32(out, b + 8, len);
    put_u16(out, b + 12, suffix.len() as u16);
    put_u16(out, b + 14, 0); // _reserved
    out[b + READ_RANGE_REQUEST_PREFIX_LEN..total].copy_from_slice(suffix);
    Some(total)
}

/// A parsed `File::ReadRange` reply: the correlating `request_id` and outcome.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RangeReplyView {
    /// Echoes the request's `request_id`.
    pub request_id: u64,
    /// The reply outcome.
    pub kind: RangeReplyKind,
}

/// The outcome carried by a [`RangeReplyView`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RangeReplyKind {
    /// Success: the filled bytes ride in `IpcMsg.handles[0]`; `content_len` is the
    /// valid byte count (a short tail at end-of-file is the caller's to zero-pad).
    Success { content_len: u32 },
    /// Error: the body was an `ErrorBody`; `kerror` is a `KError` discriminant.
    Error { kerror: i32 },
    /// A well-formed reply envelope whose body did not parse.
    Malformed,
}

/// Parse a `File::ReadRange` **reply** (`buf` = the IPC payload). Like
/// [`parse_reply`] but for the `ReadRange` body shape; the envelope's `request_id`
/// is recovered even from a malformed body.
pub fn parse_read_range_reply(buf: &[u8]) -> Option<RangeReplyView> {
    if buf.len() < RS_HEADER_LEN || get_u32(buf, 0) != RS_MAGIC {
        return None;
    }
    let flags = get_u32(buf, 16);
    if flags & RS_FLAG_REPLY == 0 {
        return None;
    }
    let request_id = get_u64(buf, REQUEST_ID_OFFSET);
    let body_len = get_u32(buf, 20) as usize;
    let end = RS_HEADER_LEN.checked_add(body_len)?;
    if buf.len() < end {
        return None;
    }
    let body = &buf[RS_HEADER_LEN..end];

    let kind = if flags & RS_FLAG_ERROR != 0 {
        if body.len() < ERROR_BODY_LEN {
            RangeReplyKind::Malformed
        } else {
            RangeReplyKind::Error { kerror: get_u32(body, 0) as i32 }
        }
    } else if body.len() < READ_RANGE_REPLY_LEN {
        RangeReplyKind::Malformed
    } else {
        RangeReplyKind::Success { content_len: get_u32(body, 0) }
    };
    Some(RangeReplyView { request_id, kind })
}

/// The operation discriminant of a well-formed reply envelope, or `None` if `buf`
/// is too short / not `RS_MAGIC`. The forwarding completion path uses it to route
/// a reply to the right parser ([`parse_reply`] for `Resolve`,
/// [`parse_read_range_reply`] for `ReadRange`).
pub fn reply_op(buf: &[u8]) -> Option<u16> {
    if buf.len() < RS_HEADER_LEN || get_u32(buf, 0) != RS_MAGIC {
        return None;
    }
    Some(get_u16(buf, 6))
}

/// `File::ReadRange` op discriminant, exported for the completion router.
pub const READ_RANGE_OP: u16 = OP_FILE_READ_RANGE;
/// `Namespace::Resolve` op discriminant, exported for the completion router.
pub const RESOLVE_OP: u16 = OP_NS_RESOLVE;

#[cfg(test)]
mod tests {
    use super::*;

    // The kernel encoder must agree byte-for-byte with `librsproto`'s decoder; these tests pin the
    // documented offsets, and the userspace crate's round-trip tests pin the same layout.

    #[test]
    fn resolve_request_has_documented_layout() {
        let mut buf = [0u8; 128];
        let n = build_resolve_request(&mut buf, 0x8000, b"system/current-generation").unwrap();
        assert_eq!(n, RS_HEADER_LEN + RESOLVE_REQUEST_PREFIX_LEN + 25);
        assert_eq!(get_u32(&buf, 0), RS_MAGIC);
        assert_eq!(get_u16(&buf, 4), RS_VERSION);
        assert_eq!(get_u16(&buf, 6), OP_NS_RESOLVE);
        assert_eq!(get_u64(&buf, REQUEST_ID_OFFSET), 0);
        assert_eq!(get_u32(&buf, 16), 0); // a request, no flags
        assert_eq!(get_u32(&buf, 20) as usize, RESOLVE_REQUEST_PREFIX_LEN + 25);
        assert_eq!(get_u16(&buf, 24), 0); // handle_count
        let b = RS_HEADER_LEN;
        assert_eq!(get_u64(&buf, b), 0x8000); // requested_rights
        assert_eq!(get_u32(&buf, b + 8), RESOLVE_FILE_LAZY);
        assert_eq!(get_u16(&buf, b + 12), 25); // suffix_len
        assert_eq!(&buf[b + 16..n], b"system/current-generation");
    }

    #[test]
    fn stamp_request_id_overwrites_the_field() {
        let mut buf = [0u8; 64];
        build_resolve_request(&mut buf, 0, b"x").unwrap();
        stamp_request_id(&mut buf, 0xABCD_1234_5678);
        assert_eq!(get_u64(&buf, REQUEST_ID_OFFSET), 0xABCD_1234_5678);
    }

    #[test]
    fn build_refuses_small_buffer() {
        let mut buf = [0u8; 8];
        assert!(build_resolve_request(&mut buf, 0, b"abc").is_none());
    }

    /// Build a reply the way a server would, to exercise the decoder.
    fn make_reply(request_id: u64, flags: u32, body: &[u8]) -> [u8; 128] {
        let mut buf = [0u8; 128];
        put_u32(&mut buf, 0, RS_MAGIC);
        put_u16(&mut buf, 4, RS_VERSION);
        put_u16(&mut buf, 6, OP_NS_RESOLVE);
        put_u64(&mut buf, REQUEST_ID_OFFSET, request_id);
        put_u32(&mut buf, 16, flags);
        put_u32(&mut buf, 20, body.len() as u32);
        buf[RS_HEADER_LEN..RS_HEADER_LEN + body.len()].copy_from_slice(body);
        buf
    }

    #[test]
    fn parse_success_reply() {
        let mut body = [0u8; RESOLVE_REPLY_LEN];
        put_u16(&mut body, 0, OBJECT_KIND_MEMOBJ);
        put_u32(&mut body, 4, 4096);
        let buf = make_reply(42, RS_FLAG_REPLY, &body);
        let r = parse_reply(&buf[..RS_HEADER_LEN + RESOLVE_REPLY_LEN]).unwrap();
        assert_eq!(r.request_id, 42);
        assert_eq!(r.kind, ReplyKind::Success { object_kind: OBJECT_KIND_MEMOBJ, content_len: 4096 });
    }

    #[test]
    fn parse_error_reply() {
        let mut body = [0u8; ERROR_BODY_LEN];
        put_u32(&mut body, 0, (-10i32) as u32); // NotFound
        let buf = make_reply(7, RS_FLAG_REPLY | RS_FLAG_ERROR, &body);
        let r = parse_reply(&buf[..RS_HEADER_LEN + ERROR_BODY_LEN]).unwrap();
        assert_eq!(r.request_id, 7);
        assert_eq!(r.kind, ReplyKind::Error { kerror: -10 });
    }

    #[test]
    fn parse_rejects_non_reply_and_bad_magic() {
        let mut req = [0u8; 64];
        build_resolve_request(&mut req, 0, b"x").unwrap();
        assert!(parse_reply(&req).is_none());
        let buf = [0u8; 32];
        assert!(parse_reply(&buf).is_none());
    }

    #[test]
    fn parse_recovers_request_id_on_malformed_body() {
        // A success reply whose body is too short still yields the request_id.
        let buf = make_reply(99, RS_FLAG_REPLY, &[0u8; 2]);
        let r = parse_reply(&buf[..RS_HEADER_LEN + 2]).unwrap();
        assert_eq!(r.request_id, 99);
        assert_eq!(r.kind, ReplyKind::Malformed);
    }

    #[test]
    fn read_range_request_has_documented_layout() {
        let mut buf = [0u8; 128];
        let n = build_read_range_request(&mut buf, 0x2000, 4096, b"system/big-file").unwrap();
        assert_eq!(n, RS_HEADER_LEN + READ_RANGE_REQUEST_PREFIX_LEN + 15);
        assert_eq!(get_u32(&buf, 0), RS_MAGIC);
        assert_eq!(get_u16(&buf, 6), OP_FILE_READ_RANGE);
        assert_eq!(get_u64(&buf, REQUEST_ID_OFFSET), 0);
        assert_eq!(get_u32(&buf, 16), 0); // a request
        assert_eq!(get_u32(&buf, 20) as usize, READ_RANGE_REQUEST_PREFIX_LEN + 15);
        let b = RS_HEADER_LEN;
        assert_eq!(get_u64(&buf, b), 0x2000); // offset
        assert_eq!(get_u32(&buf, b + 8), 4096); // len
        assert_eq!(get_u16(&buf, b + 12), 15); // suffix_len
        assert_eq!(&buf[b + 16..n], b"system/big-file");
        // The request_id stamps the same field as Resolve.
        stamp_request_id(&mut buf, 0x55);
        assert_eq!(get_u64(&buf, REQUEST_ID_OFFSET), 0x55);
    }

    #[test]
    fn parse_read_range_success_and_error() {
        let mut body = [0u8; READ_RANGE_REPLY_LEN];
        put_u32(&mut body, 0, 100);
        let mut buf = make_reply(3, RS_FLAG_REPLY, &body);
        // make_reply stamps OP_NS_RESOLVE in the op field; rewrite to ReadRange.
        put_u16(&mut buf, 6, OP_FILE_READ_RANGE);
        let r = parse_read_range_reply(&buf[..RS_HEADER_LEN + READ_RANGE_REPLY_LEN]).unwrap();
        assert_eq!(r, RangeReplyView { request_id: 3, kind: RangeReplyKind::Success { content_len: 100 } });

        let mut ebody = [0u8; ERROR_BODY_LEN];
        put_u32(&mut ebody, 0, (-10i32) as u32);
        let mut ebuf = make_reply(4, RS_FLAG_REPLY | RS_FLAG_ERROR, &ebody);
        put_u16(&mut ebuf, 6, OP_FILE_READ_RANGE);
        let e = parse_read_range_reply(&ebuf[..RS_HEADER_LEN + ERROR_BODY_LEN]).unwrap();
        assert_eq!(e.kind, RangeReplyKind::Error { kerror: -10 });
    }

    /// **The block reply's header is read at its documented offsets** (the id at 16, the flags at
    /// 24, the first run at 32) from bytes laid out by hand, so a reader and writer that moved
    /// together cannot agree by accident.
    #[test]
    fn a_file_blocks_header_carries_the_file_id_and_flags() {
        let mut body = [0u8; 32 + 24];
        put_u16(&mut body, 0, OBJECT_KIND_FILE_BLOCKS);
        put_u32(&mut body, 4, 8192);
        put_u32(&mut body, 8, 4096);
        put_u32(&mut body, 12, 1);
        put_u64(&mut body, 16, 0x1234_5678_9abc);
        put_u32(&mut body, 24, FILE_BLOCKS_READ_ONLY);
        put_u64(&mut body, 32, 0);
        put_u64(&mut body, 40, 777);
        put_u32(&mut body, 48, 2);
        let h = file_blocks_reply_header(&body).unwrap();
        assert_eq!(
            h,
            FileBlocksHeader {
                block_size: 4096,
                run_count: 1,
                file_id: 0x1234_5678_9abc,
                flags: FILE_BLOCKS_READ_ONLY
            }
        );
        assert_eq!(file_blocks_run(&body, 0), Some((0, 777, 2, 0)));
        assert_eq!(file_blocks_run(&body, 1), None, "one run, not two");
        assert_eq!(file_blocks_reply_header(&body[..31]), None, "a prefix a byte short");
    }

    #[test]
    fn each_block_run_is_read_at_its_own_offset() {
        let mut body = [0u8; 32 + 3 * 24];
        put_u32(&mut body, 12, 3);
        for i in 0..3u64 {
            let off = 32 + 24 * i as usize;
            put_u64(&mut body, off, 10 + i);
            put_u64(&mut body, off + 8, 1000 + i);
            put_u32(&mut body, off + 16, 20 + i as u32);
            put_u32(&mut body, off + 20, 30 + i as u32);
        }
        for i in 0..3u64 {
            let want = (10 + i, 1000 + i, 20 + i as u32, 30 + i as u32);
            assert_eq!(file_blocks_run(&body, i as usize), Some(want));
        }
        assert_eq!(file_blocks_run(&body, usize::MAX), None);
    }

    #[test]
    fn a_file_blocks_header_claiming_more_runs_than_its_body_holds_is_refused() {
        let mut body = [0u8; 32 + 2 * 24];
        put_u32(&mut body, 8, 4096);
        put_u32(&mut body, 12, 2);
        assert_eq!(file_blocks_reply_header(&body).map(|h| h.run_count), Some(2));
        put_u32(&mut body, 12, 3);
        assert_eq!(file_blocks_reply_header(&body), None);
        put_u32(&mut body, 12, u32::MAX);
        assert_eq!(file_blocks_reply_header(&body), None);
    }

    #[test]
    fn a_reply_body_may_not_run_past_its_message() {
        let mut body = [0u8; 16];
        put_u32(&mut body, 0, (-10i32) as u32);
        for flags in [RS_FLAG_REPLY, RS_FLAG_REPLY | RS_FLAG_ERROR] {
            let mut buf = make_reply(9, flags, &body);
            let msg = &mut buf[..RS_HEADER_LEN + 16];
            assert_eq!(reply_body(msg).map(<[u8]>::len), Some(16));
            assert!(parse_reply(msg).is_some());
            assert!(parse_read_range_reply(msg).is_some());
            put_u32(msg, 20, 17);
            assert_eq!(reply_body(msg), None);
            assert!(parse_reply(msg).is_none());
            assert!(parse_read_range_reply(msg).is_none());
            put_u32(msg, 20, u32::MAX);
            assert_eq!(reply_body(msg), None);
            assert!(parse_reply(msg).is_none());
            assert!(parse_read_range_reply(msg).is_none());
        }
    }

    #[test]
    fn a_file_blocks_file_is_writable_only_as_far_as_its_server_may_write_the_device() {
        let rw = Rights::READ | Rights::WRITE;
        let asked = Rights::MAP_READ | Rights::MAP_WRITE;
        let with = |flags, device| file_blocks_rights(asked, flags, device).map(|r| r.contains(Rights::MAP_WRITE));
        assert_eq!(with(0, rw), Some(true));
        assert_eq!(with(FILE_BLOCKS_READ_ONLY, rw), Some(false));
        assert_eq!(with(0, Rights::READ), Some(false));
        assert_eq!(with(0, Rights::WRITE), None, "no READ, nothing to fill the file from");
        assert!(file_blocks_rights(Rights::MAP_READ, 0, rw).is_some_and(|r| !r.contains(Rights::MAP_WRITE)));
    }

    /// **A forget is read at the offsets a server writes**, laid out by hand since the writer is
    /// `librsproto`'s, and only a request: a reply with the same op is not one.
    #[test]
    fn a_forget_is_a_request_carrying_the_file_id() {
        let mut buf = [0u8; RS_HEADER_LEN + 8];
        put_u32(&mut buf, 0, RS_MAGIC);
        put_u16(&mut buf, 6, 0x0607);
        put_u32(&mut buf, 20, 8);
        put_u64(&mut buf, RS_HEADER_LEN, 0x1_0000_002a);
        assert_eq!(forget_request(&buf), Some(0x1_0000_002a));
        let mut reply = buf;
        put_u32(&mut reply, 16, RS_FLAG_REPLY);
        assert_eq!(forget_request(&reply), None, "a reply is not a forget");
        let mut touch = buf;
        put_u16(&mut touch, 6, OP_FILE_TOUCH);
        assert_eq!(forget_request(&touch), None);
        let mut short = buf;
        put_u32(&mut short, 20, 7);
        assert_eq!(forget_request(&short), None, "a body a byte short");
        assert_eq!(forget_request(&buf[..RS_HEADER_LEN + 7]), None);
    }

    /// **A `SUBNAMESPACE` body is read at its documented offsets** (`consumed` at 8, the base's
    /// length at 10, the base from 12) from bytes laid out by hand.
    #[test]
    fn a_subnamespace_reply_carries_what_was_consumed_and_the_base() {
        let mut body = [0u8; 12 + 5];
        put_u16(&mut body, 0, OBJECT_KIND_SUBNAMESPACE);
        put_u16(&mut body, 8, 14);
        put_u16(&mut body, 10, 5);
        body[12..].copy_from_slice(b"/home");
        assert_eq!(subnamespace_reply(&body), Some((14, &b"/home"[..])));
        assert_eq!(subnamespace_reply(&body[..16]), None, "a base a byte short");
        assert_eq!(subnamespace_reply(&body[..11]), None, "a prefix a byte short");
    }

    #[test]
    fn a_touch_carries_the_file_id() {
        let mut out = [0u8; 64];
        let n = build_touch_request(&mut out, 0xfeed).unwrap();
        assert_eq!(n, RS_HEADER_LEN + 8);
        assert_eq!(get_u16(&out, 6), OP_FILE_TOUCH);
        assert_eq!(get_u32(&out, 20), 8, "the body is the id");
        assert_eq!(get_u64(&out, RS_HEADER_LEN), 0xfeed);
        assert_eq!(build_touch_request(&mut out[..RS_HEADER_LEN + 7], 1), None);
    }

    #[test]
    fn reply_op_routes_resolve_vs_read_range() {
        let mut req = [0u8; 64];
        build_resolve_request(&mut req, 0, b"x").unwrap();
        assert_eq!(reply_op(&req), Some(RESOLVE_OP));
        build_read_range_request(&mut req, 0, 0, b"x").unwrap();
        assert_eq!(reply_op(&req), Some(READ_RANGE_OP));
        assert_eq!(reply_op(&[0u8; 4]), None); // too short
    }

    /// **An error body under its minimum is `Malformed`**, empty, three bytes and one short of it:
    /// read as an error, the shortest would be read past its end, a panic in the kernel.
    #[test]
    fn an_error_body_under_its_minimum_is_malformed() {
        for n in [0, 3, ERROR_BODY_LEN - 1] {
            let buf = make_reply(5, RS_FLAG_REPLY | RS_FLAG_ERROR, &[0xff; ERROR_BODY_LEN][..n]);
            assert_eq!(parse_reply(&buf[..RS_HEADER_LEN + n]).unwrap().kind, ReplyKind::Malformed, "{n} bytes");
            let mut range = buf;
            put_u16(&mut range, 6, OP_FILE_READ_RANGE);
            let r = parse_read_range_reply(&range[..RS_HEADER_LEN + n]).unwrap();
            assert_eq!(r.kind, RangeReplyKind::Malformed, "{n} bytes, a read range");
        }
    }

    /// **A forget is one only with the protocol's magic**: any message with its op is not one.
    #[test]
    fn a_forget_without_the_magic_is_none() {
        let mut buf = make_reply(0, 0, &77u64.to_le_bytes());
        put_u16(&mut buf, 6, OP_FILE_FORGET);
        assert_eq!(forget_request(&buf[..RS_HEADER_LEN + FORGET_LEN]), Some(77));
        put_u32(&mut buf, 0, RS_MAGIC ^ 1);
        assert_eq!(forget_request(&buf[..RS_HEADER_LEN + FORGET_LEN]), None);
    }

    /// **Each size change carries its own flags**, a create-new the exclusive one beside a create's,
    /// so a server can tell it from a create of a name that may be taken.
    #[test]
    fn each_size_change_carries_its_flags() {
        let mut out = [0u8; 128];
        let lazy = RESOLVE_FILE_LAZY;
        for (change, flags) in [
            (SizeChange::Grow, lazy | RESOLVE_GROW),
            (SizeChange::Create, lazy | RESOLVE_GROW | RESOLVE_CREATE),
            (SizeChange::CreateNew, lazy | RESOLVE_GROW | RESOLVE_CREATE | RESOLVE_EXCLUSIVE),
            (SizeChange::Truncate, lazy | RESOLVE_TRUNCATE),
        ] {
            let n = build_resolve_request_sized(&mut out, 0, b"f", 5, change).unwrap();
            assert_eq!(get_u32(&out[..n], RS_HEADER_LEN + 8), flags, "{change:?}");
        }
    }

    /// **Every request builder takes a suffix of `u16::MAX` bytes and refuses one more**, as its
    /// length goes in a `u16`: one past it would be cut, and the server would read another path.
    #[test]
    fn each_request_builder_refuses_a_suffix_past_a_u16() {
        let mut out = std::vec![0u8; 3 * 65_536];
        let (fits, past) = (std::vec![b'a'; 65_535], std::vec![b'a'; 65_536]);
        assert!(build_resolve_request(&mut out, 0, &fits).is_some());
        assert!(build_resolve_request(&mut out, 0, &past).is_none());
        assert!(build_resolve_request_sized(&mut out, 0, &fits, 1, SizeChange::Grow).is_some());
        assert!(build_resolve_request_sized(&mut out, 0, &past, 1, SizeChange::Grow).is_none());
        assert!(build_read_range_request(&mut out, 0, 1, &fits).is_some());
        assert!(build_read_range_request(&mut out, 0, 1, &past).is_none());
        assert!(build_resolve_request_rename(&mut out, 0, &fits, &fits, 0).is_some());
        assert!(build_resolve_request_rename(&mut out, 0, &past, b"b", 0).is_none(), "the source");
        assert!(build_resolve_request_rename(&mut out, 0, b"a", &past, 0).is_none(), "the destination");
    }
}
