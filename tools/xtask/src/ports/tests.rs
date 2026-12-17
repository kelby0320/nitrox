use super::*;

/// A program header: its kind, flags, file offset, address, and sizes in the file and in memory.
type Header = (u32, u32, u64, u64, u64, u64);

const HEADERS_END: u64 = 64 + 4 * 56;

/// An ELF of `kind` with `entry` and `headers`, the program headers right after the ELF header.
fn elf(kind: u16, entry: u64, headers: &[Header]) -> Vec<u8> {
    sized(0x3000, kind, entry, headers)
}

/// The note every program `std` links carries, as its bytes are in the file.
fn stdio_note() -> Vec<u8> {
    let mut note = Vec::new();
    for word in [7u32, 5, 1] {
        note.extend(word.to_le_bytes());
    }
    note.extend(b"Nitrox\0\0bytes\0\0\0");
    note
}

/// Where [`sized`] puts its notes in the file, and the header naming them.
const NOTES_AT: usize = 0x2800;
const NOTE: Header = (PT_NOTE, 4, NOTES_AT as u64, 0x402800, 28, 28);

/// [`elf`], `len` bytes long, with the `stdio` note at [`NOTES_AT`], named by a [`NOTE`] header
/// added after `headers` unless they bring a note of their own.
fn sized(len: usize, kind: u16, entry: u64, headers: &[Header]) -> Vec<u8> {
    let mut headers = headers.to_vec();
    if !headers.iter().any(|h| h.0 == PT_NOTE) {
        headers.push(NOTE);
    }
    let mut b = vec![0u8; len];
    if len >= NOTES_AT + 28 {
        b[NOTES_AT..NOTES_AT + 28].copy_from_slice(&stdio_note());
    }
    b[..6].copy_from_slice(b"\x7fELF\x02\x01");
    b[16..18].copy_from_slice(&kind.to_le_bytes());
    b[18..20].copy_from_slice(&EM_X86_64.to_le_bytes());
    b[24..32].copy_from_slice(&entry.to_le_bytes());
    b[32..40].copy_from_slice(&64u64.to_le_bytes());
    b[54..56].copy_from_slice(&56u16.to_le_bytes());
    b[56..58].copy_from_slice(&(headers.len() as u16).to_le_bytes());
    for (i, &(kind, flags, offset, vaddr, filesz, memsz)) in headers.iter().enumerate() {
        let at = 64 + i * 56;
        b[at..at + 4].copy_from_slice(&kind.to_le_bytes());
        b[at + 4..at + 8].copy_from_slice(&flags.to_le_bytes());
        b[at + 8..at + 16].copy_from_slice(&offset.to_le_bytes());
        b[at + 16..at + 24].copy_from_slice(&vaddr.to_le_bytes());
        b[at + 32..at + 40].copy_from_slice(&filesz.to_le_bytes());
        b[at + 40..at + 48].copy_from_slice(&memsz.to_le_bytes());
    }
    b
}

const TEXT: Header = (PT_LOAD, 5, 0, 0x400000, 0x1000, 0x1000);
const DATA: Header = (PT_LOAD, 6, 0x2000, 0x402000, 0x100, 0x200);
const TLS: Header = (PT_TLS, 4, 0x2000, 0x402000, 0x30, 0x50);
const ENTRY: u64 = 0x400160;

fn refused(kind: u16, entry: u64, headers: &[Header]) -> String {
    check_linked(&elf(kind, entry, headers)).unwrap_err()
}

#[test]
fn a_static_program_with_its_headers_and_tls_loaded_links() {
    let linked = check_linked(&elf(ET_EXEC, ENTRY, &[TEXT, DATA, TLS, NOTE])).unwrap();
    assert_eq!(linked, Linked { entry: ENTRY, tls_file: 0x30, tls_mem: 0x50 });
}

#[test]
fn a_position_independent_or_dynamic_program_is_refused() {
    assert!(refused(3, ENTRY, &[TEXT, DATA, TLS]).contains("not ET_EXEC"));
    let interp = (PT_INTERP, 4, 0x200, 0x400200, 0x10, 0x10);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, TLS, interp]).contains("dynamically linked"));
    let dynamic = (PT_DYNAMIC, 6, 0x2000, 0x402000, 0x10, 0x10);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, TLS, dynamic]).contains("dynamically linked"));
}

