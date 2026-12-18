//! The client: its redirects, the caller's choices, and a body read to a limit or stopped.

use std::cell::Cell;
use std::io::Write;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use ureq::http::Method;

use crate::jar::Jar;
use crate::servers::{self, Heard};
use crate::{Choices, Client, Failure, Request, join, said, trust};

/// `undone by ureq`, as gzip compresses it.
const GZIPPED: [u8; 34] = [
    0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x03, 0x2b, 0xcd, 0x4b, 0xc9, 0xcf, 0x4b, 0x55, 0x48, 0xaa,
    0x54, 0x28, 0x2d, 0x4a, 0x2d, 0x04, 0x00, 0xef, 0xc9, 0x6f, 0x46, 0x0e, 0x00, 0x00, 0x00,
];

fn choices() -> Choices {
    Choices { timeout: Duration::from_secs(10), redirects: 20, statuses_fail: false, gzip: true, user_agent: None }
}

fn client(choices: Choices) -> Client {
    Client::new(&trust::read(Path::new("/nowhere")), choices)
}

fn answered(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let head = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    [head.as_bytes(), body].concat()
}

fn post(url: &str, body: &str) -> Request {
    Request {
        method: Method::POST,
        url: url.to_string(),
        headers: Vec::new(),
        body: Some((String::from("application/x-www-form-urlencoded"), body.as_bytes().to_vec())),
        origin: None,
        deadline: None,
    }
}

/// **A 302 or 303 turns a `POST` into a `GET`, a 307 keeps it; each hop's cookie goes on.**
#[test]
fn a_redirect_turns_or_keeps_a_post_by_its_status_and_carries_its_cookie() {
    let (port, heard) = servers::hearing(4, |asked: &Heard| match asked.path.as_str() {
        "/form" => answered("302 Found", "Location: /landed\r\nSet-Cookie: hop=1\r\n", b""),
        "/keep" => answered("307 Temporary Redirect", "Location: kept\r\n", b""),
        _ => answered("200 OK", "", b"ok"),
    });
    let (client, jar) = (client(choices()), Jar::new());
    let landed = client.send(post(&format!("http://127.0.0.1:{port}/form"), "a=1"), Some(&jar), &|| false);
    assert_eq!(landed.unwrap().url, format!("http://127.0.0.1:{port}/landed"));
    let kept = client.send(post(&format!("http://127.0.0.1:{port}/keep"), "b=2"), Some(&jar), &|| false).unwrap();
    assert_eq!((kept.status, kept.read(100, &|| false).unwrap()), (200, b"ok".to_vec()));
    let heard = heard.lock().unwrap();
    let seen: Vec<(&str, &str, &[u8], Option<&str>)> =
        heard.iter().map(|h| (h.method.as_str(), h.path.as_str(), h.body.as_slice(), h.header("cookie"))).collect();
    assert_eq!(
        seen,
        [
            ("POST", "/form", &b"a=1"[..], None),
            ("GET", "/landed", &b""[..], Some("hop=1")),
            ("POST", "/keep", &b"b=2"[..], Some("hop=1")),
            ("POST", "/kept", &b"b=2"[..], Some("hop=1")),
        ]
    );
    assert_eq!(heard[3].header("content-type"), Some("application/x-www-form-urlencoded"));
}

/// **A redirect's body is dropped unread**, so a reset that cuts it cannot fail the hop.
#[test]
fn a_redirect_whose_body_a_reset_cuts_is_followed() {
    let port = servers::resetting_then(
        b"HTTP/1.0 302 Found\r\nLocation: /end\r\n\r\nmoved, and cut",
        b"HTTP/1.0 200 OK\r\n\r\nend",
    );
    let answer = client(choices()).send(Request::get(&format!("http://127.0.0.1:{port}/")), None, &|| false);
    assert_eq!(answer.unwrap().read(100, &|| false).unwrap(), b"end");
}

/// **A redirect with no `Location`, or more of them than chosen, fails, said so.**
#[test]
fn a_redirect_nowhere_or_one_too_many_fails() {
    let none = trust::read(Path::new("/nowhere"));
    let port = servers::plain(1, |mut s, _| {
        let _ = s.write_all(&answered("302 Found", "", b""));
    });
    let nowhere = client(choices()).send(Request::get(&format!("http://127.0.0.1:{port}/")), None, &|| false);
    assert_eq!(said::failure(&nowhere.err().unwrap(), &none), "a redirect named nowhere to go");
    let port = servers::plain(3, |mut s, _| {
        let _ = s.write_all(&answered("301 Moved Permanently", "Location: /again\r\n", b""));
    });
    let twice = Choices { redirects: 2, ..choices() };
    let looping = client(twice).send(Request::get(&format!("http://127.0.0.1:{port}/")), None, &|| false);
    assert_eq!(said::failure(&looping.err().unwrap(), &none), "more than 2 redirects");
}

