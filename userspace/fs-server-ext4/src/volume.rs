//! **ext4 as a [`Volume`]**: what `libfsserver`'s server loop calls, over this crate's library.

use crate::ext4::{self, Unservable};
use crate::{BlockReader, BlockRun, BlockWriter, FsError};
use core::cell::Cell;
use libfsserver::{DirEntry, Mapped, Refusal, Volume};
use librsproto::file::{DIRENT_KIND_DIR, DIRENT_KIND_FILE, DIRENT_KIND_SYMLINK, DIRENT_KIND_UNKNOWN};

/// **An ext4 filesystem on `R`**: the read-write disk, or the `ReadOnly` over it a read-only
/// mount is served through, and what its unmount is to record.
pub struct Ext4<'a, R> {
    /// The device, as every operation reaches it.
    dev: Watched<'a, R>,
    /// `s_state` as a writable mount found it.
    found: Cell<Option<u16>>,
}

/// **The device, noting each write it refuses**: a change may answer `Ok`, or `TooLarge`, with a
/// write lost inside it, and its answer does not say so.
struct Watched<'a, R> {
    r: &'a R,
    /// Whether a write failed, or an operation failed on the device or found corruption.
    failed: Cell<bool>,
}

impl<R> Watched<'_, R> {
    fn note(&self, out: Result<(), FsError>) -> Result<(), FsError> {
        if matches!(out, Err(e) if e != FsError::ReadOnly) {
            self.failed.set(true);
        }
        out
    }
}

impl<R: BlockReader> BlockReader for Watched<'_, R> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), FsError> {
        self.r.read_at(offset, buf)
    }
    fn read_meta(&self, offset: u64, buf: &mut [u8]) -> Result<(), FsError> {
        self.r.read_meta(offset, buf)
    }
    fn read_only(&self) -> bool {
        self.r.read_only()
    }
}

impl<R: BlockWriter> BlockWriter for Watched<'_, R> {
    fn write_at(&self, offset: u64, buf: &[u8]) -> Result<(), FsError> {
        self.note(self.r.write_at(offset, buf))
    }
    fn write_zeroes(&self, offset: u64, len: u64) -> Result<(), FsError> {
        self.note(self.r.write_zeroes(offset, len))
    }
    fn forget(&self, offset: u64, len: u64) {
        self.r.forget(offset, len)
    }
}

impl<'a, R> Ext4<'a, R> {
    /// The filesystem on `r`.
    pub fn new(r: &'a R) -> Self {
        Ext4 { dev: Watched { r, failed: Cell::new(false) }, found: Cell::new(None) }
    }

    /// What an operation answered, noting a failure on the device or corruption, on any path.
    fn noted<T>(&self, out: Result<T, FsError>) -> Result<T, FsError> {
        if matches!(out, Err(FsError::Io | FsError::Corrupt)) {
            self.dev.failed.set(true);
        }
        out
    }
}

impl Refusal for Unservable {
    fn fs_error(&self) -> FsError {
        Unservable::fs_error(*self)
    }
}

/// Map an ext4 `ext4_dir_entry_2.file_type` to the neutral wire kind, falling back to the
/// inode's `i_mode` format bits when the directory entry does not carry a type (a
/// filesystem without the `filetype` feature stores `0` in every entry, and a listing that
/// reported everything as "unknown" would be useless).
fn map_kind(ext4_ft: u8, mode: u16) -> u8 {
    match ext4_ft {
        1 => DIRENT_KIND_FILE, // EXT4_FT_REG_FILE
        ext4::EXT4_FT_DIR => DIRENT_KIND_DIR,
        ext4::EXT4_FT_SYMLINK => DIRENT_KIND_SYMLINK,
        _ => match mode & 0xF000 {
            0x8000 => DIRENT_KIND_FILE,
            0x4000 => DIRENT_KIND_DIR,
            0xA000 => DIRENT_KIND_SYMLINK,
            _ => DIRENT_KIND_UNKNOWN,
        },
    }
}

/// An inode number, from a protocol id: ext4's ids are its inode numbers, which are `u32`.
fn ino(id: u64) -> Result<u32, FsError> {
    u32::try_from(id).map_err(|_| FsError::NotFound)
}