#[test]
fn the_headers_must_be_in_the_first_loaded_segment() {
    let ends_at_them = (PT_LOAD, 5, 0, 0x400000, HEADERS_END, 0x1000);
    assert!(check_linked(&elf(ET_EXEC, 0x400100, &[ends_at_them, DATA, TLS, NOTE])).is_ok(), "just holds them");
    let one_short = (PT_LOAD, 5, 0, 0x400000, HEADERS_END - 1, 0x1000);
    assert!(refused(ET_EXEC, 0x400100, &[one_short, DATA, TLS, NOTE]).contains("headers are not loaded"));
    let past_them = (PT_LOAD, 5, 0x1000, 0x401000, 0x1000, 0x1000);
    assert!(refused(ET_EXEC, 0x401100, &[past_them, DATA, TLS]).contains("headers are not loaded"));
    assert!(refused(ET_EXEC, ENTRY, &[DATA, TEXT, TLS]).contains("headers are not loaded"), "not the first");
}

#[test]
fn the_entry_must_be_in_an_executable_segment() {
    assert!(refused(ET_EXEC, 0, &[TEXT, DATA, TLS]).contains("in no executable segment"), "no `_start`");
    assert!(refused(ET_EXEC, 0x402010, &[TEXT, DATA, TLS]).contains("in no executable segment"), "in data");
    assert!(check_linked(&elf(ET_EXEC, 0x400fff, &[TEXT, DATA, TLS])).is_ok(), "its last byte");
    assert!(refused(ET_EXEC, 0x401000, &[TEXT, DATA, TLS]).contains("in no executable segment"), "one past");
    let short = (PT_LOAD, 5, 0, 0x400000, 0x400, 0x1000);
    assert!(check_linked(&elf(ET_EXEC, 0x4003ff, &[short, DATA, TLS])).is_ok(), "its last file byte");
    assert!(refused(ET_EXEC, 0x400400, &[short, DATA, TLS]).contains("in no executable segment"), "zeroed, not loaded");
}

#[test]
fn a_program_needs_its_tls_template_loaded() {
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA]).contains("no `PT_TLS`"));
    let empty = (PT_TLS, 4, 0, 0, 0, 0);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, empty]).contains("an empty `PT_TLS`"));
    let not_loaded = "not in the file bytes of a loaded segment";
    let to_the_file_end = (PT_TLS, 4, 0x20d0, 0x4020d0, 0x30, 0x50);
    assert!(check_linked(&elf(ET_EXEC, ENTRY, &[TEXT, DATA, to_the_file_end])).is_ok(), "DATA's last file byte");
    let one_past = (PT_TLS, 4, 0x20d1, 0x4020d1, 0x30, 0x50);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, one_past]).contains(not_loaded), "one byte zeroed, not copied");
    let zeroed = (PT_TLS, 4, 0x2100, 0x402100, 0x80, 0x80);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, zeroed]).contains(not_loaded), "all in the zeroed rest");
    let elsewhere = (PT_TLS, 4, 0x2001, 0x402000, 0x30, 0x50);
    assert!(refused(ET_EXEC, ENTRY, &[TEXT, DATA, elsewhere]).contains(not_loaded), "its offset another's bytes");
}

