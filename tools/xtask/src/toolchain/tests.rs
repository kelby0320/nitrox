use super::*;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::atomic::{AtomicU32, Ordering};

const PATCH: &str = "diff --git a/std/build.rs b/std/build.rs\n--- a/std/build.rs\n+++ b/std/build.rs\n\
                     @@ -1,2 +1,3 @@\n a\n+nitrox\n b\n";

/// A stock toolchain and a patch, **inside this repository**, where `git apply` would apply nothing.
struct Fixture {
    dir: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = repo_root().join(format!("tools/target/xtask-toolchain-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let f = Fixture { dir };
        f.write("stock/bin/rustc", "rustc");
        f.write("stock/lib/libdriver.so", "driver");
        std::os::unix::fs::symlink("libdriver.so", f.dir.join("stock/lib/libdriver.so.1")).unwrap();
        f.write("stock/lib/rustlib/src/rust/library/std/build.rs", "a\nb\n");
        f.write("stock/lib/rustlib/src/rust/library/std/src/replaced.rs", "old");
        f.write("stock/lib/rustlib/src/rust/library/core/src/lib.rs", "core\n");
        f.write("stock/share/doc/big.html", "docs");
        f.write("patch/patches/0001-x.diff", PATCH);
        f.write("patch/library/std/src/sys/pal/nitrox/mod.rs", "new");
        f.write("patch/library/std/src/replaced.rs", "replaced");
        for name in CRATES {
            f.write(&format!("userspace/{name}/Cargo.toml"), name);
            f.write(&format!("userspace/{name}/src/lib.rs"), name);
        }
        f.write("userspace/libother/Cargo.toml", "not std's");
        f.write("userspace/libos/target/debug/built", "a build's output");
        f
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    fn assemble(&self, stamp: &str, link: &dyn Fn(&Path, &Path) -> io::Result<()>) -> R<()> {
        assemble(&self.at("stock"), &self.at("patch"), &self.at("userspace"), &self.at("out"), stamp, link)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(path).unwrap()
}

fn inode(path: PathBuf) -> u64 {
    fs::metadata(path).unwrap().ino()
}

fn hard(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)
}

#[test]
fn an_assembly_links_the_toolchain_and_copies_its_source_patched() {
    let f = Fixture::new();
    let in_repo = Command::new("git").arg("-C").arg(&f.dir).args(["rev-parse", "--is-inside-work-tree"]).output();
    assert!(in_repo.unwrap().status.success(), "the fixture is inside a repository, as tools/build-cache is");
    f.assemble("s1", &hard).unwrap();
    assert_eq!(inode(f.at("out/bin/rustc")), inode(f.at("stock/bin/rustc")), "linked, not copied");
    assert_eq!(fs::read_link(f.at("out/lib/libdriver.so.1")).unwrap(), Path::new("libdriver.so"));
    let built = "lib/rustlib/src/rust/library/std/build.rs";
    assert_eq!(read(f.at(&format!("out/{built}"))), "a\nnitrox\nb\n", "patched");
    assert_eq!(read(f.at(&format!("stock/{built}"))), "a\nb\n", "the stock source untouched");
    assert_ne!(inode(f.at(&format!("out/{built}"))), inode(f.at(&format!("stock/{built}"))));
    assert_eq!(read(f.at("out/lib/rustlib/src/rust/library/std/src/sys/pal/nitrox/mod.rs")), "new");
    let (core, replaced) =
        ("lib/rustlib/src/rust/library/core/src/lib.rs", "lib/rustlib/src/rust/library/std/src/replaced.rs");
    assert_ne!(inode(f.at(&format!("out/{core}"))), inode(f.at(&format!("stock/{core}"))), "the source a copy");
    assert_eq!(
        (read(f.at(&format!("out/{replaced}"))), read(f.at(&format!("stock/{replaced}")))),
        ("replaced".into(), "old".into())
    );
    assert!(!f.at("out/share").exists(), "documentation left out");
    assert_eq!(read(f.at("out/.nitrox-stamp")), "s1");
    assert!(!f.at("out.new").exists());
}

#[test]
fn a_file_no_link_reaches_is_copied() {
    let f = Fixture::new();
    f.assemble("s1", &|_, _| Err(io::Error::from(io::ErrorKind::CrossesDevices))).unwrap();
    assert_ne!(inode(f.at("out/bin/rustc")), inode(f.at("stock/bin/rustc")));
    assert_eq!(read(f.at("out/bin/rustc")), "rustc");
    let driver = fs::symlink_metadata(f.at("out/lib/libdriver.so.1")).unwrap();
    assert!(driver.file_type().is_symlink(), "a symbolic link stays one, not a copy of its file");
}

#[test]
fn a_patch_that_does_not_apply_fails_and_leaves_the_last_assembly() {
    let f = Fixture::new();
    f.assemble("s1", &hard).unwrap();
    f.write("patch/patches/0002-y.diff", &PATCH.replace(" a\n+nitrox", " absent\n+nitrox"));
    let refused = f.assemble("s2", &hard).unwrap_err().to_string();
    assert!(refused.contains("0002-y.diff did not apply"), "{refused}");
    assert_eq!(read(f.at("out/.nitrox-stamp")), "s1", "the last assembly stands");
    assert!(!f.at("out.new").exists(), "and the failed one is gone");
}

#[test]
fn the_stamp_follows_every_input_an_assembly_is_made_from() {
    let f = Fixture::new();
    let (stock, patch, userspace) = (f.at("stock"), f.at("patch"), f.at("userspace"));
    let of = |channel: &str| stamp(&inputs(channel, &stock, &patch, &userspace).unwrap());
    let first = of("nightly-a");
    assert_eq!(of("nightly-a"), first);
    assert_ne!(of("nightly-b"), first, "another nightly");
    f.write("stock/lib/rustlib/components", "rustc\nmiri\n");
    let installed = of("nightly-a");
    assert_ne!(installed, first, "a component installed");
    f.write("patch/library/std/src/sys/pal/nitrox/mod.rs", "new!");
    let edited = of("nightly-a");
    assert_ne!(edited, installed, "a file edited");
    fs::rename(f.at("patch/patches/0001-x.diff"), f.at("patch/patches/0009-x.diff")).unwrap();
    let reordered = of("nightly-a");
    assert_ne!(reordered, edited, "a patch's order changed");
    f.write("userspace/libos/src/lib.rs", "libos, edited");
    let crate_edited = of("nightly-a");
    assert_ne!(crate_edited, reordered, "a crate std depends on edited");
    f.write("userspace/libother/Cargo.toml", "edited, and not std's");
    assert_eq!(of("nightly-a"), crate_edited, "a crate std does not depend on");
    f.write("userspace/libos/target/debug/built", "built again");
    assert_eq!(of("nightly-a"), crate_edited, "a build's output in one it does");
    let rules = ("rules".to_string(), RULES.as_bytes().to_vec());
    assert!(
        inputs("nightly-a", &stock, &patch, &userspace).unwrap().contains(&rules) && RULES.contains("fn assemble(")
    );
}

#[test]
fn the_crates_std_depends_on_are_copied_into_its_library() {
    let f = Fixture::new();
    f.assemble("s1", &hard).unwrap();
    for name in CRATES {
        let copied = format!("out/{LIBRARY}/{CRATES_AT}/{name}/src/lib.rs");
        assert_eq!(read(f.at(&copied)), name);
        assert_ne!(inode(f.at(&copied)), inode(f.at(&format!("userspace/{name}/src/lib.rs"))), "a copy");
    }
    assert!(!f.at(&format!("out/{LIBRARY}/{CRATES_AT}/libother")).exists(), "only std's");
    assert!(!f.at(&format!("out/{LIBRARY}/{CRATES_AT}/libos/target")).exists(), "not a build's output");
}

#[test]
fn an_assembly_missing_a_crate_std_depends_on_is_refused() {
    let f = Fixture::new();
    fs::remove_dir_all(f.at("userspace/librsproto")).unwrap();
    let refused = f.assemble("s1", &hard).unwrap_err().to_string();
    assert!(refused.contains("librsproto has no Cargo.toml"), "{refused}");
}

#[test]
fn an_assembly_is_current_for_its_own_stamp_alone() {
    let f = Fixture::new();
    assert!(!current(&f.at("out"), "s1"), "none yet");
    f.assemble("s1", &hard).unwrap();
    assert!(current(&f.at("out"), "s1"));
    assert!(!current(&f.at("out"), "s2"));
}

#[test]
fn an_assembly_replaces_the_last() {
    let f = Fixture::new();
    f.assemble("s1", &hard).unwrap();
    f.write("patch/library/std/src/sys/pal/nitrox/mod.rs", "newer");
    f.assemble("s2", &hard).unwrap();
    assert_eq!(read(f.at("out/.nitrox-stamp")), "s2");
    assert_eq!(read(f.at("out/lib/rustlib/src/rust/library/std/src/sys/pal/nitrox/mod.rs")), "newer");
    assert!(!f.at("out.new").exists() && !f.at("out.old").exists());
}

#[test]
fn what_a_killed_run_left_is_cleared_first() {
    let f = Fixture::new();
    f.assemble("s1", &hard).unwrap();
    f.write("out.new/bin/stale", "stale");
    f.write("out.old/stale", "stale");
    f.assemble("s2", &hard).unwrap();
    assert!(!f.at("out/bin/stale").exists(), "a half-built assembly is not built on");
    assert!(!f.at("out.new").exists() && !f.at("out.old").exists());
}

#[test]
fn a_last_assembly_that_cannot_be_removed_leaves_the_new_one_whole() {
    let f = Fixture::new();
    f.assemble("s1", &hard).unwrap();
    let locked = "lib/rustlib/src/rust/library/core/src";
    fs::set_permissions(f.at(&format!("out/{locked}")), fs::Permissions::from_mode(0o555)).unwrap();
    let privileged = fs::write(f.at(&format!("out/{locked}/probe")), "").is_ok();
    let swapped = f.assemble("s2", &hard);
    let _ = fs::set_permissions(f.at(&format!("out.old/{locked}")), fs::Permissions::from_mode(0o755));
    assert_eq!(read(f.at("out/.nitrox-stamp")), "s2", "{swapped:?}");
    assert_eq!(read(f.at("out/bin/rustc")), "rustc");
    assert!(!f.at("out.new").exists());
    if !privileged {
        let refused = swapped.unwrap_err().to_string();
        assert!(refused.contains("out.old, was not removed"), "{refused}");
    }
}

#[test]
fn a_patch_that_changes_nothing_is_refused() {
    let f = Fixture::new();
    let same = "diff --git a/core/src/lib.rs b/core/src/lib.rs\n--- a/core/src/lib.rs\n+++ b/core/src/lib.rs\n\
                @@ -1 +1 @@\n-core\n+core\n";
    f.write("patch/patches/0002-same.diff", same);
    let refused = f.assemble("s1", &hard).unwrap_err().to_string();
    assert!(refused.contains("0002-same.diff did not apply"), "{refused}");
}

#[test]
fn a_patch_without_its_header_is_refused() {
    let f = Fixture::new();
    f.write(
        "patch/patches/0002-bare.diff",
        "--- a/core/src/lib.rs\n+++ b/core/src/lib.rs\n@@ -1 +1 @@\n-core\n+core!\n",
    );
    let refused = f.assemble("s1", &hard).unwrap_err().to_string();
    assert!(refused.contains("0002-bare.diff names no file"), "{refused}");
}

#[test]
fn a_patch_applies_whatever_repository_git_is_pointed_at() {
    let f = Fixture::new();
    let other = f.at("other");
    assert!(Command::new("git").args(["init", "-q"]).arg(&other).status().unwrap().success());
    let library = f.at("stock/lib/rustlib/src/rust/library");
    let mut hooked = Command::new("git");
    hooked.env("GIT_DIR", other.join(".git")).env("GIT_WORK_TREE", &f.dir);
    apply(&library, &f.at("patch/patches/0001-x.diff"), hooked).unwrap();
    assert_eq!(read(library.join("std/build.rs")), "a\nnitrox\nb\n");
}

#[test]
fn a_stock_toolchain_is_found_by_its_driver_only_with_its_source() {
    let f = Fixture::new();
    assert_eq!(stock_of(&f.at("stock/bin/rustc")), Some(f.at("stock")));
    fs::remove_dir_all(f.at("stock/lib/rustlib/src")).unwrap();
    assert_eq!(stock_of(&f.at("stock/bin/rustc")), None, "no rust-src");
}

/// A `rustc` as `sh` runs `body`: executing a script just written races another test's fork.
fn rustc(f: &Fixture, name: &str, body: &str) -> Command {
    f.write(name, body);
    let mut sh = Command::new("sh");
    sh.arg(f.at(name));
    sh
}

#[test]
fn the_sysroot_is_asked_without_the_inherited_library_path() {
    let f = Fixture::new();
    fs::create_dir_all(f.at("out")).unwrap();
    let out = f.at("out").canonicalize().unwrap();
    for var in ["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "DYLD_FALLBACK_LIBRARY_PATH"] {
        let by_path = format!("if [ -n \"${var}\" ]; then echo /stock; else echo {}; fi", out.display());
        let mut under_rustup = rustc(&f, &format!("by-path-{var}.sh"), &by_path);
        under_rustup.env(var, "/stock/lib");
        check_sysroot(&out, under_rustup).unwrap_or_else(|e| panic!("{var} reached rustc: {e}"));
    }
    let refused = check_sysroot(&out, rustc(&f, "other.sh", "echo /elsewhere")).unwrap_err().to_string();
    assert!(refused.contains("finds the sysroot /elsewhere"), "{refused}");
    let failed = check_sysroot(&out, rustc(&f, "broken.sh", "echo boom >&2; exit 3")).unwrap_err().to_string();
    assert!(failed.contains("boom"), "its reason kept: {failed}");
}

#[test]
fn the_name_is_taken_only_when_unlinked_or_its_assembly_is_gone() {
    let f = Fixture::new();
    f.assemble("s1", &hard).unwrap();
    f.write("elsewhere/bin/rustc", "rustc");
    let (out, other) = (f.at("out"), f.at("elsewhere"));
    assert_eq!(claim(None, &out), Claim::Take);
    assert_eq!(claim(Some(&out), &out), Claim::Ours);
    assert_eq!(claim(Some(&other), &out), Claim::Other(other.clone()));
    assert_eq!(claim(Some(&f.at("gone")), &out), Claim::Take, "dangling");
}

#[test]
fn the_name_is_read_from_rustups_listing() {
    let listing = "stable-x86_64 (active, default) /r/stable\nnitrox-old /r/x\nnitrox /home/a b/toolchain\n";
    assert_eq!(linked(listing), Some(PathBuf::from("/home/a b/toolchain")));
    assert_eq!(linked("nitrox (active) /r/n\n"), Some(PathBuf::from("/r/n")));
    assert_eq!(linked("stable /r/s\nnitroxen /r/x\n"), None);
}

#[test]
fn a_patch_names_its_files_by_their_headers_alone() {
    let gone = "diff --git a/gone.rs b/gone.rs\n--- a/gone.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n--- a/x\n-++ b/y\n";
    let hunk = "@@ -5 +5,2 @@\n x\n+++ b/fake.rs\n";
    let named = named_files(&format!("{PATCH}{hunk}{gone}"));
    assert_eq!(named, ["gone.rs", "std/build.rs"], "a deletion by its old path, and no hunk's line");
    assert!(named_files("--- a/x\n+++ b/x\n").is_empty(), "no `diff --git`, no header");
}

#[test]
fn the_pinned_nightly_is_read_from_its_line() {
    let toml = "# a comment naming channel = \"x\"\n[toolchain]\nchannel = \"nightly-2026-07-20\"\n";
    assert_eq!(pinned_nightly(toml).unwrap(), "nightly-2026-07-20");
    assert!(pinned_nightly("[toolchain]\n").is_err());
    assert!(pinned_nightly("channel = \"\"\n").is_err());
}
