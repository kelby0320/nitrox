//! The shell while programs that speak bytes run: idle while they are, feeding the head of a
//! pipeline as it reads, stopping them at `Ctrl-C` whenever it comes, and refusing a program whose
//! notes it cannot read.

use super::bytes::{find, plain, zero};
use super::std_programs::{Given, Sampled, failed, run_given};
use super::*;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;
use libos::Notify;

/// Ten messages fed: more than a pipe holds while a program that writes as it reads waits to write.
const BIG: &str = "/system/e-big.txt";
/// More program headers than the shell reads.
const WIDE: &str = "/system/e-wide.elf";
/// A note larger than the shell reads.
const NOTED: &str = "/system/e-noted.elf";

/// What nxsh's prompt is typed, a command a line; what each must show before the next, and what it
/// must not.
const TYPED: &[(&str, &[&str], &[&str])] = &[
    // Sampled from its stderr to its output: the shell waits, idle.
    ("std-child wait 1500", &["std-child: waited 1500 ms"], &[]),
    ("/system/e-wide.elf", &["more program headers than nxsh reads"], &[]),
    ("/system/e-noted.elf", &["a note larger than nxsh reads"], &[]),
    // `Ctrl-C` comes as its stderr is shown, in the exchange that shows it.
    ("std-child wait 4000", &["std-child: waits 4000 ms"], &["waited 4000"]),
    // And while the shell feeds a program that reads none of it.
    ("open /system/e-big.txt | std-child wait 4001", &["std-child: waits 4001 ms"], &["waited 4001"]),
    // A program that writes as it reads, fed more than the pipes hold.
    ("open /system/e-big.txt | std-stdin", &["read 99 bytes: 0399", "stdin is a terminal: false"], &[]),
    ("1 + 1", &["\n2\n"], &[]),
];

/// An ELF64 header whose `count` program headers follow it.
fn elf(count: u16) -> Vec<u8> {
    let mut h = alloc::vec![0u8; 64];
    h[..8].copy_from_slice(b"\x7fELF\x02\x01\x01\x00");
    h[16..18].copy_from_slice(&2u16.to_le_bytes());
    h[18..20].copy_from_slice(&0x3eu16.to_le_bytes());
    h[20..24].copy_from_slice(&1u32.to_le_bytes());
    h[32..40].copy_from_slice(&64u64.to_le_bytes());
    h[52..54].copy_from_slice(&64u16.to_le_bytes());
    h[54..56].copy_from_slice(&56u16.to_le_bytes());
    h[56..58].copy_from_slice(&count.to_le_bytes());
    h
}

fn wide() -> Vec<u8> {
    let mut f = elf(65);
    f.resize(64 + 65 * 56, 0);
    f
}

fn noted() -> Vec<u8> {
    let mut f = elf(1);
    let mut header = [0u8; 56];
    header[..4].copy_from_slice(&4u32.to_le_bytes());
    header[8..16].copy_from_slice(&120u64.to_le_bytes());
    header[32..40].copy_from_slice(&5000u64.to_le_bytes());
    f.extend_from_slice(&header);
    f.resize(120 + 5000, 0);
    f
}

/// **The shell waits on programs that speak bytes without spinning, feeds the head of a pipeline as
/// it reads, stops them at `Ctrl-C` whenever it comes, and refuses a program whose notes it cannot
/// read**: nxsh's prompt typed at, at a terminal boot-probe plays, the machine sampled meanwhile.
pub(super) fn the_shell_waits_feeds_and_stops_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>) -> bool {
    const WHAT: &[u8] = b"the shell waits idle, feeds as a program reads, and stops it at Ctrl-C";
    let Some(notify) = notify else { return words::verdict_line(WHAT, Some(b"no notifications")) };
    let big: Vec<u8> = (0..400).flat_map(|i: u32| alloc::format!("{i:04}{}\n", "x".repeat(95)).into_bytes()).collect();
    let files = [(BIG, big), (WIDE, wide()), (NOTED, noted())];
    if files.iter().any(|(path, bytes)| libfs::write(root, path, bytes).is_err()) {
        return words::verdict_line(WHAT, Some(b"its files were not written"));
    }
    let lines: Vec<Vec<u8>> = TYPED.iter().map(|(line, ..)| [line.as_bytes(), b"\r"].concat()).collect();
    let keys: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
    let sampled =
        Sampled { from: b"std-child: waits 1500 ms", to: b"std-child: waited 1500 ms", busy: Cell::new((0, 0)) };
    let given = Given {
        terminal: Some(&[]),
        keys: Some(&keys),
        interrupt_at: &[b"std-child: waits 4000 ms", b"std-child: waits 4001 ms"],
        sampled: Some(&sampled),
        ..Given::default()
    };
    let env = super::std_io::env_of(&[("PWD", "/system"), ("HOME", "/system")], &["/bin"]);
    let ran = run_given(root, notify, ("/bin/nxsh", &["nxsh"], &env), &given, None, zero);
    let removed = files.iter().all(|(path, _)| libfs::remove_entry(root, path).is_ok());
    let Some(mut ran) = ran else { return words::verdict_line(WHAT, Some(b"nxsh did not start")) };
    ran.out = plain(&ran.screen);
    // Each line's own failure, so one says nothing of the next.
    let mut why: Vec<String> = Vec::new();
    let (screen, mut at) = (&ran.out, 0);
    for (i, (line, shows, hides)) in TYPED.iter().enumerate() {
        let Some(start) = find(&screen[at..], line.as_bytes()).map(|p| at + p + line.len()) else {
            why.push(alloc::format!("`{line}` never typed"));
            break;
        };
        let next = TYPED.get(i + 1).and_then(|(l, ..)| find(&screen[start..], l.as_bytes())).map(|p| start + p);
        let shown = &screen[start..next.unwrap_or(screen.len())];
        why.extend(
            shows.iter().filter(|s| find(shown, s.as_bytes()).is_none()).map(|s| alloc::format!("not shown: {s}")),
        );
        why.extend(hides.iter().filter(|s| find(shown, s.as_bytes()).is_some()).map(|s| alloc::format!("shown: {s}")));
        at = start;
    }
    // A shell that spins keeps a CPU busy at every look; one that waits leaves the CPUs to whatever
    // else runs, which on a desktop machine is busy at many looks, but not at nine in ten.
    let (busy, looks) = sampled.busy.get();
    Line::new()
        .s(b"boot-probe: the shell waiting: busy at ")
        .u(busy.into())
        .s(b" of ")
        .u(looks.into())
        .s(b" looks")
        .end();
    if looks < 10 || busy * 10 >= looks * 9 {
        why.push(alloc::format!("busy at {busy} of {looks} looks while it waited"));
    }
    if !ran.ours {
        why.push(String::from("nxsh did not end 0 at Ctrl-D"));
    }
    if !removed {
        why.push(String::from("its files were not removed"));
    }
    match why.is_empty() {
        true => words::verdict_line(WHAT, None),
        false => failed(WHAT, why.join("; ").as_bytes(), &ran),
    }
}