/// Each layout below the kernel's loader refuses (`kernel/src/mm/elf.rs`), and its neighbour it takes.
#[test]
fn what_the_kernels_loader_refuses_is_refused() {
    let takes = |headers: &[Header]| check_linked(&elf(ET_EXEC, ENTRY, headers)).map(|_| ());
    let refuses = |headers: &[Header], why: &str| {
        let refused = refused(ET_EXEC, ENTRY, headers);
        assert!(refused.contains("loader refuses it") && refused.contains(why), "{refused}");
    };
    let headers_page = (PT_LOAD, 4, 0, 0x400000, 0x200, 0x200);
    let text_after = (PT_LOAD, 5, 0x200, 0x400200, 0x400, 0x400);
    refuses(&[headers_page, text_after, DATA, TLS], "shares a page");
    let text_a_page_on = (PT_LOAD, 5, 0x1200, 0x401200, 0x400, 0x400);
    assert!(check_linked(&elf(ET_EXEC, 0x401300, &[headers_page, text_a_page_on, DATA, TLS])).is_ok());
    refuses(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2000, 0x500010, 0x10, 0x10)], "not page-congruent");
    takes(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2010, 0x500010, 0x10, 0x10)]).unwrap();
    refuses(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2000, 0x500000, 0x11, 0x10)], "more file bytes");
    refuses(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2ff1, 0x502ff1, 0x10, 0x10)], "more file bytes");
    takes(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2ff0, 0x502ff0, 0x10, 0x10)]).unwrap();
    takes(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2000, USER_MAP_END - PAGE, 0x10, PAGE)]).unwrap();
    refuses(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2000, USER_MAP_END - PAGE, 0x10, PAGE + 1)], "leaves the user half");
    refuses(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2000, STACK_TOP - PAGE, 0x10, 0x10)], "or the stack");
    takes(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2000, STACK_TOP, 0x10, 0x10)]).unwrap();
    let rest = MAX_LOAD_BYTES - 2 * PAGE;
    takes(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2000, 0x1000_0000, 0, rest)]).unwrap();
    refuses(&[TEXT, DATA, TLS, (PT_LOAD, 6, 0x2000, 0x1000_0000, 0, rest + 1)], "claim more than");
    // One file range named again and again: the pages made at load are bounded by the image's.
    let again = |n: u64| (0..n).map(|i| (PT_LOAD, 4, 0, 0x1000_0000 + i * 0x4000, 0x3000, 0x3000));
    let headers = |n| [TEXT, DATA, TLS].into_iter().chain(again(n)).collect::<Vec<_>>();
    takes(&headers(1)).unwrap();
    refuses(&headers(2), "fill more pages");
    // At the bound: two pages more, and a segment; a segment of no file bytes, one more and none.
    takes(&[headers(1), vec![(PT_LOAD, 4, 0, 0x1000_8000, 0x2000, 0x2000)]].concat()).unwrap();
    let bss = (PT_LOAD, 6, 0x10, 0x2000_0010, 0, 0x4000);
    takes(&[TEXT, DATA, TLS, bss].into_iter().chain(again(2)).collect::<Vec<_>>()).unwrap();
    let one_page = |n: u64| (0..n).map(|i| (PT_LOAD, 4, 0, 0x1000_0000 + i * 0x2000, 0x10, 0x10));
    let pages = |n| [TEXT, DATA, TLS].into_iter().chain(one_page(n)).collect::<Vec<_>>();
    takes(&pages(MAX_LOADS - 2)).unwrap();
    refuses(&pages(MAX_LOADS - 1), "more than 64 loadable segments");
}

#[test]
fn an_image_spawn_cannot_take_or_read_is_refused() {
    let at_most = MAX_IMAGE_BYTES as usize;
    assert!(check_linked(&sized(at_most, ET_EXEC, ENTRY, &[TEXT, DATA, TLS])).is_ok());
    let over = check_linked(&sized(at_most + 1, ET_EXEC, ENTRY, &[TEXT, DATA, TLS])).unwrap_err();
    assert!(over.contains("a spawn takes"), "{over}");
    let mut wide = elf(ET_EXEC, ENTRY, &[TEXT, DATA, TLS]);
    wide[54] = 64;
    assert!(check_linked(&wide).unwrap_err().contains("program headers of 64 bytes"));
}

#[test]
fn what_is_not_an_x86_64_elf_is_refused() {
    assert!(check_linked(b"\x7fELF\x01\x01").unwrap_err().contains("not a 64-bit"));
    let mut arm = elf(ET_EXEC, ENTRY, &[TEXT, DATA, TLS]);
    arm[18] = 183;
    assert!(check_linked(&arm).unwrap_err().contains("not x86_64"));
    assert_eq!(check_linked(&elf(ET_EXEC, ENTRY, &[TEXT, DATA, TLS])[..100]).unwrap_err(), "truncated");
}

