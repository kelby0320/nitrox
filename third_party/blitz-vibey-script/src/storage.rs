//! Nitrox: `localStorage` and `sessionStorage`, over areas the embedder keeps.

use std::cell::RefCell;
use std::rc::Rc;

/// The most an area holds, in bytes: two a UTF-16 unit of its keys and values, as a page's
/// strings are held. Past it, a set is refused with a `QuotaExceededError`.
pub const AREA_MAX: usize = 5 << 20;

/// One storage area: its items, in the order each was first set, and the bytes they hold.
#[derive(Debug, Default)]
pub struct StorageArea {
    items: Vec<(String, String)>,
    bytes: usize,
}

/// An area shared by the embedder and each document of its origin.
pub type SharedArea = Rc<RefCell<StorageArea>>;

/// The bytes `text` takes, two a UTF-16 unit.
fn bytes(text: &str) -> usize {
    text.encode_utf16().count() * 2
}

impl StorageArea {
    /// The bytes its keys and values hold.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// How many items it holds.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn key(&self, n: usize) -> Option<&str> {
        self.items.get(n).map(|(key, _)| key.as_str())
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.items
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, value)| value.as_str())
    }

    /// Set `key` to `value`; refused, and nothing changed, past [`AREA_MAX`].
    pub(crate) fn set(&mut self, key: &str, value: &str) -> bool {
        let old = self.items.iter().position(|(k, _)| k == key);
        let freed = old.map_or(0, |at| bytes(key) + bytes(&self.items[at].1));
        let bytes = self.bytes - freed + bytes(key) + bytes(value);
        if bytes > AREA_MAX {
            return false;
        }
        self.bytes = bytes;
        match old {
            Some(at) => self.items[at].1 = value.to_string(),
            None => self.items.push((key.to_string(), value.to_string())),
        }
        true
    }

    pub(crate) fn remove(&mut self, key: &str) {
        if let Some(at) = self.items.iter().position(|(k, _)| k == key) {
            let (key, value) = self.items.remove(at);
            self.bytes -= bytes(&key) + bytes(&value);
        }
    }

    pub(crate) fn clear(&mut self) {
        self.items.clear();
        self.bytes = 0;
    }
}
