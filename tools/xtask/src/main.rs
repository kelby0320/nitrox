//! Nitrox build orchestrator.
//!
//! `cargo xtask help` lists its commands.
//!
//! **Host tooling, and the kernel's rules do not reach it.** What applies here is written down in
//! `tools/CLAUDE.md`: the bar a host dependency clears, and why the checked-in lockfile pins it.

use std::collections::BTreeMap;
use std::env;
use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod bench;
mod build;
mod checks;
mod desktop;
mod diag;
mod files;
mod gates;
mod guest_input;
mod help;
mod host_test;
mod image;
mod licences;
mod live_image;
mod manual;
mod miri;
mod mouse_trace;
mod net_peers;
mod nic;
mod ports;
mod preview;
mod qemu;
mod qmp;
mod render;
mod rootfs;
mod screen;
mod scsi_trace;
mod session;
mod shot;
mod syscall_counts;
mod throughput;
mod tls_peers;
mod toolchain;
mod usb;

use bench::*;
use build::*;
use checks::*;
use desktop::*;
use diag::*;
use files::read_text;
use gates::*;
use guest_input::*;
use host_test::*;
use image::*;
use live_image::*;
use manual::*;
use net_peers::*;
use nic::*;
use preview::*;
use qemu::*;
use qmp::*;
use render::*;
use rootfs::*;
use screen::*;
use session::*;
use shot::*;
use throughput::*;
use usb::*;

/// The kernel console's glyphs and layout, compiled here by path so that `check-fbcon` reads a
/// screendump back with the code the kernel drew it with; `super::glyphs` is this crate's root
/// here.
#[path = "../../../kernel/src/fbcon/glyphs.rs"]
#[allow(dead_code, reason = "the kernel's module, of which the gates use the screen-reading half")]
mod glyphs;
#[path = "../../../kernel/src/fbcon/text.rs"]
#[allow(dead_code, reason = "the kernel's module, of which the gates use the screen-reading half")]
mod text;

/// Limine version we build against; bump it with any change to `kernel/src/limine.rs`.
const LIMINE_VERSION: &str = "v12.2.0";

/// Total boot-disk size, in MiB: the EFI System Partition ([`ESP_SIZE_MIB`]) and the ext4 root.
const IMAGE_SIZE_MIB: u64 = 128;
/// The EFI System Partition size: comfortably above the FAT32 minimum, so `mformat -F` is
/// valid.
const ESP_SIZE_MIB: u64 = 48;

/// Smallest FAT32 this tooling builds: below about this many MiB `mformat` refuses the geometry.
const FAT32_MIN_MIB: u64 = 33;