#[test]
fn the_ports_are_the_workspaces_members_alone() {
    let dir = repo_root().join(format!("tools/target/xtask-ports-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for name in ["listed", "unlisted"] {
        fs::create_dir_all(dir.join(name)).unwrap();
        fs::write(dir.join(name).join("Cargo.toml"), "[package]\n").unwrap();
    }
    fs::write(dir.join("Cargo.toml"), "[workspace]\n# the members cargo builds\nmembers = [\"listed\"]\n").unwrap();
    let ports = ports_in(&dir);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(ports.unwrap(), ["listed"], "a directory cargo does not build is no port");
    assert_eq!(members("members = [\n  \"a\",\n  \"b\",\n]\n").unwrap(), ["a", "b"], "over lines");
    assert!(members("[workspace]\n").is_err());
    assert!(ports_in(&repo_root().join("ports")).unwrap().contains(&"std-hello".to_string()));
    let ports = repo_root().join("ports");
    assert!(is_program(&ports.join("fetch")) && !is_program(&ports.join("libhttps")), "a library builds no program");
}

#[test]
fn a_port_with_no_program_is_named() {
    let missing = read_program(&repo_root().join("tools/target/no-such-release"), "gone").unwrap_err().to_string();
    assert!(missing.contains("ports/gone: no program at") && missing.contains("no-such-release/gone"), "{missing}");
}

/// The right-hand side of `const <name>` in the kernel's `file`.
fn kernel_const(file: &str, name: &str) -> String {
    let text = fs::read_to_string(repo_root().join("kernel/src").join(file)).unwrap();
    let decl = text.lines().find(|l| l.contains(&format!("const {name}:"))).unwrap_or_else(|| panic!("{name}"));
    decl.split_once('=').unwrap().1.trim().trim_end_matches(';').to_string()
}

/// A product of integer literals, hexadecimal or decimal.
fn value(expr: &str) -> u64 {
    let number = |t: &str| {
        let t = t.trim().replace('_', "");
        t.strip_prefix("0x").map_or_else(|| t.parse(), |h| u64::from_str_radix(h, 16)).unwrap()
    };
    expr.split('*').map(number).product()
}

#[test]
fn the_loaders_bounds_are_the_kernels() {
    assert_eq!(value(&kernel_const("mm/mod.rs", "PAGE_SIZE")), PAGE);
    let abi = "arch/x86_64/abi.rs";
    assert_eq!(kernel_const(abi, "USER_MAP_END"), "USER_VIRT_END - PAGE_SIZE as u64");
    assert_eq!(value(&kernel_const(abi, "USER_VIRT_END")) - PAGE, USER_MAP_END);
    assert_eq!(value(&kernel_const(abi, "DEFAULT_USER_STACK_TOP")), STACK_TOP);
    assert_eq!(value(&kernel_const(abi, "DEFAULT_USER_STACK_SIZE")), STACK_SIZE);
    assert_eq!(kernel_const("mm/elf.rs", "MAX_LOAD_BYTES"), "crate::mm::addr_space::ANONYMOUS_MAX");
    assert_eq!(kernel_const("mm/addr_space.rs", "ANONYMOUS_MAX"), "256 << 20");
    assert_eq!(MAX_LOAD_BYTES, 256 << 20);
    assert_eq!(kernel_const("mm/elf.rs", "MAX_IMAGE_BYTES"), "MemoryObject::MAX_SIZE");
    assert_eq!(value(&kernel_const("object/memory_object.rs", "MAX_SIZE")), MAX_IMAGE_BYTES);
    assert_eq!(value(&kernel_const("libkern/spawn.rs", "SPAWN_IMAGE_MAX")), MAX_IMAGE_BYTES);
    assert_eq!(value(&kernel_const("mm/elf.rs", "MAX_LOADS")), MAX_LOADS);
    assert_eq!(value(&kernel_const("mm/elf.rs", "ELF64_PHDR_SIZE")), PHDR_SIZE);
    let elf = fs::read_to_string(repo_root().join("kernel/src/mm/elf.rs")).unwrap();
    assert!(elf.contains("DEFAULT_USER_STACK_SIZE as STACK_SIZE, DEFAULT_USER_STACK_TOP as STACK_TOP"));
    assert!(elf.contains("VirtAddr::new(STACK_TOP - STACK_SIZE), VirtAddr::new(STACK_TOP)"), "its stack");
}

#[test]
fn the_test_ports_are_members_of_the_ports_workspace() {
    let ports = ports_in(&repo_root().join("ports")).unwrap();
    for name in crate::build::TEST_PORTS {
        assert!(ports.contains(&name.to_string()), "{name} is staged but not built");
    }
}

/// An ELF whose one note segment holds `notes`.
fn with_notes(notes: &[u8]) -> Result<Linked, String> {
    let len = notes.len() as u64;
    let mut b = elf(ET_EXEC, ENTRY, &[TEXT, DATA, TLS, (PT_NOTE, 4, NOTES_AT as u64, 0x402800, len, len)]);
    b[NOTES_AT..NOTES_AT + notes.len()].copy_from_slice(notes);
    check_linked(&b)
}

#[test]
fn a_program_carries_the_stdio_note() {
    assert!(with_notes(&stdio_note()).is_ok());
    let mut other = Vec::new();
    for word in [4u32, 3, 7] {
        other.extend(word.to_le_bytes());
    }
    other.extend(b"GNU\0abc\0");
    assert!(with_notes(&[other.clone(), stdio_note()].concat()).is_ok(), "after another note");
    let refused = |notes: &[u8]| with_notes(notes).unwrap_err().contains("no `stdio: bytes` note");
    assert!(refused(&[]), "none");
    assert!(refused(&other), "only another");
    let edited = |at: usize, with: &[u8]| {
        let mut note = stdio_note();
        note[at..at + with.len()].copy_from_slice(with);
        note
    };
    assert!(refused(&edited(8, &2u32.to_le_bytes())), "another type");
    assert!(refused(&edited(12, b"Nitrix")), "another owner");
    assert!(refused(&edited(20, b"typed")), "other words");
    assert!(with_notes(&stdio_note()[..25]).is_ok(), "only its padding cut");
    assert!(refused(&stdio_note()[..24]), "its words cut short");
    let elsewhere = elf(
        ET_EXEC,
        ENTRY,
        &[TEXT, DATA, TLS, (PT_NOTE, 4, 0x2900, 0x402900, 0, 0), (6, 4, NOTES_AT as u64, 0x402800, 28, 28)],
    );
    let found = check_linked(&elsewhere).unwrap_err();
    assert!(found.contains("no `stdio: bytes` note"), "its bytes in a segment that is no note: {found}");
}

/// **The licence check counts a `third_party/` crate and leaves out ours from `userspace/`**, both
/// path sources, and a member.
#[test]
fn the_ports_crates_leave_out_userspaces_and_keep_third_partys() {
    let tree = "base64 v0.23.1\n\
                libkern v0.1.0 (/repo/userspace/libkern)\n\
                libos v0.1.0 (/repo/userspace/libos) (*)\n\
                std-window v0.1.0 (/repo/ports/std-window)\n\
                ureq v3.6.0 (/repo/third_party/ureq)\n\
                ureq v3.6.0 (/repo/third_party/ureq) (*)\n";
    let crates = outside(tree, &["std-window".to_string()], Path::new("/repo/userspace"));
    assert_eq!(crates, [("base64".to_string(), "0.23.1".to_string()), ("ureq".to_string(), "3.6.0".to_string())]);
}

/// Each package `lock` names, with the names of the packages it depends on.
fn lock_graph(lock: &str) -> Vec<(String, Vec<String>)> {
    let mut graph: Vec<(String, Vec<String>)> = Vec::new();
    let (mut in_package, mut in_dependencies) = (false, false);
    for line in lock.lines() {
        if line.starts_with('[') {
            in_package = line == "[[package]]";
            in_dependencies = false;
        } else if !in_package {
            continue;
        } else if let Some(name) = line.strip_prefix("name = \"").and_then(|r| r.strip_suffix('"')) {
            graph.push((name.to_string(), Vec::new()));
        } else if line == "dependencies = [" {
            in_dependencies = true;
        } else if line == "]" {
            in_dependencies = false;
        } else if in_dependencies && let Some(last) = graph.last_mut() {
            let dependency = line.trim().trim_start_matches('"').split([' ', '"']).next().unwrap_or("");
            last.1.push(dependency.to_string());
        }
    }
    graph
}

/// Whether `from` depends on `to` in `graph`, directly or through others.
fn reaches(graph: &[(String, Vec<String>)], from: &str, to: &str) -> bool {
    let mut seen = vec![from.to_string()];
    let mut next = vec![from.to_string()];
    while let Some(name) = next.pop() {
        for (_, dependencies) in graph.iter().filter(|(n, _)| *n == name) {
            for d in dependencies {
                if d == to {
                    return true;
                }
                if !seen.contains(d) {
                    seen.push(d.clone());
                    next.push(d.clone());
                }
            }
        }
    }
    false
}

/// `manifest` without its comments.
fn uncommented(manifest: &str) -> String {
    manifest.lines().map(|l| l.split('#').next().unwrap_or("").trim_end()).collect::<Vec<_>>().join("\n")
}

/// Every declaration of the dependency `name` in `manifest`'s dependency tables: an inline table,
/// dotted keys, or a table of its own.
fn dependency(manifest: &str, name: &str) -> String {
    let mut found = String::new();
    let (mut table, mut own) = (false, false);
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            let header = line.trim_matches(['[', ']']);
            table = header.ends_with("dependencies");
            own = header.ends_with(&format!("dependencies.{name}"));
        } else if own || (table && line.split(['=', '.', ' ']).next() == Some(name)) {
            found.push_str(line);
            found.push('\n');
        }
    }
    found
}

