//! **The page `blitz-render` paints, on the guest and on the host**: `test-qemu` holds the guest's
//! pixels to the host's render of the same program at the same SIMD level, byte for byte.

use crate::build::userspace_cargo;
use crate::*;

/// What a `blitz-render` run printed of its picture: the hash of its pixels, and one per band.
#[derive(Debug, PartialEq)]
pub(crate) struct Rendered {
    pub(crate) pixels: String,
    pub(crate) bands: Vec<String>,
}

const BAND_ROWS: usize = 64;

/// Build `blitz-render` for the host at the guest's profile, with our toolchain, scripts run for a
/// page that has them: its path.
pub(crate) fn host_blitz_render() -> R<PathBuf> {
    let ports = repo_root().join("ports");
    let mut cargo = userspace_cargo();
    cargo.arg(format!("+{}", build_cache().join("toolchain").display()));
    let build = ["build", "--locked", "-p", "blitz-render", "--features", "scripts", "--profile", "release-small"];
    run(cargo.args(build).current_dir(&ports))?;
    Ok(ports.join("target/release-small/blitz-render"))
}

/// Render its page on the host at AVX2 from the faces the image stages. A host without AVX2 fails
/// here, saying so.
pub(crate) fn host_render() -> R<Rendered> {
    let rendered = render(&host_blitz_render()?, &[], "-".as_ref(), "-".as_ref())?;
    println!("xtask: the host renders blitz-render's page as {}", rendered.pixels);
    Ok(rendered)
}

/// `blitz-render` at `program` run at AVX2 with `flags`, from the image's faces, on `page`, its picture
/// written to `out`: what it drew. `-` is its own page, and no picture.
pub(crate) fn render(program: &Path, flags: &[String], page: &std::ffi::OsStr, out: &std::ffi::OsStr) -> R<Rendered> {
    let out = Command::new(program)
        .args(["--simd", "avx2"])
        .args(flags)
        .arg(repo_root().join("assets/fonts"))
        .args([page, out])
        .output()
        .map_err(|e| format!("run the host's blitz-render: {e}"))?;
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    if !out.status.success() {
        return Err(format!("the host's blitz-render failed ({}): {}", out.status, stderr.trim()).into());
    }
    parse(&stdout, "blitz-render").ok_or_else(|| format!("the host's blitz-render printed no picture: {stdout}").into())
}

/// The box `blitz-render` at `program` says the first element `selector` matches has in `page`,
/// rendered with `flags`: its left, top, width and height.
pub(crate) fn found(program: &Path, flags: &[String], selector: &str, page: &std::ffi::OsStr) -> R<[f64; 4]> {
    let out = Command::new(program)
        .args(["--simd", "avx2"])
        .args(flags)
        .args(["--where", selector])
        .arg(repo_root().join("assets/fonts"))
        .args([page, "-".as_ref()])
        .output()
        .map_err(|e| format!("run the host's blitz-render: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.lines().find_map(|l| l.strip_prefix(&format!("blitz-render: {selector} at ")));
    let unread = || format!("the host's blitz-render found no {selector}: {stdout}");
    let (at, size) = line.and_then(|l| l.split_once(' ')).ok_or_else(unread)?;
    let ((x, y), (w, h)) = (at.split_once(',').ok_or_else(unread)?, size.split_once('x').ok_or_else(unread)?);
    Ok([x.parse()?, y.parse()?, w.parse()?, h.parse()?])
}

/// The picture `text` says a `prefix` run drew, its lines wherever they sit in a longer one.
pub(crate) fn parse(text: &str, prefix: &str) -> Option<Rendered> {
    let after = |key: &str| text.lines().find_map(|l| l.split_once(key).map(|(_, rest)| rest.trim().to_string()));
    let pixels = after(&format!("{prefix}: pixels "))?.split(';').next()?.trim().to_string();
    let bands = after(&format!("{prefix}: bands "))?.split_whitespace().map(String::from).collect();
    Some(Rendered { pixels, bands })
}

/// Hold the guest's picture, in `transcript`, to `host`'s; a mismatch names the rows that differ.
pub(crate) fn check(transcript: &[u8], host: &Rendered) -> R<()> {
    let text = String::from_utf8_lossy(transcript);
    let guest =
        parse(&text, "blitz-render").ok_or("no `blitz-render: pixels` line from the guest: the page did not render")?;
    held(&guest, host, "blitz-render's page")?;
    println!("xtask: the guest rendered blitz-render's page as the host does, {} ✓", host.pixels);
    Ok(())
}

/// `guest`'s picture held to `host`'s: a mismatch names the rows that differ.
pub(crate) fn held(guest: &Rendered, host: &Rendered, what: &str) -> R<()> {
    if guest == host {
        return Ok(());
    }
    let differ: Vec<String> = (0..host.bands.len().max(guest.bands.len()))
        .filter(|&i| host.bands.get(i) != guest.bands.get(i))
        .map(|i| format!("rows {}..{}", i * BAND_ROWS, (i + 1) * BAND_ROWS))
        .collect();
    Err(format!(
        "the guest's {what} is not the host's: pixels {} against {}, differing in {differ:?}",
        guest.pixels, host.pixels
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "blitz-render: pixels 00ff; 3616 colours\nblitz-render: bands aaaa bbbb cccc\n";

    /// **The guest's lines, inside boot-probe's, are held to the host's**, a difference by its band.
    #[test]
    fn the_guests_page_is_held_to_the_hosts_by_band() {
        let host = parse(HOST, "blitz-render").unwrap();
        assert_eq!(host.bands, ["aaaa", "bbbb", "cccc"]);
        let guest =
            "boot-probe: blitz-render: pixels 00ff; 3616 colours\nboot-probe: blitz-render: bands aaaa bbbb cccc\n";
        check(guest.as_bytes(), &host).unwrap();
        let other =
            "boot-probe: blitz-render: pixels 0100; 3616 colours\nboot-probe: blitz-render: bands aaaa bbbd cccc\n";
        let why = check(other.as_bytes(), &host).unwrap_err().to_string();
        assert!(why.contains("[\"rows 64..128\"]"), "{why}");
        assert!(check(b"boot-probe: a page renders FAIL\n", &host).is_err());
        let short = "boot-probe: blitz-render: pixels 0100; 3616 colours\nboot-probe: blitz-render: bands aaaa bbbb\n";
        let why = check(short.as_bytes(), &host).unwrap_err().to_string();
        assert!(why.contains("[\"rows 128..192\"]"), "a band the guest lacks differs: {why}");
    }
}
