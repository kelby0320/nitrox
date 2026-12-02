use super::*;
use std::os::unix::fs::MetadataExt;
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
        f.write("stock/lib/rustlib/src/rust/library/core/src/lib.rs", "core");
        f.write("stock/share/doc/big.html", "docs");
        f.write("patch/patches/0001-x.diff", PATCH);
        f.write("patch/library/std/src/sys/pal/nitrox/mod.rs", "new");
        f.write("patch/library/std/src/replaced.rs", "replaced");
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
        assemble(&self.at("stock"), &self.at("patch"), &self.at("out"), stamp, link)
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
fn the_stamp_follows_the_channel_and_every_file_of_the_patch() {
    let f = Fixture::new();
    let patch = f.at("patch");
    let first = stamp("nightly-a", &patch).unwrap();
    assert_eq!(stamp("nightly-a", &patch).unwrap(), first);
    assert_ne!(stamp("nightly-b", &patch).unwrap(), first, "another nightly");
    f.write("patch/library/std/src/sys/pal/nitrox/mod.rs", "new!");
    let edited = stamp("nightly-a", &patch).unwrap();
    assert_ne!(edited, first, "a file edited");
    fs::rename(f.at("patch/patches/0001-x.diff"), f.at("patch/patches/0009-x.diff")).unwrap();
    assert_ne!(stamp("nightly-a", &patch).unwrap(), edited, "a patch's order changed");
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