/// The `Cargo.toml` of the workspace in `dir` and of each crate directly under it.
fn manifests(dir: &str) -> Vec<PathBuf> {
    let mut found = vec![repo_root().join(dir).join("Cargo.toml")];
    for entry in fs::read_dir(repo_root().join(dir)).expect("the crates are listed") {
        found.push(entry.expect("a crate").path().join("Cargo.toml"));
    }
    found.retain(|m| m.is_file());
    found
}

/// **Only a port names `beside-std`, and every port that reaches `libkern` does**: a native program
/// without `libkern`'s `mem*` links `compiler_builtins`' misplaced ones, and the ports' workspace
/// unifies features, so one port's naming it would hide another's omission. Cargo turns the feature
/// on only where a manifest names it, so no manifest a native program is built from may, but
/// `libkern`'s own, which defines it; a port reaching `libkern` by any path its lockfile records
/// names it on its own dependency, or on the workspace's that dependency inherits.
#[test]
fn only_a_port_names_beside_std_and_every_port_reaching_libkern_does() {
    let libkern = repo_root().join("userspace/libkern/Cargo.toml");
    let native: Vec<_> = manifests("userspace").into_iter().chain(manifests("third_party")).collect();
    assert!(native.len() > 50 && native.contains(&libkern), "the native manifests were found");
    for manifest in &native {
        let text = uncommented(&fs::read_to_string(manifest).expect("a manifest"));
        let named: Vec<&str> = text.lines().filter(|l| l.contains("beside-std")).collect();
        let allowed: &[&str] = if *manifest == libkern { &["beside-std = []"] } else { &[] };
        assert_eq!(named, allowed, "{} names `beside-std`", manifest.display());
    }
    let ports = repo_root().join("ports");
    let graph = lock_graph(&fs::read_to_string(ports.join("Cargo.lock")).expect("the ports' lockfile"));
    let workspace = uncommented(&fs::read_to_string(ports.join("Cargo.toml")).expect("the ports' workspace"));
    let mut reaching = 0;
    for manifest in manifests("ports").into_iter().filter(|m| m.parent() != Some(ports.as_path())) {
        let text = uncommented(&fs::read_to_string(&manifest).expect("a port's manifest"));
        let name = text.lines().find_map(|l| l.strip_prefix("name = \"")).and_then(|n| n.strip_suffix('"'));
        if !reaches(&graph, name.expect("a port's name"), "libkern") {
            continue;
        }
        reaching += 1;
        let mut declared = dependency(&text, "libkern");
        if declared.contains("workspace") {
            declared += &dependency(&workspace, "libkern");
        }
        assert!(
            declared.contains("\"beside-std\""),
            "{} reaches `libkern` with no `beside-std` on its dependency or the one it inherits: {declared:?}",
            manifest.display()
        );
    }
    assert!(reaching > 0, "a port reaching `libkern` was found");
}

