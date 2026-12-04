//! Whole files by path, over [`libos`]: sizes, reads, writes, copies, replacing saves and renames.

use alloc::vec::Vec;
use libkern::Rights;
use libkern::abi::HandleInfo;
use libkern::error::KError;
use libkern::handle::{KOBJ_FILE_OBJECT, KOBJ_MEMORY_OBJECT};
use libos::{CanLookup, File, Handle, MapRead, MapReadWrite, Memory, Namespace, Ref, block_on, fs};
use librsproto::namespace::RENAME_REPLACE;

use crate::tree::remove_entry;

/// What a file operation can fail with.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FileError {
    /// The path does not resolve.
    NotFound,
    /// The destination already exists and no overwrite was requested.
    Exists,
    /// The destination could not be shrunk to the source's length.
    TruncateFailed,
    /// The file exceeds [`MAX_COPY`], to read or write whole; or, to copy, what a file may hold.
    TooLarge,
    /// A [`rename_path`] across filesystems; the caller falls back to [`copy`] + unlink.
    CrossDevice,
    /// A file held open was moved or replaced: a resize of its path left it as it was.
    Moved,
    /// A syscall failed; the payload is its negative return.
    Io(i32),
}

/// **The largest file [`read`] and [`write`] take**, which hold it whole in memory. A [`copy`] is
/// not held to it: the kernel copies a window at a time, each let go once copied.
pub const MAX_COPY: u64 = 8 * 1024 * 1024;

/// The suffix of [`save`]'s temporary. Beside the file it replaces, as a rename is only
/// atomic within one filesystem.
pub const SAVE_SUFFIX: &str = ".save-tmp";

/// Which step of [`save`] failed; either way the file is as it was.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// The temporary could not be written.
    Write(FileError),
    /// The temporary could not be renamed over the file.
    Replace(FileError),
}

fn look() -> Rights {
    Rights::MAP_READ | Rights::INSPECT
}

/// `INSPECT` too: a handle the caller will not map is still stated.
fn rw() -> Rights {
    Rights::MAP_READ | Rights::MAP_WRITE | Rights::INSPECT
}

fn io(e: libos::Error) -> FileError {
    FileError::Io(e.code().as_i32())
}

fn resolve<'a, M: CanLookup + 'a>(ns: Ref<'a, Namespace, M>, path: &str) -> libos::Result<Handle<File, MapRead>> {
    block_on(ns.lookup(path, look()))
}

/// The size of the object `handle` names, or `None` if it does not stat as a file or memory
/// object; a directory's session endpoint stats with size 0.
fn stated<T, M>(handle: &Handle<T, M>) -> Option<u64> {
    let HandleInfo { object_type, size, .. } = handle.stat().ok()?;
    matches!(object_type, KOBJ_FILE_OBJECT | KOBJ_MEMORY_OBJECT).then_some(size)
}

/// Resolve `path` and return its size, or `None` if it does not resolve to a file (a directory
/// does not).
pub fn file_len<'a, M: CanLookup + 'a>(ns: impl Into<Ref<'a, Namespace, M>>, path: &str) -> Option<u64> {
    stated(&resolve(ns.into(), path).ok()?)
}

/// Copy the regular file at `src` to `dst`, returning the bytes copied.
///
/// [`FileError::Exists`] if `dst` exists and `overwrite` is false. A longer `dst` is shrunk first,
/// else its old tail would survive. `dst` is resolved twice at most: once to look, once to shrink
/// or to create.
pub fn copy<'a, M: CanLookup + 'a>(
    ns: impl Into<Ref<'a, Namespace, M>>,
    src: &str,
    dst: &str,
    overwrite: bool,
) -> Result<u64, FileError> {
    let ns = ns.into();
    let src = resolve(ns, src).map_err(|_| FileError::NotFound)?;
    copy_from(ns, &src, dst, overwrite)
}

/// [`copy`] from the file `src` names, stated and mapped through that one handle.
fn copy_from<M: CanLookup>(
    ns: Ref<'_, Namespace, M>,
    src: &Handle<File, MapRead>,
    dst: &str,
    overwrite: bool,
) -> Result<u64, FileError> {
    let size = stated(src).ok_or(FileError::NotFound)?;
    let existing = file_len(ns, dst);
    if existing.is_some() && !overwrite {
        return Err(FileError::Exists);
    }
    let out = open_sized(ns, dst, size, existing)?;
    // A zero-length object cannot be mapped, but the destination must still exist.
    if size == 0 {
        return Ok(0);
    }
    copy_windows(src, &out, size, libkern::MAX_USER_COPY_SIZE)?;
    Ok(size)
}

