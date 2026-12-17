//! One `GET`: its body written whole to stdout, or to a file renamed into place once whole.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::time::Duration;

use libhttps::trust::Trust;
use libhttps::{Choices, Client, Failure, Request};

/// Fetch `url` into `file`, or to stdout, giving up after `timeout` with no progress; the bytes
/// written.
pub fn fetch(url: &str, file: Option<&str>, trust: &Trust, timeout: Duration) -> Result<u64, Failure> {
    match file {
        None => fetch_into(url, trust, timeout, &mut io::stdout().lock(), "stdout"),
        Some(file) => fetch_to_file(url, trust, timeout, file),
    }
}

/// A failed fetch leaves `file` as it was: the body is written beside it, in a file made new, and
/// renamed over it once written back, as a rename can reach the disk before the bytes it names.
/// A file already beside is someone's, so it is neither written nor removed.
fn fetch_to_file(url: &str, trust: &Trust, timeout: Duration, file: &str) -> Result<u64, Failure> {
    let beside = format!("{file}.fetching");
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&beside)
        .map_err(|e| Failure::Written(beside.clone(), e))?;
    let written = fetch_into(url, trust, timeout, &mut out, &beside)
        .and_then(|n| out.sync_all().map(|()| n).map_err(|e| Failure::Written(beside.clone(), e)));
    drop(out);
    let fetched =
        written.and_then(|n| fs::rename(&beside, file).map(|()| n).map_err(|e| Failure::Written(file.to_string(), e)));
    if fetched.is_err() {
        let _ = fs::remove_file(&beside);
    }
    fetched
}

/// Fetch `url` into `out`, which errors name `to`; the bytes written.
pub fn fetch_into(url: &str, trust: &Trust, timeout: Duration, out: &mut dyn Write, to: &str) -> Result<u64, Failure> {
    let mut answer = client(trust, timeout).send(Request::get(url), None, &|| false)?;
    let mut body = answer.reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0;
    loop {
        let n = body.read(&mut buf).map_err(Failure::Body)?;
        if n == 0 {
            return out.flush().map(|()| written).map_err(|e| Failure::Written(to.to_string(), e));
        }
        out.write_all(&buf[..n]).map_err(|e| Failure::Written(to.to_string(), e))?;
        written += n as u64;
    }
}

/// `fetch`'s client: ten redirects, a status of 400 or more a failure, no compression asked for, and
/// `ureq`'s own name, as its manual says.
pub fn client(trust: &Trust, timeout: Duration) -> Client {
    Client::new(trust, Choices { timeout, redirects: 10, statuses_fail: true, gzip: false, user_agent: None })
}