/// The names of the `static`s a line of Rust declares, its comment aside: `'static` is a lifetime.
fn statics_declared(line: &str) -> Vec<&str> {
    let code = line.split("//").next().unwrap_or("");
    let mut names = Vec::new();
    let mut from = 0;
    while let Some(at) = code[from..].find("static").map(|i| i + from) {
        from = at + "static".len();
        let word = |c: char| c == '_' || c.is_alphanumeric();
        let after = &code[from..];
        if code[..at].chars().next_back().is_some_and(|c| c == '\'' || word(c)) || !after.starts_with(' ') {
            continue;
        }
        let after = after.trim_start();
        let after = after.strip_prefix("mut ").map_or(after, str::trim_start);
        let name = after.split(|c: char| !word(c)).next().unwrap_or("");
        if !name.is_empty() {
            names.push(name);
        }
    }
    names
}

/// **The crates a port takes beside `std` keep no state in statics**, but `libos`'s count for
/// `block_on`, each copy's own: a port holds two copies of `libkern` and `libos`, and state in one
/// is not in the other. The crates are every one of ours the ports' lockfile names, and every
/// `static` outside a test file is read, whatever its type: one not listed here with why it may stay
/// fails.
#[test]
fn the_crates_beside_std_keep_no_state_in_statics() {
    const KEPT: [(&str, &str); 5] = [
        ("libos/src/exec.rs UNWATCHED", "each copy's `block_on` counts its own polls"),
        ("libos/src/exec.rs VTABLE", "a table of functions, never written"),
        ("libos/src/exec.rs CLONE_VTABLE", "a table of functions, never written"),
        ("libos/src/exec.rs FOREIGN", "a test's, in `exec.rs`'s test module"),
        ("libkern/src/channel.rs CLOSED", "a test's, in `channel.rs`'s test module"),
    ];
    let userspace = repo_root().join("userspace");
    let lock = fs::read_to_string(repo_root().join("ports/Cargo.lock")).expect("the ports' lockfile");
    let crates: Vec<String> = lock_graph(&lock)
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| userspace.join(name).join("Cargo.toml").is_file())
        .collect();
    assert!(crates.iter().any(|c| c == "libui") && crates.len() >= 7, "our crates in the ports: {crates:?}");
    let mut files = Vec::new();
    for c in &crates {
        let mut dirs = vec![userspace.join(c).join("src")];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).expect("a source directory") {
                let path = entry.expect("a source entry").path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
    }
    let mut found = Vec::new();
    for path in &files {
        let shown = path.strip_prefix(&userspace).unwrap_or(path).display().to_string();
        if shown.contains("/tests") || shown.ends_with("tests.rs") || shown.contains("mock") {
            continue;
        }
        for line in fs::read_to_string(path).expect("a source file").lines() {
            found.extend(statics_declared(line).into_iter().map(|name| format!("{shown} {name}")));
        }
    }
    let kept: Vec<&str> = KEPT.iter().map(|(s, _)| *s).collect();
    let stale: Vec<_> = kept.iter().filter(|k| !found.iter().any(|f| f == *k)).collect();
    assert!(stale.is_empty(), "kept but not found, so the scan or the list has gone stale: {stale:?}");
    let unkept: Vec<_> = found.iter().filter(|f| !kept.contains(&f.as_str())).collect();
    assert!(unkept.is_empty(), "a static two copies would each keep, or one to list with why: {unkept:?}");
}
