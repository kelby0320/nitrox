//! The root filesystem's tree staged for `mke2fs`, and a partition spliced into a GPT disk.

use crate::*;

/// Stage the root filesystem's tree for `mode` into `staging`: everything `mke2fs -d` puts on
/// `nitrox-root`, shared by every image that carries a root.
pub(crate) fn stage_rootfs(staging: &Path, mode: BuildMode) -> R<()> {
    fs::create_dir_all(staging.join("system"))?;
    // `/scratch` backs the **second writable mount**: a second bind with base `/scratch` is
    // cross-mount to `/system` yet writable, which a rename's cross-filesystem fallback needs
    // (`/initramfs` is read-only).
    fs::create_dir_all(staging.join("scratch"))?;
    fs::write(staging.join("system").join("current-generation"), b"nitrox-rootfs generation 1\n")?;
    // **The declarations and the profile manifest** are read after `init` mounts this filesystem;
    // with the test package they are the only files a test root may differ in
    // (`ROOT_DIVERGENCE_ALLOWED`).
    fs::write(staging.join("system").join("services.toml"), services_toml(mode))?;
    fs::write(staging.join("system").join("network.toml"), network_toml(mode))?;
    fs::create_dir_all(staging.join("system").join("profiles"))?;
    fs::write(staging.join("system").join("profiles").join("system.toml"), system_profile(mode)?)?;
    // `system/large.bin`: **position-sensitive** content, byte `i` being `((i >> 12) ^ i) as u8`,
    // so `boot-probe` catches a mis-faulted page; it MUST match `fill_byte` in
    // `bootprobe/files.rs`. 8 pages, as each demand-fault costs ~325 ms under emulated AHCI.
    const LARGE_FILE_BYTES: usize = 32 * 1024; // 8 pages
    let mut large = vec![0u8; LARGE_FILE_BYTES];
    for (i, b) in large.iter_mut().enumerate() {
        *b = (((i >> 12) ^ i) & 0xFF) as u8;
    }
    fs::write(staging.join("system").join("large.bin"), &large)?;
    // `system/rwtest`: one block, byte `i` being `i & 0xFF`, which `boot-probe` overwrites through
    // a mapping, syncs and reads back.
    let mut rwtest = vec![0u8; 4096];
    for (i, b) in rwtest.iter_mut().enumerate() {
        *b = (i & 0xFF) as u8;
    }
    fs::write(staging.join("system").join("rwtest"), &rwtest)?;
    // `/system/users`, seeded as a one-way PBKDF2 so no verifier is committed, **written by
    // `libusers::write_record`** so the line is one the service reads by construction.
    {
        let mut users =
            Vec::from(&b"# Nitrox user database (auth-service).\n# name:salt_hex:iterations:verifier_hex:home\n"[..]);
        let mut line = [0u8; libusers::MAX_FILE];
        let n = libusers::write_record(
            &mut line,
            DEMO_USER.as_bytes(),
            DEMO_HOME.as_bytes(),
            DEMO_PASSWORD.as_bytes(),
            &DEMO_SALT,
        )
        .map_err(|r| format!("seed the demo account: {}", String::from_utf8_lossy(r.why())))?;
        users.extend_from_slice(&line[..n]);
        fs::write(staging.join("system").join("users"), &users)?;
    }
    // `/system/views.toml`: the demo account administers the machine, and `install` is a narrower
    // view, so a gate can see a request refused by policy.
    fs::write(staging.join("system").join("views.toml"), seeded_views_toml().as_bytes())?;
    fs::create_dir_all(staging.join(DEMO_HOME.trim_start_matches('/')))?;
    {
        let (_, text) = staged_theme()?;
        let path = staging.join(DEMO_HOME.trim_start_matches('/')).join("theme.toml");
        fs::write(&path, text.as_bytes()).map_err(|e| format!("stage {}: {e}", path.display()))?;
    }
    {
        let path = staging.join(DEMO_HOME.trim_start_matches('/')).join("wallpaper.png");
        let bytes = wallpaper_png()?;
        let n = bytes.len();
        fs::write(&path, &bytes).map_err(|e| format!("stage {}: {e}", path.display()))?;
        println!("xtask: seeded {WALLPAPER_PATH} ({WALLPAPER_W}x{WALLPAPER_H}, {n} bytes)");
    }
    // **The folders the browser's sidebar offers**, spelled twice: `libfs` names the same three in
    // `HOME_FOLDERS` and `check-login` demands a *listing* from a sidebar row.
    for name in HOME_FOLDERS {
        let path = staging.join(DEMO_HOME.trim_start_matches('/')).join(name);
        fs::create_dir_all(&path).map_err(|e| format!("stage {}: {e}", path.display()))?;
    }
    println!("xtask: seeded {DEMO_HOME}/{{{}}}", HOME_FOLDERS.join(","));
    println!("xtask: seeded /system/users + {DEMO_HOME} (with a theme)");
    // The content-addressed store is pre-built read-only into the root:
    // `/store/<hash>-<name>-<version>/bin/<prog>`, projected into /bin by the profile server.
    let programs = profile_programs();
    let cu_store = store_path_for_all(&programs, "coreutils", "0.1.0")?;
    let cu_bin = staging.join(cu_store.trim_start_matches('/')).join("bin");
    fs::create_dir_all(&cu_bin)?;
    for prog in &programs {
        fs::copy(userspace_bin_path(prog), cu_bin.join(prog))
            .map_err(|e| format!("stage {prog} into the store: {e}"))?;
    }
    println!("xtask: store package {cu_store}/bin/ ({} programs)", programs.len());

    // **The desktop entries**, one per graphical application, projected at `/applications`: *"is
    // this graphical?"* cannot be read off a binary. **An entry no package ships is a build error**,
    // in every mode, whichever packages this one stages.
    if let Some(why) = unshipped_entry(&defined_packages()) {
        return Err(why.into());
    }
    stage_entries(&staging.join(cu_store.trim_start_matches('/')), &cu_store, &programs)?;
    // **The manual's pages**, beside `man` in its package, projected read-only at `/system/manual`.
    stage_manual(&staging.join(cu_store.trim_start_matches('/')).join("manual"))?;

    let sys_store = store_path_for_all(SYSTEM_SERVICES, "system", "0.1.0")?;
    let sys_bin = staging.join(sys_store.trim_start_matches('/')).join("bin");
    fs::create_dir_all(&sys_bin)?;
    for prog in SYSTEM_SERVICES {
        fs::copy(userspace_bin_path(prog), sys_bin.join(prog))
            .map_err(|e| format!("stage {prog} into the store: {e}"))?;
    }
    println!("xtask: store package {sys_store}/bin/ ({} services)", SYSTEM_SERVICES.len());

    let rg_store = ripgrep_store()?;
    let rg_bin = staging.join(rg_store.trim_start_matches('/')).join("bin");
    fs::create_dir_all(&rg_bin)?;
    fs::copy(userspace_bin_path("rg"), rg_bin.join("rg")).map_err(|e| format!("stage rg into the store: {e}"))?;
    println!("xtask: store package {rg_store}/bin/rg");

    let fetch_store = fetch_store()?;
    let fetch_bin = staging.join(fetch_store.trim_start_matches('/')).join("bin");
    fs::create_dir_all(&fetch_bin)?;
    fs::copy(userspace_bin_path("fetch"), fetch_bin.join("fetch"))
        .map_err(|e| format!("stage fetch into the store: {e}"))?;
    println!("xtask: store package {fetch_store}/bin/fetch");

    if mode.stages_test_data() {
        let programs = test_package();
        let test_store = store_path_for_all(&programs, "test", "0.1.0")?;
        let test_bin = staging.join(test_store.trim_start_matches('/')).join("bin");
        fs::create_dir_all(&test_bin)?;
        for prog in &programs {
            fs::copy(userspace_bin_path(prog), test_bin.join(prog))
                .map_err(|e| format!("stage {prog} into the store: {e}"))?;
        }
        println!("xtask: store package {test_store}/bin/ ({} test programs)", programs.len());
        stage_entries(&staging.join(test_store.trim_start_matches('/')), &test_store, &programs)?;
        // The authority the gate's TLS servers' leaf is signed by, at `/system/tls/nitrox-test.pem`.
        let tls = staging.join(test_store.trim_start_matches('/')).join("tls");
        fs::create_dir_all(&tls)?;
        fs::copy(crate::tls_peers::certificates()?.join(crate::tls_peers::AUTHORITY), tls.join("nitrox-test.pem"))?;
    }

    // `/system/fonts`: **here and not in the initramfs**, as nothing that draws text runs before
    // the root is mounted. **Which files come from the theme**, so "the guest reads the font the
    // host rendered with" is a property of the build. One DejaVu notice covers all three faces and
    // must travel with them.
    {
        let fonts = staging.join("system").join("fonts");
        fs::create_dir_all(&fonts)?;
        let theme = libdraw::theme::Theme::light();
        // **Distinct paths, however the theme names them** (`dedup` only removes adjacent equals).
        let mut faces: Vec<PathBuf> = Vec::with_capacity(4);
        for face in [
            font_asset(theme.font_ui.as_str())?,
            font_asset(libdraw::text::UI_BOLD_FONT_PATH)?,
            font_asset(theme.font_mono.as_str())?,
        ] {
            if !faces.contains(&face) {
                faces.push(face);
            }
        }
        faces.push(repo_root().join("assets/fonts").join("LICENSE-DejaVu.txt"));
        let mut total = 0u64;
        for from in &faces {
            let name = from.file_name().ok_or("a font asset with no file name")?;
            total += fs::copy(from, fonts.join(name)).map_err(|e| format!("stage {}: {e}", from.display()))?;
        }
        println!("xtask: seeded /system/fonts ({} files, {total} bytes)", faces.len());
    }

    // `/system/licenses`: each crates.io crate's licence texts, which ask that a copy of the
    // software carry them, and the project's own.
    {
        let licenses = staging.join("system").join("licenses");
        let crates = dependency_licences(&shipped_crates()?, &repo_root().join("assets").join("licenses"))?;
        let mut copies = vec![(repo_root().join("LICENSE"), licenses.join("nitrox"))];
        for (name, texts) in &crates {
            copies.extend(texts.iter().map(|t| (t.clone(), licenses.join(name))));
        }
        for (from, dir) in &copies {
            fs::create_dir_all(dir)?;
            let name = from.file_name().ok_or("a licence with no file name")?;
            fs::copy(from, dir.join(name)).map_err(|e| format!("stage {}: {e}", from.display()))?;
        }
        println!("xtask: seeded /system/licenses (the project's and {} crates')", crates.len());
    }
    Ok(())
}

