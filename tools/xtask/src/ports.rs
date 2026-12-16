//! `cargo xtask ports`: build the programs under `ports/`, which use `std`, with our toolchain named
//! by its path, and hold each binary to what the kernel's loader and `std`'s start need of its link.
//! Each port is a member of the `ports` workspace, holding one program of its name.

use std::fs;
use std::path::{Path, PathBuf};

use crate::build::userspace_cargo;
use crate::{R, build_cache, repo_root, run};

const ET_EXEC: u16 = 2;
const EM_X86_64: u16 = 62;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PT_NOTE: u32 = 4;
const PT_TLS: u32 = 7;
const PF_X: u32 = 1;
const PHDR_SIZE: u64 = 56;

/// The kernel's loader's bounds, held to its source by a test: its page, the end of what a user
/// half maps, the stack it reserves below that, what the `PT_LOAD`s may claim in all, and the
/// largest image spawn takes. The pages it makes at load are bounded by the image's, and one more a
/// segment.
const PAGE: u64 = 4096;
const USER_MAP_END: u64 = 0x0000_8000_0000_0000 - PAGE;
const STACK_TOP: u64 = 0x0000_7FFF_FFFF_0000;
const STACK_SIZE: u64 = 8 * 1024 * 1024;
const MAX_LOAD_BYTES: u64 = 256 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 16_777_216;
const MAX_LOADS: u64 = 64;

/// **The crates the ports link from outside their workspace**, for our target, as `cargo tree -e
/// normal` must say: each has its licences in `assets/licenses`. Our own from `userspace/` are not
/// among them, as they carry none.
pub(crate) const CRATES: [(&str, &str); 30] = [
    ("ab_glyph", "0.2.32"),
    ("ab_glyph_rasterizer", "0.1.10"),
    ("adler2", "2.0.1"),
    ("base64", "0.23.1"),
    ("bytes", "1.12.2"),
    ("cfg-if", "1.0.5"),
    ("core_maths", "0.1.1"),
    ("getrandom", "0.4.4"),
    ("graviola", "0.4.6"),
    ("http", "1.6.0"),
    ("httparse", "1.10.1"),
    ("itoa", "1.0.19"),
    ("libm", "0.2.16"),
    ("log", "0.4.35"),
    ("miniz_oxide", "0.9.1"),
    ("once_cell", "1.21.4"),
    ("owned_ttf_parser", "0.25.1"),
    ("percent-encoding", "2.3.2"),
    ("rustls", "0.23.49"),
    ("rustls-graviola", "0.4.6"),
    ("rustls-pki-types", "1.16.0"),
    ("rustls-webpki", "0.103.17"),
    ("subtle", "2.6.1"),
    ("ttf-parser", "0.25.1"),
    ("untrusted", "0.9.0"),
    ("ureq", "3.6.0"),
    ("ureq-proto", "0.7.2"),
    ("utf8-zero", "0.8.1"),
    ("webpki-root-certs", "1.0.12"),
    ("zeroize", "1.9.2"),
];

/// Build every port and ripgrep, then check each one's link.
pub(crate) fn cmd_ports() -> R<()> {
    crate::toolchain::cmd_toolchain()?;
    let ports = repo_root().join("ports");
    let mut cargo = port_cargo("build");
    cargo.args(["--release", "--workspace"]);
    for small in SMALL {
        cargo.args(["--exclude", small]);
    }
    run(cargo.current_dir(&ports))?;
    let members = ports_in(&ports)?;
    for name in members.iter().filter(|name| !SMALL.contains(&name.as_str())) {
        let elf = read_program(&release_dir(), name)?;
        said_linked(&format!("ports/{name}"), &elf)?;
    }
    build_small()?;
    let linked = linked_by_ports(&ports, &members)?;
    if let Some(why) = differs("the ports link", "ports::CRATES", &linked, &CRATES) {
        return Err(why.into());
    }
    println!("xtask: the ports link {} crates from outside their workspace, as listed ✓", CRATES.len());
    build_ripgrep()
}

/// Build what every image ships from crates.io, `fetch` and ripgrep, as an image without the test
/// ports needs.
pub(crate) fn cmd_shipped() -> R<()> {
    crate::toolchain::cmd_toolchain()?;
    build_small()?;
    build_ripgrep()
}

/// **The ports built at `release-small`**, the workspace's profile for a program that must shrink:
/// `fetch`, a TLS client, is 3.9 MB at `release`, of the 4 MiB a spawn takes.
pub(crate) const SMALL: [&str; 1] = ["fetch"];

