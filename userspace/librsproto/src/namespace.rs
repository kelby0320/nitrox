//! `Namespace` category (`op = 0x01xx`) bodies: `Resolve`, the kernel-forwarded path
//! resolution. See `docs/spec/rsproto-namespace-ops.md`.

use crate::{Reader, put_u16, put_u32, put_u64};

/// `RESOLVE_FILE_AS_MEMOBJ` — resolve a regular file to a read-only `MemoryObject`, eagerly.
pub const RESOLVE_FILE_AS_MEMOBJ: u32 = 1 << 0;
/// `RESOLVE_FILE_LAZY` — resolve a regular file to a `File` resource
/// ([`OBJECT_KIND_FILE`]) whose pages are filled on demand via
/// [`File::ReadRange`](crate::file). The reply carries the size, not the bytes; no handle
/// rides in `handles[0]`.
pub const RESOLVE_FILE_LAZY: u32 = 1 << 1;
/// `RESOLVE_GROW` — grow the file to the `new_size` appended after the suffix (a `u32`)
/// before replying its map. Combined with `RESOLVE_FILE_LAZY`. See
/// [`parse_resolve_grow_size`]. `docs/architecture/ext4-fs-server-rw.md`.
pub const RESOLVE_GROW: u32 = 1 << 2;
/// `RESOLVE_CREATE` — create the file (allocate an inode + insert a directory entry in
/// the parent) if it does not exist, before growing/mapping it. Combined with
/// `RESOLVE_FILE_LAZY | RESOLVE_GROW`; the `new_size` rides after the suffix as for
/// [`RESOLVE_GROW`]. `docs/architecture/ext4-fs-server-rw.md`.
pub const RESOLVE_CREATE: u32 = 1 << 3;
/// `RESOLVE_TRUNCATE` — **shrink** the file to the `new_size` appended after the suffix
/// (free the blocks past the new end) before replying its map. Combined with
/// [`RESOLVE_FILE_LAZY`]; for `RESOLVE_OP_TRUNCATE`. Mutually exclusive with [`RESOLVE_GROW`].
pub const RESOLVE_TRUNCATE: u32 = 1 << 4;
/// `RESOLVE_RENAME` — **rename** the resolved path to a second path carried in the same
/// request, and reply status-only ([`OBJECT_KIND_NONE`]) rather than an object.
///
/// A rename names *two* directories, so it rides the path-addressed resolve surface; a server
/// never sees a cross-filesystem rename (`rsproto-namespace-ops.md`).
pub const RESOLVE_RENAME: u32 = 1 << 5;
/// `RESOLVE_EXCLUSIVE` — with [`RESOLVE_CREATE`], **fail `AlreadyExists` if the name is taken**,
/// by a file or a directory, rather than resolve what is there; for `RESOLVE_OP_CREATE_NEW`.
pub const RESOLVE_EXCLUSIVE: u32 = 1 << 6;

/// `RENAME_REPLACE` — the rename flag permitting an existing destination to be replaced.
/// Absent, a taken destination fails; the primitive does not guess.
pub const RENAME_REPLACE: u16 = 1 << 0;

/// Completed with **no object**: a status-only success for the mutating resolves
/// (`RESOLVE_RENAME`); no handle, result `0`.
pub const OBJECT_KIND_NONE: u16 = 0;
/// The reply's `handles[0]` is a read-only `MemoryObject` of file content.
pub const OBJECT_KIND_MEMOBJ: u16 = 1;
/// A directory resource: reserved. An open directory is answered as [`OBJECT_KIND_CHANNEL`].
pub const OBJECT_KIND_DIRECTORY: u16 = 2;
/// A nested namespace (deferred).
pub const OBJECT_KIND_SUBNAMESPACE: u16 = 3;
/// A lazily-filled file: `content_len` is the **total file size**; the kernel
/// builds a page-cache object filled on demand via `File::ReadRange`. No handle
/// rides in `handles[0]`. Paired with [`RESOLVE_FILE_LAZY`].
pub const OBJECT_KIND_FILE: u16 = 4;
/// The reply's `handles[0]` is a live **`IpcChannel`** endpoint — a connection to the
/// resolving server, not a file. Used by connect-style servers (the logging service
/// resolves a log path to a per-principal write channel). `content_len` is unused.
pub const OBJECT_KIND_CHANNEL: u16 = 5;
/// A **Model A** (block-filesystem) lazy file: `content_len` is the file size, `handles[0]`
/// transfers the block device, and the reply body carries the filesystem block size + the
/// file's `BlockRun` map (see `docs/spec/rsproto-block-ops.md`). The kernel fills each page
/// zero-copy from the device.
pub const OBJECT_KIND_FILE_BLOCKS: u16 = 6;