/// **The crates the image's programs take from crates.io**: those `userspace/Cargo.lock` names from
/// a registry or a git source, those it names from `third_party/`, and those ports and `rg` link.
pub(crate) fn shipped_crates() -> R<Vec<String>> {
    let lock = read_text(&repo_root().join("userspace").join("Cargo.lock"))?;
    let mut crates = registry_crates(&lock);
    crates.extend(vendored_crates(&lock, &vendored()?));
    crates.extend(crate::ports::CRATES.iter().map(|(name, _)| name.to_string()));
    crates.extend(crate::ports::ripgrep::CRATES.iter().map(|(name, _)| name.to_string()));
    crates.sort();
    crates.dedup();
    Ok(crates)
}

/// The crates `lock` takes from a registry or a git source.
fn registry_crates(lock: &str) -> Vec<String> {
    packages(lock).into_iter().filter(|&(_, sourced)| sourced).map(|(name, _)| name.to_string()).collect()
}

/// **The crates `lock` takes from `third_party/`**: those with no source named in `vendored`, as a
/// vendored crate's directory is named for it. One vendored but taken by nothing is not counted.
fn vendored_crates(lock: &str, vendored: &[String]) -> Vec<String> {
    let path = packages(lock).into_iter().filter(|&(_, sourced)| !sourced);
    path.map(|(name, _)| name.to_string()).filter(|name| vendored.contains(name)).collect()
}

