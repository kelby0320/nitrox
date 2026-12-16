//! `cargo xtask licences`, the licence texts the image ships, and the rule for MPL-2.0 crates.

use std::fs;
use std::path::{Path, PathBuf};

use crate::rootfs::shipped_crates;
use crate::{R, repo_root};

/// **The MPL-2.0 crates the image may ship, by name** (decision log, 2026-12-16). Each is copyleft
/// file by file, so its directory in `assets/licenses` holds a [`SOURCE`] note naming its version
/// and where its source is.
pub(crate) const MPL_CRATES: [&str; 14] = [
    "app_units",
    "cssparser",
    "cssparser-macros",
    "dtoa-short",
    "selectors",
    "stylo",
    "stylo_atoms",
    "stylo_derive",
    "stylo_dom",
    "stylo_static_prefs",
    "stylo_traits",
    "to_shmem",
    "to_shmem_derive",
    "uluru",
];

/// The note beside an MPL-2.0 crate's licence: `<crate> <version> is MPL-2.0.`, then its source.
pub(crate) const SOURCE: &str = "SOURCE";

/// Copy each shipped crate's licence files into `assets/licenses/<crate>/` where they differ, and
/// list the crates that publish none. A directory is renamed into place whole, so an interrupted
/// run leaves none half-written.
pub(crate) fn cmd_licences() -> R<()> {
    let dir = repo_root().join("assets/licenses");
    let (mut written, mut none) = (Vec::new(), Vec::new());
    for (name, version) in shipped_versions()? {
        let from = source_of(&name, &version)?;
        let texts = licence_files(&from)?;
        if texts.is_empty() {
            none.push(format!("{name} {version}"));
        } else if !same_texts(&dir.join(&name), &texts)? {
            replace_whole(&dir.join(&name), &texts)?;
            written.push(format!("{name} {version}"));
        }
    }
    println!("xtask: licences written for {} crates: {written:?}", written.len());
    if !none.is_empty() {
        println!("xtask: {} crates publish no licence file, whose texts are a person's to add: {none:?}", none.len());
    }
    Ok(())
}

/// Each crate the image ships, with each version it takes.
fn shipped_versions() -> R<Vec<(String, String)>> {
    let lock = fs::read_to_string(repo_root().join("userspace/Cargo.lock"))?;
    let mut all = locked_versions(&lock);
    all.extend(crate::ports::CRATES.iter().map(|&(n, v)| (n.to_string(), v.to_string())));
    all.extend(crate::ports::ripgrep::CRATES.iter().map(|&(n, v)| (n.to_string(), v.to_string())));
    let shipped = shipped_crates()?;
    all.retain(|(name, _)| shipped.contains(name));
    all.sort();
    all.dedup();
    Ok(all)
}

/// Each package `lock` names, with its version.
pub(crate) fn locked_versions(lock: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut name = None;
    for line in lock.lines() {
        if line.starts_with('[') {
            name = None;
        } else if let Some(n) = line.strip_prefix("name = \"").and_then(|r| r.strip_suffix('"')) {
            name = Some(n.to_string());
        } else if let (Some(n), Some(v)) = (&name, line.strip_prefix("version = \"").and_then(|r| r.strip_suffix('"')))
        {
            found.push((n.clone(), v.to_string()));
        }
    }
    found
}

/// Where the crate `name` at `version` is: `third_party/<name>` if vendored, else Cargo's registry.
fn source_of(name: &str, version: &str) -> R<PathBuf> {
    let vendored = repo_root().join("third_party").join(name);
    if vendored.join("Cargo.toml").is_file() {
        return Ok(vendored);
    }
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from);
    let home =
        home.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo"))).ok_or("no cargo home")?;
    for index in fs::read_dir(home.join("registry/src"))? {
        let dir = index?.path().join(format!("{name}-{version}"));
        if dir.join("Cargo.toml").is_file() {
            return Ok(dir);
        }
    }
    Err(format!("{name} {version} is not in Cargo's registry: build what takes it first").into())
}