/// Where [`SMALL`]'s programs are built.
pub(crate) fn small_dir() -> PathBuf {
    repo_root().join("ports/target/x86_64-unknown-nitrox/release-small")
}

fn build_small() -> R<()> {
    let mut cargo = port_cargo("build");
    cargo.args(["--profile", "release-small"]);
    for small in SMALL {
        cargo.args(["-p", small]);
    }
    run(cargo.current_dir(repo_root().join("ports")))?;
    for name in SMALL {
        let elf = read_program(&small_dir(), name)?;
        said_linked(&format!("ports/{name} at release-small ({} bytes)", elf.len()), &elf)?;
    }
    Ok(())
}

/// `cargo <sub>` by our toolchain for the ports, `--locked`, for our target.
fn port_cargo(sub: &str) -> std::process::Command {
    let mut cargo = userspace_cargo();
    cargo.arg(format!("+{}", build_cache().join("toolchain").display())).arg(sub);
    cargo.args(["--locked", "-Z", "build-std=std,panic_abort", "-Z", "json-target-spec", "--target"]).arg(target());
    cargo
}

/// The crates the workspace at `ports` links for our target, its own `members` left out.
fn linked_by_ports(ports: &Path, members: &[String]) -> R<Vec<(String, String)>> {
    let mut tree = userspace_cargo();
    tree.arg(format!("+{}", build_cache().join("toolchain").display()));
    tree.args(["-Z", "json-target-spec", "tree", "--locked", "--offline", "--workspace", "-e", "normal"]);
    let out = tree.args(["--prefix", "none", "--target"]).arg(target()).current_dir(ports).output()?;
    if !out.status.success() {
        return Err(format!("cargo tree of the ports failed: {}", String::from_utf8_lossy(&out.stderr)).into());
    }
    Ok(outside(&String::from_utf8_lossy(&out.stdout), members, &repo_root().join("userspace")))
}

