//! Answers kept in memory: a `GET`'s by its URL, and a `POST`'s for the history entry it answers.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// How many bytes of bodies the cache holds: past it, the one used longest ago goes.
pub const LIMIT: usize = 32 * 1024 * 1024;

/// What an answer is kept under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// A `GET` of this URL.
    Get(String),
    /// The `POST` a history entry made, by the number the window gave it.
    Post(u64),
}

/// An answer kept: where its last redirect led, its type, and its body.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    /// The URL it came from at last.
    pub url: String,
    /// Its `Content-Type`, if it said one.
    pub kind: Option<String>,
    /// Its body.
    pub body: Arc<Vec<u8>>,
}

/// The answers kept, oldest used first, each with when it stops being fresh.
pub struct Cache {
    entries: VecDeque<(Key, Kept, Option<Instant>)>,
    bytes: usize,
    limit: usize,
}

impl Cache {
    /// An empty cache holding at most `limit` bytes of bodies.
    pub fn new(limit: usize) -> Cache {
        Cache { entries: VecDeque::new(), bytes: 0, limit }
    }

    /// What is kept under `key`, whatever its age, now the one used last: as history shows it.
    pub fn get(&mut self, key: &Key) -> Option<Kept> {
        self.used(key, |_| true)
    }

    /// What is kept under `key` if it is still fresh at `now`, now the one used last.
    pub fn fresh(&mut self, key: &Key, now: Instant) -> Option<Kept> {
        self.used(key, |until| until.is_some_and(|until| now < until))
    }

    fn used(&mut self, key: &Key, fresh: impl Fn(Option<Instant>) -> bool) -> Option<Kept> {
        let at = self.entries.iter().position(|(k, _, until)| k == key && fresh(*until))?;
        let entry = self.entries.remove(at)?;
        let kept = entry.1.clone();
        self.entries.push_back(entry);
        Some(kept)
    }

    /// Keep `kept` under `key`, fresh until `until`, in place of what was there, letting the oldest
    /// go until it fits. A body larger than the whole cache is not kept.
    pub fn put(&mut self, key: Key, kept: Kept, until: Option<Instant>) {
        self.remove(&key);
        if kept.body.len() > self.limit {
            return;
        }
        while self.bytes + kept.body.len() > self.limit {
            let Some((_, old, _)) = self.entries.pop_front() else { break };
            self.bytes -= old.body.len();
        }
        self.bytes += kept.body.len();
        self.entries.push_back((key, kept, until));
    }

    /// Forget every `GET`, as a reload asks; a `POST`'s answer stays for its entry.
    pub fn forget_gets(&mut self) {
        self.entries.retain(|(key, _, _)| matches!(key, Key::Post(_)));
        self.bytes = self.entries.iter().map(|(_, kept, _)| kept.body.len()).sum();
    }

    fn remove(&mut self, key: &Key) {
        if let Some(at) = self.entries.iter().position(|(k, _, _)| k == key) {
            let (_, old, _) = self.entries.remove(at).expect("an index position found");
            self.bytes -= old.body.len();
        }
    }
}

/// An answer's headers that say how long it stays fresh.
#[derive(Clone, Copy, Default)]
pub struct Said<'a> {
    /// `Cache-Control`.
    pub control: Option<&'a str>,
    /// `Expires`.
    pub expires: Option<&'a str>,
    /// `Date`.
    pub date: Option<&'a str>,
    /// `Age`.
    pub age: Option<&'a str>,
}

/// How long an answer stays fresh from when it came, by RFC 9111 § 4.2: its `max-age`, else its
/// `Expires` less its `Date`, less its `Age`. `None`, to be fetched again, for `no-cache` or
/// neither said: there are no conditional requests, and no freshness is guessed.
pub fn freshness(said: Said, now: SystemTime) -> Option<Duration> {
    let directives: Vec<String> =
        said.control.unwrap_or("").split(',').map(|d| d.trim().to_ascii_lowercase()).collect();
    if directives.iter().any(|d| d == "no-cache" || d.starts_with("no-cache=")) {
        return None;
    }
    let max_age = directives.iter().find_map(|d| d.strip_prefix("max-age=")?.trim_matches('"').parse::<u64>().ok());
    let lifetime = match max_age {
        Some(secs) => Duration::from_secs(secs),
        None => {
            let expires = libhttps::date(said.expires?).unwrap_or(SystemTime::UNIX_EPOCH);
            let date = said.date.and_then(libhttps::date).unwrap_or(now);
            expires.duration_since(date).unwrap_or_default()
        }
    };
    let age = Duration::from_secs(said.age.and_then(|a| a.trim().parse().ok()).unwrap_or(0));
    lifetime.checked_sub(age).filter(|left| !left.is_zero())
}

/// Whether an answer with `status` and a `Cache-Control` of `control` is kept.
pub fn keeps(status: u16, control: Option<&str>) -> bool {
    status == 200 && !control.is_some_and(|c| c.split(',').any(|d| d.trim().eq_ignore_ascii_case("no-store")))
}

#[cfg(test)]
mod tests;
