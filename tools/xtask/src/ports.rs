//! `cargo xtask ports`: build the programs under `ports/`, which use `std`, with our toolchain named
//! by its path, and hold each binary to what the kernel's loader and `std`'s start need of its link.
//! Each port is a directory there holding one program of its name.

use std::fs;
use std::path::Path;

use crate::build::userspace_cargo;
use crate::{R, build_cache, repo_root, run};

const ET_EXEC: u16 = 2;
const EM_X86_64: u16 = 62;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PT_TLS: u32 = 7;
const PF_X: u32 = 1;

/// Build every port, then check each one's link.
pub(crate) fn cmd_ports() -> R<()> {
    crate::toolchain::cmd_toolchain()?;
    let root = repo_root();
    let ports = root.join("ports");
    let mut cargo = userspace_cargo();
    cargo.arg(format!("+{}", build_cache().join("toolchain").display()));
    cargo.args(["build", "--release", "--locked", "-Z", "build-std=std,panic_abort", "-Z", "json-target-spec"]);
    run(cargo.arg("--target").arg(root.join("userspace/x86_64-unknown-nitrox.json")).current_dir(&ports))?;
    for name in programs(&ports)? {
        let elf = fs::read(ports.join("target/x86_64-unknown-nitrox/release").join(&name))?;
        let linked = check_linked(&elf).map_err(|e| format!("ports/{name}: {e}"))?;
        println!(
            "xtask: ports/{name}: ET_EXEC, entry {:#x}, headers loaded, TLS {:#x} of {:#x} bytes ✓",
            linked.entry, linked.tls_file, linked.tls_mem
        );
    }
    Ok(())
}

/// The ports: each directory under `ports` with a `Cargo.toml`, by name.
fn programs(ports: &Path) -> R<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(ports)? {
        let path = entry?.path();
        if path.join("Cargo.toml").is_file() {
            names.push(path.file_name().ok_or("a port with no name")?.to_string_lossy().into_owned());
        }
    }
    names.sort();
    Ok(names)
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
    fn holds(&self, from: u64, len: u64) -> bool {
        from >= self.vaddr && from.saturating_add(len) <= self.vaddr.saturating_add(self.memsz)
    }
}

/// Check `elf` is a program the kernel's loader takes and whose start can find its TLS template:
/// a static `ET_EXEC` for x86_64, its entry in an executable segment, its ELF and program headers
/// loaded with the first segment (where `__ehdr_start` points), and a `PT_TLS` holding `std`'s
/// thread-locals, its template loaded for the start to copy.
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
    if !loads.iter().any(|s| s.holds(tls.vaddr, tls.filesz)) {
        return Err("its `PT_TLS` template is in no loaded segment".into());
    }
    Ok(Linked { entry, tls_file: tls.filesz, tls_mem: tls.memsz })
}

#[cfg(test)]
mod tests;
