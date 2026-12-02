//! `cargo xtask toolchain`: ours, the pinned nightly with `std`'s source patched from `tools/std/`,
//! assembled in `tools/build-cache/toolchain/` and linked with rustup as [`NAME`].
//!
//! **Everything but the source is hard-linked to the stock toolchain.** `rustc` finds its sysroot
//! from where its driver library was loaded, which a symbolic link resolves to the stock one; a
//! hard link has a path of its own, and costs nothing on the same filesystem. The source is copied,
//! as a patch written through a hard link would change the stock toolchain's file too.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{R, build_cache, repo_root, run};

/// The name rustup knows ours by: `cargo +nitrox`.
pub(crate) const NAME: &str = "nitrox";

/// The stock toolchain's parts a build needs; `share`, its documentation, is left out.
const PARTS: [&str; 4] = ["bin", "lib", "libexec", "etc"];

/// `rust-src` under a toolchain, and the library the patch is against within it.
const SOURCE: &str = "lib/rustlib/src";
const LIBRARY: &str = "lib/rustlib/src/rust/library";

/// What an assembly was made from, written into it last.
const STAMP: &str = ".nitrox-stamp";

pub(crate) fn cmd_toolchain() -> R<()> {
    let root = repo_root();
    let channel = pinned_nightly(&fs::read_to_string(root.join("userspace/rust-toolchain.toml"))?)?;
    let stock = stock_dir(&channel)?;
    let patch = root.join("tools/std");
    let out = build_cache().join("toolchain");
    let stamp = stamp(&channel, &patch)?;
    if fs::read_to_string(out.join(STAMP)).is_ok_and(|s| s == stamp) {
        println!("xtask: toolchain `{NAME}` is {channel} with tools/std as it is: nothing to do");
    } else {
        assemble(&stock, &patch, &out, &stamp, &|from, to| fs::hard_link(from, to))?;
        println!("xtask: assembled `{NAME}` from {channel} and tools/std at {}", out.display());
    }
    run(Command::new("rustup").args(["toolchain", "link", NAME]).arg(&out))?;
    let sysroot = Command::new(out.join("bin/rustc")).args(["--print", "sysroot"]).output()?;
    let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot.stdout).trim());
    if sysroot != out.canonicalize()? {
        return Err(format!("`{NAME}`'s rustc finds the sysroot {}, not its own", sysroot.display()).into());
    }
    Ok(())
}

/// The channel `userspace/rust-toolchain.toml` pins, from its text.
fn pinned_nightly(toml: &str) -> R<String> {
    let line = toml.lines().map(str::trim).find(|l| l.starts_with("channel"));
    let channel = line.and_then(|l| l.split('"').nth(1)).filter(|c| !c.is_empty());
    channel.map(String::from).ok_or_else(|| "userspace/rust-toolchain.toml names no channel".into())
}

/// Where rustup keeps `channel`, which must be installed with `rust-src`.
fn stock_dir(channel: &str) -> R<PathBuf> {
    let found = Command::new("rustup").args(["which", "--toolchain", channel, "rustc"]).output()?;
    let rustc = PathBuf::from(String::from_utf8_lossy(&found.stdout).trim());
    let dir = rustc.parent().and_then(Path::parent).filter(|_| found.status.success());
    match dir {
        Some(dir) if dir.join(LIBRARY).is_dir() => Ok(dir.to_path_buf()),
        _ => Err(format!(
            "{channel} with rust-src is not installed: `rustup toolchain install {channel} --component rust-src`"
        )
        .into()),
    }
}

/// A hex SHA-256 of `channel` and every file under `patch`, by path, so a change to either
/// assembles again.
pub(crate) fn stamp(channel: &str, patch: &Path) -> R<String> {
    let mut input = channel.as_bytes().to_vec();
    for file in files_under(patch)? {
        let rel = file.strip_prefix(patch)?.to_string_lossy().into_owned();
        let bytes = fs::read(&file)?;
        input.extend_from_slice(format!("\0{rel}\0{}\0", bytes.len()).as_bytes());
        input.extend_from_slice(&bytes);
    }
    Ok(libcrypto::sha256::sha256(&input).iter().map(|b| format!("{b:02x}")).collect())
}

/// Every file under `dir`, sorted; none if it does not exist.
fn files_under(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if dir.is_dir() {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() { files.extend(files_under(&path)?) } else { files.push(path) }
        }
    }
    files.sort();
    Ok(files)
}

