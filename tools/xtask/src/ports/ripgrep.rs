//! **ripgrep, from its published package**: crates.io's at [`VERSION`], `--locked` to the lockfile
//! it publishes, built by our toolchain for our target with one change of ours, [`PATCH`]: `ignore`'s
//! parallel walk makes no entry on a system neither Unix nor Windows, and so walks no directory. The
//! profile is the one its manifest names `release-lto`, as `release` keeps line tables: 28 MB, where
//! a spawn takes 4 MiB.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::build::userspace_cargo;
use crate::{R, build_cache, repo_root, run};

/// The version built.
pub(crate) const VERSION: &str = "16.0.0";

/// A copy of the lockfile the package publishes, which each build holds it to.
const LOCK: &str = "ports/ripgrep/Cargo.lock";

/// The change of ours, to the `ignore` its lockfile pins, which the build uses in place of the
/// registry's.
const PATCH: &str = "ports/ripgrep/ignore.diff";

/// **The crates `rg` links for our target**, ripgrep among them: the package's `cargo tree -e
/// normal` for `x86_64-unknown-nitrox`, which each build holds this to. Its lockfile names more,
/// for other systems. Each has its licences in `assets/licenses`.
pub(crate) const CRATES: [(&str, &str); 37] = [
    ("aho-corasick", "1.1.5"),
    ("anyhow", "1.0.104"),
    ("bstr", "1.14.0"),
    ("cfg-if", "1.0.5"),
    ("core_detect", "1.0.0"),
    ("crossbeam-deque", "0.8.8"),
    ("crossbeam-epoch", "0.9.21"),
    ("crossbeam-utils", "0.8.23"),
    ("encoding_rs", "0.8.44"),
    ("encoding_rs_io", "0.1.8"),
    ("globset", "0.4.22"),
    ("grep", "0.4.2"),
    ("grep-cli", "0.1.13"),
    ("grep-matcher", "0.1.10"),
    ("grep-printer", "0.3.2"),
    ("grep-regex", "0.1.15"),
    ("grep-searcher", "0.1.18"),
    ("ignore", "0.4.35"),
    ("itoa", "1.0.19"),
    ("lexopt", "0.3.2"),
    ("log", "0.4.35"),
    ("memchr", "2.8.3"),
    ("memmap2", "0.9.12"),
    ("multiversion_no_op", "1.0.0"),
    ("regex-automata", "0.4.19"),
    ("regex-syntax", "0.8.12"),
    ("ripgrep", "16.0.0"),
    ("same-file", "1.0.6"),
    ("scopeguard", "1.2.0"),
    ("serde", "1.0.229"),
    ("serde_core", "1.0.229"),
    ("serde_json", "1.0.154"),
    ("simdutf8", "0.1.5"),
    ("termcolor", "1.4.1"),
    ("textwrap", "0.16.4"),
    ("walkdir", "2.5.1"),
    ("zmij", "1.0.23"),
];

/// Where the package and its build are kept.
fn dir() -> PathBuf {
    build_cache().join("ripgrep")
}

/// The built `rg`.
pub(crate) fn program() -> PathBuf {
    dir().join("target/x86_64-unknown-nitrox/release-lto/rg")
}

/// `cargo` by our toolchain, with git finding no repository above `src`: ripgrep's build script
/// would take this one's commit for its own.
fn cargo(toolchain: &Path, src: &Path) -> Command {
    let mut cargo = userspace_cargo();
    cargo.arg(format!("+{}", toolchain.display())).env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
    cargo.env("GIT_CEILING_DIRECTORIES", src);
    cargo
}

