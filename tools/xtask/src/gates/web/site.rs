//! **`check-web`'s site**: an index with a stylesheet, a PNG, a JPEG, links and a form; a redirect
//! setting a cookie; a second page, taller than the window; a page its scripts build, a script and a
//! module that never end, and Preact's TodoMVC. Each file is written twice: its body, which the host
//! renders, and the whole response `openssl s_server -HTTP` serves, headers ours. The form posts over
//! plain HTTP to a server of xtask's, which keeps what it heard.

use crate::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Where `openssl s_server -HTTP` serves the site over HTTPS.
pub(crate) const HTTPS_PORT: u16 = 47_447;
/// Where xtask takes the form's `POST` over HTTP.
pub(crate) const POST_PORT: u16 = 47_448;
/// Where the link and the form's field are in the index, by its stylesheet: each one's centre. The
/// field is below an 880-pixel block, in the flow: Blitz leaves what is positioned out of how far a
/// page scrolls.
pub(crate) const LINK: (i32, i32) = (40, 152);
pub(crate) const FIELD: (i32, i32) = (140, 910);
/// Where the links to the scripted pages are in the index, each one's centre.
pub(crate) const SCRIPTED: (i32, i32) = (40, 202);
pub(crate) const LOOPING: (i32, i32) = (40, 242);
pub(crate) const AWAITING: (i32, i32) = (40, 282);
pub(crate) const TODO: (i32, i32) = (40, 322);
/// A spot of each page with nothing on it that takes a click.
pub(crate) const EMPTY: (i32, i32) = (700, 320);

const INDEX: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>The gate's index</title><link rel="stylesheet" href="style.css"></head>
<body><div class="top"><h1>The gate's site</h1>
<p>Served from the host over HTTPS, under the test authority's certificate.</p>
<div class="band"></div>
<img class="png" src="dot.png" alt=""><img class="jpeg" src="photo.jpg" alt="">
<a class="next" href="next">The second page</a>
<a class="scripted" href="scripted.html">A page its scripts build</a>
<a class="looping" href="looping.html">A script that never ends</a>
<a class="awaiting" href="awaiting.html">A module that never ends</a>
<a class="todo" href="todo/index.html">Preact's TodoMVC</a></div>
<form method="post" action="http://https.nitrox.test:47448/posted"><input class="word" name="word"></form>
</body></html>
"#;

const SECOND: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>The second page</title><link rel="stylesheet" href="style.css"></head>
<body><h1>The second page</h1>
<p>Reached through a redirect, which set a cookie.</p>
<img class="big" src="photo.jpg" alt=""><div class="tall"></div>
</body></html>
"#;

