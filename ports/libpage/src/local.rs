//! What a page names by `file:` or `data:`, read here rather than fetched.

use std::sync::atomic::{AtomicUsize, Ordering};

use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request, Url};
use percent_encoding::percent_decode_str;

/// The bytes a `file:` or `data:` URL names, or why not; `None` for any other scheme. A `file:`
/// URL's path is a path in this program's namespace.
pub fn local(url: &Url) -> Option<Result<Vec<u8>, String>> {
    match url.scheme() {
        "file" => {
            let path = percent_decode_str(url.path()).decode_utf8().map_err(|_| format!("{url}: a path not UTF-8"));
            Some(path.and_then(|path| std::fs::read(&*path).map_err(|e| format!("{path}: {e}"))))
        }
        "data" => {
            let data = data_url::DataUrl::process(url.as_str()).map_err(|e| format!("{url}: {e:?}"));
            Some(
                data.and_then(|data| data.decode_to_vec().map(|(bytes, _)| bytes).map_err(|e| format!("{url}: {e:?}"))),
            )
        }
        _ => None,
    }
}

/// A provider of `file:` and `data:` alone, answering each request as it is made, as a page
/// rendered from files needs; any other scheme is refused.
#[derive(Default)]
pub struct Files {
    answered: AtomicUsize,
}

impl Files {
    /// How many requests it has answered.
    pub fn answered(&self) -> usize {
        self.answered.load(Ordering::Relaxed)
    }
}

impl NetProvider for Files {
    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url;
        match local(&url) {
            Some(Ok(bytes)) => handler.bytes(url.to_string(), Bytes::from(bytes)),
            Some(Err(why)) => handler.error(url.to_string(), why),
            None => handler.error(url.to_string(), format!("{}: not read from files", url.scheme())),
        }
        self.answered.fetch_add(1, Ordering::Relaxed);
    }
}