/// The directories of `third_party/`, each a vendored crate.
fn vendored() -> R<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(repo_root().join("third_party"))? {
        let path = entry?.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()).filter(|_| path.is_dir()) {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// Each package `lock` names, and whether it has a source: a registry or git, where a path has none.
/// Only a `[[package]]` is one: a `[[patch.unused]]` names a patch nothing takes.
fn packages(lock: &str) -> Vec<(&str, bool)> {
    let mut packages: Vec<(&str, bool)> = Vec::new();
    let mut in_package = false;
    for line in lock.lines() {
        if line.starts_with('[') {
            in_package = line == "[[package]]";
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(n) = line.strip_prefix("name = \"").and_then(|r| r.strip_suffix('"')) {
            packages.push((n, false));
        } else if line.starts_with("source = ")
            && let Some(last) = packages.last_mut()
        {
            last.1 = true;
        }
    }
    packages
}

/// **Each of `crates` with its licence texts** in `dir/<crate>/`. Refused when one has none there,
/// or a directory there names none of them.
pub(crate) fn dependency_licences(crates: &[String], dir: &Path) -> R<Vec<(String, Vec<PathBuf>)>> {
    let mut out = Vec::new();
    for name in crates {
        let mut texts: Vec<PathBuf> = match fs::read_dir(dir.join(name)) {
            Ok(entries) => entries.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_file()).collect(),
            Err(_) => Vec::new(),
        };
        if texts.is_empty() {
            return Err(format!(
                "{name} comes from crates.io but {} holds no licence of it: copy its LICENSE files there",
                dir.join(name).display()
            )
            .into());
        }
        texts.sort();
        out.push((name.clone(), texts));
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(n) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if path.is_dir() && !crates.iter().any(|c| c == n) {
            return Err(format!("{} is for a crate no program in the image takes: remove it", path.display()).into());
        }
    }
    Ok(out)
}

/// Parse `sgdisk -i <n> <disk>` for partition `n`'s first LBA and sector count.
pub(crate) fn partition_extent(disk: &Path, n: u32) -> R<(u64, u64)> {
    let out = Command::new("sgdisk")
        .arg("-i")
        .arg(n.to_string())
        .arg(disk)
        .output()
        .map_err(|e| format!("failed to run sgdisk -i {n}: {e}"))?;
    if !out.status.success() {
        return Err(format!("sgdisk -i {n} {} failed", disk.display()).into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut first = None;
    let mut last = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("First sector:") {
            first = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok());
        } else if let Some(rest) = line.strip_prefix("Last sector:") {
            last = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok());
        }
    }
    let first = first.ok_or("sgdisk: missing 'First sector'")?;
    let last = last.ok_or("sgdisk: missing 'Last sector'")?;
    Ok((first, last - first + 1))
}

