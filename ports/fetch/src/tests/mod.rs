mod servers;

use std::io::Write;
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

#[test]
fn each_feature_graviola_needs_is_named_when_missing() {
    assert!(cpu::missing(|_| true).is_empty());
    for feature in cpu::NEEDED {
        assert_eq!(cpu::missing(|f| f != feature), [feature]);
    }
    assert!(cpu::NEEDED.contains(&"bmi2"), "graviola's P-256 code runs mulx without asking");
}

#[test]
fn trust_is_mozillas_and_every_authority_file_beside_them() {
    let none = trust::read(&scratch("none").join("absent"));
    assert_eq!((none.added, none.certificates.len(), none.refused.len()), (None, none.mozilla, 0));
    assert!(none.mozilla > 100, "{}", none.mozilla);
    let dir = scratch("two");
    std::fs::write(dir.join("a.pem"), include_bytes!("data/authority.pem")).unwrap();
    std::fs::write(dir.join("b.pem"), include_bytes!("data/leaf.pem")).unwrap();
    std::fs::write(dir.join("ignored.txt"), b"not a .pem file").unwrap();
    let two = trust::read(&dir);
    assert_eq!((two.added, two.certificates.len()), (Some(2), two.mozilla + 2), "{:?}", two.refused);
}

#[test]
fn an_authority_file_not_read_whole_is_refused_whole_and_named() {
    let authority = include_str!("data/authority.pem");
    let key = include_str!("data/leaf.key");
    let junk = "-----BEGIN CERTIFICATE-----\nAAECAwQFBgcICQ==\n-----END CERTIFICATE-----\n";
    let unnamed = "-----BEGIN NOTHING WE KNOW-----\nAAECAwQFBgcICQ==\n-----END NOTHING WE KNOW-----\n";
    let cut = &authority[..authority.len() / 2];
    for (name, text) in [
        ("key", format!("{key}{authority}")),
        ("junk", format!("{authority}{junk}")),
        ("unnamed", format!("{authority}{unnamed}")),
        ("cut", format!("{authority}{cut}")),
        ("empty", String::new()),
    ] {
        let dir = scratch(name);
        std::fs::write(dir.join("bad.pem"), text).unwrap();
        let read = trust::read(&dir);
        assert_eq!((read.added, read.certificates.len()), (Some(0), read.mozilla), "{name}");
        assert_eq!(read.refused.len(), 1, "{name}");
        assert!(read.refused[0].contains("bad.pem") && read.refused[0].ends_with("none of it is trusted"), "{name}");
    }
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
    let port = servers::resetting(b"HTTP/1.0 200 OK\r\n\r\nthe first half");
    assert!(matches!(get::fetch(&asked(port), &none, DEADLINE), Err(Failure::Body(_))));
    assert_eq!(std::fs::read(&file).unwrap(), b"as it was");
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nthe whole page");
    });
    assert!(get::fetch(&asked(port), &none, DEADLINE).is_ok());
    assert_eq!(std::fs::read(&file).unwrap(), b"the whole page");
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, [std::ffi::OsString::from("page")], "nothing written beside it is left");
}