/// Fixed prefix of a `ResolveRequest` (before the suffix bytes).
pub const RESOLVE_REQUEST_PREFIX_LEN: usize = 16;

/// A parsed `ResolveRequest`.
#[derive(Copy, Clone, Debug)]
pub struct ResolveRequest<'a> {
    /// Rights requested on the resolved resource.
    pub requested_rights: u64,
    /// `RESOLVE_*` flags.
    pub flags: u32,
    /// The path suffix (UTF-8, no leading `/`).
    pub suffix: &'a [u8],
}

/// Write a `ResolveRequest` body; returns its length.
pub fn resolve_request(out: &mut [u8], requested_rights: u64, flags: u32, suffix: &[u8]) -> Option<usize> {
    if suffix.len() > u16::MAX as usize {
        return None;
    }
    let total = RESOLVE_REQUEST_PREFIX_LEN + suffix.len();
    if out.len() < total {
        return None;
    }
    put_u64(out, 0, requested_rights);
    put_u32(out, 8, flags);
    put_u16(out, 12, suffix.len() as u16);
    put_u16(out, 14, 0);
    out[RESOLVE_REQUEST_PREFIX_LEN..total].copy_from_slice(suffix);
    Some(total)
}

/// Parse a `ResolveRequest` body.
pub fn parse_resolve_request(body: &[u8]) -> Option<ResolveRequest<'_>> {
    read_resolve_request(&mut Reader::new(body))
}

/// A `ResolveRequest` at the reader, leaving it after the suffix.
fn read_resolve_request<'a>(r: &mut Reader<'a>) -> Option<ResolveRequest<'a>> {
    let requested_rights = r.u64()?;
    let flags = r.u32()?;
    let suffix_len = r.u16()?;
    r.skip(2)?;
    Some(ResolveRequest { requested_rights, flags, suffix: r.bytes(suffix_len as usize)? })
}

/// For a `RESOLVE_GROW` request, the `new_size` appended after the suffix; `None` if too short.
pub fn parse_resolve_grow_size(body: &[u8]) -> Option<u32> {
    let mut r = Reader::new(body);
    read_resolve_request(&mut r)?;
    r.u32()
}

/// `ResolveReply` wire length (the resource handle rides in `IpcMsg.handles[0]`).
pub const RESOLVE_REPLY_LEN: usize = 8;

/// A parsed success `ResolveReply`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ResolveReply {
    /// An `OBJECT_KIND_*` value.
    pub object_kind: u16,
    /// Exact resource length in bytes (a MemoryObject may zero-pad its tail).
    pub content_len: u32,
}

/// Write a success `ResolveReply` body; returns its length.
pub fn resolve_reply(out: &mut [u8], object_kind: u16, content_len: u32) -> Option<usize> {
    if out.len() < RESOLVE_REPLY_LEN {
        return None;
    }
    put_u16(out, 0, object_kind);
    put_u16(out, 2, 0);
    put_u32(out, 4, content_len);
    Some(RESOLVE_REPLY_LEN)
}

/// Bytes of a `FILE_BLOCKS` reply body before its runs: the `ResolveReply`, then `block_size`,
/// `run_count`, `file_id`, `flags` and four reserved bytes.
pub const FILE_BLOCKS_PREFIX_LEN: usize = 32;
/// Bytes of one `BlockRun` in a `FILE_BLOCKS` reply: `file_block: u64`, `device_lba: u64`,
/// `length: u32`, `flags: u32`.
pub const BLOCK_RUN_WIRE_LEN: usize = 24;
/// Write one `BlockRun` of a `FILE_BLOCKS` reply into `out`, returning [`BLOCK_RUN_WIRE_LEN`]; `None`
/// if `out` is too small.
pub fn put_block_run(out: &mut [u8], file_block: u64, device_lba: u64, length: u32, flags: u32) -> Option<usize> {
    if out.len() < BLOCK_RUN_WIRE_LEN {
        return None;
    }
    put_u64(out, 0, file_block);
    put_u64(out, 8, device_lba);
    put_u32(out, 16, length);
    put_u32(out, 20, flags);
    Some(BLOCK_RUN_WIRE_LEN)
}

/// `FILE_BLOCKS` flag: a file that may not be written, a read-only mount's or one resolved on a
/// mount refusing changes; the kernel installs it without `MAP_WRITE`.
pub const FILE_BLOCKS_READ_ONLY: u32 = 1 << 0;

