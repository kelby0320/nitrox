//! `cargo xtask licences`, the licence texts the image ships, and the rule for MPL-2.0 crates.

use std::ffi::OsString;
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
    let shipped = shipped_versions()?;
    let mut names: Vec<&str> = shipped.iter().map(|(n, _)| n.as_str()).collect();
    names.dedup();
    for name in names {
        let mut sets = Vec::new();
        for (_, version) in shipped.iter().filter(|(n, _)| n == name) {
            sets.push((version.clone(), licence_files(&source_of(name, version)?)?));
        }
        let texts = shipped_texts(&sets)?;
        if texts.is_empty() {
            none.push(name.to_string());
        } else if !same_texts(&dir.join(name), &texts)? {
            replace_whole(&dir.join(name), &texts)?;
            written.push(name.to_string());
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

/// A licence text: the file it is read from, and the name it ships under.
type Text = (PathBuf, OsString);

/// **The licence texts of a crate shipped at each version in `sets`**, under their own names when
/// every version's are the same. Where they differ, each version's ship, each file named with its
/// version after it: a text left out could be a notice the licence asks be kept, as `rand_core`
/// 0.6.4's second copyright line, which 0.10.1's lacks.
fn shipped_texts(sets: &[(String, Vec<PathBuf>)]) -> R<Vec<Text>> {
    let read = |files: &[PathBuf]| -> R<Vec<(Option<OsString>, Vec<u8>)>> {
        files.iter().map(|f| Ok((f.file_name().map(|n| n.to_os_string()), fs::read(f)?))).collect()
    };
    let Some((_, first)) = sets.first() else { return Ok(Vec::new()) };
    let want = read(first)?;
    let mut alike = true;
    for (_, other) in &sets[1..] {
        alike &= read(other)? == want;
    }
    let mut texts = Vec::new();
    for (version, files) in if alike { &sets[..1] } else { sets } {
        for file in files {
            let name = file.file_name().ok_or("a licence with no name")?.to_os_string();
            let name = if alike { name } else { format!("{}-{version}", name.to_string_lossy()).into() };
            texts.push((file.clone(), name));
        }
    }
    texts.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(texts)
}

/// Where the crate `name` at `version` is: `third_party/<name>` if vendored at that version, else
/// Cargo's registry.
fn source_of(name: &str, version: &str) -> R<PathBuf> {
    let vendored = repo_root().join("third_party").join(name);
    let manifest = fs::read_to_string(vendored.join("Cargo.toml")).unwrap_or_default();
    if package_version(&manifest) == Some(version) {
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

/// The version a manifest's `[package]` gives.
fn package_version(manifest: &str) -> Option<&str> {
    let package = manifest.split("[package]").nth(1)?.split("\n[").next()?;
    package.lines().find_map(|l| l.trim().strip_prefix("version = \"")?.strip_suffix('"'))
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

/// Whether `dir` holds exactly `texts`, each under its name, byte for byte, beside a [`SOURCE`] note
/// of ours.
fn same_texts(dir: &Path, texts: &[Text]) -> R<bool> {
    let Ok(entries) = fs::read_dir(dir) else { return Ok(false) };
    let mut held = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if name != SOURCE {
            held.push(name);
        }
    }
    held.sort();
    let wanted: Vec<_> = texts.iter().map(|(_, name)| name.clone()).collect();
    if held != wanted {
        return Ok(false);
    }
    for (text, name) in texts {
        if fs::read(text)? != fs::read(dir.join(name))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Make `dir` hold `texts`, keeping its [`SOURCE`] note: built beside it, then renamed into place.
fn replace_whole(dir: &Path, texts: &[Text]) -> R<()> {
    let name = dir.file_name().and_then(|n| n.to_str()).ok_or("a licence directory with no name")?;
    let (fresh, old) = (dir.with_file_name(format!(".{name}.new")), dir.with_file_name(format!(".{name}.old")));
    // An interrupted run may have left the note in either copy beside the directory, or there alone.
    let note = [dir, old.as_path(), fresh.as_path()].iter().map(|d| d.join(SOURCE)).find(|n| n.is_file());
    let note = note.map(fs::read).transpose()?;
    for stale in [&fresh, &old] {
        if stale.exists() {
            fs::remove_dir_all(stale)?;
        }
    }
    fs::create_dir_all(&fresh)?;
    for (text, name) in texts {
        fs::copy(text, fresh.join(name))?;
    }
    if let Some(note) = note {
        fs::write(fresh.join(SOURCE), note)?;
    }
    if dir.exists() {
        fs::rename(dir, &old)?;
    }
    fs::rename(&fresh, dir)?;
    if old.exists() {
        fs::remove_dir_all(&old)?;
    }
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
        let texts = shipped_texts(&[("1.0.0".to_string(), licence_files(&from).unwrap())]).unwrap();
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

    /// **A crate shipped at two versions ships their texts once if they are the same, and each
    /// version's, named by it, where they differ**, so no notice of either is left out; and a
    /// vendored copy is taken only at its own version.
    #[test]
    fn two_versions_ship_one_set_or_each_by_name_and_a_vendored_copy_holds_its_own() {
        let (a, b, dir) = (scratch("v1"), scratch("v2"), scratch("to-v"));
        fs::write(a.join("LICENSE-MIT"), "MIT\n").unwrap();
        fs::write(b.join("LICENSE-MIT"), "MIT\n").unwrap();
        let sets = |a: &Path, b: &Path| {
            vec![("1.0.0".to_string(), licence_files(a).unwrap()), ("2.0.0".to_string(), licence_files(b).unwrap())]
        };
        let names = |texts: &[Text]| -> Vec<String> { texts.iter().map(|(_, n)| n.to_string_lossy().into()).collect() };
        assert_eq!(names(&shipped_texts(&sets(&a, &b)).unwrap()), ["LICENSE-MIT"]);
        fs::write(b.join("LICENSE-MIT"), "MIT, and a second holder\n").unwrap();
        fs::write(b.join("NOTICE"), "a notice\n").unwrap();
        let texts = shipped_texts(&sets(&a, &b)).unwrap();
        assert_eq!(names(&texts), ["LICENSE-MIT-1.0.0", "LICENSE-MIT-2.0.0", "NOTICE-2.0.0"]);
        replace_whole(&dir.join("c"), &texts).unwrap();
        assert!(same_texts(&dir.join("c"), &texts).unwrap());
        assert_eq!(fs::read_to_string(dir.join("c").join("LICENSE-MIT-1.0.0")).unwrap(), "MIT\n");
        assert_eq!(fs::read_to_string(dir.join("c").join("LICENSE-MIT-2.0.0")).unwrap(), "MIT, and a second holder\n");
        let _ = fs::remove_dir_all(&dir);
        let manifest = "[package]\nname = \"c\"\nversion = \"0.25.0\"\n\n[dependencies.d]\nversion = \"1.0.0\"\n";
        assert_eq!(package_version(manifest), Some("0.25.0"));
        let _ = fs::remove_dir_all(&a);
        let _ = fs::remove_dir_all(&b);
    }

    /// **A replacement interrupted between its renames loses no note**: the next run finds the note
    /// in the copy an earlier one left beside the directory, and leaves nothing beside it after.
    #[test]
    fn an_interrupted_replacement_keeps_its_note() {
        let (from, dir) = (scratch("from-i"), scratch("to-i"));
        fs::write(from.join("LICENSE"), "MPL\n").unwrap();
        let texts = shipped_texts(&[("1.0.0".to_string(), licence_files(&from).unwrap())]).unwrap();
        for left in [".c.new", ".c.old"] {
            write(&dir, left, "LICENSE", "MPL\n");
            write(&dir, left, SOURCE, "c 1.0.0 is MPL-2.0.\n");
            replace_whole(&dir.join("c"), &texts).unwrap();
            assert!(dir.join("c").join(SOURCE).is_file(), "the note kept from {left}");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing left beside it after {left}");
            fs::remove_dir_all(dir.join("c")).unwrap();
        }
        let _ = fs::remove_dir_all(&from);
        let _ = fs::remove_dir_all(&dir);
    }
}
