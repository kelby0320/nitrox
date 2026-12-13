//! `cargo xtask toolchain`: ours, the pinned nightly with `std`'s source patched from `tools/std/`,
//! assembled in `tools/build-cache/toolchain/` and linked with rustup as [`NAME`].
//!
//! **Everything but the source is hard-linked to the stock toolchain.** `rustc` finds its sysroot
//! from where its driver library was loaded, which a symbolic link resolves to the stock one; a
//! hard link has a path of its own, and costs nothing on the same filesystem. The source is copied,
//! as `tools/std/library/`'s files are written over it in place, which through a hard link would
//! rewrite the stock toolchain's file too.
//! **Not on macOS**: no hard link has a path of its own there, so every file is copied ([`install`]).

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

/// The userspace crates `std` stands on, copied whole into its library's `nitrox/`, where the
/// patched manifest finds them.
const CRATES: [&str; 7] = ["libkern", "libheap", "libos", "librsproto", "libfs", "libstream", "libnet"];
const CRATES_AT: &str = "nitrox";
/// A build's output in a crate, which is not the crate's own: neither copied nor stamped.
const BUILT: &str = "target";

/// What an assembly was made from, written into it last.
const STAMP: &str = ".nitrox-stamp";

/// The rules an assembly is made by, so a change to them assembles again.
const RULES: &str = include_str!("toolchain.rs");

/// Assemble ours unless the last assembly was made from the same inputs, check that its `rustc`
/// finds its own sysroot, and link it as [`NAME`] unless another checkout holds the name.
pub(crate) fn cmd_toolchain() -> R<()> {
    let root = repo_root();
    let channel = pinned_nightly(&fs::read_to_string(root.join("userspace/rust-toolchain.toml"))?)?;
    let stock = stock_dir(&channel)?;
    let (patch, userspace) = (root.join("tools/std"), root.join("userspace"));
    let out = build_cache().join("toolchain");
    let stamp = stamp(&inputs(&channel, &stock, &patch, &userspace)?);
    if current(&out, &stamp) {
        println!("xtask: toolchain `{NAME}` is {channel} with tools/std as it is: nothing to do");
    } else {
        assemble(&stock, &patch, &userspace, &out, &stamp, &install)?;
        println!("xtask: assembled `{NAME}` from {channel} and tools/std at {}", out.display());
    }
    check_sysroot(&out, Command::new(out.join("bin/rustc")))?;
    let listed = Command::new("rustup").args(["toolchain", "list", "-v"]).output()?;
    if !listed.status.success() {
        return Err(
            format!("`rustup toolchain list` failed: {}", String::from_utf8_lossy(&listed.stderr).trim()).into()
        );
    }
    match claim(linked(&String::from_utf8_lossy(&listed.stdout)).as_deref(), &out) {
        Claim::Ours => {}
        Claim::Take => run(Command::new("rustup").args(["toolchain", "link", NAME]).arg(&out))?,
        Claim::Other(at) => println!(
            "xtask: `{NAME}` stays linked to {}; `rustup toolchain link {NAME} {}` makes it this one",
            at.display(),
            out.display()
        ),
    }
    Ok(())
}

/// Put one stock file in. **Copied on macOS**, where a link makes [`check_sysroot`] answer at random.
fn install(from: &Path, to: &Path) -> io::Result<()> {
    if cfg!(target_os = "macos") { fs::copy(from, to).map(|_| ()) } else { fs::hard_link(from, to) }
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
    found.status.success().then(|| stock_of(&rustc)).flatten().ok_or_else(|| {
        format!("{channel} with rust-src is not installed: `rustup toolchain install {channel} --component rust-src`")
            .into()
    })
}

/// The toolchain `rustc` is the driver of, if it has `rust-src`.
fn stock_of(rustc: &Path) -> Option<PathBuf> {
    rustc.parent().and_then(Path::parent).filter(|dir| dir.join(LIBRARY).is_dir()).map(Path::to_path_buf)
}

