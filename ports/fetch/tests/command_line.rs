//! `fetch` as a shell runs it: what it says where, the file it writes, and how it ends.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const PAGE: &[u8] = b"the whole page";

/// A plain server answering `connections` requests with [`PAGE`].
fn serving(connections: usize) -> u16 {
    answering(connections, |_| [b"HTTP/1.0 200 OK\r\n\r\n", PAGE].concat())
}

/// A plain server answering `connections` requests, each with what `answer` makes of its path.
fn answering(connections: usize, answer: impl Fn(&str) -> Vec<u8> + Send + 'static) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(connections).flatten() {
            let mut reader = BufReader::new(stream);
            let (mut first, mut line) = (String::new(), String::new());
            let _ = reader.read_line(&mut first);
            while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                line.clear();
            }
            let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
            let _ = reader.into_inner().write_all(&answer(&path));
        }
    });
    port
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fetch-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fetch(args: &[&str], dir: &Path) -> Output {
    let mut fetch = Command::new(env!("CARGO_BIN_EXE_fetch"));
    fetch.args(args).current_dir(dir).env("PWD", dir).output().unwrap()
}

fn said(out: &Output) -> (Option<i32>, String, String) {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (out.status.code(), text(&out.stdout), text(&out.stderr))
}

#[test]
fn help_and_version_are_answered_on_stdout() {
    let dir = scratch("help");
    let (code, out, err) = said(&fetch(&["--help"], &dir));
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert!(out.starts_with("usage: fetch [-o FILE | -O] [-q] [--timeout SECONDS] URL\n"), "{out}");
    assert!(out.contains("  -o, --output FILE ") && out.contains("      --version "), "{out}");
    let (code, out, err) = said(&fetch(&["--version"], &dir));
    assert_eq!((code, out.starts_with("fetch (nitrox ports) "), err.as_str()), (Some(0), true, ""));
}

#[test]
fn a_command_line_it_cannot_read_ends_2_pointing_at_help() {
    let dir = scratch("usage");
    for (args, said_) in [
        (&["--bogus", "x"][..], "fetch: unknown flag `--bogus` (try --help)\n"),
        (&[][..], "fetch: no URL (try --help)\n"),
        (&["-o", "f", "-O", "x"][..], "fetch: -o and -O both name the file (try --help)\n"),
        (&["-o", "", "http://127.0.0.1:9/"][..], "fetch: -o needs a FILE, not an empty name (try --help)\n"),
        (&[""][..], "fetch: an empty URL (try --help)\n"),
        (&["--help", "--bogus"][..], "fetch: unknown flag `--bogus` (try --help)\n"),
        (
            &["--timeout", "18446744073709551615", "x"][..],
            "fetch: --timeout takes whole seconds from 1 to 86400, not `18446744073709551615` (try --help)\n",
        ),
    ] {
        assert_eq!(said(&fetch(args, &dir)), (Some(2), String::new(), said_.to_string()), "{args:?}");
    }
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "nothing written for a line it could not read");
}

#[test]
fn the_timeout_asked_for_is_the_one_kept() {
    let dir = scratch("timeout");
    // Never accepted, its connections are made in the kernel's backlog and never answered.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}/", silent.local_addr().unwrap().port());
    let started = Instant::now();
    let mut fetch = Command::new(env!("CARGO_BIN_EXE_fetch"));
    let mut child = fetch.args(["--timeout", "1", &url]).current_dir(&dir).stderr(Stdio::piped()).spawn().unwrap();
    while child.try_wait().unwrap().is_none() && started.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let ended = child.wait_with_output().unwrap();
    let took = started.elapsed();
    assert_eq!(ended.status.code(), Some(1), "{took:?}");
    assert_eq!(String::from_utf8_lossy(&ended.stderr), format!("fetch: {url}: timed out\n"));
    assert!(took < Duration::from_secs(5), "within --timeout 1, not 30: {took:?}");
    drop(silent);
}

#[test]
fn a_body_to_stdout_is_all_it_says() {
    let dir = scratch("stdout");
    let url = format!("http://127.0.0.1:{}/page.txt", serving(1));
    assert_eq!(said(&fetch(&[&url], &dir)), (Some(0), String::from_utf8_lossy(PAGE).into_owned(), String::new()));
}

#[test]
fn a_body_to_a_file_is_said_with_its_length_unless_quiet() {
    let dir = scratch("files");
    let url = format!("http://127.0.0.1:{}/dir/page.txt?x=1", serving(4));
    let ended = |args: &[&str]| said(&fetch(args, &dir));
    assert_eq!(ended(&["-O", &url]), (Some(0), String::new(), String::from("fetch: 14 bytes to page.txt\n")));
    assert_eq!(std::fs::read(dir.join("page.txt")).unwrap(), PAGE, "named by the URL, in the working directory");
    assert_eq!(ended(&["-o", "out", &url]), (Some(0), String::new(), String::from("fetch: 14 bytes to out\n")));
    assert_eq!(std::fs::read(dir.join("out")).unwrap(), PAGE);
    for quiet in [&["-qO", &url][..], &["-q", "-o", "out", &url]] {
        assert_eq!(ended(quiet), (Some(0), String::new(), String::new()), "{quiet:?}");
    }
}

#[test]
fn the_file_named_is_the_url_asked_for_not_a_redirect() {
    let dir = scratch("redirect");
    let port = answering(2, |path| match path {
        "/dir/asked.txt" => b"HTTP/1.0 302 Found\r\nLocation: /elsewhere/moved.txt\r\n\r\n".to_vec(),
        _ => [b"HTTP/1.0 200 OK\r\n\r\n", PAGE].concat(),
    });
    let url = format!("http://127.0.0.1:{port}/dir/asked.txt");
    assert_eq!(
        said(&fetch(&["-O", &url], &dir)),
        (Some(0), String::new(), String::from("fetch: 14 bytes to asked.txt\n"))
    );
    assert_eq!(std::fs::read(dir.join("asked.txt")).unwrap(), PAGE);
    assert!(!dir.join("moved.txt").exists());
}

/// A stderr no one reads is let go: the file is already in place, and a fetch that failed still
/// ends 1, never 101 as a panic would.
#[test]
fn a_stderr_no_one_reads_changes_no_exit() {
    let dir = scratch("stderr");
    let url = format!("http://127.0.0.1:{}/page.txt", serving(1));
    for (args, code) in [(&["-o", "out", &url][..], 0), (&["http://127.0.0.1:9/"][..], 1), (&["--bogus"][..], 2)] {
        let mut fetch = Command::new(env!("CARGO_BIN_EXE_fetch"));
        let mut child =
            fetch.args(args).current_dir(&dir).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        drop(child.stderr.take());
        assert_eq!(child.wait().unwrap().code(), Some(code), "{args:?}");
    }
    assert_eq!(std::fs::read(dir.join("out")).unwrap(), PAGE);
}

#[test]
fn a_url_whose_name_is_no_file_name_is_refused_before_it_is_fetched() {
    let dir = scratch("unnamed");
    let (code, out, err) = said(&fetch(&["-O", "http://127.0.0.1:9/a%2Fb"], &dir));
    assert_eq!((code, out.as_str()), (Some(1), ""));
    assert!(err.starts_with("fetch: http://127.0.0.1:9/a%2Fb: ") && err.ends_with("give the file with -o\n"), "{err}");
}