/// **A `Location` is read against the URL it answered** as RFC 3986 § 5.2 reads a reference: every
/// example of § 5.4, normal and abnormal.
#[test]
fn a_location_is_read_against_the_url_it_answered() {
    let examples = [
        ("g:h", "g:h"),
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q#s"),
        ("g#s", "http://a/b/c/g#s"),
        ("g?y#s", "http://a/b/c/g?y#s"),
        (";x", "http://a/b/c/;x"),
        ("g;x", "http://a/b/c/g;x"),
        ("g;x?y#s", "http://a/b/c/g;x?y#s"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("./", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../..", "http://a/"),
        ("../../", "http://a/"),
        ("../../g", "http://a/g"),
        ("../../../g", "http://a/g"),
        ("../../../../g", "http://a/g"),
        ("/./g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g.", "http://a/b/c/g."),
        (".g", "http://a/b/c/.g"),
        ("g..", "http://a/b/c/g.."),
        ("..g", "http://a/b/c/..g"),
        ("./../g", "http://a/b/g"),
        ("./g/.", "http://a/b/c/g/"),
        ("g/./h", "http://a/b/c/g/h"),
        ("g/../h", "http://a/b/c/h"),
        ("g;x=1/./y", "http://a/b/c/g;x=1/y"),
        ("g;x=1/../y", "http://a/b/c/y"),
        ("g?y/./x", "http://a/b/c/g?y/./x"),
        ("g?y/../x", "http://a/b/c/g?y/../x"),
        ("g#s/./x", "http://a/b/c/g#s/./x"),
        ("g#s/../x", "http://a/b/c/g#s/../x"),
        ("http:g", "http:g"),
    ];
    let wrong: Vec<String> = examples
        .iter()
        .filter_map(|&(reference, expected)| {
            let joined = joined("http://a/b/c/d;p?q", reference);
            (joined.as_deref() != Some(expected)).then(|| format!("{reference:?} gave {joined:?}, not {expected:?}"))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn joined(base: &str, reference: &str) -> Option<String> {
    Some(join(base, reference))
}

/// **A status of 400 or more is an answer, or a failure, as the caller chose.**
#[test]
fn a_status_is_an_answer_or_a_failure_as_chosen() {
    let missing = || servers::plain(1, |mut s, _| drop(s.write_all(&answered("404 Not Found", "", b"missing"))));
    let url = |port: u16| format!("http://127.0.0.1:{port}/");
    let answer = client(choices()).send(Request::get(&url(missing())), None, &|| false).unwrap();
    assert_eq!((answer.status, answer.read(100, &|| false).unwrap()), (404, b"missing".to_vec()));
    let failing = Choices { statuses_fail: true, ..choices() };
    let failed = client(failing).send(Request::get(&url(missing())), None, &|| false);
    assert!(matches!(failed, Err(Failure::Asked(ureq::Error::StatusCode(404)))));
}

/// **gzip is offered as chosen, and undone when it comes.**
#[test]
fn gzip_is_offered_as_chosen_and_undone() {
    let (port, heard) = servers::hearing(2, |_| answered("200 OK", "Content-Encoding: gzip\r\n", &GZIPPED));
    let url = format!("http://127.0.0.1:{port}/");
    let offered = client(choices()).send(Request::get(&url), None, &|| false).unwrap();
    assert_eq!(offered.read(100, &|| false).unwrap(), b"undone by ureq");
    let plain = Choices { gzip: false, user_agent: Some(String::from("named/1")), ..choices() };
    client(plain).send(Request::get(&url), None, &|| false).unwrap();
    let heard = heard.lock().unwrap();
    assert_eq!((heard[0].header("accept-encoding"), heard[1].header("accept-encoding")), (Some("gzip"), None));
    assert_eq!(heard[1].header("user-agent"), Some("named/1"));
}

/// **A body past its limit is refused, and one stopped is ended between its pieces.**
#[test]
fn a_body_past_its_limit_is_refused_and_one_stopped_ends_between_pieces() {
    let hundred = || servers::plain(1, |mut s, _| drop(s.write_all(&answered("200 OK", "", &[b'x'; 100]))));
    let get = |port: u16| client(choices()).send(Request::get(&format!("http://127.0.0.1:{port}/")), None, &|| false);
    assert_eq!(get(hundred()).unwrap().read(100, &|| false).map(|b| b.len()).ok(), Some(100));
    assert!(matches!(get(hundred()).unwrap().read(99, &|| false), Err(Failure::TooLarge(99))));
    let dripping = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\n");
        for _ in 0..20 {
            let _ = s.write_all(b"d").and_then(|()| s.flush());
            thread::sleep(Duration::from_millis(50));
        }
    });
    let asked = Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 3
    };
    assert!(matches!(get(dripping).unwrap().read(100, &stop), Err(Failure::Stopped)));
    assert_eq!(asked.get(), 4, "stopped at the fourth piece, not at the body's end");
}

/// **A request's deadline ends it however far it has come**: an answer that does not come, and a
/// body that comes too slowly, each well within the timeout of a step.
#[test]
fn a_requests_deadline_ends_it_however_far_it_has_come() {
    let silent = servers::plain(1, |s, _| {
        thread::sleep(Duration::from_secs(3));
        drop(s);
    });
    let dripping = servers::plain(1, |mut s, _| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\n");
        for _ in 0..20 {
            let _ = s.write_all(b"d").and_then(|()| s.flush());
            thread::sleep(Duration::from_millis(50));
        }
    });
    let within = |port: u16| {
        let deadline = Some(Instant::now() + Duration::from_millis(300));
        let request = Request { deadline, ..Request::get(&format!("http://127.0.0.1:{port}/")) };
        let started = Instant::now();
        let read = client(choices()).send(request, None, &|| false).and_then(|answer| answer.read(100, &|| false));
        (read, started.elapsed())
    };
    let (read, took) = within(silent);
    assert!(matches!(read, Err(Failure::Asked(ureq::Error::Timeout(_)))), "{read:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");
    let (read, took) = within(dripping);
    assert!(read.is_err() && took < Duration::from_millis(800), "{read:?} in {took:?}");
}

/// **An answer's URL keeps the fragment asked for**, or the one a redirect names in its place.
#[test]
fn an_answers_url_keeps_its_fragment_through_redirects() {
    let site = servers::serving(|heard: &Heard| match heard.path.as_str() {
        "/hop" => answered("302 Found", "Location: /end\r\n", b""),
        "/named" => answered("302 Found", "Location: /end#named\r\n", b""),
        _ => answered("200 OK", "", b"end"),
    });
    let base = format!("http://127.0.0.1:{}", site.port);
    let url =
        |asked: &str| client(choices()).send(Request::get(&format!("{base}{asked}")), None, &|| false).unwrap().url;
    assert_eq!(url("/end#here"), format!("{base}/end#here"));
    assert_eq!(url("/hop#kept"), format!("{base}/end#kept"));
    assert_eq!(url("/named#old"), format!("{base}/end#named"));
    assert_eq!(url("/hop"), format!("{base}/end"));
}

/// **A request held to an origin keeps it at every hop**: a redirect within it is followed, and
/// one away from it, or a first URL of another, fails unasked, so a page's script cannot be led
/// to another site with that site's cookies.
#[test]
fn a_request_held_to_an_origin_follows_no_redirect_away_from_it() {
    let (port, heard) = servers::hearing(3, |asked: &Heard| match asked.path.as_str() {
        "/same" => answered("302 Found", "Location: /landed\r\n", b""),
        "/away" => {
            let elsewhere = asked.header("host").unwrap_or_default().replace("127.0.0.1", "localhost");
            answered("302 Found", &format!("Location: http://{elsewhere}/taken\r\n"), b"")
        }
        _ => answered("200 OK", "", b"ok"),
    });
    let client = client(choices());
    let held = |path: &str| Request {
        origin: crate::Origin::of(&format!("http://127.0.0.1:{port}/")),
        ..Request::get(&format!("http://127.0.0.1:{port}{path}"))
    };
    let same = client.send(held("/same"), None, &|| false).unwrap();
    assert_eq!((same.url, same.status), (format!("http://127.0.0.1:{port}/landed"), 200));
    let away = client.send(held("/away"), None, &|| false).err().unwrap();
    let to = format!("http://localhost:{port}/taken");
    assert!(matches!(&away, Failure::Origin(url) if *url == to), "{away:?}");
    assert_eq!(
        said::failure(&away, &trust::read(Path::new("/nowhere"))),
        format!("{to}, of another origin than the page's")
    );
    let first = Request { url: format!("http://localhost:{port}/first"), ..held("/") };
    assert!(matches!(client.send(first, None, &|| false), Err(Failure::Origin(_))));
    let heard: Vec<String> = heard.lock().unwrap().iter().map(|h| h.path.clone()).collect();
    assert_eq!(heard, ["/same", "/landed", "/away"], "nothing asked away from the origin");
    let default_port = crate::Origin::of("https://a.example/").unwrap();
    assert_eq!(Some(default_port), crate::Origin::of("HTTPS://A.example:443/x"));
}