/// The licence files at the top of a crate's directory, by name, sorted.
pub(crate) fn licence_files(dir: &Path) -> R<Vec<PathBuf>> {
    const NAMES: [&str; 5] = ["licen", "unlicen", "copying", "copyright", "notice"];
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
        if path.is_file() && NAMES.iter().any(|n| name.starts_with(n)) {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// Whether `dir` holds exactly `texts`, byte for byte, beside a [`SOURCE`] note of ours.
fn same_texts(dir: &Path, texts: &[PathBuf]) -> R<bool> {
    let Ok(entries) = fs::read_dir(dir) else { return Ok(false) };
    let mut held = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if name != SOURCE {
            held.push(name);
        }
    }
    held.sort();
    let wanted: Vec<_> = texts.iter().filter_map(|t| t.file_name().map(|n| n.to_os_string())).collect();
    if held != wanted {
        return Ok(false);
    }
    for text in texts {
        let name = text.file_name().ok_or("a licence with no name")?;
        if fs::read(text)? != fs::read(dir.join(name))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Make `dir` hold `texts`, keeping its [`SOURCE`] note: built beside it, then renamed into place.
fn replace_whole(dir: &Path, texts: &[PathBuf]) -> R<()> {
    let name = dir.file_name().and_then(|n| n.to_str()).ok_or("a licence directory with no name")?;
    let fresh = dir.with_file_name(format!(".{name}.new"));
    if fresh.exists() {
        fs::remove_dir_all(&fresh)?;
    }
    fs::create_dir_all(&fresh)?;
    for text in texts {
        fs::copy(text, fresh.join(text.file_name().ok_or("a licence with no name")?))?;
    }
    if dir.join(SOURCE).is_file() {
        fs::copy(dir.join(SOURCE), fresh.join(SOURCE))?;
    }
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    fs::rename(&fresh, dir)?;
    Ok(())
}

/// Where `dir`'s licences break the MPL rule: an MPL text outside [`MPL_CRATES`], or a [`SOURCE`]
/// note missing or naming a version other than `versions` holds.
pub(crate) fn mpl_unnamed(dir: &Path, versions: &[(&str, &str)]) -> R<Vec<String>> {
    let mut why = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        if !path.is_dir() || name.starts_with('.') {
            continue;
        }
        let mut mpl = false;
        for text in licence_files(&path)? {
            mpl |= String::from_utf8_lossy(&fs::read(text)?).contains("Mozilla Public License");
        }
        let named = MPL_CRATES.contains(&name.as_str());
        if mpl && !named {
            why.push(format!("{name} ships an MPL text but is not one of the MPL crates named"));
        }
        if !named {
            continue;
        }
        let note = fs::read_to_string(path.join(SOURCE)).unwrap_or_default();
        let version = versions.iter().find(|(n, _)| *n == name).map(|(_, v)| *v);
        match version {
            Some(v) if note.lines().next() == Some(&format!("{name} {v} is MPL-2.0.")) => {}
            Some(v) => why.push(format!("{name}'s {SOURCE} does not begin `{name} {v} is MPL-2.0.`")),
            None => {}
        }
    }
    why.sort();
    Ok(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory for one test, named for it.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-licences-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, crate_name: &str, file: &str, text: &str) {
        fs::create_dir_all(dir.join(crate_name)).unwrap();
        fs::write(dir.join(crate_name).join(file), text).unwrap();
    }

    /// **The licences shipped hold the MPL rule**: the fourteen named, each with its note at the
    /// version the ports take, and no other crate's text the MPL.
    #[test]
    fn the_shipped_licences_name_each_mpl_crate_and_its_source() {
        let dir = repo_root().join("assets/licenses");
        assert_eq!(mpl_unnamed(&dir, &crate::ports::CRATES).unwrap(), Vec::<String>::new());
        for name in MPL_CRATES {
            assert!(dir.join(name).join(SOURCE).is_file(), "{name} has its note");
        }
    }

    /// **An MPL text outside the named crates fails, and so does a named crate's note that is missing
    /// or names another version**; a named crate's note at its version passes.
    #[test]
    fn an_unnamed_mpl_crate_or_a_stale_note_is_refused() {
        let dir = scratch("mpl");
        let mpl = "Mozilla Public License Version 2.0\n";
        write(&dir, "stylo", "LICENSE", mpl);
        write(&dir, "stylo", SOURCE, "stylo 0.25.0 is MPL-2.0.\nthird_party/stylo\n");
        write(&dir, "ureq", "LICENSE-MIT", "MIT\n");
        assert!(mpl_unnamed(&dir, &[("stylo", "0.25.0")]).unwrap().is_empty());
        let stale = mpl_unnamed(&dir, &[("stylo", "0.26.0")]).unwrap();
        assert!(stale.len() == 1 && stale[0].contains("stylo 0.26.0"), "{stale:?}");
        write(&dir, "somecrate", "LICENSE", mpl);
        assert_eq!(mpl_unnamed(&dir, &[("stylo", "0.25.0")]).unwrap().len(), 1, "an MPL text not named");
        fs::remove_file(dir.join("stylo").join(SOURCE)).unwrap();
        assert_eq!(mpl_unnamed(&dir, &[("stylo", "0.25.0")]).unwrap().len(), 2, "and a note gone");
        let _ = fs::remove_dir_all(&dir);
    }

    /// **A changed licence is written whole, keeping our note, and one unchanged is left**: the
    /// directory is renamed into place, leaving nothing beside it.
    #[test]
    fn a_changed_licence_is_rewritten_whole_and_keeps_its_note() {
        let (from, dir) = (scratch("from"), scratch("to"));
        fs::write(from.join("LICENSE-MIT"), "MIT, new\n").unwrap();
        fs::write(from.join("LICENSE-APACHE"), "Apache\n").unwrap();
        fs::write(from.join("README.md"), "not a licence\n").unwrap();
        let texts = licence_files(&from).unwrap();
        assert_eq!(texts.len(), 2, "README is no licence: {texts:?}");
        write(&dir, "c", "LICENSE-MIT", "MIT, old\n");
        write(&dir, "c", SOURCE, "c 1.0.0 is MPL-2.0.\n");
        assert!(!same_texts(&dir.join("c"), &texts).unwrap());
        replace_whole(&dir.join("c"), &texts).unwrap();
        assert!(same_texts(&dir.join("c"), &texts).unwrap());
        assert_eq!(fs::read_to_string(dir.join("c").join("LICENSE-MIT")).unwrap(), "MIT, new\n");
        assert!(dir.join("c").join(SOURCE).is_file(), "the note kept");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing left beside it");
        let _ = fs::remove_dir_all(&from);
        let _ = fs::remove_dir_all(&dir);
    }
}