/// Build `rg` with `toolchain` for `target`, its sources made once a version and patch, then hold
/// its lockfile to [`LOCK`] and what it links to [`CRATES`].
pub(crate) fn build(toolchain: &Path, target: &Path) -> R<()> {
    let src = dir().join("src");
    let made = crate::toolchain::stamp(&[(VERSION.into(), fs::read(repo_root().join(PATCH))?)]);
    if fs::read_to_string(src.join(".made")).ok() != Some(made.clone()) {
        make_sources(toolchain, target, &src)?;
        fs::write(src.join(".made"), &made)?;
    }
    let package = src.join("ripgrep");
    if fs::read_to_string(package.join("Cargo.lock"))? != unpinned(&fs::read_to_string(repo_root().join(LOCK))?)? {
        return Err(format!("{}'s lockfile is not {LOCK} with `ignore` ours", package.display()).into());
    }
    let patched = format!("patch.crates-io.ignore.path=\"{}\"", src.join("ignore").display());
    let mut build = cargo(toolchain, &src);
    build.args(["build", "--locked", "--profile", "release-lto", "--config", &patched]);
    build.args(["-Z", "build-std=std,panic_abort", "-Z", "json-target-spec", "--target"]).arg(target);
    run(build.arg("--target-dir").arg(dir().join("target")).current_dir(&package))?;
    let mut tree = cargo(toolchain, &src);
    tree.args(["-Z", "json-target-spec", "tree", "--locked", "--offline", "-e", "normal", "--prefix", "none"]);
    let out = tree.args(["--config", &patched, "--target"]).arg(target).current_dir(&package).output()?;
    if !out.status.success() {
        return Err(format!("cargo tree of ripgrep failed: {}", String::from_utf8_lossy(&out.stderr)).into());
    }
    match differs(&listed(&String::from_utf8_lossy(&out.stdout))) {
        Some(why) => Err(why.into()),
        None => Ok(()),
    }
}

/// Copy the package from cargo's registry into `src`, `ignore` beside it with [`PATCH`] applied,
/// and its lockfile [`unpinned`] to name that copy.
fn make_sources(toolchain: &Path, target: &Path, src: &Path) -> R<()> {
    // A dry run fetches the package and what it builds from for `target`, checked against the
    // registry's index, and builds nothing. `cargo fetch` would take every package the lockfile
    // pins, optional and for other systems.
    let mut fetch = cargo(toolchain, src);
    fetch.args(["install", "ripgrep", "--version", &format!("={VERSION}"), "--locked", "--dry-run"]);
    fetch.args(["-Z", "unstable-options", "-Z", "build-std=std,panic_abort", "-Z", "json-target-spec"]);
    run(fetch.arg("--root").arg(dir().join("dry")).arg("--target").arg(target).current_dir(repo_root()))?;
    let registry = registry_holding(&format!("ripgrep-{VERSION}"))?;
    let published = registry.join(format!("ripgrep-{VERSION}"));
    if fs::read(published.join("Cargo.lock"))? != fs::read(repo_root().join(LOCK))? {
        return Err(format!("{LOCK} is not the lockfile ripgrep {VERSION} publishes, {}", published.display()).into());
    }
    if src.exists() {
        fs::remove_dir_all(src)?;
    }
    copy_tree(&published, &src.join("ripgrep"))?;
    let ignore = CRATES.iter().find(|c| c.0 == "ignore").ok_or("no `ignore` in CRATES")?;
    copy_tree(&registry.join(format!("ignore-{}", ignore.1)), &src.join("ignore"))?;
    crate::toolchain::apply(&src.join("ignore"), &repo_root().join(PATCH), Command::new("git"))?;
    let lock = fs::read_to_string(src.join("ripgrep/Cargo.lock"))?;
    fs::write(src.join("ripgrep/Cargo.lock"), unpinned(&lock)?)?;
    Ok(())
}

/// `lock` with `ignore` taken from a path, as cargo writes it for a `[patch]` that names one: its
/// registry source and checksum gone.
fn unpinned(lock: &str) -> R<String> {
    let mut out = String::new();
    let (mut ignore, mut cut) = (false, 0);
    for line in lock.split_inclusive('\n') {
        if line.starts_with("[[package]]") {
            ignore = false;
        } else if line == "name = \"ignore\"\n" {
            ignore = true;
        }
        if ignore && (line.starts_with("source = ") || line.starts_with("checksum = ")) {
            cut += 1;
            continue;
        }
        out.push_str(line);
    }
    if cut != 2 {
        return Err(format!("the lockfile's `ignore` had {cut} of its source and checksum").into());
    }
    Ok(out)
}

