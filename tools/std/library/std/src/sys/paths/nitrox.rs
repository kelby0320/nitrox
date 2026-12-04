//! The working directory is `PWD`, the environment's, which a relative path resolves against and
//! the shell hands every stage: one source, so nothing can disagree with it. A list of paths is
//! joined by `:`, as the setup message's `PATH` reads in `std` (`environment_strings`).

use crate::ffi::{OsStr, OsString};
use crate::path::{self, PathBuf};
use crate::sys::os_str::Buf;
use crate::sys::{FromInner, env, unsupported};
use crate::{fmt, io};

const SEPARATOR: u8 = b':';

pub fn getcwd() -> io::Result<PathBuf> {
    let unset = io::const_error!(io::ErrorKind::NotFound, "no working directory: PWD is not set");
    env::getenv(OsStr::new("PWD")).map(PathBuf::from).ok_or(unset)
}

/// `PWD` set to `path` made absolute, once it is found to be a directory.
pub fn chdir(path: &path::Path) -> io::Result<()> {
    let to = crate::sys::pal::names::absolute(path)?;
    if !crate::sys::fs::metadata(path)?.file_type().is_dir() {
        return Err(io::const_error!(io::ErrorKind::NotADirectory, "not a directory"));
    }
    // SAFETY: the environment is `start::ENV`'s, behind its lock, so no read races the write.
    unsafe { env::setenv(OsStr::new("PWD"), OsStr::new(&to)) }
}

pub struct SplitPaths<'a> {
    rest: Option<&'a [u8]>,
}

pub fn split_paths(unparsed: &OsStr) -> SplitPaths<'_> {
    SplitPaths { rest: Some(unparsed.as_encoded_bytes()) }
}

impl Iterator for SplitPaths<'_> {
    type Item = PathBuf;

    fn next(&mut self) -> Option<PathBuf> {
        let rest = self.rest?;
        let (part, after) = match rest.iter().position(|&b| b == SEPARATOR) {
            Some(at) => (&rest[..at], Some(&rest[at + 1..])),
            None => (rest, None),
        };
        self.rest = after;
        Some(PathBuf::from(OsString::from_inner(Buf { inner: part.to_vec() })))
    }
}

#[derive(Debug)]
pub struct JoinPathsError;

pub fn join_paths<I, T>(paths: I) -> Result<OsString, JoinPathsError>
where
    I: Iterator<Item = T>,
    T: AsRef<OsStr>,
{
    let mut joined = Vec::new();
    for (i, path) in paths.enumerate() {
        let path = path.as_ref().as_encoded_bytes();
        if path.contains(&SEPARATOR) {
            return Err(JoinPathsError);
        }
        if i > 0 {
            joined.push(SEPARATOR);
        }
        joined.extend_from_slice(path);
    }
    Ok(OsString::from_inner(Buf { inner: joined }))
}

impl fmt::Display for JoinPathsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        "a path holds the separator `:`".fmt(f)
    }
}

impl crate::error::Error for JoinPathsError {}

/// A program is spawned from an image in memory, so nothing says where it was read from.
pub fn current_exe() -> io::Result<PathBuf> {
    unsupported()
}

pub fn temp_dir() -> PathBuf {
    env::getenv(OsStr::new("TMPDIR")).map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
}

pub fn home_dir() -> Option<PathBuf> {
    env::getenv(OsStr::new("HOME")).map(PathBuf::from)
}
