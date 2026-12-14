mod authorities;
mod servers;
mod wording;

use std::io::ErrorKind::{AlreadyExists, NotFound};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::args::{self, Asked, Run, To};
use crate::get::{self, Failure};
use crate::{cpu, said, trust};

const TIMEOUT: Duration = Duration::from_secs(10);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fetch-tests-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Mozilla's roots, and the fixtures' authority from a directory of its own.
fn trusting_the_fixtures() -> trust::Trust {
    let dir = scratch("trusted");
    std::fs::write(dir.join("fixtures.pem"), include_bytes!("data/authority.pem")).unwrap();
    trust::read(&dir)
}

fn fetched(url: &str, trust: &trust::Trust) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    get::fetch_into(url, trust, TIMEOUT, &mut out, "a buffer").map_err(|f| said::failure(&f, trust))?;
    Ok(out)
}

#[test]
fn the_arguments_are_flags_and_one_url() {
    let parse = |v: &[&str]| args::parse(&v.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    let fetch = |url: &str, to: To, quiet: bool, secs: u64| {
        Ok(Run::Fetch(Asked { url: url.into(), to, quiet, timeout: Duration::from_secs(secs) }))
    };
    assert_eq!(parse(&["https://x/"]), fetch("https://x/", To::Stdout, false, 30));
    assert_eq!(parse(&["http://x/"]), fetch("http://x/", To::Stdout, false, 30));
    assert_eq!(parse(&["x/p"]), fetch("https://x/p", To::Stdout, false, 30), "no scheme is HTTPS");
    assert_eq!(parse(&["x:8443/p"]), fetch("https://x:8443/p", To::Stdout, false, 30));
    assert_eq!(parse(&["//x/p"]), fetch("https://x/p", To::Stdout, false, 30));
    for later in ["x/login?next=https://y/", "x/web/2020/https://y/", "x:8/p#https://y"] {
        let url = format!("https://{later}");
        assert_eq!(parse(&[later]), fetch(&url, To::Stdout, false, 30), "a :// after the host names no scheme");
    }
    assert_eq!(parse(&["HTTP://x/"]), fetch("HTTP://x/", To::Stdout, false, 30));
    assert_eq!(parse(&["svn+ssh://x/"]), fetch("svn+ssh://x/", To::Stdout, false, 30), "ureq refuses it");
    assert_eq!(parse(&["-o", "f", "x"]), fetch("https://x", To::File("f".into()), false, 30));
    assert_eq!(parse(&["--output=f", "x"]), fetch("https://x", To::File("f".into()), false, 30));
    assert_eq!(parse(&["-qO", "--timeout", "5", "x"]), fetch("https://x", To::Named, true, 5));
    assert_eq!(parse(&["--remote-name", "--quiet", "--timeout=1", "x"]), fetch("https://x", To::Named, true, 1));
    assert_eq!(parse(&["-qo", "f", "x"]), fetch("https://x", To::File("f".into()), true, 30));
    assert_eq!(parse(&["--", "-x"]), fetch("https://-x", To::Stdout, false, 30));
    assert_eq!(parse(&["--help", "x", "y"]), Ok(Run::Help));
    assert_eq!(parse(&["--version"]), Ok(Run::Version));
    assert_eq!(parse(&["--timeout", "86400", "x"]), fetch("https://x", To::Stdout, false, 86_400));
    for wrong in [
        &[][..],
        &["-o"],
        &["-o", "f"],
        &["a", "b"],
        &["-x", "u"],
        &["--outpt", "f", "u"],
        &["-o", "f", "-O", "u"],
        &["-q", "-q", "u"],
        &["-oq", "f", "u"],
        &["--quiet=yes", "u"],
        &["--timeout", "0", "u"],
        &["--timeout", "-1", "u"],
        &["--timeout", "soon", "u"],
        &["--timeout", "86401", "u"],
        &["--timeout", "18446744073709551615", "u"],
        &["-o", "", "u"],
        &["--output=", "u"],
        &[""],
        &["--help", "--bogus"],
        &["--help", "--timeout"],
    ] {
        assert!(parse(wrong).is_err(), "{wrong:?}");
    }
}

/// Each step a fetch takes is held to the timeout, and nothing holds the whole: a host cannot be
/// made to drop a connection's first packet or leave a name unanswered at will.
#[test]
fn every_step_of_a_fetch_is_held_to_its_timeout_and_the_whole_to_none() {
    let none = trust::read(Path::new("/nowhere"));
    let timeout = Duration::from_secs(7);
    let agent = get::agent(&none, timeout);
    let (config, every) = (agent.config(), Some(timeout));
    let timeouts = config.timeouts();
    assert_eq!((timeouts.resolve, timeouts.connect, timeouts.global, timeouts.per_call), (every, every, None, None));
    assert_eq!((config.timeout_per_read(), config.timeout_per_write()), (every, every));
}

#[test]
fn help_names_every_flag_and_so_does_the_manual() {
    let (help, manual) = (args::help(), include_str!("../../../../docs/manual/1/fetch.md"));
    assert!(help.starts_with("usage: fetch [-o FILE | -O] [-q] [--timeout SECONDS] URL\n"), "{help}");
    for flag in &args::FLAGS {
        let long = format!("--{}", flag.long());
        assert!(help.contains(&long) && manual.contains(&long), "{long}");
    }
    assert_eq!(args::version(), format!("fetch (nitrox ports) {}\n", env!("CARGO_PKG_VERSION")));
}

#[test]
fn the_file_a_url_names_is_its_last_part_decoded() {
    let named = |url: &str| crate::named::named(url);
    assert_eq!(named("https://x/dir/page.txt?q=1#f"), Ok(String::from("page.txt")));
    assert_eq!(named("https://x/a%20page%C3%A9.txt"), Ok(String::from("a pageé.txt")));
    assert_eq!(named("https://x/dir/"), Ok(String::from("index.html")));
    assert_eq!(named("https://x"), Ok(String::from("index.html")));
    for refused in
        ["https://x/a%2Fb", "https://x/%2e%2e", "https://x/.", "https://x/a%0Ab", "https://x/%FF", "https://x/%4"]
    {
        let why = named(refused).unwrap_err();
        assert!(why.starts_with(refused) && why.ends_with("so give the file with -o"), "{why}");
    }
}

/// Each name in `NEEDED` is detected as the host's kernel says it has the feature: a name mapped
/// to another feature's test, or to none, is caught where the host's answer differs.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn each_feature_graviola_needs_is_detected_as_the_host_says() {
    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap();
    let flags = cpuinfo.lines().find_map(|line| line.strip_prefix("flags")).unwrap();
    let flags: Vec<_> = flags.trim_start_matches([' ', '\t', ':']).split_whitespace().collect();
    for feature in cpu::NEEDED {
        assert_eq!(cpu::detected(feature), flags.contains(&feature), "{feature}");
    }
    assert!(!cpu::detected("a feature no CPU has"));
}

