//! Synchronous fetching of external script sources (`<script src="...">`)

use std::fmt;

use url::Url;

#[derive(Debug)]
pub enum FetchError {
    UnsupportedScheme(String),
    /// The requesting document is not allowed to load this URL
    /// (see [`document_may_load`])
    Forbidden(Url),
    Io(std::io::Error),
    InvalidData(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedScheme(scheme) => {
                write!(f, "unsupported URL scheme for script: {scheme}")
            }
            Self::Forbidden(url) => write!(f, "not allowed to load {url} from this document"),
            Self::Io(error) => write!(f, "IO error fetching script: {error}"),
            Self::InvalidData(msg) => write!(f, "invalid script data: {msg}"),
        }
    }
}

impl std::error::Error for FetchError {}

/// Trait for synchronously fetching external script sources.
///
/// Scripts are fetched synchronously because the HTML spec requires classic
/// scripts to execute in document order, blocking parsing.
pub trait ScriptFetcher: 'static {
    fn fetch(&self, url: &Url) -> Result<String, FetchError>;

    /// Nitrox: start `request`, a script's `fetch()`, and answer it through `answer` once it has
    /// come, from any thread. A redirect must be followed only to `request.origin`, where it
    /// names one, and another refused as a network error. The default answers at once from
    /// [`fetch`](Self::fetch).
    fn fetch_async(&self, request: ScriptRequest, answer: FetchAnswer) {
        let response = |status, text| ScriptResponse {
            status,
            url: request.url.to_string(),
            headers: Vec::new(),
            text,
        };
        answer.send(match self.fetch(&request.url) {
            Ok(text) => Ok(response(200, text)),
            // A missing resource is a 404, as an HTTP server would answer.
            Err(FetchError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(response(404, String::new()))
            }
            Err(error) => Err(error.to_string()),
        });
    }
}

/// Nitrox: a script's `fetch()`, which the layer has held to the document's origin.
#[derive(Clone, Debug)]
pub struct ScriptRequest {
    /// Where to.
    pub url: Url,
    /// `GET` or `HEAD`.
    pub method: String,
    /// The origin every hop must stay at: the document's, for an `http:` or `https:` request.
    pub origin: Option<url::Origin>,
    /// Whether the document had not yet loaded, its `readyState` not `complete`: an embedder may
    /// hold the page as loading until such a request is answered, and no later one.
    pub before_load: bool,
}

/// Nitrox: a `fetch()`'s answer.
#[derive(Clone, Debug)]
pub struct ScriptResponse {
    /// Its status.
    pub status: u16,
    /// The URL it came from, after any redirect.
    pub url: String,
    /// Its headers.
    pub headers: Vec<(String, String)>,
    /// Its body, as text.
    pub text: String,
}

/// Answers waiting for a document's next poll: each `fetch()`'s number, and its answer or why
/// it failed.
pub(crate) type Answers = std::sync::Arc<
    std::sync::Mutex<std::collections::VecDeque<(u64, Result<ScriptResponse, String>)>>,
>;

/// Nitrox: where a `fetch()`'s answer goes, from any thread: onto its document, which settles
/// it at its next poll. An embedder that waits on its own loop wakes it after sending.
pub struct FetchAnswer {
    pub(crate) id: u64,
    pub(crate) answers: Answers,
}

impl FetchAnswer {
    /// The answer, or why the request failed, which the page sees as a network error.
    pub fn send(self, result: Result<ScriptResponse, String>) {
        if let Ok(mut answers) = self.answers.lock() {
            answers.push_back((self.id, result));
        }
    }
}

/// Whether a document at `document_url` may load `url` (via `<script src>`,
/// `import` or `fetch()`). `file:` URLs may only be loaded by `file:` documents,
/// so that remote pages cannot read local files.
pub fn document_may_load(document_url: Option<&Url>, url: &Url) -> bool {
    url.scheme() != "file"
        || document_url.is_some_and(|document_url| document_url.scheme() == "file")
}

/// The default [`ScriptFetcher`]: supports `file:` and `data:` URLs.
pub struct DefaultScriptFetcher;

impl ScriptFetcher for DefaultScriptFetcher {
    fn fetch(&self, url: &Url) -> Result<String, FetchError> {
        match url.scheme() {
            "file" => {
                #[cfg(any(unix, windows))]
                let path = url
                    .to_file_path()
                    .map_err(|_| FetchError::InvalidData(format!("invalid file URL: {url}")))?;
                // Nitrox: `url` offers `to_file_path` on Unix and Windows alone; elsewhere the
                // path is the URL's, percent-decoded.
                #[cfg(not(any(unix, windows)))]
                let path = percent_encoding::percent_decode_str(url.path())
                    .decode_utf8()
                    .map(|path| std::path::PathBuf::from(path.as_ref()))
                    .map_err(|_| FetchError::InvalidData(format!("invalid file URL: {url}")))?;
                std::fs::read_to_string(path).map_err(FetchError::Io)
            }
            "data" => {
                let data_url = data_url::DataUrl::process(url.as_str())
                    .map_err(|err| FetchError::InvalidData(format!("{err:?}")))?;
                let (bytes, _) = data_url
                    .decode_to_vec()
                    .map_err(|err| FetchError::InvalidData(format!("{err:?}")))?;
                String::from_utf8(bytes).map_err(|err| FetchError::InvalidData(format!("{err:?}")))
            }
            scheme => Err(FetchError::UnsupportedScheme(scheme.to_string())),
        }
    }
}