/// **A framed window's chrome, as the gates aim at it**: `libui::widget`'s geometry, copied on
/// purpose so a gate cannot agree with a toolkit that stopped drawing where it says. `libui`'s
/// tests pin the other side as literals (`the_title_buttons_land_where_the_gates_aim`,
/// `dialog_buttons_land_where_the_constants_say`). The browser's metrics are [`browser`].
mod chrome {
    /// A title bar's height, its bottom rule included (`libui::widget::TITLE_BAR_H`).
    pub const TITLE_BAR_H: i32 = 31;
    /// How far below a window's top edge its title bar is aimed at: the middle of the bar's
    /// face.
    pub const TITLE_Y: i32 = 16;
    /// How far left of a window's right edge the **close** button's centre is: the border, five of
    /// padding, and half of a 23-pixel button.
    pub const CLOSE_X: i32 = 18;
    /// The **maximise** button's, one button and one 9-pixel gap further left.
    pub const MAXIMISE_X: i32 = 50;
    /// The **minimise** button's, one more further.
    pub const MINIMISE_X: i32 = 82;
    /// How far right of a window's left edge its content starts: the border, and no frame.
    pub const CONTENT_X: i32 = 1;
    /// A tab strip's height (`libui::widget::TAB_STRIP_H`). **Kept though no aim reads it**: a test
    /// compares it, so the next aim starts from a checked number.
    #[allow(dead_code, reason = "read only by the test that holds it to the toolkit's")]
    pub const TAB_STRIP_H: i32 = 30;
    /// One tab's height (`TAB_H`); [`TAB_TOP`] is the strip's padding above it.
    pub const TAB_H: i32 = 24;
    /// See [`TAB_H`].
    pub const TAB_TOP: i32 = 5;
    /// One tab's width (`TAB_W`): fixed, so a gate can aim at tab `n`.
    pub const TAB_W: i32 = 120;
    /// The strip's padding before its first tab (`TAB_SIDE`).
    pub const TAB_SIDE: i32 = 6;
    /// From one tab's left edge to the next's (`TAB_PITCH`): a tab and the pixel between them.
    pub const TAB_PITCH: i32 = 121;
    /// **A `libui` dialog's size and its two buttons' centres** (`DIALOG_W`, `DIALOG_H`,
    /// `DIALOG_LEFT_CX`, `DIALOG_RIGHT_CX`, `DIALOG_BUTTON_CY`): the editor's confirmation and the
    /// shell's waiting dialog.
    pub const DIALOG_W: i32 = 340;
    /// See [`DIALOG_W`].
    pub const DIALOG_H: i32 = 132;
    /// See [`DIALOG_W`]: the left button's centre — discard, End anyway.
    pub const DIALOG_LEFT_CX: i32 = 89;
    /// See [`DIALOG_W`]: the right button's centre — keep editing, Cancel.
    pub const DIALOG_RIGHT_CX: i32 = 250;
    /// See [`DIALOG_W`]: both buttons' vertical centre.
    pub const DIALOG_BUTTON_CY: i32 = 106;
    /// How far in from the screen's right edge the power button is aimed at (`POWER_W` / 2).
    pub const POWER_FROM_RIGHT: i32 = 17;
}

/// **The file browser's own chrome, as the gates aim at it**: `nxfiles`'s metrics, copied for
/// [`chrome`]'s reason and read out of its source by a test, as that bare-target crate cannot be
/// linked.
mod browser {
    /// The sidebar's width (`nxfiles::SIDEBAR_W`).
    pub const SIDEBAR_W: i32 = 132;
    /// The margin around it (`nxfiles::SIDEBAR_PAD`): the sidebar runs to the window's edge.
    pub const SIDEBAR_PAD: i32 = 0;
    /// The path strip's height (`nxfiles::PATH_H`).
    pub const PATH_H: i32 = 24;
    /// A listing row's height (`nxfiles::ROW_H`).
    pub const ROW_H: i32 = 25;
    /// The column header above the rows (`nxfiles::HEADER_H`).
    pub const HEADER_H: i32 = 25;
    /// The menu bar above the path strip (`nxfiles::MENU_BAR_H`).
    pub const MENU_BAR_H: i32 = 24;
    /// The Drives heading below the places (`nxfiles::DRIVES_HEADING_H`, a row's height).
    pub const DRIVES_HEADING_H: i32 = ROW_H;
}

/// **The editor's chooser, as the gates aim at it**: `nxedit::CHOOSER_KEY`, the key its dialog's
/// elements are numbered from; a test keeps the copy honest.
mod editor {
    /// The chooser's key base (`nxedit::CHOOSER_KEY`).
    pub const CHOOSER_KEY: u64 = 200;
    /// Its Up button's key, as `libui::chooser::view` numbers it.
    pub const CHOOSER_UP_KEY: u64 = CHOOSER_KEY + 7;
}

