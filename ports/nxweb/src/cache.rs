//! Answers kept in memory: a `GET`'s by its URL, and a `POST`'s for the history entry it answers.

use std::collections::VecDeque;
use std::sync::Arc;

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

/// The answers kept, oldest used first.
pub struct Cache {
    entries: VecDeque<(Key, Kept)>,
    bytes: usize,
    limit: usize,
}

impl Cache {
    /// An empty cache holding at most `limit` bytes of bodies.
    pub fn new(limit: usize) -> Cache {
        Cache { entries: VecDeque::new(), bytes: 0, limit }
    }

    /// What is kept under `key`, now the one used last.
    pub fn get(&mut self, key: &Key) -> Option<Kept> {
        let at = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(at)?;
        let kept = entry.1.clone();
        self.entries.push_back(entry);
        Some(kept)
    }

    /// Keep `kept` under `key`, in place of what was there, letting the oldest go until it fits. A
    /// body larger than the whole cache is not kept.
    pub fn put(&mut self, key: Key, kept: Kept) {
        self.remove(&key);
        if kept.body.len() > self.limit {
            return;
        }
        while self.bytes + kept.body.len() > self.limit {
            let Some((_, old)) = self.entries.pop_front() else { break };
            self.bytes -= old.body.len();
        }
        self.bytes += kept.body.len();
        self.entries.push_back((key, kept));
    }

    /// Forget every `GET`, as a reload asks; a `POST`'s answer stays for its entry.
    pub fn forget_gets(&mut self) {
        self.entries.retain(|(key, _)| matches!(key, Key::Post(_)));
        self.bytes = self.entries.iter().map(|(_, kept)| kept.body.len()).sum();
    }

    fn remove(&mut self, key: &Key) {
        if let Some(at) = self.entries.iter().position(|(k, _)| k == key) {
            let (_, old) = self.entries.remove(at).expect("an index position found");
            self.bytes -= old.body.len();
        }
    }
}

/// Whether an answer with `status` and a `Cache-Control` of `control` is kept.
pub fn keeps(status: u16, control: Option<&str>) -> bool {
    status == 200 && !control.is_some_and(|c| c.split(',').any(|d| d.trim().eq_ignore_ascii_case("no-store")))
}

#[cfg(test)]
mod tests;