/// `path` as a read-write handle of exactly `size` bytes, given `existing`, its size now.
///
/// A longer file is shrunk and its size read back from the handle the shrink gave: a silent
/// failure would keep the tail. Anything else is a create, which grows a shorter file.
fn open_sized<M: CanLookup>(
    ns: Ref<'_, Namespace, M>,
    path: &str,
    size: u64,
    existing: Option<u64>,
) -> Result<Handle<File, MapReadWrite>, FileError> {
    if existing.is_some_and(|len| len > size) {
        return cut(ns, path, size, rw());
    }
    block_on(fs::create(ns, path, size, rw())).map_err(io)
}

/// **The file at `path`, shrunk to `size` if it is longer, its size read back**: a server serves a
/// truncate it could not finish as the file as it now is, so a cut that left the file longer is
/// [`FileError::TruncateFailed`], not a file whose old tail a write would keep. `rights` needs
/// `INSPECT`, by which the size is read.
pub fn cut<'a, M: CanLookup + 'a, F>(
    ns: impl Into<Ref<'a, Namespace, M>>,
    path: &str,
    size: u64,
    rights: Rights,
) -> Result<Handle<File, F>, FileError> {
    let shrunk: Handle<File, F> = block_on(fs::truncate(ns, path, size, rights)).map_err(io)?;
    if stated(&shrunk).is_some_and(|now| now <= size) { Ok(shrunk) } else { Err(FileError::TruncateFailed) }
}

/// **Copy `size` bytes a window at a time**, each window's pages let go once it is on the device,
/// so a copy holds two windows at most however large the file; then flush the destination.
pub(crate) fn copy_windows(
    src: &Handle<File, MapRead>,
    dst: &Handle<File, MapReadWrite>,
    size: u64,
    window: u64,
) -> Result<(), FileError> {
    let mut at = 0;
    while at < size {
        let n = (size - at).min(window);
        if block_on(dst.copy_from(src, at, at, n)).map_err(io)? as u64 != n {
            return Err(FileError::Io(KError::IoError.as_i32()));
        }
        at += n;
    }
    block_on(fs::flush(dst)).map_err(io)
}

/// **Grow or cut `file`, open at `path`, to `size`**, by a resolve of the path, its size read back.
/// **`file` is kept**, the object resized in place, unless it had no blocks or is left none, as a
/// FAT file is then another object, and `file` becomes the resolve's. One the resize left as it was
/// is a file moved or replaced while open, [`FileError::Moved`]: a later write must not follow its
/// old name to whatever is there now (`TODO(file-resize-by-handle)`).
pub fn resize<'a, M: CanLookup + 'a>(
    ns: impl Into<Ref<'a, Namespace, M>>,
    path: &str,
    file: &mut Handle<File, MapReadWrite>,
    size: u64,
) -> Result<(), FileError> {
    let ns = ns.into();
    let now = stated(file).ok_or(FileError::NotFound)?;
    let resized = match size {
        _ if size > now => block_on(fs::grow(ns, path, size, rw())).map_err(io)?,
        _ if size < now => cut(ns, path, size, rw())?,
        _ => return Ok(()),
    };
    match stated(file) {
        Some(is) if is == size => Ok(()),
        _ if now == 0 || size == 0 => {
            *file = resized;
            Ok(())
        }
        _ => Err(FileError::Moved),
    }
}

/// **Write `len` bytes of `buf` to `file`, open at `path`, from `at`**, [`resize`]d first if it
/// ends short of where the write does, and cut back to the length it had if the write then fails:
/// how many it wrote.
pub fn write_at<'a, M: CanLookup + 'a>(
    ns: impl Into<Ref<'a, Namespace, M>>,
    path: &str,
    file: &mut Handle<File, MapReadWrite>,
    buf: &Handle<Memory, MapReadWrite>,
    at: u64,
    len: u64,
) -> Result<usize, FileError> {
    let ns = ns.into();
    let (was, end) = (stated(file).ok_or(FileError::NotFound)?, at.checked_add(len).ok_or(FileError::TooLarge)?);
    if end > was {
        resize(ns, path, file, end)?;
    }
    block_on(file.write(buf, 0, at, len)).map_err(|e| {
        if end > was {
            let _ = resize(ns, path, file, was);
        }
        io(e)
    })
}