#[test]
fn each_feature_graviola_needs_is_named_when_missing() {
    assert!(cpu::missing(|_| true).is_empty());
    for feature in cpu::NEEDED {
        assert_eq!(cpu::missing(|f| f != feature), [feature]);
    }
    assert!(cpu::NEEDED.contains(&"bmi2"), "graviola's P-256 code runs mulx without asking");
}

#[test]
fn a_body_the_close_ends_is_whole_only_at_a_clean_close() {
    let none = trust::read(Path::new("/nowhere"));
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nthe whole page");
    });
    assert_eq!(fetched(&format!("http://127.0.0.1:{port}/"), &none), Ok(b"the whole page".to_vec()));
    let port = servers::resetting(b"HTTP/1.0 200 OK\r\n\r\nthe first half");
    let cut = fetched(&format!("http://127.0.0.1:{port}/"), &none);
    assert_eq!(cut, Err(String::from("the connection ended before the body did")));
}

#[test]
fn a_body_with_a_length_or_chunks_cut_short_is_refused() {
    let none = trust::read(Path::new("/nowhere"));
    for said in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nthe first half"[..],
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nfirst\r\n",
    ] {
        let port = servers::plain(1, move |mut s, _| {
            let _ = s.write_all(said);
        });
        let cut = fetched(&format!("http://127.0.0.1:{port}/"), &none);
        assert_eq!(cut, Err(String::from("the connection ended before the body did")));
    }
}

#[test]
fn over_tls_a_close_with_no_close_notify_cuts_the_body() {
    let trust = trusting_the_fixtures();
    let page = b"HTTP/1.0 200 OK\r\n\r\nthe whole page";
    let port = servers::tls(page, true);
    assert_eq!(fetched(&format!("https://127.0.0.1:{port}/"), &trust), Ok(b"the whole page".to_vec()));
    let port = servers::tls(page, false);
    let cut = fetched(&format!("https://127.0.0.1:{port}/"), &trust);
    assert_eq!(cut, Err(String::from("the connection ended before the body did")));
}

