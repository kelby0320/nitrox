//! Files and directories by path in the program's namespace (`pal::names`). A file is the page
//! cache's, read and written through `sys_io_submit` by way of a thread's bounce buffer, and grown
//! and cut by resolves of the path it was opened by, which it keeps: a file renamed while it is
//! open grows at its old name (`TODO(file-resize-by-handle)`).

use libkern::Rights;
use libkern::handle::{KOBJ_FILE_OBJECT, KOBJ_IPC_CHANNEL, KOBJ_MEMORY_OBJECT};
use libos::{File as FileObject, Handle, MapRead, MapReadWrite, Mapping, Memory, Msg, block_on, fs as files};
use librsproto::file::{DIRENT_KIND_DIR, DIRENT_KIND_FILE, DIRENT_KIND_UNKNOWN, OwnedEntry};
use librsproto::namespace::RENAME_REPLACE;
use librsproto::session::{self, Dir as Session};

use crate::cell::RefCell;
use crate::ffi::OsString;
use crate::fmt;
use crate::hash::Hash;
use crate::io::{self, BorrowedCursor, IoSlice, IoSliceMut, SeekFrom};
use crate::path::{Path, PathBuf};
use crate::sync::{Arc, Mutex, MutexGuard};
pub use crate::sys::fs::common::{Dir, exists, remove_dir_all};
use crate::sys::os_str::Buf;
use crate::sys::pal::names::{absolute, dir_error, error, root};
use crate::sys::time::{SystemTime, UNIX_EPOCH};
use crate::sys::{FromInner, unsupported};
use crate::time::Duration;

/// The most one read or write moves: the bounce buffer's size.
const BOUNCE: usize = 64 * 1024;

fn ro() -> Rights {
    Rights::MAP_READ | Rights::INSPECT
}

fn rw() -> Rights {
    Rights::MAP_READ | Rights::MAP_WRITE | Rights::INSPECT
}

/// A memory object a file's reads land in and its writes leave from, mapped for the copy.
struct Bounce {
    memory: Handle<Memory, MapReadWrite>,
    view: Mapping<MapReadWrite>,
}

impl Bounce {
    fn new() -> io::Result<Bounce> {
        let memory = Handle::<Memory, MapReadWrite>::create(BOUNCE).map_err(error)?;
        let view = memory.map(BOUNCE).map_err(error)?;
        Ok(Bounce { memory, view })
    }
}

thread_local! {
    static BOUNCES: RefCell<Option<Bounce>> = const { RefCell::new(None) };
}

/// `f` with this thread's bounce buffer, made at its first use and kept for its life; a thread
/// whose thread-locals are gone gets one for the call.
fn bounced<R>(f: impl FnOnce(&mut Bounce) -> io::Result<R>) -> io::Result<R> {
    let mut f = Some(f);
    let kept = BOUNCES.try_with(|cell| {
        let mut slot = cell.borrow_mut();
        let bounce = match &mut *slot {
            Some(bounce) => bounce,
            empty => empty.insert(Bounce::new()?),
        };
        f.take().map_or_else(|| unreachable!(), |f| f(bounce))
    });
    match (kept, f) {
        (Ok(done), _) => done,
        (Err(_), Some(f)) => f(&mut Bounce::new()?),
        (Err(_), None) => unreachable!(),
    }
}

/// What an open file reads from.
enum Backing {
    /// A file, which `sys_io_submit` reads and writes.
    File(Handle<FileObject, MapReadWrite>),
    /// A memory object, as the kernel serves a synthetic file, copied when it was opened.
    Snapshot(Vec<u8>),
    /// A directory, which has metadata and nothing to read.
    Directory,
}

struct State {
    backing: Backing,
    pos: u64,
}

impl State {
    fn size(&self) -> io::Result<u64> {
        match &self.backing {
            Backing::File(file) => file.stat().map(|info| info.size).map_err(error),
            Backing::Snapshot(bytes) => Ok(bytes.len() as u64),
            Backing::Directory => Ok(0),
        }
    }