/// Assemble the toolchain at `out` from `stock` and `patch`, linking files with `link`. Built beside
/// it and renamed into place, so one that fails leaves the last assembly as it was.
pub(crate) fn assemble(
    stock: &Path,
    patch: &Path,
    out: &Path,
    stamp: &str,
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> R<()> {
    let new = out.with_extension("new");
    if new.exists() {
        fs::remove_dir_all(&new)?;
    }
    let built = build(stock, patch, &new, stamp, link);
    if built.is_err() {
        let _ = fs::remove_dir_all(&new);
        return built;
    }
    if out.exists() {
        fs::remove_dir_all(out)?;
    }
    fs::rename(&new, out)?;
    Ok(())
}

fn build(stock: &Path, patch: &Path, new: &Path, stamp: &str, link: &dyn Fn(&Path, &Path) -> io::Result<()>) -> R<()> {
    let source = stock.join(SOURCE);
    for part in PARTS.iter().map(|p| stock.join(p)).filter(|p| p.exists()) {
        mirror(&part, &new.join(part.strip_prefix(stock)?), &source, link)?;
    }
    mirror(&source, &new.join(SOURCE), Path::new(""), &|from, to| fs::copy(from, to).map(|_| ()))?;
    let library = new.join(LIBRARY);
    for diff in files_under(&patch.join("patches"))? {
        apply(&library, &diff)?;
    }
    let whole = patch.join("library");
    for file in files_under(&whole)? {
        let to = library.join(file.strip_prefix(&whole)?);
        fs::create_dir_all(to.parent().ok_or("a file with no directory")?)?;
        fs::copy(&file, &to)?;
    }
    fs::write(new.join(STAMP), stamp)?;
    Ok(())
}

/// Recreate `from` at `to`, each file through `link`, a copy where that is refused (another
/// filesystem), each symbolic link as itself; nothing under `skip`.
fn mirror(from: &Path, to: &Path, skip: &Path, link: &dyn Fn(&Path, &Path) -> io::Result<()>) -> R<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let path = entry?.path();
        let dest = to.join(path.file_name().ok_or("an entry with no name")?);
        let kind = fs::symlink_metadata(&path)?.file_type();
        if path == skip {
            continue;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&path)?, &dest)?;
        } else if kind.is_dir() {
            mirror(&path, &dest, skip, link)?;
        } else if link(&path, &dest).is_err() {
            fs::copy(&path, &dest)?;
        }
    }
    Ok(())
}

/// Apply `diff` to `library`, as if no repository held it, and require every file it names to have
/// changed. `tools/build-cache` is inside this repository, where `git apply` takes a patch's paths
/// from its root, applies nothing and succeeds: git's word is no proof, the files are.
fn apply(library: &Path, diff: &Path) -> R<()> {
    let named = named_files(&fs::read_to_string(diff)?);
    let before: Vec<_> = named.iter().map(|n| fs::read(library.join(n)).ok()).collect();
    let ceiling = library.parent().ok_or("a library with no parent")?;
    let mut git = Command::new("git");
    let applied = git.current_dir(library).env("GIT_CEILING_DIRECTORIES", ceiling).arg("apply").arg(diff).status()?;
    let changed = named.iter().zip(&before).all(|(n, was)| fs::read(library.join(n)).ok() != *was);
    if named.is_empty() || !applied.success() || !changed {
        return Err(format!("{} did not apply to {}", diff.display(), library.display()).into());
    }
    Ok(())
}

/// The files a `git diff` names, from each file's header: its `+++ b/` path, or its `--- a/` one
/// where it is deleted. A hunk's line is never a header, though it may begin `---`.
fn named_files(diff: &str) -> Vec<String> {
    let (mut named, mut header, mut old) = (Vec::new(), false, None);
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            header = true;
        } else if line.starts_with("@@") {
            header = false;
        } else if let Some(path) = line.strip_prefix("--- ") {
            old = path.strip_prefix("a/").map(String::from);
        } else if let Some(path) = line.strip_prefix("+++ ").filter(|_| header) {
            named.extend(path.strip_prefix("b/").map(String::from).or(old.take()));
        }
    }
    named.sort();
    named.dedup();
    named
}

#[cfg(test)]
mod tests;