impl<R: BlockReader + BlockWriter> Volume for Ext4<'_, R> {
    const NAME: &'static [u8] = b"fs-server-ext4";
    const KIND: &'static [u8] = b"ext4";
    type Unservable = Unservable;

    fn read_only(&self) -> bool {
        self.dev.read_only()
    }

    fn check(&self) -> Result<(), Unservable> {
        ext4::check_device(&self.dev)
    }

    fn state_unwritable() -> Unservable {
        Unservable::StateUnwritable
    }

    fn was_left_clean(&self) -> Result<bool, FsError> {
        ext4::was_left_clean(&self.dev)
    }

    fn mark_mounted(&self) -> Result<(), FsError> {
        self.found.set(Some(ext4::mark_mounted(&self.dev)?));
        Ok(())
    }

    fn mark_clean(&self) -> Result<(), FsError> {
        match self.found.get() {
            Some(found) => ext4::mark_unmounted(&self.dev, found, self.dev.failed.get()),
            None => Ok(()),
        }
    }

    fn map_file(&self, path: &[u8], runs: &mut [BlockRun]) -> Result<Mapped, FsError> {
        let m = self.noted(ext4::map_file(&self.dev, path, runs))?;
        Ok(Mapped { size: m.size, block_size: m.block_size, runs: m.runs, id: m.ino as u64 })
    }

    fn read_file(&self, path: &[u8], out: &mut [u8]) -> Result<usize, FsError> {
        self.noted(ext4::read_file(&self.dev, path, out))
    }

    fn read_file_range(&self, path: &[u8], offset: u64, len: usize, out: &mut [u8]) -> Result<usize, FsError> {
        self.noted(ext4::read_file_range(&self.dev, path, offset, len, out))
    }

    fn create_file(&self, parent: &[u8], name: &[u8], now: i64) -> Result<bool, FsError> {
        self.noted(ext4::create_file(&self.dev, parent, name, now).map(|(_, made)| made))
    }

    fn grow_file(&self, path: &[u8], size: usize, now: i64) -> Result<u64, FsError> {
        self.noted(ext4::grow_file_from(&self.dev, path, size, now).map(|(was, _)| was as u64))
    }

    /// An ext4 file keeps its inode at any size, so a truncate ends no id.
    fn truncate_file(&self, path: &[u8], size: usize, now: i64) -> Result<Option<u64>, FsError> {
        self.noted(ext4::truncate_file(&self.dev, path, size, now).map(|_| None))
    }

    fn resolve_dir(&self, path: &[u8]) -> Result<u64, FsError> {
        self.noted(ext4::resolve_dir(&self.dev, path).map(u64::from))
    }

    fn read_dir(&self, dir: u64, cursor: u64, mut emit: impl FnMut(&DirEntry) -> bool) -> Result<u64, FsError> {
        self.noted(ext4::read_dir_stat(&self.dev, ino(dir)?, cursor, |id, ft, name, st| {
            emit(&DirEntry { id, kind: map_kind(ft, st.mode), mode: st.mode, size: st.size, mtime: st.mtime, name })
        }))
    }

    fn mkdir_at(&self, dir: u64, name: &[u8], now: i64) -> Result<(), FsError> {
        self.noted(ext4::mkdir_at(&self.dev, ino(dir)?, name, now))
    }

    fn unlink_at(&self, dir: u64, name: &[u8], now: i64) -> Result<Option<u64>, FsError> {
        self.noted(ext4::unlink_at(&self.dev, ino(dir)?, name, now).map(|orphan| orphan.map(u64::from)))
    }

    fn rmdir_at(&self, dir: u64, name: &[u8], now: i64, freeing: impl FnOnce(u64)) -> Result<(), FsError> {
        self.noted(ext4::rmdir_at(&self.dev, ino(dir)?, name, now, |i| freeing(u64::from(i))))
    }

    fn touch_at(&self, dir: u64, name: &[u8], now: i64) -> Result<(), FsError> {
        self.noted(ext4::touch_at(&self.dev, ino(dir)?, name, now))
    }

    fn rename_at(&self, dir: u64, old: &[u8], new: &[u8], now: i64) -> Result<(), FsError> {
        self.noted(ext4::rename_at(&self.dev, ino(dir)?, old, new, now))
    }

    fn rename_path(&self, old: &[u8], new: &[u8], replace: bool, now: i64) -> Result<Option<u64>, FsError> {
        self.noted(ext4::rename_path(&self.dev, old, new, replace, now).map(|replaced| replaced.map(u64::from)))
    }

    fn touch_file(&self, id: u64, now: i64) -> Result<(), FsError> {
        self.noted(ext4::touch_file(&self.dev, ino(id)?, now))
    }

    fn release(&self, id: u64, now: i64) -> Result<(), FsError> {
        self.noted(ext4::release_inode(&self.dev, ino(id)?, now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{ImageReader, fixture};
    use libfsserver::serve::{MAX_REASON, Served, encode_refusal, serve, serve_resolve};
    use libkern::KError;
    use librsproto::error::parse_error;
    use librsproto::file::{parse_read_range_reply, read_range_request};
    use librsproto::namespace::{OBJECT_KIND_MEMOBJ, RESOLVE_FILE_LAZY};
    use librsproto::namespace::{RESOLVE_FILE_AS_MEMOBJ, parse_resolve_reply, resolve_request};
    use librsproto::{OP_FILE_READ_RANGE, OP_NS_RESOLVE, RS_FLAG_ERROR, decode, encode};

    /// Build a `Namespace::Resolve` request for `suffix` (the kernel's wire form).
    fn make_request(request_id: u64, suffix: &[u8]) -> ([u8; 512], usize) {
        let mut body = [0u8; 256];
        let body_len = resolve_request(&mut body, /*requested_rights*/ 0x8000, RESOLVE_FILE_AS_MEMOBJ, suffix).unwrap();
        let mut buf = [0u8; 512];
        let n = encode(&mut buf, OP_NS_RESOLVE, request_id, /*flags*/ 0, &body[..body_len], 0).unwrap();
        (buf, n)
    }

    /// **A suffix one byte over `MAX_SUFFIX` opens no directory session**, though it names one,
    /// and is refused `TooLarge`; one of `MAX_SUFFIX` opens one. Cut to its first 1,024 bytes, the
    /// longer named `eeee`, a sibling of `eeeee`, which it asked for.
    #[test]
    fn a_suffix_past_the_longest_opens_no_directory() {
        use crate::test_support::RwImage;
        use libfsserver::serve::{MAX_SUFFIX, directory_open};
        let rw = RwImage(std::cell::RefCell::new(fixture(4096, b"g\n")));
        let vol = Ext4::new(&rw);
        let mut path = Vec::new();
        for c in *b"abcd" {
            vol.mkdir_at(vol.resolve_dir(&path).unwrap(), &[c; 254], 0).unwrap();
            if !path.is_empty() {
                path.push(b'/');
            }
            path.extend_from_slice(&[c; 254]);
        }
        let parent = vol.resolve_dir(&path).unwrap();
        vol.mkdir_at(parent, b"eeee", 0).unwrap();
        vol.mkdir_at(parent, b"eeeee", 0).unwrap();
        path.push(b'/');
        let cut = vol.resolve_dir(&[&path[..], b"eeee"].concat()).unwrap();
        path.extend_from_slice(b"eeeee");
        assert_eq!(path.len(), MAX_SUFFIX + 1);
        assert_eq!(vol.resolve_dir(&path[..MAX_SUFFIX]), Ok(cut), "its first bytes name `eeee`");
        let request = |suffix: &[u8]| {
            let mut body = [0u8; 2048];
            let n = resolve_request(&mut body, 0x8000, 0, suffix).unwrap();
            let mut req = [0u8; 4096];
            let len = encode(&mut req, OP_NS_RESOLVE, 3, 0, &body[..n], 0).unwrap();
            (req, len)
        };
        let (req, len) = request(&path[..MAX_SUFFIX]);
        assert_eq!(directory_open(&vol, &req[..len]), Some((3, Ok(cut))));
        let (req, len) = request(&path);
        assert!(vol.resolve_dir(&path).is_ok(), "the whole suffix names a directory");
        assert_eq!(directory_open(&vol, &req[..len]), None);
        let (mut content, mut reply) = ([0u8; ext4::MAX_FILE], [0u8; 4096]);
        let Served::Error { reply_len } = serve(&vol, &req[..len], &mut content, &mut reply) else { panic!() };
        let e = parse_error(decode(&reply[..reply_len]).unwrap().body).unwrap();
        assert_eq!(e.kerror, KError::TooLarge as i32);
    }

    /// **A read that fails on the walk to a directory is the resolve's `Io`**, at every read.
    #[test]
    fn a_failed_read_on_the_walk_to_a_directory_is_its_io() {
        use libfsserver::serve::directory_open;
        struct FailsOnce(Vec<u8>, std::cell::Cell<u64>, u64);
        impl BlockReader for FailsOnce {
            fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), FsError> {
                let n = self.1.replace(self.1.get() + 1);
                let at = offset as usize;
                let src = self.0.get(at..at + buf.len()).filter(|_| n != self.2).ok_or(FsError::Io)?;
                buf.copy_from_slice(src);
                Ok(())
            }
        }
        impl BlockWriter for FailsOnce {
            fn write_at(&self, _: u64, _: &[u8]) -> Result<(), FsError> {
                Err(FsError::Io)
            }
        }
        let img = fixture(1024, b"nitrox-gen-0001\n");
        let (req, n) = make_request(9, b"system");
        let whole = FailsOnce(img.clone(), 0.into(), u64::MAX);
        assert!(matches!(directory_open(&Ext4::new(&whole), &req[..n]), Some((9, Ok(_)))));
        let reads = whole.1.get();
        assert!(reads > 0);
        for k in 0..reads {
            let dev = FailsOnce(img.clone(), 0.into(), k);
            assert_eq!(directory_open(&Ext4::new(&dev), &req[..n]), Some((9, Err(FsError::Io))), "read {k} failed");
        }
    }

    #[test]
    fn resolves_a_file_to_a_memobj_reply() {
        let r = ImageReader(fixture(1024, b"nitrox-gen-0001\n"));
        let (req, req_len) = make_request(42, b"system/current-generation");
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];

        match serve_resolve(&Ext4::new(&r), &req[..req_len], &mut content, &mut reply) {
            Served::File { reply_len, content_len } => {
                assert_eq!(&content[..content_len], b"nitrox-gen-0001\n");
                // The reply is a success ResolveReply echoing the request id.
                let m = decode(&reply[..reply_len]).unwrap();
                assert_eq!(m.op, OP_NS_RESOLVE);
                assert_eq!(m.request_id, 42);
                assert!(m.is_reply() && !m.is_error());
                assert_eq!(m.handle_count, 1);
                let rr = parse_resolve_reply(m.body).unwrap();
                assert_eq!(rr.object_kind, OBJECT_KIND_MEMOBJ);
                assert_eq!(rr.content_len as usize, content_len);
            }
            _ => panic!("expected a File reply"),
        }
    }

    #[test]
    fn missing_path_yields_a_not_found_error_reply() {
        let r = ImageReader(fixture(1024, b"x\n"));
        let (req, req_len) = make_request(7, b"system/nope");
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];

        match serve_resolve(&Ext4::new(&r), &req[..req_len], &mut content, &mut reply) {
            Served::Error { reply_len } => {
                let m = decode(&reply[..reply_len]).unwrap();
                assert_eq!(m.request_id, 7);
                assert!(m.is_reply() && m.is_error());
                assert_eq!(m.handle_count, 0);
                let e = parse_error(m.body).unwrap();
                assert_eq!(e.kerror, KError::NotFound.as_i32());
            }
            _ => panic!("expected an Error reply"),
        }
    }

    #[test]
    fn a_directory_is_not_a_regular_file() {
        let r = ImageReader(fixture(1024, b"x\n"));
        let (req, req_len) = make_request(1, b"system"); // a directory
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];
        match serve_resolve(&Ext4::new(&r), &req[..req_len], &mut content, &mut reply) {
            Served::Error { reply_len } => {
                let m = decode(&reply[..reply_len]).unwrap();
                let e = parse_error(m.body).unwrap();
                assert_eq!(e.kerror, KError::NotFound.as_i32());
            }
            _ => panic!("a directory must not resolve to a file"),
        }
    }

    #[test]
    fn a_non_resolve_op_is_unsupported() {
        let r = ImageReader(fixture(1024, b"x\n"));
        // A well-formed envelope with the wrong op (Ping).
        let mut buf = [0u8; 64];
        let n = encode(&mut buf, librsproto::OP_PING, 9, 0, &[], 0).unwrap();
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];
        match serve_resolve(&Ext4::new(&r), &buf[..n], &mut content, &mut reply) {
            Served::Error { reply_len } => {
                let m = decode(&reply[..reply_len]).unwrap();
                assert_eq!(m.request_id, 9);
                let e = parse_error(m.body).unwrap();
                assert_eq!(e.kerror, KError::Unsupported.as_i32());
            }
            _ => panic!("expected an Error reply"),
        }
    }

    #[test]
    fn a_garbage_request_replies_invalid_argument_id_zero() {
        let r = ImageReader(fixture(1024, b"x\n"));
        let garbage = [0u8; 8]; // too short / bad magic
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];
        match serve_resolve(&Ext4::new(&r), &garbage, &mut content, &mut reply) {
            Served::Error { reply_len } => {
                let m = decode(&reply[..reply_len]).unwrap();
                assert_eq!(m.request_id, 0); // unrecoverable id
                let e = parse_error(m.body).unwrap();
                assert_eq!(e.kerror, KError::InvalidArgument.as_i32());
            }
            _ => panic!("expected an Error reply"),
        }
    }

    /// Build a `RESOLVE_FILE_LAZY` resolve request (the kernel's form).
    fn make_lazy_request(request_id: u64, suffix: &[u8]) -> ([u8; 512], usize) {
        let mut body = [0u8; 256];
        let body_len = resolve_request(&mut body, 0x8000, RESOLVE_FILE_LAZY, suffix).unwrap();
        let mut buf = [0u8; 512];
        let n = encode(&mut buf, OP_NS_RESOLVE, request_id, 0, &body[..body_len], 0).unwrap();
        (buf, n)
    }

    /// Build a `File::ReadRange` request (the page-cache fill's form).
    fn make_range_request(request_id: u64, offset: u64, len: u32, suffix: &[u8]) -> ([u8; 512], usize) {
        let mut body = [0u8; 256];
        let body_len = read_range_request(&mut body, offset, len, suffix).unwrap();
        let mut buf = [0u8; 512];
        let n = encode(&mut buf, OP_FILE_READ_RANGE, request_id, 0, &body[..body_len], 0).unwrap();
        (buf, n)
    }

    #[test]
    fn lazy_resolve_replies_block_map_and_device_handle() {
        use librsproto::namespace::OBJECT_KIND_FILE_BLOCKS;
        let r = ImageReader(fixture(1024, b"nitrox-gen-0001\n")); // 16 bytes → 1 block
        let (req, req_len) = make_lazy_request(11, b"system/current-generation");
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];

        match serve(&Ext4::new(&r), &req[..req_len], &mut content, &mut reply) {
            Served::LazyBlocks { reply_len } => {
                let m = decode(&reply[..reply_len]).unwrap();
                assert_eq!(m.op, OP_NS_RESOLVE);
                assert_eq!(m.request_id, 11);
                assert!(m.is_reply() && !m.is_error());
                assert_eq!(m.handle_count, 1); // the transferred device handle
                let body = m.body;
                let rr = parse_resolve_reply(body).unwrap();
                assert_eq!(rr.object_kind, OBJECT_KIND_FILE_BLOCKS);
                assert_eq!(rr.content_len, 16); // the file size
                let block_size = u32::from_le_bytes(body[8..12].try_into().unwrap());
                let run_count = u32::from_le_bytes(body[12..16].try_into().unwrap());
                assert_eq!(block_size, 1024);
                assert_eq!(run_count, 1);
                // The file's id is its inode — what the kernel keeps one object per, and what
                // it will touch by. Nothing here is read-only.
                let file_id = u64::from_le_bytes(body[16..24].try_into().unwrap());
                let flags = u32::from_le_bytes(body[24..28].try_into().unwrap());
                let mut runs = [crate::BlockRun::default(); 4];
                let ino = ext4::map_file(&r, b"/system/current-generation", &mut runs).unwrap().ino;
                assert!(ino > 2, "a file's inode, not the root's");
                assert_eq!(file_id, ino as u64);
                assert_eq!(flags, 0);
                // The single run, at 32, covers file block 0, non-hole, length 1.
                let file_block = u64::from_le_bytes(body[32..40].try_into().unwrap());
                let device_lba = u64::from_le_bytes(body[40..48].try_into().unwrap());
                let length = u32::from_le_bytes(body[48..52].try_into().unwrap());
                assert_eq!(file_block, 0);
                assert_eq!(length, 1);
                assert_ne!(device_lba, 0);
            }
            _ => panic!("expected a LazyBlocks reply"),
        }
    }

    /// **A grow's reply marks the blocks it added `UNWRITTEN`, and only that reply**: through
    /// ext4's volume, a file grown from 4,196 bytes to five blocks of 4 KiB is replied with blocks
    /// 2 to 4 marked (the first two are its old ones, the second holding its old end), and a plain
    /// resolve of it after marks nothing, since by then the kernel may have written them.
    #[test]
    fn a_grows_reply_marks_the_blocks_it_added_and_a_plain_resolve_does_not() {
        use crate::test_support::RwImage;
        use libfsserver::RUN_UNWRITTEN;
        use libfsserver::serve::serve_grown;
        let rw = RwImage(std::cell::RefCell::new(fixture(4096, b"seed\n")));
        let vol = Ext4::new(&rw);
        vol.create_file(b"/system", b"g", 0).unwrap();
        assert_eq!(vol.grow_file(b"/system/g", 4196, 0), Ok(0), "grown from nothing");
        let was = vol.grow_file(b"/system/g", 5 * 4096, 0).unwrap();
        assert_eq!(was, 4196, "the size it grew from");
        assert_eq!(vol.grow_file(b"/system/g", 100, 0), Ok(5 * 4096), "a grow to less answers its size");

        // `(file block, length, flags)` of each run a block-file reply carries.
        let runs_of = |served: Served, reply: &[u8]| match served {
            Served::LazyBlocks { reply_len } => {
                let b = decode(&reply[..reply_len]).unwrap().body;
                let u32_at = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
                let u64_at = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
                (0..u32_at(12) as usize)
                    .map(|i| 32 + 24 * i)
                    .map(|at| (u64_at(at), u32_at(at + 16), u32_at(at + 20)))
                    .collect::<Vec<_>>()
            }
            _ => panic!("expected a LazyBlocks reply"),
        };
        let (req, req_len) = make_lazy_request(13, b"system/g");
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];
        let grown = runs_of(serve_grown(&vol, &req[..req_len], &mut content, &mut reply, was), &reply);
        let blocks_flagged = |want: u32| -> Vec<u64> {
            grown.iter().filter(|r| r.2 == want).flat_map(|&(fb, len, _)| fb..fb + len as u64).collect()
        };
        assert_eq!((blocks_flagged(RUN_UNWRITTEN), blocks_flagged(0)), (vec![2, 3, 4], vec![0, 1]), "{grown:?}");
        // What is marked reads zero on the device, as the flag promises.
        let mut runs = [crate::BlockRun::default(); 4];
        let m = ext4::map_file(&rw, b"/system/g", &mut runs).unwrap();
        for b in 2..5u64 {
            let r = runs[..m.runs].iter().find(|r| b >= r.file_block && b < r.file_block + r.length as u64).unwrap();
            let mut block = [0xFFu8; 4096];
            rw.read_at((r.device_lba + b - r.file_block) * 4096, &mut block).unwrap();
            assert!(block.iter().all(|&x| x == 0), "block {b} reads zero on the device");
        }

        let later = runs_of(serve(&vol, &req[..req_len], &mut content, &mut reply), &reply);
        assert!(later.iter().all(|&(_, _, flags)| flags == 0), "{later:?}");
        assert_eq!(later.iter().map(|&(_, len, _)| len as u64).sum::<u64>(), 5);
    }

    /// **A read-only mount marks what it resolves** — the flag at 24 of the block-file body,
    /// which the kernel installs without `MAP_WRITE` — and a writable one does not. The mark
    /// comes from the reader the server serves through, the same one that refuses its writes.
    #[test]
    fn a_read_only_mount_marks_its_files_read_only() {
        let r = ImageReader(fixture(1024, b"nitrox-gen-0001\n"));
        let flags_of = |served: Served, reply: &[u8]| match served {
            Served::LazyBlocks { reply_len } => {
                let body = decode(&reply[..reply_len]).unwrap().body;
                u32::from_le_bytes(body[24..28].try_into().unwrap())
            }
            _ => panic!("expected a LazyBlocks reply"),
        };
        let (req, req_len) = make_lazy_request(12, b"system/current-generation");
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];
        let served = serve(&Ext4::new(&crate::ReadOnly(&r)), &req[..req_len], &mut content, &mut reply);
        assert_eq!(flags_of(served, &reply), librsproto::namespace::FILE_BLOCKS_READ_ONLY);
        let served = serve(&Ext4::new(&r), &req[..req_len], &mut content, &mut reply);
        assert_eq!(flags_of(served, &reply), 0);
    }

    /// A lazy resolve of `suffix` with `flags` and a size, as the kernel forwards one.
    fn req(flags: u32, suffix: &[u8], size: u32) -> Vec<u8> {
        let mut body = vec![0u8; 2048];
        let n = resolve_request(&mut body, 0, flags | RESOLVE_FILE_LAZY, suffix).unwrap();
        body[n..n + 4].copy_from_slice(&size.to_le_bytes());
        let mut msg = vec![0u8; 4096];
        let len = encode(&mut msg, OP_NS_RESOLVE, 7, 0, &body[..n + 4], 0).unwrap();
        msg.truncate(len);
        msg
    }

    /// **A resolve whose create or grow fails answers the failure**, not the file at its old size,
    /// which the kernel installs as the new one: a grow past what is free, a create of a name too
    /// long. A truncate of nothing is served, and the serve answers `NotFound`. One that changes the
    /// file says how.
    #[test]
    fn a_resolve_whose_create_or_grow_fails_answers_the_failure() {
        use crate::test_support::RwImage;
        use libfsserver::serve::{Resized, apply_size};
        use librsproto::namespace::{RESOLVE_CREATE, RESOLVE_GROW, RESOLVE_TRUNCATE};
        let rw = RwImage(std::cell::RefCell::new(fixture(4096, b"seed\n")));
        let vol = Ext4::new(&rw);
        let grow = RESOLVE_CREATE | RESOLVE_GROW;
        let long = [b"system/" as &[u8], &[b'a'; 300]].concat();
        assert_eq!(apply_size(&vol, &req(grow, b"system/big", 64 << 20), 0), Err(FsError::TooLarge));
        assert_eq!(apply_size(&vol, &req(grow, &long, 4096), 0), Err(FsError::Unsupported));
        assert_eq!(apply_size(&vol, &req(RESOLVE_TRUNCATE, b"system/none", 0), 0), Ok(Resized::default()));
        let grown = Resized { grown_from: Some(0), ended: None };
        assert_eq!(apply_size(&vol, &req(grow, b"system/new", 8192), 0), Ok(grown));
        let read_only = crate::ReadOnly(&rw);
        let ro = Ext4::new(&read_only);
        assert_eq!(apply_size(&ro, &req(grow, b"system/other", 8192), 0), Err(FsError::ReadOnly));
        let cut = req(RESOLVE_TRUNCATE, b"system/current-generation", 0);
        assert_eq!(apply_size(&ro, &cut, 0), Err(FsError::ReadOnly), "a read-only truncate changed nothing");
    }

    /// **An exclusive create makes an absent name and refuses a taken one**, a file's or a
    /// directory's, leaving the file as it was; a create that is not exclusive takes the file
    /// there.
    #[test]
    fn an_exclusive_create_refuses_a_taken_name() {
        use crate::test_support::RwImage;
        use libfsserver::serve::apply_size;
        use librsproto::namespace::{RESOLVE_CREATE, RESOLVE_EXCLUSIVE, RESOLVE_GROW};
        let rw = RwImage(std::cell::RefCell::new(fixture(4096, b"seed\n")));
        let vol = Ext4::new(&rw);
        vol.mkdir_at(2, b"dir", 0).unwrap();
        let (create, new) = (RESOLVE_CREATE | RESOLVE_GROW, RESOLVE_CREATE | RESOLVE_GROW | RESOLVE_EXCLUSIVE);
        let taken = b"system/current-generation";
        let before = vol.read_file(b"/system/current-generation", &mut [0; 64]).unwrap();
        assert_eq!(apply_size(&vol, &req(new, taken, 4096), 0), Err(FsError::Exists), "a file");
        assert_eq!(vol.read_file(b"/system/current-generation", &mut [0; 64]), Ok(before), "refused, as it was");
        assert_eq!(apply_size(&vol, &req(new, b"dir", 4096), 0), Err(FsError::Exists), "a directory");
        assert_eq!(apply_size(&vol, &req(new, b"system/made", 4096), 0).map(|r| r.grown_from), Ok(Some(0)));
        assert_eq!(apply_size(&vol, &req(new, b"system/made", 4096), 0), Err(FsError::Exists), "made, so taken");
        assert!(apply_size(&vol, &req(create, taken, 4096), 0).is_ok(), "a create takes it");
    }

    /// **A truncate stopped at any write is answered with the file as it now is**: it may have freed
    /// blocks the kernel's map of the file still names, and an error kept the kernel on that map,
    /// the freed blocks the next file's. An error, then, only while every block the file had is in
    /// use; otherwise a map naming none that is free.
    #[test]
    fn a_truncate_stopped_at_any_write_is_answered_with_the_file_as_it_is() {
        use crate::ext4::{block_in_use, read_superblock};
        use crate::test_support::{Failing, RwImage};
        use libfsserver::serve::apply_size;
        use librsproto::namespace::RESOLVE_TRUNCATE;
        let blocks = |vol: &Ext4<'_, Failing>| {
            let mut runs = [BlockRun::default(); 8];
            let m = vol.map_file(b"/system/big", &mut runs).unwrap();
            let runs = runs[..m.runs].iter().filter(|r| r.device_lba != 0);
            runs.flat_map(|r| r.device_lba..r.device_lba + r.length as u64).collect::<Vec<_>>()
        };
        let rw = RwImage(std::cell::RefCell::new(fixture(4096, b"seed\n")));
        Ext4::new(&rw).create_file(b"/system", b"big", 0).unwrap();
        Ext4::new(&rw).grow_file(b"/system/big", 40960, 0).unwrap();
        let base = rw.0.into_inner();
        let all = Failing::after(base.clone(), u64::MAX);
        let had = blocks(&Ext4::new(&all));
        apply_size(&Ext4::new(&all), &req(RESOLVE_TRUNCATE, b"system/big", 4096), 0).unwrap();
        for n in 0..all.writes.get() {
            for once in [true, false] {
                let rw = if once { Failing::once(base.clone(), n) } else { Failing::after(base.clone(), n) };
                let vol = Ext4::new(&rw);
                let sb = read_superblock(&rw).unwrap();
                let named = match apply_size(&vol, &req(RESOLVE_TRUNCATE, b"system/big", 4096), 0) {
                    Err(_) => had.clone(),
                    Ok(_) => blocks(&vol),
                };
                let free: Vec<u64> = named.into_iter().filter(|&b| !block_in_use(&rw, &sb, b)).collect();
                assert!(free.is_empty(), "write {n} refused {}: answered over free blocks {free:?}", once);
            }
        }
    }

    /// **A directory moves into a sibling whose name begins with its own, and never into itself**,
    /// whatever bytes name the destination: `/abc` is not under `/ab`, and `/abc/./ab/x` is.
    #[test]
    fn a_directory_moves_beside_a_name_that_begins_with_its_own_but_never_into_itself() {
        use crate::test_support::{RwImage, assert_e2fsck_clean};
        let rw = RwImage(std::cell::RefCell::new(fixture(4096, b"seed\n")));
        let vol = Ext4::new(&rw);
        for name in [b"ab" as &[u8], b"abc", b"d", b"dd"] {
            vol.mkdir_at(2, name, 0).unwrap();
        }
        vol.mkdir_at(vol.resolve_dir(b"/ab").unwrap(), b"x", 0).unwrap();
        assert_eq!(vol.rename_path(b"/ab", b"/abc/ab", false, 0), Ok(None));
        assert_eq!(vol.rename_path(b"/d", b"/dd/d", false, 0), Ok(None));
        for into in [b"/abc/./ab/x/ab" as &[u8], b"/abc/ab/ab", b"/abc/ab/x/y"] {
            assert_eq!(vol.rename_path(b"/abc/ab", into, false, 0), Err(FsError::Unsupported), "{into:?}");
        }
        assert_eq!(vol.rename_path(b"/abc", b"/abc/ab/x/abc", false, 0), Err(FsError::Unsupported));
        assert_e2fsck_clean(&rw.0.into_inner(), "after moves beside and into a directory");
    }

    /// **A name past 255 bytes is no ext4 entry**, whichever call would insert it: an entry's
    /// length is one byte, and a rename to 256 wrote a zero-length name, one to 300 a 44-byte one.
    /// The protocol leaves the length to the filesystem, since FAT's can run to 765 bytes.
    #[test]
    fn a_name_past_255_bytes_is_refused_by_every_insert() {
        use crate::test_support::{RwImage, assert_e2fsck_clean};
        let rw = RwImage(std::cell::RefCell::new(fixture(4096, b"seed\n")));
        let vol = Ext4::new(&rw);
        let sys = vol.resolve_dir(b"/system").unwrap();
        for len in [256, 300] {
            let long = vec![b'a'; len];
            let path = [b"/system/" as &[u8], &long].concat();
            let old = b"/system/current-generation";
            assert!(libfsserver::serve::entry_name(&long), "the protocol leaves it to the filesystem");
            assert_eq!(vol.rename_path(old, &path, false, 0), Err(FsError::Unsupported), "{len}, by path");
            assert_eq!(vol.rename_at(sys, b"current-generation", &long, 0), Err(FsError::Unsupported), "{len}");
            assert_eq!(vol.mkdir_at(sys, &long, 0), Err(FsError::Unsupported), "{len}");
            assert_eq!(vol.create_file(b"/system", &long, 0), Err(FsError::Unsupported), "{len}");
        }
        let longest = [b"/system/" as &[u8], &[b'a'; 255]].concat();
        assert_eq!(vol.rename_path(b"/system/current-generation", &longest, false, 0), Ok(None));
        assert_e2fsck_clean(&rw.0.into_inner(), "after names past 255 bytes");
    }

    /// **A removal gives its directory's id before any write it can fail after**, since the
    /// server ends the sessions on that id with it: with each write failing in turn, a directory
    /// whose id was not given is still there, and its inode is not the next directory's. A
    /// refusal gives nothing — a read-only mount's too, which would otherwise fail at a write.
    #[test]
    fn a_removal_gives_its_id_before_any_write_it_can_fail_after() {
        use crate::test_support::{Failing, RwImage};
        let rw = RwImage(std::cell::RefCell::new(fixture(4096, b"seed\n")));
        let vol = Ext4::new(&rw);
        let sys = vol.resolve_dir(b"/system").unwrap();
        vol.mkdir_at(sys, b"gone", 0).unwrap();
        let gone = vol.resolve_dir(b"/system/gone").unwrap();
        vol.mkdir_at(sys, b"full", 0).unwrap();
        vol.create_file(b"/system/full", b"f", 0).unwrap();
        let mut given = None;
        assert_eq!(vol.rmdir_at(sys, b"full", 0, |id| given = Some(id)), Err(FsError::NotEmpty));
        assert_eq!(vol.rmdir_at(sys, b"current-generation", 0, |id| given = Some(id)), Err(FsError::Unsupported));
        let ro = crate::ReadOnly(&rw);
        assert_eq!(Ext4::new(&ro).rmdir_at(sys, b"gone", 0, |id| given = Some(id)), Err(FsError::ReadOnly));
        assert_eq!(given, None, "a refusal gives no id");

        let image = rw.0.into_inner();
        for n in 0.. {
            let f = Failing::once(image.clone(), n);
            let mut given = None;
            let r = Ext4::new(&f).rmdir_at(sys, b"gone", 0, |id| given = Some(id));
            let after = Ext4::new(&f.image);
            match given {
                Some(id) => assert_eq!(id, gone, "write {n} failing"),
                None => {
                    assert_eq!(after.resolve_dir(b"/system/gone"), Ok(gone), "write {n} failing, nothing given");
                    after.mkdir_at(sys, b"fresh", 0).unwrap();
                    assert_ne!(after.resolve_dir(b"/system/fresh"), Ok(gone), "write {n}: its inode reused");
                }
            }
            if r.is_ok() {
                assert_eq!(given, Some(gone), "a removal that succeeded");
                break;
            }
        }
    }

    #[test]
    fn read_range_serves_a_byte_window() {
        let content_bytes = b"0123456789ABCDEF\n"; // 17 bytes
        let r = ImageReader(fixture(1024, content_bytes));
        let (req, req_len) = make_range_request(22, 4, 6, b"system/current-generation");
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];

        match serve(&Ext4::new(&r), &req[..req_len], &mut content, &mut reply) {
            Served::File { reply_len, content_len } => {
                assert_eq!(content_len, 6);
                assert_eq!(&content[..content_len], b"456789");
                let m = decode(&reply[..reply_len]).unwrap();
                assert_eq!(m.op, OP_FILE_READ_RANGE);
                assert_eq!(m.request_id, 22);
                assert_eq!(m.handle_count, 1);
                let rr = parse_read_range_reply(m.body).unwrap();
                assert_eq!(rr.content_len, 6);
            }
            _ => panic!("expected a File reply"),
        }
    }

    #[test]
    fn read_range_tail_clamps_at_eof() {
        let r = ImageReader(fixture(1024, b"ABCDEFG\n")); // 8 bytes
        // Ask a full page from offset 4 → only 4 bytes remain.
        let (req, req_len) = make_range_request(23, 4, 4096, b"system/current-generation");
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];
        match serve(&Ext4::new(&r), &req[..req_len], &mut content, &mut reply) {
            Served::File { content_len, .. } => {
                assert_eq!(content_len, 4);
                assert_eq!(&content[..content_len], b"EFG\n");
            }
            _ => panic!("expected a File reply"),
        }
    }

    #[test]
    fn read_range_error_carries_the_read_range_op() {
        // A ReadRange for a missing file must reply with the ReadRange op so the
        // kernel routes the error to the pending fill (not a lookup) — else the
        // faulting thread would hang.
        let r = ImageReader(fixture(1024, b"x\n"));
        let (req, req_len) = make_range_request(24, 0, 4096, b"system/nope");
        let mut content = [0u8; ext4::MAX_FILE];
        let mut reply = [0u8; 4096];
        match serve(&Ext4::new(&r), &req[..req_len], &mut content, &mut reply) {
            Served::Error { reply_len } => {
                let m = decode(&reply[..reply_len]).unwrap();
                assert_eq!(m.op, OP_FILE_READ_RANGE);
                assert_eq!(m.request_id, 24);
                assert!(m.is_error());
                let e = parse_error(m.body).unwrap();
                assert_eq!(e.kerror, KError::NotFound.as_i32());
            }
            _ => panic!("expected an Error reply"),
        }
    }

    // ---- the refusal in place of Ready ----

    use crate::ext4::Unservable;

    #[test]
    fn a_refusal_is_a_ready_with_the_error_flag_the_reason_and_no_handle() {
        let why = Unservable::NoMagic { found: 0 };
        let mut out = [0u8; 512];
        let n = encode_refusal(&mut out, &why).unwrap();
        let m = decode(&out[..n]).unwrap();
        assert_eq!(m.op, librsproto::OP_READY);
        assert_eq!(m.flags, RS_FLAG_ERROR, "an error, and not a reply to anything");
        assert_eq!(m.handle_count, 0, "a refusal hands over no endpoint");
        let e = parse_error(m.body).unwrap();
        assert_eq!(e.msg, format!("{why}").as_bytes());
        assert_eq!(e.kerror, KError::IoError as i32);
    }

    /// `MAX_REASON`'s doc says every reason fits: so no refusal the server sends is cut.
    #[test]
    fn every_reason_fits_a_refusal_uncut() {
        let all = [
            Unservable::Unreadable,
            Unservable::NoMagic { found: 0xFFFF },
            Unservable::Wide64Bit,
            Unservable::BlockTooLarge { log: u32::MAX },
            Unservable::ZeroField("s_inodes_per_group"),
            Unservable::Geometry("s_blocks_per_group"),
            Unservable::RootUnreadable,
            Unservable::RootNotDirectory { mode: 0xFFFF },
            Unservable::StateUnwritable,
        ];
        for why in all {
            let text = format!("{why}");
            assert!(text.len() < MAX_REASON, "{} bytes: {text}", text.len());
            let mut out = [0u8; 512];
            let n = encode_refusal(&mut out, &why).unwrap();
            assert_eq!(parse_error(decode(&out[..n]).unwrap().body).unwrap().msg, text.as_bytes());
        }
    }
}

#[cfg(test)]
mod hostile_tests;

#[cfg(test)]
mod crash_tests;

#[cfg(test)]
mod unmount_tests;
