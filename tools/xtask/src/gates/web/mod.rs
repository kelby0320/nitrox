//! `check-web`: `nxweb` browses a site the host serves, and each page it shows is the host's render.

mod site;

use crate::screen::parse_ppm;
use crate::*;
use std::time::Duration;

use super::page::{self, Rendered};

/// The MAC boot-probe knows `check-web`'s machine by (`bootprobe/net.rs`).
const MAC: &str = "52:54:00:4e:58:03";
/// The site's index, as boot-probe opens it.
const INDEX: &str = "https://https.nitrox.test:47447/index.html";
const SECOND: &str = "https://https.nitrox.test:47447/second.html";
const POSTED: &str = "http://https.nitrox.test:47448/posted";
const SCRIPTED: &str = "https://https.nitrox.test:47447/scripted.html";
const LOOPING: &str = "https://https.nitrox.test:47447/looping.html";
const AWAITING: &str = "https://https.nitrox.test:47447/awaiting.html";
const TODO: &str = "https://https.nitrox.test:47447/todo/index.html";
/// What `nxweb` says of a script its time limit stopped.
const STOPPED: &str = "ran past its time limit";
/// How far three detents of the wheel scroll a page: Blitz's three lines of 20 pixels each.
const WHEELED: f64 = 180.0;
const WORD: &str = "nitrox";

/// Where `nxweb` says its page and toolbar are on the screen.
struct Window {
    page: (i32, i32, u32, u32),
    back: (i32, i32),
    forward: (i32, i32),
    address: (i32, i32),
    scripts: (i32, i32),
}