/// Build a `FILE_BLOCKS` reply body's prefix into `out`, returning [`FILE_BLOCKS_PREFIX_LEN`];
/// the caller writes the `run_count` runs from there. `file_id` is the file's identity on
/// its server — an inode number — and is what the kernel keeps one object per, so it must be
/// stable for the file's life and never `0` for a file that should be cached. `None` if
/// `out` is too small.
pub fn file_blocks_prefix(
    out: &mut [u8],
    content_len: u32,
    block_size: u32,
    run_count: u32,
    file_id: u64,
    flags: u32,
) -> Option<usize> {
    if out.len() < FILE_BLOCKS_PREFIX_LEN {
        return None;
    }
    resolve_reply(out, OBJECT_KIND_FILE_BLOCKS, content_len)?;
    put_u32(out, 8, block_size);
    put_u32(out, 12, run_count);
    put_u64(out, 16, file_id);
    put_u32(out, 24, flags);
    put_u32(out, 28, 0);
    Some(FILE_BLOCKS_PREFIX_LEN)
}

/// Bytes of a `SUBNAMESPACE` reply body before its base: the `ResolveReply`, `consumed` and
/// `base_len`.
pub const SUBNAMESPACE_PREFIX_LEN: usize = 12;

/// Build an **`OBJECT_KIND_SUBNAMESPACE`** reply body into `out`: the
/// resolve continues in the namespace the server transfers in `handles[0]` (which it must hold
/// `LOOKUP` on): the first `consumed` bytes of the suffix stand for `base`, and the kernel
/// resolves `base` plus the rest there, a rename's destination too
/// (`rsproto-namespace-ops.md` § `SUBNAMESPACE`). `None` if `out` is short.
pub fn subnamespace_reply(out: &mut [u8], consumed: u16, base: &[u8]) -> Option<usize> {
    let total = SUBNAMESPACE_PREFIX_LEN.checked_add(base.len())?;
    if out.len() < total || base.len() > u16::MAX as usize {
        return None;
    }
    resolve_reply(out, OBJECT_KIND_SUBNAMESPACE, 0)?;
    put_u16(out, 8, consumed);
    put_u16(out, 10, base.len() as u16);
    out[SUBNAMESPACE_PREFIX_LEN..total].copy_from_slice(base);
    Some(total)
}

/// Parse a success `ResolveReply` body.
pub fn parse_resolve_reply(body: &[u8]) -> Option<ResolveReply> {
    let mut r = Reader::new(body);
    let object_kind = r.u16()?;
    r.skip(2)?;
    Some(ResolveReply { object_kind, content_len: r.u32()? })
}

