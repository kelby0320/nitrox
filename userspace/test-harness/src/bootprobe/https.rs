//! **`fetch` over HTTPS**, from the host's `openssl s_server`s (xtask's `tls_peers.rs`), in a
//! namespace binding `/system/tls` as a session's does, and in one `libsession` builds.

use super::std_programs::{Given, Ran, failed, run_given};
use super::*;
use libkern::abi::EXIT_NORMAL;
use libos::{Channel, Notify};
use libsession::{Members, build_namespace};
use libstream::wire::{Record, Schema, TypeModifiers, TypeTag, Value};

type Endpoint = Handle<Channel, Only>;

const OVER_TLS13: &str = "https://https.nitrox.test:47443/page.txt";
const OVER_TLS12: &str = "https://https.nitrox.test:47444/page.txt";
const BY_ADDRESS: &str = "https://10.0.2.2:47444/page.txt";
const UNTRUSTED: &str = "https://https.nitrox.test:47445/page.txt";
const NO_SCHEME: &str = "https.nitrox.test:47443/page.txt";
const SILENT: &str = "http://10.0.2.2:47446/";
const NO_HOST: &str = "http://10.0.2.123/";
const WRITTEN: &str = "/system/fetched-page";

/// What `service-mgr` hands boot-probe after its log endpoint, as its declaration's `profile` and
/// `routes` ask: the profile server's endpoint, and a route to `netstack`.
pub(super) struct Handed {
    profile: Option<Endpoint>,
    net: Option<Endpoint>,
}

impl Handed {
    /// The profile server's endpoint, to bind `/system/tls` from.
    pub(super) fn profile(&self) -> Option<&Endpoint> {
        self.profile.as_ref()
    }

    pub(super) fn receive(control: Option<&Endpoint>) -> Handed {
        let next = || control.and_then(receive);
        let _log = next();
        let profile = next();
        Handed { profile, net: next() }
    }
}

/// The next handle `control` brings, read positionally: an empty message is `None`.
fn receive(control: &Endpoint) -> Option<Endpoint> {
    let mut set = WaitSet::<1>::new();
    let came = set.add(control).and_then(|_| set.wait(Deadline::at(clock_ns() + 5_000 * MS)));
    came.ok().filter(|s| !s.is_empty())?;
    control.recv(&mut Msg::new()).ok()?.take(0)
}

pub(super) fn https_test(root: Root<'_>, notify: Option<&Handle<Notify, Only>>, handed: &Handed) -> bool {
    const WHAT: &[u8] = b"fetch: over TLS 1.3 and 1.2, trusting the authority /system/tls adds";
    let (Some(notify), Some(profile)) = (notify, handed.profile.as_ref()) else {
        return words::verdict_line(WHAT, Some(b"no notifications, or no profile server's endpoint handed"));
    };
    // The root's, with `/system/tls` bound as a session binds it: `/system` stays the root's, so
    // `-o` has somewhere to write.
    let Some(ns) = root.copy().ok().filter(|ns| ns.bind_server("/system/tls", profile.as_ref(), "/tls").is_ok()) else {
        return words::verdict_line(WHAT, Some(b"no copy of the root with /system/tls bound"));
    };
    let given = Given { namespace: Some(&ns), ..Given::default() };
    let fetch = |args: &[&str], code: i32| fetch(root, notify, &given, args, code, &Record::default());
    let Some(page) = fetch(&["fetch", OVER_TLS13], 0) else { return words::verdict_line(WHAT, Some(b"not started")) };
    if !page.ours || !page.err.is_empty() || page.out.is_empty() {
        return failed(WHAT, b"the page over TLS 1.3 was not fetched whole", &page);
    }
    let mut ok = words::verdict_line(WHAT, None);
    ok &= answers_help(&fetch);
    ok &= written_over_tls12(&fetch, root, &page.out);
    ok &= named_with_no_scheme(root, notify, &given, &page.out);
    ok &= gives_up_on_silence(&fetch);
    ok &= refused(&fetch, root, &page.out);
    ok &= from_a_session(root, notify, profile, handed.net.as_ref(), &page.out);
    if ok {
        let hash =
            page.out.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
        let line = alloc::format!("boot-probe: fetch: the gate's page, {} bytes, FNV-1a {hash:016x}\n", page.out.len());
        log::write(line.as_bytes());
    }
    ok
}