/// `cargo xtask check-web`: the test image, one NIC of [`MAC`], the gate's DNS server, the site over
/// HTTPS and the form's server over HTTP; boot-probe opens `nxweb` on the index, and the gate drives
/// its window.
pub(crate) fn cmd_check_web(accel: Accel) -> R<()> {
    preflight_accel(accel)?;
    cmd_image(BuildMode::TestHarness)?;
    let blitz = page::host_blitz_render()?;
    let ovmf = locate_ovmf()?;
    let work = build_cache().join("web");
    let site = site::write(&work)?;
    let _dns = crate::net_peers::Peers::start()?;
    let _https = site::serve(&site)?;
    let posts = site::take_posts()?;
    crate::qemu::require_user_network()?;
    let size = DisplaySize::GATE;
    let qmp_sock = build_cache().join("qmp-web.sock");
    let _ = fs::remove_file(&qmp_sock);
    let mut cmd = Command::new("qemu-system-x86_64");
    qemu_base_args(&mut cmd, &ovmf, accel, Some(size))?;
    qmp_args(&mut cmd, &qmp_sock);
    cmd.arg("-drive").arg(format!("format=raw,file={}", image_path().display()));
    cmd.args(["-netdev", "user,id=web", "-device", &format!("e1000e,netdev=web,mac={MAC}")]);
    cmd.args(["-display", "none", "-chardev", "stdio,id=hostserial,signal=off", "-serial", "chardev:hostserial"]);
    cmd.args(["-smp", "4", "-no-reboot"]);
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());

    println!("xtask: web gate — booting, and browsing the host's site…\n");
    let mut session = Session::spawn(cmd, "check-web")?;
    let mut qmp = Qmp::connect(&qmp_sock)?;
    qmp.screen = Some(size);
    if !session.expect_within("boot-probe: nxweb: page at ", Duration::from_secs(300))? {
        return Err("nxweb never said where its page is".into());
    }
    let window = window(&session.rest_of_line()?)?;
    let (x, y, width, height) = window.page;
    let held = |what: &str, file: &str, scroll: f64, guest: Rendered, qmp: &mut Qmp| -> R<()> {
        let shot = work.join(format!("{}.ppm", what.replace(' ', "-")));
        let flags = ["--size".into(), format!("{width}x{height}"), "--scroll".into(), format!("{}", scroll as u32)];
        let host = page::render(
            &blitz,
            &flags,
            site.files.join(file).as_os_str(),
            shot.with_extension("host.ppm").as_os_str(),
        )?;
        page::held(&guest, &host, what)?;
        let left_out = on_screen(qmp, &window, &shot, what)?;
        println!(
            "  ok: {what} is the host's render, {}, on the screen but the frame's corner ({left_out} pixels)",
            host.pixels
        );
        Ok(())
    };

    // A page whose scripts run draws again as their answers and timers come: the picture held is
    // the first of the guest's that is the host's, or the last before none came for `QUIET`; and
    // then the screen.
    let scripted = |what: &str,
                    file: &str,
                    more: &[&str],
                    first: Option<Rendered>,
                    session: &mut Session,
                    qmp: &mut Qmp| {
        let shot = work.join(format!("{}.ppm", what.replace(' ', "-")));
        let mut flags = vec!["--size".into(), format!("{width}x{height}"), "--scripts".into()];
        flags.extend(more.iter().map(|f| f.to_string()));
        let host = page::render(
            &blitz,
            &flags,
            site.files.join(file).as_os_str(),
            shot.with_extension("host.ppm").as_os_str(),
        )?;
        let mut guest = first;
        while guest.as_ref() != Some(&host) {
            match next_picture(session)? {
                Some(next) => guest = Some(next),
                None => break,
            }
        }
        let guest = guest.ok_or_else(|| format!("no picture of {what} in {} s", QUIET.as_secs()))?;
        page::held(&guest, &host, what)?;
        let left_out = on_screen(qmp, &window, &shot, what)?;
        println!(
            "  ok: {what} is the host's render with scripts, {}, on the screen but the frame's corner ({left_out} pixels)",
            host.pixels
        );
        R::Ok(())
    };

    let (index, scroll) = shown(&mut session, INDEX)?;
    // The test image's own windows first: `ui-testclient`'s raise themselves until it passes, and
    // `input-testclient` opens an unseen window over the whole screen at the first press it reads,
    // unless it has gone idle and ended. Then a click on the address field raises `nxweb`.
    seen(&session, "ui-testclient: PASSED")?;
    seen(&session, "input-testclient: idle before the window phase")?;
    click_at(&mut qmp, &mut session, window.address.0, window.address.1)?;
    held("the index", "index.html", scroll, index, &mut qmp)?;

    click_at(&mut qmp, &mut session, x + site::LINK.0, y + site::LINK.1)?;
    let (second, scroll) = shown(&mut session, SECOND)?;
    held("the second page", "second.html", scroll, second, &mut qmp)?;

    move_pointer_to(&mut qmp, x + site::EMPTY.0, y + site::EMPTY.1)?;
    for _ in 0..3 {
        qmp.send_wheel(true)?;
        std::thread::sleep(Duration::from_millis(100));
    }
    let (wheeled, _) = picture_at(&mut session, |scroll| scroll == WHEELED)?;
    held("the second page wheeled", "second.html", WHEELED, wheeled, &mut qmp)?;

    click_at(&mut qmp, &mut session, window.back.0, window.back.1)?;
    let (again, scroll) = shown(&mut session, INDEX)?;
    held("the index again", "index.html", scroll, again, &mut qmp)?;

    click_at(&mut qmp, &mut session, x + site::SCRIPTED.0, y + site::SCRIPTED.1)?;
    let (built, _) = shown(&mut session, SCRIPTED)?;
    scripted("the page its scripts build", "scripted.html", &[], Some(built), &mut session, &mut qmp)?;
    click_at(&mut qmp, &mut session, window.scripts.0, window.scripts.1)?;
    let (off, scroll) = shown(&mut session, SCRIPTED)?;
    held("the page its scripts build, scripts off", "scripted.html", scroll, off, &mut qmp)?;
    click_at(&mut qmp, &mut session, window.scripts.0, window.scripts.1)?;
    let (on, _) = shown(&mut session, SCRIPTED)?;
    scripted("the page its scripts build, scripts on again", "scripted.html", &[], Some(on), &mut session, &mut qmp)?;
    click_at(&mut qmp, &mut session, window.back.0, window.back.1)?;
    shown(&mut session, INDEX)?;

    for (link, url, file, what) in [
        (site::LOOPING, LOOPING, "looping.html", "the page whose script never ends"),
        (site::AWAITING, AWAITING, "awaiting.html", "the page whose module never ends"),
    ] {
        let before = session.transcript().matches(STOPPED).count();
        click_at(&mut qmp, &mut session, x + link.0, y + link.1)?;
        let (first, _) = shown(&mut session, url)?;
        said_times(&session, STOPPED, before + 1)?;
        scripted(what, file, &[], Some(first), &mut session, &mut qmp)?;
        click_at(&mut qmp, &mut session, window.back.0, window.back.1)?;
        shown(&mut session, INDEX)?;
        println!("  ok: {what} was stopped at its time limit, and the window answers");
    }

    click_at(&mut qmp, &mut session, x + site::TODO.0, y + site::TODO.1)?;
    let (todo, _) = shown(&mut session, TODO)?;
    scripted("Preact's TodoMVC", "todo/index.html", &[], Some(todo), &mut session, &mut qmp)?;
    let flags = ["--size".into(), format!("{width}x{height}"), "--scripts".into()];
    let [fx, fy, fw, fh] = page::found(&blitz, &flags, ".new-todo", site.files.join("todo/index.html").as_os_str())?;
    let (fx, fy) = ((fx + fw / 2.0) as i32, (fy + fh / 2.0) as i32);
    click_at(&mut qmp, &mut session, x + fx, y + fy)?;
    type_answer(&mut qmp, WORD)?;
    let (click, text) = (format!("{fx},{fy}"), format!("{WORD}\\n"));
    let input = ["--click", click.as_str(), "--type", text.as_str()];
    scripted("Preact's TodoMVC, a todo typed and listed", "todo/index.html", &input, None, &mut session, &mut qmp)?;
    click_at(&mut qmp, &mut session, window.back.0, window.back.1)?;
    shown(&mut session, INDEX)?;

    click_at(&mut qmp, &mut session, x + site::EMPTY.0, y + site::EMPTY.1)?;
    press(&mut qmp, "end")?;
    let (_, end) = picture_at(&mut session, |scroll| scroll > 0.0)?;
    click_at(&mut qmp, &mut session, x + site::FIELD.0, y + site::FIELD.1 - end as i32)?;
    type_answer(&mut qmp, WORD)?;
    shown(&mut session, POSTED)?;
    posted_once(&posts)?;

    click_at(&mut qmp, &mut session, window.back.0, window.back.1)?;
    shown(&mut session, INDEX)?;
    click_at(&mut qmp, &mut session, window.forward.0, window.forward.1)?;
    shown(&mut session, POSTED)?;
    posted_once(&posts)?;
    println!("  ok: back and forward show the form's answer again, posted once");

    qmp.send_key("ctrl", true)?;
    press(&mut qmp, "w")?;
    qmp.send_key("ctrl", false)?;
    session.expect("boot-probe: nxweb: the gate's site browsed, and its window closed by Ctrl+W ok")?;
    expect_probe_pass(&session)?;
    println!("\nxtask: check-web passed");
    Ok(())
}