const STYLE: &str = "body { margin: 0; padding: 16px; font-family: sans-serif; background: #f4f1e8; color: #222 }
h1 { font-family: serif; font-size: 28px; margin: 0 0 8px }
.band { height: 32px; width: 360px; background: linear-gradient(90deg, #c0392b, #2980b9) }
.png { position: absolute; left: 420px; top: 40px }
.jpeg { position: absolute; left: 500px; top: 40px }
.next { position: absolute; left: 20px; top: 140px; font-size: 20px }
.scripted, .looping, .awaiting, .todo { position: absolute; left: 20px; font-size: 20px }
.scripted { top: 190px } .looping { top: 230px } .awaiting { top: 270px } .todo { top: 310px }
.top { height: 880px }
form { margin: 0 }
.word { display: block; margin: 0 0 0 4px; width: 240px; height: 28px }
.big { display: block; width: 320px; height: 200px; margin: 16px 0 }
.tall { height: 2400px; background: linear-gradient(#e0e8f0, #304050) }
";

/// A page its scripts build: an inline script, `scripted.js` beside it, a `fetch()`, storage and a
/// timer, each in an element of its own, so the order their answers come in draws nothing.
const SCRIPTED_PAGE: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>A page its scripts build</title><link rel="stylesheet" href="style.css"></head>
<body><h1>A page its scripts build</h1><div class="band"></div>
<noscript><p>Scripts are off.</p></noscript>
<ul id="built"></ul><p id="stored"></p><p id="fetched"></p><p id="later"></p>
<script>document.getElementById('built').innerHTML = '<li>Built by an inline script</li>';</script>
<script src="scripted.js"></script>
</body></html>
"#;

/// The script `scripted.html` names. Its cookies say what it read and what its `fetch()`es of
/// another origin did, which the form's `POST` carries back; none is drawn.
const SCRIPTED_JS: &str = r#"const line = (id, text) => { document.getElementById(id).textContent = text; };
const item = document.createElement('li');
item.textContent = 'Built by scripted.js';
document.getElementById('built').append(item);
localStorage.setItem('kept', 'A stored value, read back');
line('stored', localStorage.getItem('kept'));
fetch('data.txt').then((r) => r.text()).then((t) => line('fetched', t.trim()));
setTimeout(() => line('later', 'A timer, 200 ms later'), 200);
const read = document.cookie;
document.cookie = 'saw=' + (read.includes('gate=1') && !read.includes('secret') ? 'ok' : 'wrong') + '; Path=/';
const said = (name) => [() => { document.cookie = name + '=answered; Path=/'; }, () => { document.cookie = name + '=refused; Path=/'; }];
fetch('http://https.nitrox.test:47448/stolen').then(...said('other'));
fetch('away').then(...said('away'));
"#;

/// A page whose script builds a line, then never ends; and one whose module does so before a
/// top-level `await`.
const LOOPING_PAGE: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>A script that never ends</title><link rel="stylesheet" href="style.css"></head>
<body><h1>A script that never ends</h1><div class="band"></div><p id="first"></p>
<script>document.getElementById('first').textContent = 'Its line, before the loop'; while (true) {}</script>
</body></html>
"#;
const AWAITING_PAGE: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>A module that never ends</title><link rel="stylesheet" href="style.css"></head>
<body><h1>A module that never ends</h1><div class="band"></div><p id="first"></p>
<script type="module">document.getElementById('first').textContent = 'Its line, before the loop'; for (;;) {} await 0;</script>
</body></html>
"#;

/// The JPEG, made once by ImageMagick, as xtask encodes none: an input, from which the host computes
/// what is expected as the guest does.
const PHOTO: &[u8] = include_bytes!("photo.jpg");

/// The site as written: the bodies, for the host's render, and the whole responses, for the server.
pub(crate) struct Site {
    pub(crate) files: PathBuf,
    www: PathBuf,
}

/// Write the site under `dir`, anew.
pub(crate) fn write(dir: &Path) -> R<Site> {
    let (files, www) = (dir.join("files"), dir.join("www"));
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(&files)?;
    fs::create_dir_all(&www)?;
    let png = checkers()?;
    let html = String::from("text/html; charset=utf-8");
    let cookies = vec![
        (String::from("Content-Type"), html.clone()),
        (String::from("Set-Cookie"), String::from("gate=1; Path=/")),
        (String::from("Set-Cookie"), String::from("held=1; Path=/; Secure")),
    ];
    let mut gzipped = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzipped.write_all(STYLE.as_bytes())?;
    let css = vec![
        (String::from("Content-Type"), String::from("text/css")),
        (String::from("Content-Encoding"), String::from("gzip")),
    ];
    let typed = |kind: &str| vec![(String::from("Content-Type"), kind.to_string())];
    let pages: [(&str, &[u8], Vec<u8>); 5] = [
        ("index.html", INDEX.as_bytes(), response("200 OK", &cookies, INDEX.as_bytes())),
        ("style.css", STYLE.as_bytes(), response("200 OK", &css, &gzipped.finish()?)),
        ("dot.png", &png, response("200 OK", &typed("image/png"), &png)),
        ("photo.jpg", PHOTO, response("200 OK", &typed("image/jpeg"), PHOTO)),
        (
            "second.html",
            SECOND.as_bytes(),
            response("200 OK", &[(String::from("Content-Type"), html)], SECOND.as_bytes()),
        ),
    ];
    for (name, body, whole) in pages {
        fs::write(files.join(name), body)?;
        fs::write(www.join(name), whole)?;
    }
    let redirect = [
        (String::from("Location"), String::from("/second.html")),
        (String::from("Set-Cookie"), String::from("hop=1; Path=/")),
    ];
    fs::write(www.join("next"), response("302 Found", &redirect, b""))?;
    let secret = vec![
        (String::from("Content-Type"), String::from("text/html; charset=utf-8")),
        (String::from("Set-Cookie"), String::from("secret=1; Path=/; HttpOnly")),
    ];
    let scripted: [(&str, &[u8], Vec<u8>); 5] = [
        ("scripted.html", SCRIPTED_PAGE.as_bytes(), response("200 OK", &secret, SCRIPTED_PAGE.as_bytes())),
        ("scripted.js", SCRIPTED_JS.as_bytes(), response("200 OK", &typed("text/javascript"), SCRIPTED_JS.as_bytes())),
        ("data.txt", b"Answered by fetch()\n", response("200 OK", &typed("text/plain"), b"Answered by fetch()\n")),
        ("looping.html", LOOPING_PAGE.as_bytes(), response("200 OK", &typed("text/html"), LOOPING_PAGE.as_bytes())),
        ("awaiting.html", AWAITING_PAGE.as_bytes(), response("200 OK", &typed("text/html"), AWAITING_PAGE.as_bytes())),
    ];
    for (name, body, whole) in scripted {
        fs::write(files.join(name), body)?;
        fs::write(www.join(name), whole)?;
    }
    let away = [(String::from("Location"), String::from("http://https.nitrox.test:47448/taken"))];
    fs::write(www.join("away"), response("302 Found", &away, b""))?;
    todo(&files, &www)?;
    Ok(Site { files, www })
}

/// Preact's TodoMVC, as Blitz's script layer vendors it: its page and Preact's two builds.
fn todo(files: &Path, www: &Path) -> R<()> {
    let example = repo_root().join("third_party/blitz-vibey-script/examples/preact");
    for (name, kind) in [
        ("index.html", "text/html; charset=utf-8"),
        ("vendor/preact.min.js", "text/javascript"),
        ("vendor/hooks.umd.js", "text/javascript"),
    ] {
        let body = fs::read(example.join(name))?;
        for dir in [files, www] {
            fs::create_dir_all(dir.join("todo/vendor"))?;
        }
        fs::write(files.join("todo").join(name), &body)?;
        let typed = [(String::from("Content-Type"), kind.to_string())];
        fs::write(www.join("todo").join(name), response("200 OK", &typed, &body))?;
    }
    Ok(())
}

/// A whole HTTP/1.0 response, which the connection's close ends.
fn response(status: &str, headers: &[(String, String)], body: &[u8]) -> Vec<u8> {
    let mut head = format!("HTTP/1.0 {status}\r\n");
    for (name, value) in headers {
        head += &format!("{name}: {value}\r\n");
    }
    head += &format!("Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    [head.as_bytes(), body].concat()
}

/// A 48-pixel square of four colours in 8-pixel squares: a PNG decoded wrong shows.
fn checkers() -> R<Vec<u8>> {
    const COLOURS: [[u8; 3]; 4] = [[0x20, 0x60, 0xa0], [0xe0, 0xc0, 0x30], [0x30, 0x90, 0x50], [0xb0, 0x30, 0x60]];
    let mut pixels = Vec::with_capacity(48 * 48 * 3);
    for y in 0..48 {
        for x in 0..48 {
            pixels.extend(COLOURS[(x / 8 + y / 8 * 2) % 4]);
        }
    }
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 48, 48);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(png)
}

/// `openssl s_server -HTTP`, serving the site under the test authority's leaf, until dropped.
pub(crate) struct Https(Child);

impl Drop for Https {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Serve `site` over HTTPS, refused if the port is taken or the server does not answer.
pub(crate) fn serve(site: &Site) -> R<Https> {
    if TcpListener::bind(("127.0.0.1", HTTPS_PORT)).is_err() {
        return Err(format!("something holds 127.0.0.1:{HTTPS_PORT}, which check-web's site needs").into());
    }
    let tls = crate::tls_peers::certificates()?;
    let accept = format!("127.0.0.1:{HTTPS_PORT}");
    let mut server = Command::new("openssl");
    server.args(["s_server", "-quiet", "-HTTP", "-accept", &accept]);
    server.args([
        "-cert",
        &tls.join("leaf.pem").display().to_string(),
        "-key",
        &tls.join("leaf.key").display().to_string(),
    ]);
    let log = fs::File::create(site.www.with_file_name("server.log"))?;
    let child = server.current_dir(&site.www).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).spawn();
    let mut https = Https(child.map_err(|e| format!("openssl s_server on {HTTPS_PORT}: {e}"))?);
    if !crate::tls_peers::answers(HTTPS_PORT, &mut https.0) {
        return Err(format!("openssl s_server on 127.0.0.1:{HTTPS_PORT} did not answer").into());
    }
    Ok(https)
}

/// A request the form's server heard: its method, path, headers and body.
#[derive(Clone, Debug, Default)]
pub(crate) struct Heard {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl Heard {
    /// The value of header `name`, lowercase, if it came.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// The form's server, until dropped: what it heard.
pub(crate) struct Posts {
    pub(crate) heard: Arc<Mutex<Vec<Heard>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Posts {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Take every request over HTTP, the form's `POST` and any a script should never have sent, each
/// answered with a page saying what came.
pub(crate) fn take_posts() -> R<Posts> {
    let listener = TcpListener::bind(("127.0.0.1", POST_PORT))
        .map_err(|e| format!("check-web's form server cannot take 127.0.0.1:{POST_PORT}: {e}"))?;
    listener.set_nonblocking(true)?;
    let (heard, stop) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)));
    let (kept, stopped) = (heard.clone(), stop.clone());
    std::thread::spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => answer(stream, &kept),
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });
    Ok(Posts { heard, stop })
}

/// Hear one request whole, keep it, and answer with a page.
fn answer(stream: TcpStream, kept: &Mutex<Vec<Heard>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    let _ = reader.read_line(&mut first);
    let mut words = first.split_whitespace();
    let mut heard = Heard {
        method: words.next().unwrap_or("").into(),
        path: words.next().unwrap_or("").into(),
        ..Heard::default()
    };
    let mut line = String::new();
    while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
        if let Some((name, value)) = line.trim_end().split_once(':') {
            heard.headers.push((name.to_ascii_lowercase(), value.trim().to_string()));
        }
        line.clear();
    }
    let length = heard.header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
    heard.body = vec![0; length];
    let _ = reader.read_exact(&mut heard.body);
    let said = String::from_utf8_lossy(&heard.body).replace('&', "&amp;").replace('<', "&lt;");
    let page = format!(
        "<!DOCTYPE html><html><head><title>Posted</title></head><body><h1>Posted</h1><p>{said}</p></body></html>"
    );
    if let Ok(mut kept) = kept.lock() {
        kept.push(heard);
    }
    let html = [(String::from("Content-Type"), String::from("text/html"))];
    let _ = reader.into_inner().write_all(&response("200 OK", &html, page.as_bytes()));
}