/// Overwrite `dst` in place with `src`'s bytes from `offset`: splice a partition into a GPT disk.
pub(crate) fn splice_into(dst: &Path, offset: u64, src: &Path) -> R<()> {
    use std::io::{Seek, SeekFrom, Write};
    let data = fs::read(src)?;
    let mut f = fs::OpenOptions::new().write(true).open(dst)?;
    f.seek(SeekFrom::Start(offset))?;
    f.write_all(&data)?;
    Ok(())
}

/// Every package a build defines, by name, with its programs, whether or not its mode stages it.
pub(crate) fn defined_packages() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("system", SYSTEM_SERVICES.to_vec()),
        ("coreutils", profile_programs()),
        ("ripgrep", vec!["rg"]),
        ("fetch", vec!["fetch"]),
        ("test", crate::build::test_package()),
    ]
}

/// The desktop entries a package holding `programs` carries: those whose program it ships.
pub(crate) fn entries_of(programs: &[&str]) -> Vec<(&'static str, &'static str)> {
    GRAPHICAL_APPLICATIONS.iter().copied().filter(|(exec, _)| programs.contains(exec)).collect()
}

/// Why an entry names a program no package in `packages` ships, if one does: the menu would list it
/// and launching it would open nothing.
pub(crate) fn unshipped_entry(packages: &[(&str, Vec<&str>)]) -> Option<String> {
    let (exec, name) =
        GRAPHICAL_APPLICATIONS.iter().find(|(exec, _)| !packages.iter().any(|(_, p)| p.contains(exec)))?;
    Some(format!("the desktop entry for {name:?} names {exec:?}, which no package ships"))
}