/// How long a scripted page may go without drawing again before its last picture is the one held:
/// a page a time limit stops takes about this under TCG.
const QUIET: Duration = Duration::from_secs(30);

/// The next picture `nxweb` says it drew, or `None` if none comes within [`QUIET`].
fn next_picture(session: &mut Session) -> R<Option<Rendered>> {
    if !session.expect_within("boot-probe: nxweb: pixels ", QUIET)? {
        return Ok(None);
    }
    Ok(Some(picture_read(session)?.0))
}

/// Wait until `nxweb` has said `what`, relayed, at least `times` times in the transcript.
fn said_times(session: &Session, what: &str, times: usize) -> R<()> {
    let until = std::time::Instant::now() + Duration::from_secs(120);
    while session.transcript().matches(what).count() < times {
        if std::time::Instant::now() > until {
            return Err(format!("{what:?} not said {times} times in two minutes").into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Wait until `line` is anywhere in the transcript, which `expect` would not find behind its cursor.
fn seen(session: &Session, line: &str) -> R<()> {
    let until = std::time::Instant::now() + Duration::from_secs(120);
    while !session.transcript().contains(line) {
        if std::time::Instant::now() > until {
            return Err(format!("no {line:?} in two minutes").into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("  ok: saw {line:?}");
    Ok(())
}

/// Where the page and the buttons are, from `nxweb`'s line after `page at `.
fn window(line: &str) -> R<Window> {
    let unread = || format!("nxweb's line is not in the form this gate reads: {line:?}");
    let point = |s: &str| -> Option<(i32, i32)> {
        let (x, y) = s.trim().split_once(',')?;
        Some((x.parse().ok()?, y.parse().ok()?))
    };
    let mut parts = line.split("; ");
    let (at, size) = parts.next().and_then(|p| p.trim().split_once(' ')).ok_or_else(unread)?;
    let ((x, y), (w, h)) = (point(at).ok_or_else(unread)?, size.split_once('x').ok_or_else(unread)?);
    let mut named = |name: &str| parts.next().and_then(|p| p.strip_prefix(name)).and_then(point).ok_or_else(unread);
    let (back, forward, _reload, address, scripts) =
        (named("back at ")?, named("forward at ")?, named("reload at ")?, named("address at ")?, named("scripts at ")?);
    Ok(Window { page: (x, y, w.parse()?, h.parse()?), back, forward, address, scripts })
}

/// The page `url`, shown and settled: its picture and scroll.
fn shown(session: &mut Session, url: &str) -> R<(Rendered, f64)> {
    session.expect(&format!("boot-probe: nxweb: shown {url} in "))?;
    picture(session)
}

/// The next picture `nxweb` says it drew.
fn picture(session: &mut Session) -> R<(Rendered, f64)> {
    session.expect("boot-probe: nxweb: pixels ")?;
    picture_read(session)
}

/// The picture whose `pixels ` the session has just read.
fn picture_read(session: &mut Session) -> R<(Rendered, f64)> {
    let line = session.rest_of_line()?;
    let (pixels, scroll) = line.trim().split_once("; scroll ").ok_or_else(|| format!("no scroll in {line:?}"))?;
    session.expect("boot-probe: nxweb: bands ")?;
    let bands = session.rest_of_line()?.split_whitespace().map(String::from).collect();
    Ok((Rendered { pixels: pixels.to_string(), bands }, scroll.parse()?))
}

/// The first picture at a scroll `wanted` takes, of the next ten.
fn picture_at(session: &mut Session, wanted: impl Fn(f64) -> bool) -> R<(Rendered, f64)> {
    for _ in 0..10 {
        let (picture, scroll) = picture(session)?;
        if wanted(scroll) {
            return Ok((picture, scroll));
        }
    }
    Err("ten pictures, none at the scroll asked for".into())
}

/// The page's rectangle on the screen, the pointer away from it, is the host's picture at `shot`'s
/// `host.ppm`: the comparison is the hash's again, from what the compositor shows. The square the
/// window frame's round corner is drawn over at the page's bottom left is left out, its pixels the
/// frame's; answers how many were.
fn on_screen(qmp: &mut Qmp, window: &Window, shot: &Path, what: &str) -> R<usize> {
    move_pointer_to(qmp, window.address.0, window.address.1)?;
    std::thread::sleep(Duration::from_millis(500));
    qmp.screendump(shot)?;
    let (sw, sh, screen) = parse_ppm(&fs::read(shot)?)?;
    let (w, h, host) = parse_ppm(&fs::read(shot.with_extension("host.ppm"))?)?;
    let (x, y) = (window.page.0, window.page.1);
    if x < 0 || y < 0 || x as u32 + w > sw || y as u32 + h > sh {
        return Err(format!("{what}: the page at {x},{y} {w}x{h} is off the {sw}x{sh} screen").into());
    }
    let corner = libdraw::corner::WINDOW_RADIUS as usize;
    let (mut differ, mut left_out) = (0, 0);
    for row in 0..h as usize {
        let from = ((y as usize + row) * sw as usize + x as usize) * 3;
        let theirs = &host[row * w as usize * 3..(row + 1) * w as usize * 3];
        for (col, (a, b)) in screen[from..from + w as usize * 3].chunks(3).zip(theirs.chunks(3)).enumerate() {
            if row + corner >= h as usize && col < corner {
                left_out += 1;
            } else if a != b {
                differ += 1;
            }
        }
    }
    if differ > 0 {
        let at = shot.display();
        return Err(format!("{what}: {differ} pixels of the page on the screen are not the host's ({at})").into());
    }
    Ok(left_out)
}

/// The form's server heard one `POST` of the word, URL-encoded, with the cookies set over HTTPS
/// that are not `Secure`, and not the one that is.
fn posted_once(posts: &site::Posts) -> R<()> {
    let heard = posts.heard.lock().map_err(|_| "the form server's lock")?;
    let posted: Vec<&site::Heard> = heard.iter().filter(|h| h.method == "POST").collect();
    let [post] = posted[..] else { return Err(format!("{} POSTs heard, not one: {heard:?}", posted.len()).into()) };
    let cookie = post.header("cookie").unwrap_or("");
    let cookies: Vec<&str> = cookie.split("; ").collect();
    let form = Some("application/x-www-form-urlencoded");
    if post.path != "/posted" || post.body != format!("word={WORD}").as_bytes() || post.header("content-type") != form {
        return Err(format!("the form's POST was not the word, URL-encoded: {post:?}").into());
    }
    if !cookies.contains(&"gate=1") || !cookies.contains(&"hop=1") || cookie.contains("held") {
        return Err(format!("the form's POST did not carry gate and hop without held: {cookie:?}").into());
    }
    // What the scripted page's script read and did, in cookies of its own: it read no `HttpOnly`
    // cookie, and its `fetch()`es of another origin, one asked and one a redirect led to, were
    // refused, this server hearing nothing but the form.
    for script in ["saw=ok", "other=refused", "away=refused"] {
        if !cookies.contains(&script) {
            return Err(format!("the form's POST did not carry {script}: {cookie:?}").into());
        }
    }
    if let Some(other) = heard.iter().find(|h| h.method != "POST") {
        return Err(format!("the form's server heard a script's request: {other:?}").into());
    }
    println!("  ok: the form posted `word={WORD}` once, with {cookie:?}");
    Ok(())
}