/// The registry source directory, in cargo's home, that holds `package`.
fn registry_holding(package: &str) -> R<PathBuf> {
    let home = env::var_os("CARGO_HOME").map(PathBuf::from);
    let home = home.or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo"))).ok_or("no cargo home")?;
    for index in fs::read_dir(home.join("registry/src"))? {
        let index = index?.path();
        if index.join(package).join("Cargo.toml").is_file() {
            return Ok(index);
        }
    }
    Err(format!("no {package} in {}/registry/src", home.display()).into())
}

/// Copy the directory `from` to `to`, which must not exist.
fn copy_tree(from: &Path, to: &Path) -> R<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (path, into) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            copy_tree(&path, &into)?;
        } else {
            fs::copy(&path, &into)?;
        }
    }
    Ok(())
}

/// The crates a `cargo tree --prefix none` lists, each once, as its lines name them.
fn listed(tree: &str) -> Vec<(String, String)> {
    let mut crates: Vec<(String, String)> = (tree.lines())
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?.to_string(), words.next()?.strip_prefix('v')?.to_string()))
        })
        .collect();
    crates.sort();
    crates.dedup();
    crates
}

/// How `linked` differs from [`CRATES`], if it does.
fn differs(linked: &[(String, String)]) -> Option<String> {
    let named = |&(n, v): &(&str, &str)| (n.to_string(), v.to_string());
    let expected: Vec<(String, String)> = CRATES.iter().map(named).collect();
    let say = |c: &(String, String)| format!("{} {}", c.0, c.1);
    let extra: Vec<String> = linked.iter().filter(|c| !expected.contains(c)).map(say).collect();
    let missing: Vec<String> = expected.iter().filter(|c| !linked.contains(c)).map(say).collect();
    (!extra.is_empty() || !missing.is_empty())
        .then(|| format!("rg links {extra:?} past `ripgrep::CRATES`, and not {missing:?} of it"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_lists_each_crate_once_by_its_name_and_version() {
        let tree = "ripgrep v16.0.0 (/x/ripgrep-16.0.0)\nmemchr v2.8.3\nmemchr v2.8.3 (*)\n\
                    multiversion_no_op v1.0.0 (proc-macro)\n\n";
        let want = [("memchr", "2.8.3"), ("multiversion_no_op", "1.0.0"), ("ripgrep", "16.0.0")];
        assert_eq!(listed(tree), want.map(|(n, v)| (n.to_string(), v.to_string())));
    }

    #[test]
    fn a_lockfile_is_unpinned_at_ignore_alone() {
        let lock = "[[package]]\nname = \"globset\"\nversion = \"0.4.22\"\nsource = \"registry+x\"\nchecksum = \"ab\"\n\n\
                    [[package]]\nname = \"ignore\"\nversion = \"0.4.35\"\nsource = \"registry+x\"\nchecksum = \"cd\"\n\
                    dependencies = [\n \"globset\",\n]\n";
        let want = lock.replace("source = \"registry+x\"\nchecksum = \"cd\"\n", "");
        assert_eq!(unpinned(lock).unwrap(), want);
        assert!(unpinned(&want).is_err(), "a lockfile with `ignore` unpinned already");
        let published = fs::read_to_string(repo_root().join(LOCK)).unwrap();
        assert_eq!(unpinned(&published).unwrap().lines().count() + 2, published.lines().count());
    }

    #[test]
    fn a_crate_linked_past_the_list_or_missing_from_it_is_said() {
        let all: Vec<(String, String)> = CRATES.iter().map(|&(n, v)| (n.into(), v.into())).collect();
        assert_eq!(differs(&all), None);
        let mut other = all.clone();
        other[0].1 = "1.1.6".into();
        other.push(("libc".into(), "0.2.191".into()));
        let said = differs(&other).unwrap();
        assert!(said.contains("[\"aho-corasick 1.1.6\", \"libc 0.2.191\"]"), "{said}");
        assert!(said.contains("not [\"aho-corasick 1.1.5\"]"), "{said}");
    }
}