// The demo login, a test fixture and **not a secret**: the image stores only the one-way PBKDF2
// verifier of `DEMO_PASSWORD`, and a fixed `DEMO_SALT` keeps the image build reproducible.
const DEMO_USER: &str = "alice";
const DEMO_PASSWORD: &str = "correct horse battery staple";
const DEMO_HOME: &str = "/home/alice";
/// A second account `test-interactive` adds, logs in as, and removes.
const BOB_PASSWORD: &str = "bob's first password";
/// What bob changes his password to.
const BOB_NEW_PASSWORD: &str = "bob's second password";
/// A second copy that does not match the first, typed once to be refused.
const BOB_MISTYPED_PASSWORD: &str = "bob's second pasword";
/// The wrong password `test-interactive` types at the login prompt, before the right one.
const LOGIN_WRONG_PASSWORD: &str = "wrong-password";
/// Typed at the password prompt after a `Ctrl-C` at `nitrox login:`.
const AFTER_INTERRUPT_PASSWORD: &str = "after-interrupt";
/// The wrong password it types at `with`'s prompt, in step 20b.
const WITH_WRONG_PASSWORD: &str = "not-the-password-4271";
/// **Every password `test-interactive` types**, none of which may appear in what the guest prints:
/// each is typed with echo off, and a copy on the console is a copy in every log.
const TYPED_PASSWORDS: &[&str] = &[
    DEMO_PASSWORD,
    LOGIN_WRONG_PASSWORD,
    AFTER_INTERRUPT_PASSWORD,
    WITH_WRONG_PASSWORD,
    BOB_PASSWORD,
    BOB_NEW_PASSWORD,
    BOB_MISTYPED_PASSWORD,
];

/// The greeter's window, `GREETER_W`×`GREETER_H`: **this file's own copy** of
/// `desktop-session-mgr`'s pair, which `the_gates_greeter_size_is_the_greeters_own` reads out of
/// that crate's source and compares.
const GREETER: (u32, u32) = (340, 141);

/// The `font_px` the staged `theme.toml` carries, **deliberately not the built-in 13**: a gate
/// asserting the default passes with the wire cut, while this can only have come from the file.
const THEME_FONT_PX: u8 = 12;

/// Where the staged wallpaper goes, **as the session sees it** (`/home` is the user's home).
const WALLPAPER_PATH: &str = "/home/wallpaper.png";

/// The size the staged wallpaper is cropped to, **deliberately not the screen's**: a picture the
/// size of the screen would let a shell that never decoded anything report the right numbers. 16:10
/// filled into 1360x768 draws `1360x850 at 0,-41` where fit leaves side bars, so the drawn half
/// tells fit from fill only because the gate's screen is not this shape.
const WALLPAPER_W: u32 = 1920;
/// See [`WALLPAPER_W`]. 16:10, which the gate's 1360x768 is not.
const WALLPAPER_H: u32 = 1200;

/// The folders staged under the demo home, which `libfs::HOME_FOLDERS` names too (held by
/// `check-login`).
const HOME_FOLDERS: &[&str] = &["Documents", "Downloads", "Pictures"];

/// The photograph the wallpaper is cropped from (`assets/wallpapers/README.md`).
const WALLPAPER_ASSET: &str = "assets/wallpapers/scuba-divers.png";
const DEMO_SALT: [u8; 8] = [0x9e, 0x3f, 0xa2, 0x5c, 0x71, 0x0b, 0xd4, 0x86];

type R<T> = Result<T, Box<dyn Error>>;

/// What to compile into the kernel: selects the cargo feature; userspace binaries are
/// feature-less.
#[derive(Clone, Copy, PartialEq)]
enum BuildMode {
    /// Production boot: straight to userspace, no demos.
    Normal,
    /// `--selftest`: compile + run the boot self-tests / demos, then drop to eshell.
    Selftest,
    /// `test-qemu`: `Selftest` plus the `isa-debug-exit` verdict path (`test-harness` feature).
    TestHarness,
    /// `check-input --no-ps2-irq`: [`TestHarness`](Self::TestHarness) plus the kernel's
    /// `no-ps2-irq`, so the tick-driven `ps2::poll` sweep is the only path.
    TestHarnessNoPs2Irq,
    /// `bench-compose`: [`TestHarness`](Self::TestHarness) with `compose-bench` declared **instead
    /// of** `boot-probe`: a measurement needs the screen to itself, and `boot-probe` fires the
    /// verdict, which would stop a bench declared after it.
    Bench,
    /// `check-fbcon`: [`Normal`](Self::Normal) userspace over a kernel built with `fbcon-gate`,
    /// which holds the screen still at two moments and panics on F10: a sampling gate needs frames
    /// that hold, and a machine that stops after userspace has drawn.
    FbconGate,
    /// `syscall-counts`: [`Normal`](Self::Normal) userspace over a kernel built with
    /// `syscall-counts`, which writes every process's counts at each spawn and exit.
    SyscallCounts,
}