/// Read the whole file at `path`.
///
/// An empty file is `Ok(empty)`: there is nothing to map. Lives here rather than with its one
/// consumer because it is mechanism over this module's private primitives, not policy.
pub fn read<'a, M: CanLookup + 'a>(ns: impl Into<Ref<'a, Namespace, M>>, path: &str) -> Result<Vec<u8>, FileError> {
    let file = resolve(ns.into(), path).map_err(|_| FileError::NotFound)?;
    let size = match stated(&file) {
        Some(size) if size <= MAX_COPY => size as usize,
        Some(_) => return Err(FileError::TooLarge),
        None => return Err(FileError::NotFound),
    };
    let mut out = alloc::vec![0u8; size];
    if size > 0 {
        file.map(size).map_err(io)?.read_into(0, &mut out).map_err(io)?;
    }
    Ok(out)
}

/// `bytes` without the trailing NULs of a snapshot (sized in pages, so `/dev/log` is zero-padded).
/// For text only: a binary file may end in zeroes it means.
pub fn unpadded(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1)]
}

/// Write `bytes` to `path`, replacing whatever was there, shrinking first as [`copy`] does.
///
/// Not a safe save: a failure after the truncate leaves a file shorter than both versions.
/// [`save`] is one.
pub fn write<'a, M: CanLookup + 'a>(
    ns: impl Into<Ref<'a, Namespace, M>>,
    path: &str,
    bytes: &[u8],
) -> Result<(), FileError> {
    let ns = ns.into();
    let size = bytes.len() as u64;
    if size > MAX_COPY {
        return Err(FileError::TooLarge);
    }
    let out = open_sized(ns, path, size, file_len(ns, path))?;
    if size == 0 {
        return Ok(());
    }
    let mut mapped = out.map(bytes.len()).map_err(io)?;
    mapped.write_from(0, bytes).map_err(io)?;
    drop(mapped);
    block_on(fs::flush(&out)).map_err(io)
}

/// Replace the file at `path` with `bytes` the safe way: a temporary beside it, written whole,
/// then renamed over it. A failure at either step leaves `path` as it was and removes the
/// temporary, so no file is left holding neither version.
pub fn save<'a, M: CanLookup + 'a>(
    ns: impl Into<Ref<'a, Namespace, M>>,
    path: &str,
    bytes: &[u8],
) -> Result<(), SaveError> {
    let ns = ns.into();
    let temp = alloc::format!("{path}{SAVE_SUFFIX}");
    if let Err(e) = write(ns, &temp, bytes) {
        let _ = remove_entry(ns, &temp);
        return Err(SaveError::Write(e));
    }
    if let Err(e) = rename_path(ns, &temp, path, true) {
        let _ = remove_entry(ns, &temp);
        return Err(SaveError::Replace(e));
    }
    Ok(())
}

/// Create `path` as an empty file if absent; idempotent, so it cannot report which happened.
pub fn ensure_file<'a, M: CanLookup + 'a>(ns: impl Into<Ref<'a, Namespace, M>>, path: &str) -> Result<(), FileError> {
    let _: Handle<File, MapReadWrite> = block_on(fs::create(ns, path, 0, rw())).map_err(io)?;
    Ok(())
}

/// Rename `src` to `dst`, absolute namespace paths; `replace` unlinks an existing destination.
///
/// One syscall, atomic to readers. Only within one filesystem: elsewhere it returns
/// [`FileError::CrossDevice`], the cue to fall back to [`copy`] + unlink.
pub fn rename_path<'a, M: CanLookup + 'a>(
    ns: impl Into<Ref<'a, Namespace, M>>,
    src: &str,
    dst: &str,
    replace: bool,
) -> Result<(), FileError> {
    let flags = if replace { RENAME_REPLACE } else { 0 };
    block_on(fs::rename(ns, src, dst, flags)).map_err(rename_error)
}

/// Map a cross-filesystem destination to `CrossDevice`. An occupied one is not distinguished: the
/// server reports it as `InvalidArgument`, as it does a malformed request; use [`file_len`] first.
pub(crate) fn rename_error(e: libos::Error) -> FileError {
    match e.code() {
        KError::Unsupported => FileError::CrossDevice,
        KError::NotFound => FileError::NotFound,
        code => FileError::Io(code.as_i32()),
    }
}