    fn read_at(&self, buf: &mut [u8], at: u64) -> io::Result<usize> {
        match &self.backing {
            Backing::File(_) if buf.is_empty() => Ok(0),
            Backing::File(file) => bounced(|b| {
                let n = buf.len().min(BOUNCE);
                let got = block_on(file.read(&b.memory, 0, at, n as u64)).map_err(error)?.min(n);
                b.view.read_into(0, &mut buf[..got]).map_err(error)?;
                Ok(got)
            }),
            Backing::Snapshot(bytes) => {
                let from = usize::try_from(at).unwrap_or(usize::MAX).min(bytes.len());
                let n = buf.len().min(bytes.len() - from);
                buf[..n].copy_from_slice(&bytes[from..from + n]);
                Ok(n)
            }
            Backing::Directory => Err(io::const_error!(io::ErrorKind::IsADirectory, "a directory is not read")),
        }
    }

    /// Write `buf` at `at`, the file grown first if it ends short of where the write does.
    fn write_at(&mut self, path: &str, buf: &[u8], at: u64) -> io::Result<usize> {
        let n = buf.len().min(BOUNCE);
        let end = at.checked_add(n as u64).ok_or(TOO_LARGE)?;
        if n > 0 && end > self.size()? {
            self.resize(path, end)?;
        }
        let Backing::File(file) = &self.backing else { return Err(NOT_WRITTEN) };
        if n == 0 {
            return Ok(0);
        }
        bounced(|b| {
            b.view.write_from(0, &buf[..n]).map_err(error)?;
            Ok(block_on(file.write(&b.memory, 0, at, n as u64)).map_err(error)?.min(n))
        })
    }

    /// Grow or cut the file to `size` by its path, then hold the handle the resolve gave: a file
    /// with no blocks may have been another object.
    fn resize(&mut self, path: &str, size: u64) -> io::Result<()> {
        let Backing::File(_) = &self.backing else { return Err(NOT_WRITTEN) };
        let now = self.size()?;
        let resized = match size {
            _ if size > now => block_on(files::grow(root()?, path, size, rw())),
            _ if size < now => block_on(files::truncate(root()?, path, size, rw())),
            _ => return Ok(()),
        };
        self.backing = Backing::File(resized.map_err(sized)?);
        Ok(())
    }
}

const NOT_WRITTEN: io::Error = io::const_error!(io::ErrorKind::PermissionDenied, "not opened to be written");
const TOO_LARGE: io::Error = io::const_error!(io::ErrorKind::FileTooLarge, "a file holds 4 GiB less a byte");

/// A size the wire's 32 bits cannot carry is a file too large, not an argument refused.
fn sized(e: libos::Error) -> io::Error {
    if e.code() == libkern::KError::TooLarge { TOO_LARGE } else { error(e) }
}

/// An open file: its clones share it, its position among them.
pub struct File(Arc<Open>);

struct Open {
    path: String,
    write: bool,
    append: bool,
    state: Mutex<State>,
}

