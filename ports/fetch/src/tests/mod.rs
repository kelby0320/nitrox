mod authorities;
mod servers;
mod wording;

use std::io::ErrorKind::{AlreadyExists, NotFound};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::args::{self, Asked};
use crate::get::{self, Failure};
use crate::{cpu, said, trust};

const DEADLINE: Duration = Duration::from_secs(10);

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
    get::fetch_into(url, trust, DEADLINE, &mut out, "a buffer").map_err(|f| said::failure(&f, trust))?;
    Ok(out)
}

#[test]
fn the_arguments_are_a_url_and_perhaps_a_file() {
    let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    assert_eq!(args::parse(&s(&["https://x/"])), Ok(Asked { url: "https://x/".into(), to: None }));
    let to = Asked { url: "https://x/".into(), to: Some("f".into()) };
    assert_eq!(args::parse(&s(&["-o", "f", "https://x/"])), Ok(to));
    for wrong in [&[][..], &["-o"], &["-o", "f"], &["a", "b"], &["-x", "f", "u"], &["-o", "f", "-u"]] {
        assert!(args::parse(&s(wrong)).is_err(), "{wrong:?}");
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
fn the_whole_fetch_is_held_to_its_deadline() {
    let none = trust::read(Path::new("/nowhere"));
    let port = servers::plain(1, |_s, _| std::thread::sleep(Duration::from_secs(5)));
    let started = Instant::now();
    let mut out = Vec::new();
    let failed =
        get::fetch_into(&format!("http://127.0.0.1:{port}/"), &none, Duration::from_secs(1), &mut out, "a buffer");
    assert_eq!(failed.map_err(|f| said::failure(&f, &none)), Err(String::from("timed out")));
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
}

#[test]
fn a_failed_fetch_leaves_its_file_and_a_whole_one_replaces_it() {
    let none = trust::read(Path::new("/nowhere"));
    let dir = scratch("out");
    let file = dir.join("page");
    std::fs::write(&file, b"as it was").unwrap();
    let asked = |port: u16| Asked { url: format!("http://127.0.0.1:{port}/"), to: Some(file.display().to_string()) };
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    });
    assert!(matches!(get::fetch(&asked(port), &none, DEADLINE), Err(Failure::Asked(_))));
    assert_eq!(left(&dir), ["page"], "nothing written beside it is left by a refusal");
    let port = servers::resetting(b"HTTP/1.0 200 OK\r\n\r\nthe first half");
    assert!(matches!(get::fetch(&asked(port), &none, DEADLINE), Err(Failure::Body(_))));
    assert_eq!(left(&dir), ["page"], "nothing written beside it is left by a body cut short");
    assert_eq!(std::fs::read(&file).unwrap(), b"as it was");
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nthe whole page");
    });
    assert!(get::fetch(&asked(port), &none, DEADLINE).is_ok());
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
    let asked = Asked { url: format!("http://127.0.0.1:{port}/"), to: Some(file.display().to_string()) };
    match get::fetch(&asked, &none, DEADLINE) {
        Err(Failure::Written(to, e)) => assert_eq!((to, e.kind()), (beside.display().to_string(), AlreadyExists)),
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read(&beside).unwrap(), b"a file of the user's");
    assert_eq!(left(&dir), ["page.fetching"]);
    let asked = Asked { url: asked.url, to: Some(dir.join("absent/page").display().to_string()) };
    match get::fetch(&asked, &none, DEADLINE) {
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
    let asked = Asked { url: format!("http://127.0.0.1:{port}/"), to: Some(file.display().to_string()) };
    match get::fetch(&asked, &none, DEADLINE) {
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
        let failed = get::fetch_into(&url, &none, DEADLINE, &mut Refusing { writes }, "the sink");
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