impl BuildMode {
    /// The mode's test feature, as the **kernel** takes it; `nxterm` takes `test-harness` alone.
    fn features(self) -> Option<&'static str> {
        match self {
            BuildMode::Normal | BuildMode::FbconGate | BuildMode::SyscallCounts => None,
            BuildMode::Selftest => Some("selftest"),
            BuildMode::TestHarness | BuildMode::TestHarnessNoPs2Irq | BuildMode::Bench => Some("test-harness"),
        }
    }

    /// Whether the image carries **test data**: the `test` package, the probe's declaration and
    /// binds.
    fn stages_test_data(self) -> bool {
        self.features().is_some()
    }

    /// Whether this is a harness build; a predicate, as a new variant was once missed at a
    /// `matches!` site.
    fn is_test_harness(self) -> bool {
        matches!(self, BuildMode::TestHarness | BuildMode::TestHarnessNoPs2Irq | BuildMode::Bench)
    }

    /// The same, for the **kernel**, which has one feature userspace does not. No userspace crate
    /// takes `features()`: it would make that program differ between images.
    fn kernel_features(self) -> Option<&'static str> {
        match self {
            BuildMode::TestHarnessNoPs2Irq => Some("test-harness,no-ps2-irq"),
            BuildMode::FbconGate => Some("fbcon-gate"),
            BuildMode::SyscallCounts => Some("syscall-counts"),
            other => other.features(),
        }
    }
}

/// **The commit this tree was built from**, as the running system shows it: `git rev-parse
/// --short=12 HEAD`, `-dirty` when a tracked file differs, `unknown` outside a repository.
fn build_commit() -> String {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(repo_root())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let Some(head) = git(&["rev-parse", "--short=12", "HEAD"]).filter(|h| !h.is_empty()) else {
        return String::from("unknown");
    };
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    if dirty { format!("{head}-dirty") } else { head }
}

/// The line the kernel logs first on every boot, naming the commit this process built it from.
fn built_from_line() -> String {
    format!("nitrox: built from {}", env::var(COMMIT_ENV).unwrap_or_else(|_| String::from("unknown")))
}

/// The environment variable [`build_commit`]'s answer reaches every build through (`option_env!` in
/// the kernel and `nxsh`).
const COMMIT_ENV: &str = "NITROX_COMMIT";

/// `present` with each of `kegs` **appended** unless already on it: a host's own tool wins.
fn path_with_kegs(present: &std::ffi::OsStr, kegs: &[PathBuf]) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = env::split_paths(present).collect();
    for keg in kegs {
        if !dirs.contains(keg) {
            dirs.push(keg.clone());
        }
    }
    env::join_paths(&dirs).ok()
}

/// Homebrew's keg-only `mke2fs` and `sfdisk`, which the build calls by name, on children's PATH.
fn add_keg_only_tools_to_path() {
    let kegs: Vec<PathBuf> = ["/opt/homebrew/opt", "/usr/local/opt"]
        .iter()
        .flat_map(|p| ["e2fsprogs", "util-linux"].iter().map(move |f| PathBuf::from(format!("{p}/{f}/sbin"))))
        .filter(|d| d.is_dir())
        .collect();
    let present = env::var_os("PATH").unwrap_or_default();
    if let Some(joined) = path_with_kegs(&present, &kegs) {
        // SAFETY: single-threaded at this point; nothing reads the environment concurrently.
        unsafe { env::set_var("PATH", joined) };
    }
}

