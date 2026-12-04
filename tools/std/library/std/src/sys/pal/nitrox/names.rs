//! Names: the namespace a program resolves paths in, a path made absolute against `PWD`, and the
//! errors of the calls that take one.

use libos::{Namespace, NsReadOnly, Ref};
use librsproto::path::{PathError, resolve};
use librsproto::session::DirError;

use crate::ffi::OsStr;
use crate::io;
use crate::path::Path;

/// The longest path the kernel resolves, its `NS_PATH_MAX`.
const PATH_MAX: usize = 1024;

/// The namespace the program resolves names in: `NotFound` if it was given none.
pub(crate) fn root() -> io::Result<Ref<'static, Namespace, NsReadOnly>> {
    let none = io::const_error!(io::ErrorKind::NotFound, "this program was given no namespace");
    super::start::ROOT.get().map(|ns| ns.as_ref()).ok_or(none)
}

/// `path` made absolute against `PWD`, `.` and `..` folded: a namespace's names are UTF-8.
pub(crate) fn absolute(path: &Path) -> io::Result<String> {
    let pwd = crate::sys::env::getenv(OsStr::new("PWD"));
    let mut out = vec![0u8; PATH_MAX];
    let cwd = pwd.as_ref().map(|p| p.as_encoded_bytes());
    let len = resolve(cwd, path.as_os_str().as_encoded_bytes(), &mut out).map_err(path_error)?.len();
    out.truncate(len);
    String::from_utf8(out).map_err(|_| io::const_error!(io::ErrorKind::InvalidFilename, "a path that is not UTF-8"))
}

fn path_error(e: PathError) -> io::Error {
    let kind = match e {
        PathError::Empty | PathError::NoWorkingDirectory => io::ErrorKind::NotFound,
        PathError::AboveRoot | PathError::TooLong => io::ErrorKind::InvalidFilename,
        PathError::BadWorkingDirectory => io::ErrorKind::InvalidInput,
    };
    io::Error::new(kind, e.message())
}

pub(crate) fn error(e: libos::Error) -> io::Error {
    io::Error::from_raw_os_error(e.code() as i32)
}

pub(crate) fn dir_error(e: DirError) -> io::Error {
    match e {
        DirError::Server(code) | DirError::Transport(code) => io::Error::from_raw_os_error(code),
        DirError::Protocol => io::const_error!(io::ErrorKind::InvalidData, "a directory's server answered nonsense"),
    }
}
