//! **The browser, on `check-web`'s machine alone**: `nxweb` opens the site the gate serves on the
//! host, in a copy of the root with `/system/tls` bound as a session binds it, and each line it prints
//! goes to the serial line as it comes, for the gate to drive its window by. Its verdict is that it
//! ended with 0, as Ctrl+W ends it.

use super::https::Handed;
use super::std_programs::{Given, failed, run_given};
use super::*;
use libkern::abi::EXIT_NORMAL;
use libos::Notify;
use libstream::wire::Record;

/// The site's index, which `check-web` serves over HTTPS with the test authority's leaf.
const SITE: &str = "https://https.nitrox.test:47447/index.html";
/// How long the gate may take driving the window, in milliseconds.
const WITHIN_MS: u64 = 600_000;

pub(super) fn web_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>, handed: &Handed) -> bool {
    const WHAT: &[u8] = b"nxweb: the gate's site browsed, and its window closed by Ctrl+W";
    let (Some(notify), Some(profile)) = (notify, handed.profile()) else {
        return words::verdict_line(WHAT, Some(b"no notifications, or no profile server's endpoint handed"));
    };
    let Some(ns) = root.copy().ok().filter(|ns| ns.bind_server("/system/tls", profile.as_ref(), "/tls").is_ok()) else {
        return words::verdict_line(WHAT, Some(b"no copy of the root with /system/tls bound"));
    };
    let given = Given { namespace: Some(&ns), relay: true, within_ms: Some(WITHIN_MS), ..Given::default() };
    let argv = ["nxweb", "--simd", "avx2", "--report", SITE];
    let zero = |kind, code| (kind, code) == (EXIT_NORMAL, 0);
    let Some(ran) = run_given(root, notify, ("/bin/nxweb", &argv[..], &Record::default()), &given, None, zero) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    if !ran.ours {
        return failed(WHAT, b"no normal exit with 0", &ran);
    }
    words::verdict_line(WHAT, None)
}
