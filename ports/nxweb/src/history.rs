//! The window's history: each page shown, the request that made it, and how far it was scrolled.

use libhttps::ureq::http::Method;

/// How many entries are kept: past it, the oldest goes.
pub const MAX_ENTRIES: usize = 100;

/// What a navigation asks: its method, URL, and a `POST`'s body with its type.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    /// `GET` or `POST`.
    pub method: Method,
    /// Where to.
    pub url: String,
    /// A `POST`'s body, with its type.
    pub body: Option<(String, Vec<u8>)>,
}

impl Asked {
    /// A `GET` of `url`.
    pub fn get(url: &str) -> Asked {
        Asked { method: Method::GET, url: url.to_string(), body: None }
    }
}

/// A page the window showed.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The request that made it.
    pub asked: Asked,
    /// Where it was scrolled to when it was left.
    pub scroll: f64,
    /// The number its answer is kept under, for a `POST`'s: going back to it shows that answer
    /// rather than posting again.
    pub answer: Option<u64>,
}

/// The entries, and which is shown.
#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
    current: Option<usize>,
}

impl History {
    /// No entry yet.
    pub fn new() -> History {
        History::default()
    }

    /// The entry shown.
    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.current?)
    }

    /// Where the entry shown was scrolled to, kept as it is left.
    pub fn keep_scroll(&mut self, scroll: f64) {
        if let Some(entry) = self.current.and_then(|i| self.entries.get_mut(i)) {
            entry.scroll = scroll;
        }
    }

    /// The entry `index`, if there is one.
    pub fn entry(&self, index: usize) -> Option<&Entry> {
        self.entries.get(index)
    }

    /// The index of the entry before the one shown.
    pub fn back(&self) -> Option<usize> {
        self.current?.checked_sub(1)
    }

    /// The index of the entry after the one shown.
    pub fn forward(&self) -> Option<usize> {
        self.current.map(|i| i + 1).filter(|&i| i < self.entries.len())
    }

    /// A new page has been built: it is the entry shown, and those ahead of the one it replaces go.
    pub fn enter(&mut self, entry: Entry) {
        self.entries.truncate(self.current.map_or(0, |i| i + 1));
        self.entries.push(entry);
        if self.entries.len() > MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.current = Some(self.entries.len() - 1);
    }

    /// The page of entry `index` has been built again: it is the entry shown.
    pub fn arrive(&mut self, index: usize) {
        if index < self.entries.len() {
            self.current = Some(index);
        }
    }
}

#[cfg(test)]
mod tests;