/// Stage the entries of the package `store`, holding `programs`, under its directory `dir`.
pub(crate) fn stage_entries(dir: &Path, store: &str, programs: &[&str]) -> R<()> {
    let entries = entries_of(programs);
    if entries.is_empty() {
        return Ok(());
    }
    let apps = dir.join("applications");
    fs::create_dir_all(&apps)?;
    for (exec, name) in &entries {
        fs::write(
            apps.join(format!("{exec}.toml")),
            format!("# Desktop entry — see docs/spec/desktop-entry.md\nname = \"{name}\"\nexec = \"{exec}\"\n"),
        )
        .map_err(|e| format!("stage the {exec} desktop entry: {e}"))?;
    }
    println!("xtask: store package {store}/applications/ ({} entries)", entries.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = "[[package]]\nname = \"libdraw\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"libm\"\nversion = \"0.2.16\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("xtask-licences-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_image_carries_a_licence_for_every_crate_its_programs_take_from_crates_io() {
        let crates = dependency_licences(&shipped_crates().unwrap(), &repo_root().join("assets/licenses")).unwrap();
        for named in ["ab_glyph", "ripgrep", "regex-automata", "smoltcp", "managed", "getrandom"] {
            assert!(crates.iter().any(|(n, t)| n == named && !t.is_empty()), "{named}: {crates:?}");
        }
    }

    #[test]
    fn a_crate_with_no_licence_and_a_licence_with_no_crate_are_each_refused() {
        let d = scratch("missing");
        let crates = registry_crates(LOCK);
        assert_eq!(crates, ["libm"], "a path crate needs none");
        let missing = dependency_licences(&crates, &d).unwrap_err().to_string();
        assert!(missing.starts_with("libm comes from crates.io"), "{missing}");
        fs::create_dir_all(d.join("libm")).unwrap();
        assert!(dependency_licences(&crates, &d).is_err(), "an empty directory is no licence");
        fs::write(d.join("libm").join("LICENSE.txt"), "MIT").unwrap();
        let ok = dependency_licences(&crates, &d).unwrap();
        assert_eq!(ok, [(String::from("libm"), vec![d.join("libm").join("LICENSE.txt")])]);
        fs::create_dir_all(d.join("png")).unwrap();
        let stale = dependency_licences(&crates, &d).unwrap_err().to_string();
        assert!(stale.contains("png is for a crate no program in the image takes"), "{stale}");
        fs::remove_dir_all(&d).unwrap();
    }

    /// **A crate taken from `third_party/` is counted**, though the lock gives it no source; one
    /// vendored that nothing takes is not, and nor is a crate of the workspace.
    #[test]
    fn a_vendored_crate_is_counted_once_a_program_takes_it() {
        let lock = format!("{LOCK}\n[[package]]\nname = \"smoltcp\"\nversion = \"0.14.0\"\n");
        let vendored = [String::from("smoltcp"), String::from("unused")];
        assert_eq!(vendored_crates(&lock, &vendored), ["smoltcp"]);
        assert_eq!(vendored_crates(LOCK, &vendored), Vec::<String>::new(), "vendored, but taken by nothing");
        assert_eq!(registry_crates(&lock), ["libm"], "a path crate has no source");
        let unused = format!("{LOCK}\n[[patch.unused]]\nname = \"smoltcp\"\nversion = \"0.14.0\"\n");
        assert_eq!(vendored_crates(&unused, &vendored), Vec::<String>::new(), "a patch nothing takes");
    }
}