fn main() -> ExitCode {
    // Run by an edit hook, outside `cargo`: before anything that needs `CARGO_MANIFEST_DIR`.
    if env::args().nth(1).as_deref() == Some("hook-comments") {
        return comments::hook_main();
    }
    // Set once, for every child: each cargo this process runs inherits it.
    // SAFETY: single-threaded at this point; nothing reads the environment concurrently.
    unsafe { env::set_var(COMMIT_ENV, build_commit()) };
    add_keg_only_tools_to_path();
    let mut args = env::args().skip(1);
    let cmd = args.next();
    let rest: Vec<String> = args.collect();

    // `--selftest` compiles + runs the boot self-tests / demos.
    let selftest = rest.iter().any(|a| a == "--selftest");
    // `--no-ps2-irq` (check-input only): the tick-driven recovery sweep is the only input path.
    let no_ps2_irq = rest.iter().any(|a| a == "--no-ps2-irq");
    // `--usb`: no i8042 and a USB keyboard and mouse, so a key that arrives came through USB.
    let usb = rest.iter().any(|a| a == "--usb");
    // `--grab` (interactive `qemu` only): the QEMU window takes the host's pointer and keyboard.
    let grab = rest.iter().any(|a| a == "--grab");
    let live = rest.iter().any(|a| a == "--live");
    // `--size WxH`: the screen QEMU gives the guest; `DisplaySize::GATE` for a gate without it.
    let size_flag = rest.iter().position(|a| a == "--size");
    let size = match size_flag.map(|i| rest.get(i + 1)) {
        None => None,
        Some(None) => {
            eprintln!("xtask: `--size` wants a size, WxH");
            return ExitCode::FAILURE;
        }
        Some(Some(text)) => match DisplaySize::parse(text) {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("xtask: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    // **Rejected before dispatch**: a guard arm after the per-command arms never runs, and an
    // ignored flag would hide a path.
    if grab && !matches!(cmd.as_deref(), Some("qemu") | Some("qemu-debug")) {
        eprintln!(
            "xtask: `--grab` is only meaningful for `qemu`/`qemu-debug` — it is about a person \
             using the window, and every other command drives the guest over QMP"
        );
        return ExitCode::FAILURE;
    }
    if live && cmd.as_deref() != Some("image") {
        eprintln!(
            "xtask: `--live` is only meaningful for `image` — `check-live` builds the live image \
             itself, and `check-images` compares it"
        );
        return ExitCode::FAILURE;
    }
    const SIZED: &[&str] = &[
        "check-display",
        "check-input",
        "check-terminal",
        "check-login",
        "check-logout",
        "check-fbcon",
        "check-live",
        "check-storage",
        "check-copy",
        "check-media",
        "check-shutdown",
        "check-report",
        "check-install",
        "check-recovery",
        "shot",
        "bench-compose",
        "qemu",
        "qemu-debug",
    ];
    if size.is_some() && !cmd.as_deref().is_some_and(|c| SIZED.contains(&c)) {
        eprintln!(
            "xtask: `--size` is only meaningful for a command that boots a screen ({}) — \
             `test-qemu` and `test-interactive` keep QEMU's default, so every CI run boots two sizes",
            SIZED.join(", ")
        );
        return ExitCode::FAILURE;
    }
    let gate_size = size.unwrap_or(DisplaySize::GATE);
    if no_ps2_irq && cmd.as_deref() != Some("check-input") {
        eprintln!(
            "xtask: `--no-ps2-irq` is only meaningful for `check-input` — it boots a kernel \
             whose i8042 never asserts its IRQs, so the tick-driven recovery sweep is the \
             only path input can take"
        );
        return ExitCode::FAILURE;
    }
    if usb && !matches!(cmd.as_deref(), Some("check-input") | Some("check-login") | Some("check-report")) {
        eprintln!(
            "xtask: `--usb` is only meaningful for `check-input`, `check-login` and `check-report` — \
             it boots a machine whose only keyboard and mouse are USB"
        );
        return ExitCode::FAILURE;
    }
    let accel = if rest.iter().any(|a| a == "--kvm") { Accel::Kvm } else { Accel::Tcg };
    let qargs: Vec<String> = rest
        .iter()
        .enumerate()
        .filter(|&(i, a)| {
            *a != "--selftest"
                && *a != "--kvm"
                && *a != "--no-ps2-irq"
                && *a != "--usb"
                && *a != "--grab"
                && *a != "--live"
                && Some(i) != size_flag
                && Some(i) != size_flag.map(|f| f + 1)
        })
        .map(|(_, a)| a.clone())
        .collect();
    let mode = if selftest { BuildMode::Selftest } else { BuildMode::Normal };

    let started = std::time::Instant::now();
    let result = match cmd.as_deref() {
        Some("build") => cmd_build(mode),
        Some("image") if live => cmd_image_live_for(mode),
        Some("image") => cmd_image(mode),
        Some("qemu") => cmd_qemu(false, mode, accel, grab, size, &qargs),
        Some("qemu-debug") => cmd_qemu(true, mode, accel, grab, size, &qargs),
        Some("test") => cmd_test(),
        Some("test-qemu") => cmd_test_qemu(accel),
        Some("test-interactive") => cmd_test_interactive(accel),
        Some("check-arch") => cmd_check_arch(),
        Some("check-nightly") => cmd_check_nightly(),
        Some("check-recv") => cmd_check_recv(),
        Some("check-deferrals") => cmd_check_deferrals(),
        Some("check-docs") => docs::cmd_check_docs(),
        Some("check-comments") => comments::cmd_check_comments(&qargs),
        Some("check-moves") => moves::cmd_check_moves(&qargs),
        Some("check-syscalls") => syscalls::cmd_check_syscalls(&qargs),
        Some("check-unsafe") => unsafe_counts::cmd_check_unsafe(&qargs),
        Some("check-size") => size::cmd_check_size(&qargs),
        Some("unsafe-inventory") => unsafe_inventory::cmd_unsafe_inventory(&qargs),
        Some("check-images") => cmd_check_images(),
        Some("miri") => miri::cmd_miri(&qargs),
        // The first *positional* argument: `qargs` has the global flags stripped.
        Some("tune") => cmd_tune(&qargs),
        Some("preview") => cmd_preview(qargs.iter().find(|a| !a.starts_with('-')).map(String::as_str).unwrap_or("all")),
        Some("shot") => {
            cmd_shot(qargs.iter().find(|a| !a.starts_with('-')).map(String::as_str).unwrap_or("all"), accel, gate_size)
        }
        Some("check-display") => cmd_check_display(accel, gate_size),
        Some("check-terminal") => cmd_check_terminal(accel, gate_size),
        Some("check-web") => cmd_check_web(accel),
        Some("check-login") => cmd_check_login(accel, usb, gate_size),
        Some("check-logout") => cmd_check_logout(accel, gate_size),
        Some("check-fbcon") => cmd_check_fbcon(accel, gate_size),
        Some("check-live") => cmd_check_live(accel, gate_size),
        Some("check-storage") => cmd_check_storage(accel, gate_size),
        Some("check-copy") => cmd_check_copy(accel),
        Some("check-media") => cmd_check_media(accel, gate_size),
        Some("check-shutdown") => cmd_check_shutdown(accel, gate_size),
        Some("check-install") => cmd_check_install(accel, gate_size),
        Some("check-recovery") => cmd_check_recovery(accel, gate_size),
        Some("check-report") => cmd_check_report(accel, usb, gate_size),
        Some("check-resolutions") => cmd_check_resolutions(accel),
        Some("syscall-counts") => syscall_counts::cmd_syscall_counts(accel),
        Some("bench-compose") => cmd_bench_compose(accel, gate_size),
        Some("throughput-stick") => cmd_throughput_stick(&qargs),
        Some("check-input") => cmd_check_input(accel, no_ps2_irq, usb, gate_size),
        Some("check-irq-scope") => cmd_check_irq_scope(),
        Some("abi-sync-check") => cmd_abi_sync_check(),
        Some("fetch-limine") => cmd_fetch_limine().map(|_| ()),
        Some("toolchain") => toolchain::cmd_toolchain(),
        Some("ports") => ports::cmd_ports(),
        Some("licences") => licences::cmd_licences(),
        Some("clean") => cmd_clean(),
        Some("help") | Some("--help") | Some("-h") | None => {
            help::print_help();
            Ok(())
        }
        Some(other) => Err(format!("unknown subcommand: {other}").into()),
    };
    // On stderr, after the command's own output, so CI's gate groups are balanced from the log.
    let what: Vec<&str> = cmd.iter().chain(&rest).map(String::as_str).collect();
    eprintln!("xtask: {} took {} s", what.join(" "), started.elapsed().as_secs());

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            if let Some(report) = session::keep_transcript() {
                eprintln!("\nxtask: {report}");
            }
            ExitCode::FAILURE
        }
    }
}

fn repo_root() -> PathBuf {
    let manifest = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let path = PathBuf::from(&manifest);
    match path.parent().and_then(Path::parent) {
        Some(p) => p.to_path_buf(),
        None => panic!("cannot derive repo root from {manifest}"),
    }
}

fn build_cache() -> PathBuf {
    repo_root().join("tools").join("build-cache")
}

fn limine_dir() -> PathBuf {
    build_cache().join("limine")
}

fn kernel_elf() -> PathBuf {
    repo_root().join("kernel").join("target").join("x86_64-unknown-none").join("debug").join("nitrox-kernel")
}

fn image_path() -> PathBuf {
    build_cache().join("nitrox.hdd")
}

fn limine_conf() -> PathBuf {
    repo_root().join("boot").join("limine.conf")
}

/// Recursively visit every `.rs` file under `dir`, pruning directories named in `skip`.
fn visit_rs_files_skipping(dir: &Path, skip: &[&str], f: &mut dyn FnMut(&Path) -> R<()>) -> R<()> {
    visit_files_skipping(dir, skip, &["rs"], f)
}

/// Every file under `dir` with one of `extensions`, past the directories named in `skip`.
fn visit_files_skipping(dir: &Path, skip: &[&str], extensions: &[&str], f: &mut dyn FnMut(&Path) -> R<()>) -> R<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if skip.contains(&name) {
                continue;
            }
            visit_files_skipping(&path, skip, extensions, f)?;
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| extensions.contains(&e)) {
            f(&path)?;
        }
    }
    Ok(())
}