/// The crates `tree` lists that are neither a member nor ours from `userspace`, whose path a line
/// names after its version. A `third_party/` crate is a path source too, and stays: its licences
/// ship.
fn outside(tree: &str, members: &[String], userspace: &Path) -> Vec<(String, String)> {
    let ours = |line: &str| {
        let path = line.split_once(" (").and_then(|(_, rest)| rest.split_once(')')).map(|(path, _)| path);
        path.is_some_and(|p| Path::new(p).starts_with(userspace))
    };
    let kept: String = tree.lines().filter(|line| !ours(line)).map(|line| format!("{line}\n")).collect();
    listed(&kept).into_iter().filter(|(name, _)| !members.contains(name)).collect()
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

/// How the crates `what` (`rg links`) differ from `expected`, the list named `list`, if they do.
fn differs(what: &str, list: &str, linked: &[(String, String)], expected: &[(&str, &str)]) -> Option<String> {
    let expected: Vec<(String, String)> = expected.iter().map(|&(n, v)| (n.to_string(), v.to_string())).collect();
    let say = |c: &(String, String)| format!("{} {}", c.0, c.1);
    let extra: Vec<String> = linked.iter().filter(|c| !expected.contains(c)).map(say).collect();
    let missing: Vec<String> = expected.iter().filter(|c| !linked.contains(c)).map(say).collect();
    (!extra.is_empty() || !missing.is_empty())
        .then(|| format!("{what} {extra:?} past `{list}`, and not {missing:?} of it"))
}

fn build_ripgrep() -> R<()> {
    ripgrep::build(&build_cache().join("toolchain"), &target())?;
    let elf = fs::read(ripgrep::program()).map_err(|e| format!("ripgrep: no `rg` after its install: {e}"))?;
    said_linked(&format!("ripgrep {}", ripgrep::VERSION), &elf)?;
    let crates = ripgrep::CRATES.len();
    println!(
        "xtask: ripgrep {}: its lockfile as published but `ignore`, its {crates} crates as listed ✓",
        ripgrep::VERSION
    );
    Ok(())
}

fn target() -> PathBuf {
    repo_root().join("userspace/x86_64-unknown-nitrox.json")
}

/// Check `elf`'s link, and say what it is.
fn said_linked(name: &str, elf: &[u8]) -> R<()> {
    let linked = check_linked(elf).map_err(|e| format!("{name}: {e}"))?;
    println!(
        "xtask: {name}: ET_EXEC, entry {:#x}, headers loaded, TLS {:#x} of {:#x} bytes, stdio note ✓",
        linked.entry, linked.tls_file, linked.tls_mem
    );
    Ok(())
}

/// Where the ports' programs are built.
pub(crate) fn release_dir() -> PathBuf {
    repo_root().join("ports/target/x86_64-unknown-nitrox/release")
}

/// The ports in the workspace at `dir`: the members its manifest names, which are what cargo builds,
/// whatever else lies there.
fn ports_in(dir: &Path) -> R<Vec<String>> {
    members(&fs::read_to_string(dir.join("Cargo.toml"))?)
}

/// The program `name` built in `release`.
fn read_program(release: &Path, name: &str) -> R<Vec<u8>> {
    let path = release.join(name);
    fs::read(&path).map_err(|e| format!("ports/{name}: no program at {}: {e}", path.display()).into())
}

/// The members a workspace manifest's `members = [..]` names.
fn members(manifest: &str) -> R<Vec<String>> {
    let at = manifest.lines().position(|l| l.trim_start().starts_with("members")).ok_or("no `members`")?;
    let list: String = manifest.lines().skip(at).collect::<Vec<_>>().join("\n");
    let list = &list[..list.find(']').ok_or("an unclosed `members`")?];
    Ok(list.split('"').skip(1).step_by(2).map(String::from).collect())
}

/// A program's link, as far as the checks read it.
#[derive(Debug, PartialEq)]
struct Linked {
    entry: u64,
    tls_file: u64,
    tls_mem: u64,
}

/// One program header's fields the checks read.
struct Segment {
    kind: u32,
    flags: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
    memsz: u64,
}

impl Segment {
    /// Whether `[from, from + len)` lies in the bytes the loader copies from the file, not in the
    /// zeroed rest of `memsz`.
    fn holds(&self, from: u64, len: u64) -> bool {
        from >= self.vaddr && from.saturating_add(len) <= self.vaddr.saturating_add(self.filesz)
    }

    /// The pages the loader maps for it, or none if they leave the user half.
    fn pages(&self) -> Option<(u64, u64)> {
        let end = self.vaddr.checked_add(self.memsz)?.checked_add(PAGE - 1)? & !(PAGE - 1);
        (end <= USER_MAP_END).then_some((self.vaddr & !(PAGE - 1), end))
    }
}

/// Why the kernel's loader would refuse `loads` from an image of `len` bytes, held as it holds them.
fn refused_by_loader(len: u64, loads: &[&Segment]) -> Option<String> {
    if len > MAX_IMAGE_BYTES {
        return Some(format!("{len} bytes, past the {MAX_IMAGE_BYTES} a spawn takes"));
    }
    let (mut mapped, mut claimed) = (vec![(STACK_TOP - STACK_SIZE, STACK_TOP)], 0);
    let (mut file_pages, mut segments) = (0, 0);
    for s in loads {
        let at = s.vaddr;
        if s.vaddr % PAGE != s.offset % PAGE {
            return Some(format!("its segment at {at:#x} is not page-congruent with its offset {:#x}", s.offset));
        }
        if s.filesz > s.memsz || s.offset.saturating_add(s.filesz) > len {
            return Some(format!("its segment at {at:#x} has more file bytes than its memory or its file"));
        }
        let Some((start, end)) = s.pages() else {
            return Some(format!("its segment at {at:#x} leaves the user half"));
        };
        claimed += end - start;
        if claimed > MAX_LOAD_BYTES {
            return Some(format!("its segments claim more than {MAX_LOAD_BYTES} bytes"));
        }
        segments += 1;
        if segments > MAX_LOADS {
            return Some(format!("it has more than {MAX_LOADS} loadable segments"));
        }
        if s.filesz > 0 {
            file_pages += ((s.vaddr + s.filesz).div_ceil(PAGE) * PAGE - start) / PAGE;
        }
        if file_pages > len.div_ceil(PAGE) + segments {
            return Some(format!("its segments' file bytes fill more pages than its {len} bytes hold"));
        }
        if mapped.iter().any(|&(from, to)| start < to && from < end) {
            return Some(format!("its segment at {at:#x} shares a page with another, or the stack"));
        }
        mapped.push((start, end));
    }
    None
}

/// Check `elf` is a program the kernel's loader takes and whose start can find its TLS template:
/// a static `ET_EXEC` for x86_64 whose segments the loader maps, its entry in an executable
/// segment's file bytes, its ELF and program headers loaded with the first segment (where
/// `__ehdr_start` points), and a `PT_TLS` holding `std`'s thread-locals, its template in the bytes a
/// segment loads from the file, for the start to copy.
fn check_linked(elf: &[u8]) -> Result<Linked, String> {
    let u16_at = |at: usize| elf.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |at: usize| elf.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let u64_at = |at: usize| elf.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
    if elf.get(..6) != Some(b"\x7fELF\x02\x01") {
        return Err("not a 64-bit little-endian ELF".into());
    }
    let truncated = || "truncated".to_string();
    let (kind, machine) = (u16_at(16).ok_or_else(truncated)?, u16_at(18).ok_or_else(truncated)?);
    if machine != EM_X86_64 {
        return Err(format!("machine {machine}, not x86_64"));
    }
    if kind != ET_EXEC {
        return Err(format!("type {kind}, not ET_EXEC: the kernel's loader takes no position-independent program"));
    }
    let entry = u64_at(24).ok_or_else(truncated)?;
    let phoff = u64_at(32).ok_or_else(truncated)?;
    let (phentsize, phnum) = (u16_at(54).ok_or_else(truncated)? as u64, u16_at(56).ok_or_else(truncated)? as u64);
    if phentsize != PHDR_SIZE {
        return Err(format!("program headers of {phentsize} bytes: the loader reads them as {PHDR_SIZE}"));
    }
    let mut segments = Vec::new();
    for i in 0..phnum {
        let at = usize::try_from(phoff + i * phentsize).map_err(|_| truncated())?;
        segments.push(Segment {
            kind: u32_at(at).ok_or_else(truncated)?,
            flags: u32_at(at + 4).ok_or_else(truncated)?,
            offset: u64_at(at + 8).ok_or_else(truncated)?,
            vaddr: u64_at(at + 16).ok_or_else(truncated)?,
            filesz: u64_at(at + 32).ok_or_else(truncated)?,
            memsz: u64_at(at + 40).ok_or_else(truncated)?,
        });
    }
    if segments.iter().any(|s| s.kind == PT_INTERP || s.kind == PT_DYNAMIC) {
        return Err("dynamically linked: the kernel's loader takes a static program".into());
    }
    let loads: Vec<&Segment> = segments.iter().filter(|s| s.kind == PT_LOAD).collect();
    if let Some(refusal) = refused_by_loader(elf.len() as u64, &loads) {
        return Err(format!("the kernel's loader refuses it: {refusal}"));
    }
    if !loads.first().is_some_and(|first| first.offset == 0 && first.filesz >= phoff + phnum * phentsize) {
        return Err("its ELF and program headers are not loaded, so `__ehdr_start` finds no `PT_TLS`".into());
    }
    if !loads.iter().any(|s| s.flags & PF_X != 0 && s.holds(entry, 1)) {
        return Err(format!("its entry {entry:#x} is in no executable segment: is `_start` linked?"));
    }
    let tls = segments.iter().find(|s| s.kind == PT_TLS).ok_or("no `PT_TLS`")?;
    if tls.memsz == 0 {
        return Err("an empty `PT_TLS`: `std`'s thread-locals never reached the link".into());
    }
    let carries = |s: &&Segment| s.holds(tls.vaddr, tls.filesz) && tls.offset == s.offset + (tls.vaddr - s.vaddr);
    if !loads.iter().any(carries) {
        return Err("its `PT_TLS` template is not in the file bytes of a loaded segment".into());
    }
    if !carries_stdio_note(elf, &segments) {
        return Err("no `stdio: bytes` note: every program `std` links carries one".into());
    }
    Ok(Linked { entry, tls_file: tls.filesz, tls_mem: tls.memsz })
}

/// Whether a `PT_NOTE` of `elf` holds the note `std` marks a program with: `Nitrox`'s type 1,
/// `bytes` (`docs/spec/program-notes.md`), among any others.
fn carries_stdio_note(elf: &[u8], segments: &[Segment]) -> bool {
    let notes = segments.iter().filter(|s| s.kind == PT_NOTE);
    notes.filter_map(|s| elf.get(s.offset as usize..s.offset.saturating_add(s.filesz) as usize)).any(|mut at| {
        while let Some(head) = at.get(..12) {
            let word = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap()) as usize;
            let (namesz, descsz, kind) = (word(0), word(4), word(8));
            let desc_at = 12 + namesz.next_multiple_of(4);
            let (Some(name), Some(desc)) = (at.get(12..12 + namesz), at.get(desc_at..desc_at + descsz)) else {
                return false;
            };
            if (name, kind, desc) == (b"Nitrox\0".as_slice(), 1, b"bytes".as_slice()) {
                return true;
            }
            at = at.get(desc_at + descsz.next_multiple_of(4)..).unwrap_or_default();
        }
        false
    })
}

pub(crate) mod ripgrep;

#[cfg(test)]
mod tests;