#[test]
fn an_unknown_issuer_is_said_with_what_was_trusted() {
    let none = trust::read(Path::new("/nowhere"));
    let port = servers::tls(b"HTTP/1.0 200 OK\r\n\r\npage", true);
    let refused = fetched(&format!("https://127.0.0.1:{port}/"), &none).unwrap_err();
    assert!(refused.starts_with("the certificate is refused: invalid peer certificate: UnknownIssuer"), "{refused}");
    assert!(
        refused.contains(&format!("(trusting Mozilla's {} roots; this namespace has no", none.mozilla)),
        "{refused}"
    );
}

#[test]
fn ten_redirects_are_followed_and_an_eleventh_refused() {
    let none = trust::read(Path::new("/nowhere"));
    let redirecting = |connections| {
        servers::plain(connections, |mut s, path| {
            let left: u32 = path.trim_start_matches("/r/").parse().unwrap_or(0);
            let said = match left {
                0 => String::from("HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nend"),
                n => format!(
                    "HTTP/1.1 302 Found\r\nLocation: /r/{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    n - 1
                ),
            };
            let _ = s.write_all(said.as_bytes());
        })
    };
    let port = redirecting(11);
    assert_eq!(fetched(&format!("http://127.0.0.1:{port}/r/10"), &none), Ok(b"end".to_vec()));
    let port = redirecting(12);
    assert_eq!(fetched(&format!("http://127.0.0.1:{port}/r/11"), &none), Err(String::from("more than ten redirects")));
}

#[test]
fn a_status_of_400_or_more_is_said_with_its_code() {
    let none = trust::read(Path::new("/nowhere"));
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    });
    assert_eq!(fetched(&format!("http://127.0.0.1:{port}/"), &none), Err(String::from("the server answered 404")));
}

#[test]
fn a_fetch_that_makes_no_progress_for_its_timeout_gives_up() {
    let none = trust::read(Path::new("/nowhere"));
    let silent = servers::plain(1, |_s, _| std::thread::sleep(Duration::from_secs(5)));
    let stalled = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nthe first half");
        std::thread::sleep(Duration::from_secs(5));
    });
    for (port, what) in [(silent, "no answer"), (stalled, "a body stalled")] {
        let started = Instant::now();
        let failed =
            get::fetch_into(&format!("http://127.0.0.1:{port}/"), &none, Duration::from_secs(1), &mut Vec::new(), "");
        assert_eq!(failed.map_err(|f| said::failure(&f, &none)), Err(String::from("timed out")), "{what}");
        assert!(started.elapsed() < Duration::from_secs(3), "{what}: {:?}", started.elapsed());
    }
}

#[test]
fn a_body_slower_than_its_timeout_but_never_stalled_is_fetched_whole() {
    let none = trust::read(Path::new("/nowhere"));
    let port = servers::plain(1, |mut s, _| {
        let _ = s.set_nodelay(true);
        let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\n");
        for byte in b"dribbled" {
            std::thread::sleep(Duration::from_millis(300));
            let _ = s.write_all(&[*byte]);
        }
    });
    let started = Instant::now();
    let mut out = Vec::new();
    let fetched = get::fetch_into(&format!("http://127.0.0.1:{port}/"), &none, Duration::from_secs(1), &mut out, "");
    assert_eq!((fetched.map_err(|f| said::failure(&f, &none)), out), (Ok(8), b"dribbled".to_vec()));
    assert!(started.elapsed() > Duration::from_secs(2), "longer than the timeout: {:?}", started.elapsed());
}

#[test]
fn a_failed_fetch_leaves_its_file_and_a_whole_one_replaces_it() {
    let none = trust::read(Path::new("/nowhere"));
    let dir = scratch("out");
    let file = dir.join("page");
    std::fs::write(&file, b"as it was").unwrap();
    let fetch =
        |port: u16| get::fetch(&format!("http://127.0.0.1:{port}/"), Some(&file.display().to_string()), &none, TIMEOUT);
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    });
    assert!(matches!(fetch(port), Err(Failure::Asked(_))));
    assert_eq!(left(&dir), ["page"], "nothing written beside it is left by a refusal");
    let port = servers::resetting(b"HTTP/1.0 200 OK\r\n\r\nthe first half");
    assert!(matches!(fetch(port), Err(Failure::Body(_))));
    assert_eq!(left(&dir), ["page"], "nothing written beside it is left by a body cut short");
    assert_eq!(std::fs::read(&file).unwrap(), b"as it was");
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nthe whole page");
    });
    assert_eq!(fetch(port).ok(), Some(14), "the bytes written");
    assert_eq!(std::fs::read(&file).unwrap(), b"the whole page");
    assert_eq!(left(&dir), ["page"], "nothing written beside it is left");
}