impl File {
    pub fn open(path: &Path, opts: &OpenOptions) -> io::Result<File> {
        opts.check()?;
        let path = absolute(path)?;
        let ns = root()?;
        let write = opts.write || opts.append;
        let rights = if write { rw() } else { ro() };
        let opened: libos::Result<Handle<FileObject, MapReadWrite>> = if opts.create_new {
            block_on(files::create_new(ns, &path, 0, rights))
        } else if opts.create {
            match block_on(files::create(ns, &path, 0, rights)) {
                Ok(file) if opts.truncate && file.stat().is_ok_and(|info| info.size > 0) => {
                    block_on(files::truncate(ns, &path, 0, rights))
                }
                made => made,
            }
        } else if opts.truncate {
            block_on(files::truncate(ns, &path, 0, rights))
        } else {
            block_on(ns.lookup(&path, rights))
        };
        let handle = opened.map_err(error)?;
        let info = handle.stat().map_err(error)?;
        let backing = match info.object_type {
            KOBJ_FILE_OBJECT => Backing::File(handle),
            KOBJ_MEMORY_OBJECT if !write => Backing::Snapshot(snapshot(handle, info.size)?),
            KOBJ_IPC_CHANNEL if !write => Backing::Directory,
            KOBJ_IPC_CHANNEL => {
                return Err(io::const_error!(io::ErrorKind::IsADirectory, "a directory is not written"));
            }
            _ => return Err(io::const_error!(io::ErrorKind::Unsupported, "neither a file nor a directory")),
        };
        let state = Mutex::new(State { backing, pos: 0 });
        Ok(File(Arc::new(Open { path, write, append: opts.append, state })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn file_attr(&self) -> io::Result<FileAttr> {
        let state = self.state();
        let kind = if matches!(state.backing, Backing::Directory) { DIRENT_KIND_DIR } else { DIRENT_KIND_FILE };
        Ok(FileAttr { kind, size: state.size()?, mode: 0, mtime: 0, path: Some(self.0.path.as_str().into()) })
    }

    pub fn fsync(&self) -> io::Result<()> {
        match &self.state().backing {
            Backing::File(file) if self.0.write => block_on(files::flush(file)).map_err(error),
            _ => Ok(()),
        }
    }

    pub fn datasync(&self) -> io::Result<()> {
        self.fsync()
    }

    pub fn lock(&self) -> io::Result<()> {
        unsupported()
    }

    pub fn lock_shared(&self) -> io::Result<()> {
        unsupported()
    }

    pub fn try_lock(&self) -> Result<(), crate::fs::TryLockError> {
        Err(crate::fs::TryLockError::Error(io::Error::UNSUPPORTED_PLATFORM))
    }

    pub fn try_lock_shared(&self) -> Result<(), crate::fs::TryLockError> {
        Err(crate::fs::TryLockError::Error(io::Error::UNSUPPORTED_PLATFORM))
    }

    pub fn unlock(&self) -> io::Result<()> {
        unsupported()
    }

    pub fn truncate(&self, size: u64) -> io::Result<()> {
        if !self.0.write {
            return Err(NOT_WRITTEN);
        }
        self.state().resize(&self.0.path, size)
    }

    pub fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        let mut state = self.state();
        let n = state.read_at(buf, state.pos)?;
        state.pos += n as u64;
        Ok(n)
    }

    pub fn read_vectored(&self, bufs: &mut [IoSliceMut<'_>]) -> io::Result<usize> {
        io::default_read_vectored(|b| self.read(b), bufs)
    }

    pub fn is_read_vectored(&self) -> bool {
        false
    }

    pub fn read_buf(&self, cursor: BorrowedCursor<'_, u8>) -> io::Result<()> {
        io::default_read_buf(|buf| self.read(buf), cursor)
    }

    pub fn write(&self, buf: &[u8]) -> io::Result<usize> {
        if !self.0.write {
            return Err(NOT_WRITTEN);
        }
        let mut state = self.state();
        let at = if self.0.append { state.size()? } else { state.pos };
        let n = state.write_at(&self.0.path, buf, at)?;
        state.pos = at + n as u64;
        Ok(n)
    }

    pub fn write_vectored(&self, bufs: &[IoSlice<'_>]) -> io::Result<usize> {
        io::default_write_vectored(|b| self.write(b), bufs)
    }

    pub fn is_write_vectored(&self) -> bool {
        false
    }

    pub fn flush(&self) -> io::Result<()> {
        Ok(())
    }

    pub fn seek(&self, pos: SeekFrom) -> io::Result<u64> {
        let mut state = self.state();
        let to = match pos {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => state.size()?.checked_add_signed(by),
            SeekFrom::Current(by) => state.pos.checked_add_signed(by),
        };
        state.pos = to.ok_or(io::const_error!(io::ErrorKind::InvalidInput, "a seek outside the file's range"))?;
        Ok(state.pos)
    }

    pub fn size(&self) -> Option<io::Result<u64>> {
        Some(self.state().size())
    }

    pub fn tell(&self) -> io::Result<u64> {
        Ok(self.state().pos)
    }

    pub fn duplicate(&self) -> io::Result<File> {
        Ok(File(self.0.clone()))
    }

    pub fn set_permissions(&self, _perm: FilePermissions) -> io::Result<()> {
        unsupported()
    }

    pub fn set_times(&self, _times: FileTimes) -> io::Result<()> {
        unsupported()
    }
}

impl fmt::Debug for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("File").field("path", &self.0.path).finish()
    }
}

/// The bytes of the memory object `handle` names, `size` of them.
fn snapshot(handle: Handle<FileObject, MapReadWrite>, size: u64) -> io::Result<Vec<u8>> {
    let extra = handle.extra_rights();
    // SAFETY: the handle this open's lookup made, which nothing else holds, stated a memory object.
    let memory = unsafe { Handle::<Memory, MapRead>::from_raw(handle.into_raw(), extra) };
    let mut bytes = vec![0; usize::try_from(size).map_err(|_| TOO_LARGE)?];
    if !bytes.is_empty() {
        memory.map(bytes.len()).and_then(|view| view.read_into(0, &mut bytes)).map_err(error)?;
    }
    Ok(bytes)
}

#[derive(Clone, Debug)]
pub struct OpenOptions {
    read: bool,
    write: bool,
    append: bool,
    truncate: bool,
    create: bool,
    create_new: bool,
}

impl OpenOptions {
    pub fn new() -> OpenOptions {
        OpenOptions { read: false, write: false, append: false, truncate: false, create: false, create_new: false }
    }

    pub fn read(&mut self, read: bool) {
        self.read = read;
    }

    pub fn write(&mut self, write: bool) {
        self.write = write;
    }

    pub fn append(&mut self, append: bool) {
        self.append = append;
    }

    pub fn truncate(&mut self, truncate: bool) {
        self.truncate = truncate;
    }

    pub fn create(&mut self, create: bool) {
        self.create = create;
    }

    pub fn create_new(&mut self, create_new: bool) {
        self.create_new = create_new;
    }

    /// Unix's rules: some access, a create or a cut only with a write, and no cut on an append
    /// that may find the file.
    fn check(&self) -> io::Result<()> {
        let makes = self.create || self.create_new || self.truncate;
        if !(self.read || self.write || self.append) && !makes {
            return Err(io::const_error!(io::ErrorKind::InvalidInput, "no read, write or append access"));
        }
        let writes = self.write || self.append;
        if (!writes && makes) || (self.append && self.truncate && !self.create_new) {
            return Err(io::const_error!(io::ErrorKind::InvalidInput, "a create or a cut needs write access"));
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct FileAttr {
    kind: u8,
    size: u64,
    mode: u16,
    mtime: i64,
    /// Where its modification time is listed, if nothing gave it.
    path: Option<Arc<str>>,
}

impl FileAttr {
    fn of_entry(entry: &OwnedEntry) -> FileAttr {
        FileAttr { kind: entry.kind, size: entry.size, mode: entry.mode, mtime: entry.mtime, path: None }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn perm(&self) -> FilePermissions {
        FilePermissions { readonly: self.mode != 0 && self.mode & 0o222 == 0 }
    }

    pub fn file_type(&self) -> FileType {
        FileType { kind: self.kind }
    }

    /// From its listing, read at the call for a file stated by path or handle.
    pub fn modified(&self) -> io::Result<SystemTime> {
        let mtime = match &self.path {
            Some(path) if self.mtime == 0 => listed(path)?.mtime,
            _ => self.mtime,
        };
        let secs = u64::try_from(mtime).ok().filter(|&s| s > 0);
        let unknown = io::const_error!(io::ErrorKind::Unsupported, "its filesystem keeps no time for it");
        secs.and_then(|s| UNIX_EPOCH.checked_add_duration(&Duration::from_secs(s))).ok_or(unknown)
    }

    pub fn accessed(&self) -> io::Result<SystemTime> {
        unsupported()
    }

    pub fn created(&self) -> io::Result<SystemTime> {
        unsupported()
    }
}

/// The entry naming `path` in its parent's listing.
fn listed(path: &str) -> io::Result<OwnedEntry> {
    let (parent, name) = (libfs::parent(path.as_bytes()), libfs::basename(path.as_bytes()));
    let parent = crate::str::from_utf8(parent).unwrap_or("/");
    let mut msg = Msg::new();
    let mut dir = Session::resolve(root()?, parent, &mut msg).map_err(dir_error)?;
    let mut found = None;
    dir.read_dir(|e| {
        let this = e.name == name;
        if this {
            found = Some(OwnedEntry::from_entry(e));
        }
        !this
    })
    .map_err(dir_error)?;
    found.ok_or(io::const_error!(io::ErrorKind::NotFound, "not in its directory's listing"))
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FilePermissions {
    readonly: bool,
}

impl FilePermissions {
    pub fn readonly(&self) -> bool {
        self.readonly
    }

    pub fn set_readonly(&mut self, readonly: bool) {
        self.readonly = readonly;
    }
}

#[derive(Copy, Clone, Debug, Default)]
pub struct FileTimes {}

impl FileTimes {
    pub fn set_accessed(&mut self, _t: SystemTime) {}
    pub fn set_modified(&mut self, _t: SystemTime) {}
}

/// A `DIRENT_KIND_*`.
#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub struct FileType {
    kind: u8,
}

impl FileType {
    pub fn is_dir(&self) -> bool {
        self.kind == DIRENT_KIND_DIR
    }

    pub fn is_file(&self) -> bool {
        self.kind == DIRENT_KIND_FILE
    }

    pub fn is_symlink(&self) -> bool {
        false
    }
}

/// A directory's entries, listed whole when it was opened: its filesystem's, and the bindings
/// under it (`libfs::list_directory`).
pub struct ReadDir {
    dir: Arc<PathBuf>,
    entries: crate::vec::IntoIter<OwnedEntry>,
}

impl fmt::Debug for ReadDir {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadDir").field("dir", &self.dir).finish()
    }
}

impl Iterator for ReadDir {
    type Item = io::Result<DirEntry>;

    fn next(&mut self) -> Option<io::Result<DirEntry>> {
        self.entries.next().map(|entry| Ok(DirEntry { dir: self.dir.clone(), entry }))
    }
}

pub struct DirEntry {
    dir: Arc<PathBuf>,
    entry: OwnedEntry,
}

impl DirEntry {
    pub fn path(&self) -> PathBuf {
        self.dir.join(self.file_name())
    }

    pub fn file_name(&self) -> OsString {
        OsString::from_inner(Buf { inner: self.entry.name().to_vec() })
    }

    pub fn metadata(&self) -> io::Result<FileAttr> {
        Ok(FileAttr::of_entry(&self.entry))
    }

    pub fn file_type(&self) -> io::Result<FileType> {
        Ok(FileType { kind: self.entry.kind })
    }
}

#[derive(Debug)]
pub struct DirBuilder {}

impl DirBuilder {
    pub fn new() -> DirBuilder {
        DirBuilder {}
    }

    pub fn mkdir(&self, path: &Path) -> io::Result<()> {
        in_parent(path, |dir, name| dir.mkdir(name))
    }
}

/// `op` on `path`'s name, in a session on its parent.
fn in_parent(path: &Path, op: impl FnOnce(&mut Session<'_>, &[u8]) -> session::Result<()>) -> io::Result<()> {
    let path = absolute(path)?;
    if path == "/" {
        return Err(io::const_error!(io::ErrorKind::InvalidInput, "the root is no directory's entry"));
    }
    let (parent, name) = (libfs::parent(path.as_bytes()), libfs::basename(path.as_bytes()));
    let parent = crate::str::from_utf8(parent).unwrap_or("/");
    let mut msg = Msg::new();
    let mut dir = Session::resolve(root()?, parent, &mut msg).map_err(dir_error)?;
    op(&mut dir, name).map_err(dir_error)
}

pub fn readdir(path: &Path) -> io::Result<ReadDir> {
    let entries = libfs::list_directory(root()?, &absolute(path)?).map_err(dir_error)?;
    Ok(ReadDir { dir: Arc::new(path.to_path_buf()), entries: entries.into_iter() })
}

pub fn unlink(path: &Path) -> io::Result<()> {
    in_parent(path, |dir, name| dir.unlink(name))
}

pub fn rmdir(path: &Path) -> io::Result<()> {
    in_parent(path, |dir, name| dir.rmdir(name))
}

/// Within one filesystem, as a rename is one change to it; another is `CrossesDevices`.
pub fn rename(old: &Path, new: &Path) -> io::Result<()> {
    let (old, new) = (absolute(old)?, absolute(new)?);
    block_on(files::rename(root()?, &old, &new, RENAME_REPLACE)).map_err(|e| match e.code() {
        libkern::KError::Unsupported => io::const_error!(io::ErrorKind::CrossesDevices, "a rename across filesystems"),
        _ => error(e),
    })
}

pub fn set_perm(_p: &Path, _perm: FilePermissions) -> io::Result<()> {
    unsupported()
}

pub fn set_times(_p: &Path, _times: FileTimes) -> io::Result<()> {
    unsupported()
}

pub fn set_times_nofollow(_p: &Path, _times: FileTimes) -> io::Result<()> {
    unsupported()
}

pub fn readlink(_p: &Path) -> io::Result<PathBuf> {
    unsupported()
}

pub fn symlink(_original: &Path, _link: &Path) -> io::Result<()> {
    unsupported()
}

pub fn link(_src: &Path, _dst: &Path) -> io::Result<()> {
    unsupported()
}

/// What `path` resolves to: a file, a memory object or a directory's session, or a directory of
/// the namespace alone, with bindings under it and no filesystem.
pub fn stat(path: &Path) -> io::Result<FileAttr> {
    let path = absolute(path)?;
    let ns = root()?;
    let looked: libos::Result<Handle<FileObject, MapRead>> = block_on(ns.lookup(&path, ro()));
    let (kind, size) = match looked {
        Ok(handle) => {
            let info = handle.stat().map_err(error)?;
            match info.object_type {
                KOBJ_FILE_OBJECT | KOBJ_MEMORY_OBJECT => (DIRENT_KIND_FILE, info.size),
                KOBJ_IPC_CHANNEL => (DIRENT_KIND_DIR, 0),
                _ => (DIRENT_KIND_UNKNOWN, 0),
            }
        }
        Err(_) if !libfs::bindings_under(ns, &path).is_empty() => (DIRENT_KIND_DIR, 0),
        Err(e) => return Err(error(e)),
    };
    Ok(FileAttr { kind, size, mode: 0, mtime: 0, path: Some(path.into()) })
}

pub fn lstat(path: &Path) -> io::Result<FileAttr> {
    stat(path)
}

pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    let path = absolute(path)?;
    stat(Path::new(&path))?;
    Ok(PathBuf::from(path))
}

/// Copied by the kernel a window at a time (`libfs::copy`), the destination cut or grown to fit.
pub fn copy(from: &Path, to: &Path) -> io::Result<u64> {
    let (from, to) = (absolute(from)?, absolute(to)?);
    libfs::copy(root()?, &from, &to, true).map_err(|e| match e {
        libfs::FileError::NotFound => io::const_error!(io::ErrorKind::NotFound, "no file to copy"),
        libfs::FileError::TooLarge => TOO_LARGE,
        libfs::FileError::Io(code) => io::Error::from_raw_os_error(code),
        _ => io::const_error!(io::ErrorKind::Other, "the copy's destination was not made its length"),
    })
}