fn visit_rs_files(dir: &Path, f: &mut dyn FnMut(&Path) -> R<()>) -> R<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            visit_rs_files(&path, f)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            f(&path)?;
        }
    }
    Ok(())
}

fn host_triple() -> R<String> {
    let out = Command::new("rustc").arg("-vV").output()?;
    if !out.status.success() {
        return Err(format!("rustc -vV exited {}", out.status).into());
    }
    let text = String::from_utf8(out.stdout)?;
    parse_host_from_rustc_vv(&text).ok_or_else(|| "rustc -vV did not contain a `host:` line".into())
}

/// Whether the kernel's crate builds for `host`: one `arch` arm, and ELF-only `link_section`s.
pub(crate) fn kernel_builds_for_host(host: &str) -> bool {
    host.starts_with("x86_64") && host.contains("-linux")
}

fn parse_host_from_rustc_vv(s: &str) -> Option<String> {
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("host:") {
            let triple = rest.trim();
            if !triple.is_empty() {
                return Some(triple.to_string());
            }
        }
    }
    None
}

fn require_tool(name: &str) -> R<()> {
    let status = Command::new("which")
        .arg(name)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => Err(format!("required host tool `{name}` is missing — install it and retry").into()),
    }
}

fn run(cmd: &mut Command) -> R<()> {
    let pretty = format_cmd(cmd);
    let status = cmd.status().map_err(|e| format!("failed to spawn {pretty}: {e}"))?;
    if !status.success() {
        return Err(format!("command failed ({status}): {pretty}").into());
    }
    Ok(())
}

fn format_cmd(cmd: &Command) -> String {
    let mut s = cmd.get_program().to_string_lossy().into_owned();
    for arg in cmd.get_args() {
        s.push(' ');
        s.push_str(&arg.to_string_lossy());
    }
    s
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod diag_tests;