/// `fetch` with `args` and `env`, which must end `code`.
fn fetch(
    root: Root<'_>,
    notify: &Handle<Notify, Only>,
    given: &Given<'_>,
    args: &[&str],
    code: i32,
    env: &Record,
) -> Option<Ran> {
    let ours = move |kind, ended| (kind, ended) == (EXIT_NORMAL, code);
    run_given(root, notify, ("/bin/fetch", args, env), given, None, ours)
}

/// **`--help`**, on stdout, ending 0.
fn answers_help(fetch: &dyn Fn(&[&str], i32) -> Option<Ran>) -> bool {
    const WHAT: &[u8] = b"fetch: --help answered on stdout";
    match fetch(&["fetch", "--help"], 0) {
        None => words::verdict_line(WHAT, Some(b"not started")),
        Some(ran) if !ran.ours || !ran.err.is_empty() || !ran.out.starts_with(b"usage: fetch ") => {
            failed(WHAT, b"not its usage on stdout, ending 0", &ran)
        }
        Some(_) => words::verdict_line(WHAT, None),
    }
}

/// **`-qO` and no scheme**: over HTTPS, to the file the URL names in `PWD`, saying nothing.
fn named_with_no_scheme(root: Root<'_>, notify: &Handle<Notify, Only>, given: &Given<'_>, page: &[u8]) -> bool {
    const WHAT: &[u8] = b"fetch: no scheme is HTTPS, -O names the file in PWD, -q says nothing";
    const NAMED: &str = "/system/page.txt";
    let schema = Schema::new().field("PWD", TypeTag::String, TypeModifiers::NONE);
    let env = Record { schema, values: alloc::vec![Value::Str("/system".into())] };
    let Some(ran) = fetch(root, notify, given, &["fetch", "-qO", NO_SCHEME], 0, &env) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let read = libfs::read(root, NAMED).unwrap_or_default();
    let _ = libfs::remove_entry(root, NAMED);
    match () {
        _ if !ran.ours || !ran.err.is_empty() || !ran.out.is_empty() => {
            failed(WHAT, b"it did not end 0, quietly", &ran)
        }
        _ if read != page => failed(WHAT, b"the file the URL names is not the page", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}

/// **`--timeout`**, on a server that takes the connection and never answers, and on an address on
/// the first NIC's network no host holds, whose connection is never made: each given up on in
/// about the seconds asked.
fn gives_up_on_silence(fetch: &dyn Fn(&[&str], i32) -> Option<Ran>) -> bool {
    let mut ok = true;
    for (what, url) in [
        (&b"fetch: --timeout 2 gives up on a server that never answers"[..], SILENT),
        (b"fetch: --timeout 2 gives up on a connection never made", NO_HOST),
    ] {
        let started = clock_ns();
        let ran = fetch(&["fetch", "--timeout", "2", url], 1);
        let took = clock_ns().saturating_sub(started);
        ok &= match ran {
            None => words::verdict_line(what, Some(b"not started")),
            Some(ran) if !ran.ours || !ran.err.windows(9).any(|w| w == b"timed out") => {
                failed(what, b"it did not end 1, timed out", &ran)
            }
            Some(ran) if !(2_000 * MS..8_000 * MS).contains(&took) => failed(what, b"not in 2 to 8 s", &ran),
            Some(_) => words::verdict_line(what, None),
        };
    }
    ok
}

/// **Over TLS 1.2, with `-o`**: the file read back is the page, and nothing is left beside it.
fn written_over_tls12(fetch: &dyn Fn(&[&str], i32) -> Option<Ran>, root: Root<'_>, page: &[u8]) -> bool {
    const WHAT: &[u8] = b"fetch: over TLS 1.2, written with -o, its length said, and read back";
    let Some(ran) = fetch(&["fetch", "-o", WRITTEN, OVER_TLS12], 0) else {
        return words::verdict_line(WHAT, Some(b"not started"));
    };
    let read = libfs::read(root, WRITTEN).unwrap_or_default();
    let beside = libfs::file_len(root, &alloc::format!("{WRITTEN}.fetching"));
    let said = alloc::format!("fetch: {} bytes to {WRITTEN}\n", page.len());
    match () {
        _ if !ran.ours || ran.err != said.as_bytes() => failed(WHAT, b"it did not end 0, saying what it wrote", &ran),
        _ if read != page => failed(WHAT, b"the file is not the page", &ran),
        _ if beside.is_some() => failed(WHAT, b"what it wrote beside the file is left", &ran),
        _ => words::verdict_line(WHAT, None),
    }
}

/// **Refused by name and by issuer**, each for its own reason, and the file `-o` named as it was.
fn refused(fetch: &dyn Fn(&[&str], i32) -> Option<Ran>, root: Root<'_>, page: &[u8]) -> bool {
    const BY_NAME: &[u8] =
        b"fetch: by address, refused, the certificate naming no address, the file as it was, nothing beside it";
    const BY_ISSUER: &[u8] = b"fetch: from a server whose authority no image trusts, refused UnknownIssuer";
    let said = |ran: &Ran, reason: &[u8]| ran.ours && ran.err.windows(reason.len()).any(|w| w == reason);
    let by_name = match fetch(&["fetch", "-o", WRITTEN, BY_ADDRESS], 1) {
        None => words::verdict_line(BY_NAME, Some(b"not started")),
        Some(ran) if !said(&ran, b"not valid for name") => failed(BY_NAME, b"not refused for its name", &ran),
        Some(ran) if libfs::read(root, WRITTEN).ok().as_deref() != Some(page) => {
            failed(BY_NAME, b"the file it was to replace changed", &ran)
        }
        Some(ran) if libfs::file_len(root, &alloc::format!("{WRITTEN}.fetching")).is_some() => {
            failed(BY_NAME, b"what it wrote beside the file is left", &ran)
        }
        Some(_) => words::verdict_line(BY_NAME, None),
    };
    let by_issuer = match fetch(&["fetch", UNTRUSTED], 1) {
        None => words::verdict_line(BY_ISSUER, Some(b"not started")),
        Some(ran) if !said(&ran, b"UnknownIssuer") => failed(BY_ISSUER, b"not refused for its issuer", &ran),
        Some(_) => words::verdict_line(BY_ISSUER, None),
    };
    let _ = libfs::remove_entry(root, WRITTEN);
    by_name & by_issuer
}

/// **From a session's namespace**, as `libsession` builds one: the profile's projections and
/// `netstack`, and nothing of the root's but `/dev/entropy` and `/proc/cpus`. Its `netstack` is the
/// route `routes` hands boot-probe, not a session's endpoint, which only `service-mgr` may hold:
/// `test-interactive` connects and resolves through that one, from a real session.
fn from_a_session(
    root: Root<'_>,
    notify: &Handle<Notify, Only>,
    profile: &Endpoint,
    net: Option<&Endpoint>,
    page: &[u8],
) -> bool {
    const WHAT: &[u8] = b"fetch: from a namespace libsession builds, as a session's";
    let members = Members {
        root_ns: Some(root),
        fs_endpoint: None,
        profile_endpoint: Some(profile.as_ref()),
        tty_endpoint: None,
        clipboard_endpoint: None,
        home: "",
        user: b"",
        bind_fonts: false,
        bind_manual: false,
        bind_tls: true,
        bind_console: false,
        views_endpoint: None,
        views_base: "",
        devices_endpoint: None,
        storage_endpoint: None,
        services_endpoint: None,
        net_endpoint: net.map(Handle::as_ref),
        bind_applications: false,
        draw_endpoint: None,
        desktop_endpoint: None,
    };
    let Some(built) = build_namespace(&members) else { return words::verdict_line(WHAT, Some(b"not built")) };
    let given = Given { namespace: Some(&built.ns), ..Given::default() };
    match fetch(root, notify, &given, &["fetch", OVER_TLS13], 0, &Record::default()) {
        None => words::verdict_line(WHAT, Some(b"not started")),
        Some(ran) if !ran.ours || ran.out != page => failed(WHAT, b"the page was not fetched whole", &ran),
        Some(_) => words::verdict_line(WHAT, None),
    }
}
