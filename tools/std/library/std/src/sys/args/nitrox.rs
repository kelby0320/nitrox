//! The arguments the setup message brought, `argv[0]` the program's name.

pub use super::common::Args;

pub fn args() -> Args {
    Args::new(crate::sys::pal::start::ARGS.get().cloned().unwrap_or_default())
}