/// The destination suffix + flags a [`RESOLVE_RENAME`] request carries after its primary
/// suffix: `dest_len: u16`, `flags: u16`, then `dest_len` bytes.
/// Laid out after the suffix, like `new_size`, so the fixed prefix keeps one shape.
pub fn parse_resolve_rename(body: &[u8]) -> Option<(&[u8], u16)> {
    let mut r = Reader::new(body);
    read_resolve_request(&mut r)?;
    let dest_len = r.u16()?;
    let flags = r.u16()?;
    Some((r.bytes(dest_len as usize)?, flags))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_run_is_written_at_the_offsets_the_kernel_reads() {
        let mut out = [0xEEu8; 28];
        assert_eq!(
            put_block_run(&mut out, 0x0102_0304_0506_0708, 0x1112_1314_1516_1718, 0x2122_2324, 0x3132_3334),
            Some(24)
        );
        assert_eq!(&out[0..8], &[0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01]);
        assert_eq!(&out[8..16], &[0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12, 0x11]);
        assert_eq!(&out[16..20], &[0x24, 0x23, 0x22, 0x21]);
        assert_eq!(&out[20..24], &[0x34, 0x33, 0x32, 0x31]);
        assert_eq!(&out[24..], &[0xEE; 4], "nothing past the run is touched");
        assert_eq!(put_block_run(&mut out[..23], 1, 2, 3, 4), None);
    }

    #[test]
    fn resolve_request_round_trips() {
        let mut buf = [0u8; 128];
        let n = resolve_request(&mut buf, 0x4, RESOLVE_FILE_AS_MEMOBJ, b"system/current-generation").unwrap();
        assert_eq!(n, RESOLVE_REQUEST_PREFIX_LEN + 25);
        let r = parse_resolve_request(&buf[..n]).unwrap();
        assert_eq!(r.requested_rights, 0x4);
        assert_eq!(r.flags, RESOLVE_FILE_AS_MEMOBJ);
        assert_eq!(r.suffix, b"system/current-generation");
    }

    /// A `SUBNAMESPACE` body is laid out as the kernel reads it — `consumed` at 8, the base's
    /// length at 10, the base from 12 — checked byte by byte.
    #[test]
    fn a_subnamespace_reply_is_laid_out_as_the_spec_draws_it() {
        let mut out = [0xAAu8; 20];
        assert_eq!(subnamespace_reply(&mut out, 14, b"/home"), Some(17));
        assert_eq!(&out[0..2], &OBJECT_KIND_SUBNAMESPACE.to_le_bytes());
        assert_eq!(&out[2..8], &[0; 6], "reserved, and an unused content_len");
        assert_eq!(&out[8..10], &14u16.to_le_bytes());
        assert_eq!(&out[10..12], &5u16.to_le_bytes());
        assert_eq!(&out[12..17], b"/home");
        assert_eq!(&out[17..], &[0xAA; 3]);
        assert_eq!(subnamespace_reply(&mut out[..16], 0, b"/home"), None);
    }

    /// The prefix lands where the kernel reads it, checked byte by byte against the spec.
    #[test]
    fn a_file_blocks_prefix_is_laid_out_as_the_spec_draws_it() {
        let mut buf = [0xAAu8; 40];
        let n = file_blocks_prefix(&mut buf, 8192, 4096, 3, 0x0102_0304_0506_0708, FILE_BLOCKS_READ_ONLY).unwrap();
        assert_eq!(n, 32);
        assert_eq!(&buf[0..2], &OBJECT_KIND_FILE_BLOCKS.to_le_bytes());
        assert_eq!(&buf[2..4], &[0, 0]);
        assert_eq!(&buf[4..8], &8192u32.to_le_bytes());
        assert_eq!(&buf[8..12], &4096u32.to_le_bytes());
        assert_eq!(&buf[12..16], &3u32.to_le_bytes());
        assert_eq!(&buf[16..24], &[8, 7, 6, 5, 4, 3, 2, 1], "the id, little-endian, at 16");
        assert_eq!(&buf[24..28], &[1, 0, 0, 0], "the flags at 24");
        assert_eq!(&buf[28..32], &[0, 0, 0, 0], "reserved, zeroed");
        assert_eq!(&buf[32..], &[0xAA; 8], "nothing written past the prefix");
        assert_eq!(file_blocks_prefix(&mut buf[..31], 0, 0, 0, 1, 0), None);
    }

    #[test]
    fn resolve_reply_round_trips() {
        let mut buf = [0u8; 16];
        let n = resolve_reply(&mut buf, OBJECT_KIND_MEMOBJ, 42).unwrap();
        assert_eq!(n, RESOLVE_REPLY_LEN);
        let r = parse_resolve_reply(&buf[..n]).unwrap();
        assert_eq!(r, ResolveReply { object_kind: OBJECT_KIND_MEMOBJ, content_len: 42 });
    }

    #[test]
    fn parse_rejects_truncated() {
        assert!(parse_resolve_request(&[0u8; 8]).is_none());
        let mut buf = [0u8; 32];
        super::put_u16(&mut buf, 12, 100);
        assert!(parse_resolve_request(&buf).is_none());
        assert!(parse_resolve_reply(&[0u8; 4]).is_none());
    }

    #[test]
    fn parsers_survive_truncation_and_corruption() {
        use crate::fuzz::*;
        let mut b = [0u8; 64];
        let n = resolve_request(&mut b, 4, RESOLVE_GROW, b"a/b").unwrap();
        refuses_every_prefix(&b[..n], |x| parse_resolve_request(x).map(|r| r.suffix.len()).is_some());
        // A grow's `new_size` and a rename's destination follow the suffix.
        b[n..n + 4].copy_from_slice(&7u32.to_le_bytes());
        refuses_every_prefix(&b[..n + 4], |x| parse_resolve_grow_size(x).is_some());
        put_u16(&mut b, n, 2);
        put_u16(&mut b, n + 2, RENAME_REPLACE);
        b[n + 4..n + 6].copy_from_slice(b"xy");
        refuses_every_prefix(&b[..n + 6], |x| parse_resolve_rename(x).is_some());
        let n = resolve_reply(&mut b, OBJECT_KIND_FILE, 9).unwrap();
        refuses_every_prefix(&b[..n], |x| parse_resolve_reply(x).is_some());
    }

    /// **A suffix and a base are a `u16` long at most**: one past is refused, not wrapped.
    #[test]
    fn a_suffix_or_a_base_one_past_its_field_is_refused() {
        let (at, past) = (vec![b'a'; 65_535], vec![b'a'; 65_536]);
        let mut out = vec![0u8; past.len() + 64];
        assert_eq!(resolve_request(&mut out, 0, 0, &at), Some(RESOLVE_REQUEST_PREFIX_LEN + at.len()));
        assert_eq!(resolve_request(&mut out, 0, 0, &past), None);
        assert_eq!(subnamespace_reply(&mut out, 0, &at), Some(SUBNAMESPACE_PREFIX_LEN + at.len()));
        assert_eq!(subnamespace_reply(&mut out, 0, &past), None);
    }
}
