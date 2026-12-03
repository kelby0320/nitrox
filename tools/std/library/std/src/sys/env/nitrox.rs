//! The environment the setup message brought, as strings (`libstream::setup::environment_strings`),
//! changed here by `set_var` and `remove_var` and nowhere else.

pub use super::common::Env;
use crate::ffi::{OsStr, OsString};
use crate::io;
use crate::sync::MutexGuard;
use crate::sys::pal::start::ENV;

fn vars() -> MutexGuard<'static, Vec<(OsString, OsString)>> {
    ENV.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn env() -> Env {
    Env::new(vars().clone())
}

pub fn getenv(key: &OsStr) -> Option<OsString> {
    vars().iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

pub unsafe fn setenv(key: &OsStr, val: &OsStr) -> io::Result<()> {
    let mut vars = vars();
    match vars.iter_mut().find(|(k, _)| k == key) {
        Some((_, v)) => *v = val.to_owned(),
        None => vars.push((key.to_owned(), val.to_owned())),
    }
    Ok(())
}

pub unsafe fn unsetenv(key: &OsStr) -> io::Result<()> {
    vars().retain(|(k, _)| k != key);
    Ok(())
}