/// What an assembly is made from, each by a name: the channel, the rules assembling it, the
/// components the stock toolchain has installed, and every file under `patch` and each of the
/// [`CRATES`] in `userspace`, by path.
fn inputs(channel: &str, stock: &Path, patch: &Path, userspace: &Path) -> R<Vec<(String, Vec<u8>)>> {
    let components = match fs::read(stock.join("lib/rustlib/components")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        read => read?,
    };
    let mut inputs =
        vec![("channel".into(), channel.into()), ("rules".into(), RULES.into()), ("components".into(), components)];
    for file in files_under(patch)? {
        inputs.push((format!("tools/std/{}", file.strip_prefix(patch)?.to_string_lossy()), fs::read(&file)?));
    }
    for file in CRATES.iter().map(|c| crate_files(&userspace.join(c))).collect::<io::Result<Vec<_>>>()?.concat() {
        inputs.push((format!("userspace/{}", file.strip_prefix(userspace)?.to_string_lossy()), fs::read(&file)?));
    }
    Ok(inputs)
}

/// A crate's own files: everything under `dir` but its [`BUILT`] output.
fn crate_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let built = dir.join(BUILT);
    Ok(files_under(dir)?.into_iter().filter(|file| !file.starts_with(&built)).collect())
}

/// A hex SHA-256 of `inputs`, each name and length before its bytes.
pub(crate) fn stamp(inputs: &[(String, Vec<u8>)]) -> String {
    let mut all = Vec::new();
    for (name, bytes) in inputs {
        all.extend_from_slice(format!("\0{name}\0{}\0", bytes.len()).as_bytes());
        all.extend_from_slice(bytes);
    }
    libcrypto::sha256::sha256(&all).iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether the assembly at `out` was made from the inputs `stamp` is of.
fn current(out: &Path, stamp: &str) -> bool {
    fs::read_to_string(out.join(STAMP)).is_ok_and(|s| s == stamp)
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

/// Assemble the toolchain at `out` from `stock`, `patch` and `userspace`'s [`CRATES`], linking files
/// with `link`. Built beside it and swapped in by renames, so `out` is always one whole assembly, or
/// for an instant none.
pub(crate) fn assemble(
    stock: &Path,
    patch: &Path,
    userspace: &Path,
    out: &Path,
    stamp: &str,
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> R<()> {
    let (new, old) = (out.with_extension("new"), out.with_extension("old"));
    for stale in [&new, &old] {
        if stale.exists() {
            fs::remove_dir_all(stale)?;
        }
    }
    let built = build(stock, patch, userspace, &new, stamp, link);
    if built.is_err() {
        let _ = fs::remove_dir_all(&new);
        return built;
    }
    if out.exists() {
        fs::rename(out, &old)?;
    }
    if let Err(e) = fs::rename(&new, out) {
        let _ = fs::rename(&old, out);
        return Err(e.into());
    }
    if old.exists() {
        let removed = fs::remove_dir_all(&old);
        removed.map_err(|e| format!("the last assembly, moved to {}, was not removed: {e}", old.display()))?;
    }
    Ok(())
}

/// Build an assembly at `new`: the stock toolchain's parts linked, its source copied, the diffs
/// applied, `tools/std/library/` laid over it, the [`CRATES`] copied in, and the stamp written last.
fn build(
    stock: &Path,
    patch: &Path,
    userspace: &Path,
    new: &Path,
    stamp: &str,
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> R<()> {
    let source = stock.join(SOURCE);
    for part in PARTS.iter().map(|p| stock.join(p)).filter(|p| p.exists()) {
        mirror(&part, &new.join(part.strip_prefix(stock)?), &source, link)?;
    }
    mirror(&source, &new.join(SOURCE), Path::new(""), &|from, to| fs::copy(from, to).map(|_| ()))?;
    let library = new.join(LIBRARY);
    for diff in files_under(&patch.join("patches"))? {
        apply(&library, &diff, Command::new("git"))?;
    }
    let whole = patch.join("library");
    for file in files_under(&whole)? {
        let to = library.join(file.strip_prefix(&whole)?);
        fs::create_dir_all(to.parent().ok_or("a file with no directory")?)?;
        fs::copy(&file, &to)?;
    }
    for name in CRATES {
        let from = userspace.join(name);
        if !from.join("Cargo.toml").is_file() {
            return Err(format!("{} has no Cargo.toml, and `std` depends on it", from.display()).into());
        }
        let built = from.join(BUILT);
        mirror(&from, &library.join(CRATES_AT).join(name), &built, &|from, to| fs::copy(from, to).map(|_| ()))?;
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

/// Apply `diff` to `library` with `git`, as if no repository held it, and require every file it
/// names to have changed. Inside a repository, as `tools/build-cache` is or `GIT_DIR` may say,
/// `git apply` takes a patch's paths from its root, applies nothing and succeeds.
pub(crate) fn apply(library: &Path, diff: &Path, mut git: Command) -> R<()> {
    let named = named_files(&fs::read_to_string(diff)?);
    if named.is_empty() {
        return Err(format!("{} names no file: each needs its `diff --git` header", diff.display()).into());
    }
    let before: Vec<_> = named.iter().map(|n| fs::read(library.join(n)).ok()).collect();
    let ceiling = library.parent().ok_or("a library with no parent")?;
    git.current_dir(library).env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
    let applied = git.env("GIT_CEILING_DIRECTORIES", ceiling).arg("apply").arg(diff).status()?;
    let changed = named.iter().zip(&before).all(|(n, was)| fs::read(library.join(n)).ok() != *was);
    if !applied.success() || !changed {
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

/// Require `rustc`, the assembly's, to report `out` as its sysroot. Run without the inherited
/// library path: rustup sets it to the lib of the toolchain `cargo` ran under, and the stock
/// nightly's holds a driver library of the same name, which would be loaded in place of ours.
/// **Every name a loader reads**, since macOS uses the two `DYLD_` ones instead.
fn check_sysroot(out: &Path, mut rustc: Command) -> R<()> {
    let ran = rustc
        .env_remove("LD_LIBRARY_PATH")
        .env_remove("DYLD_LIBRARY_PATH")
        .env_remove("DYLD_FALLBACK_LIBRARY_PATH")
        .args(["--print", "sysroot"])
        .output()?;
    if !ran.status.success() {
        let why = String::from_utf8_lossy(&ran.stderr);
        return Err(format!("`{NAME}`'s rustc failed ({}): {}", ran.status, why.trim()).into());
    }
    let sysroot = PathBuf::from(String::from_utf8_lossy(&ran.stdout).trim());
    if sysroot != out.canonicalize()? {
        return Err(format!("`{NAME}`'s rustc finds the sysroot {}, not its own", sysroot.display()).into());
    }
    Ok(())
}

/// Where `rustup toolchain list -v` says [`NAME`] is linked, if it is.
fn linked(listing: &str) -> Option<PathBuf> {
    listing.lines().find_map(|line| {
        let rest = line.strip_prefix(NAME)?.strip_prefix(' ')?.trim_start();
        let path = match rest.strip_prefix('(') {
            Some(flagged) => flagged.split_once(')')?.1.trim_start(),
            None => rest,
        };
        Some(PathBuf::from(path))
    })
}

/// What to do with [`NAME`]: it is this checkout's already; it is unlinked or its assembly is gone,
/// so take it; or it is another checkout's live one, left alone, as a worktree that took it would
/// leave it dangling when removed.
#[derive(Debug, PartialEq)]
enum Claim {
    Ours,
    Take,
    Other(PathBuf),
}

/// What to do with [`NAME`], linked to `linked`, for the assembly at `out`.
fn claim(linked: Option<&Path>, out: &Path) -> Claim {
    let out = out.canonicalize().ok();
    match linked {
        Some(at) if out.is_some() && at.canonicalize().ok() == out => Claim::Ours,
        Some(at) if at.join("bin/rustc").exists() => Claim::Other(at.to_path_buf()),
        _ => Claim::Take,
    }
}

#[cfg(test)]
mod tests;