/// The names in `dir`, in order.
fn left(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> =
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[test]
fn a_file_already_beside_is_neither_written_nor_removed() {
    let none = trust::read(Path::new("/nowhere"));
    let dir = scratch("beside");
    let (file, beside) = (dir.join("page"), dir.join("page.fetching"));
    std::fs::write(&beside, b"a file of the user's").unwrap();
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    });
    let url = format!("http://127.0.0.1:{port}/");
    match get::fetch(&url, Some(&file.display().to_string()), &none, TIMEOUT) {
        Err(Failure::Written(to, e)) => assert_eq!((to, e.kind()), (beside.display().to_string(), AlreadyExists)),
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read(&beside).unwrap(), b"a file of the user's");
    assert_eq!(left(&dir), ["page.fetching"]);
    match get::fetch(&url, Some(&dir.join("absent/page").display().to_string()), &none, TIMEOUT) {
        Err(Failure::Written(to, e)) => assert_eq!((to.ends_with("absent/page.fetching"), e.kind()), (true, NotFound)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_rename_refused_names_the_file_and_leaves_nothing_beside() {
    let none = trust::read(Path::new("/nowhere"));
    let dir = scratch("rename");
    let file = dir.join("page");
    std::fs::create_dir(&file).unwrap();
    std::fs::write(file.join("inside"), b"a directory's").unwrap();
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nthe whole page");
    });
    match get::fetch(&format!("http://127.0.0.1:{port}/"), Some(&file.display().to_string()), &none, TIMEOUT) {
        Err(Failure::Written(to, _)) => assert_eq!(to, file.display().to_string()),
        other => panic!("{other:?}"),
    }
    assert_eq!(left(&dir), ["page"]);
}

/// A sink that takes every write, or refuses each, and refuses its flush.
struct Refusing {
    writes: bool,
}

impl Write for Refusing {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.writes { Ok(buf.len()) } else { Err(io::Error::other("no room")) }
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("no room"))
    }
}

#[test]
fn a_write_or_a_flush_refused_is_said_with_where_it_went() {
    let none = trust::read(Path::new("/nowhere"));
    for writes in [true, false] {
        let port = servers::plain(1, |mut s, _| {
            let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nthe whole page");
        });
        let url = format!("http://127.0.0.1:{port}/");
        let failed = get::fetch_into(&url, &none, TIMEOUT, &mut Refusing { writes }, "the sink");
        let said = failed.map_err(|f| said::failure(&f, &none));
        assert_eq!(said, Err(String::from("could not write the sink: no room")), "writes {writes}");
    }
}

#[test]
fn a_redirect_whose_body_a_reset_cuts_is_followed() {
    let none = trust::read(Path::new("/nowhere"));
    let port = servers::resetting_then(
        b"HTTP/1.0 302 Found\r\nLocation: /end\r\n\r\nmoved, and cut",
        b"HTTP/1.0 200 OK\r\n\r\nend",
    );
    assert_eq!(fetched(&format!("http://127.0.0.1:{port}/"), &none), Ok(b"end".to_vec()));
}

/// Run again as a child of this test binary, with every variable ureq reads a proxy from naming a
/// port nothing answers on.
#[test]
fn no_proxy_the_environment_names_is_used() {
    const NAME: &str = "tests::no_proxy_the_environment_names_is_used";
    if std::env::var_os("FETCH_TEST_PROXIES_NAMED").is_some() {
        let none = trust::read(Path::new("/nowhere"));
        let port = servers::plain(1, |mut s, _| {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        });
        assert_eq!(fetched(&format!("http://127.0.0.1:{port}/"), &none), Err(String::from("the server answered 404")));
        let port = servers::tls(b"HTTP/1.0 200 OK\r\n\r\npage", true);
        assert_eq!(fetched(&format!("https://127.0.0.1:{port}/"), &trusting_the_fixtures()), Ok(b"page".to_vec()));
        return;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([NAME, "--exact", "--test-threads=1"]).env("FETCH_TEST_PROXIES_NAMED", "1");
    for var in ["ALL_PROXY", "all_proxy", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        child.env(var, "http://127.0.0.1:9");
    }
    let ran = child.env_remove("NO_PROXY").env_remove("no_proxy").output().unwrap();
    let out = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success() && out.contains(" 1 passed"), "{out}{}", String::from_utf8_lossy(&ran.stderr));
}
