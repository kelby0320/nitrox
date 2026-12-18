//! The native resource bridge used by the JavaScript fetch implementation.
//!
//! Nitrox: `fetch()` is asynchronous and held to the document's origin. Upstream's
//! `__blitz_fetch_sync` fetched synchronously, holding the embedder's loop for the network, and
//! checked no origin, so a page could read another site with the person's cookies; it was a
//! global any page could call.

use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsNativeError, JsResult, JsString, JsValue};
use url::Url;

use super::ScriptRuntime;
use super::events::report_js_error;
use crate::dom::dom_ctx;
use crate::fetch::{FetchAnswer, ScriptRequest, ScriptResponse, document_may_load};

/// `__blitz_fetch_start(url, method)`: resolve `url` against the document base URL and start it
/// through the document's [`ScriptFetcher`](crate::fetch::ScriptFetcher), returning the number
/// its answer will settle. Throws a `TypeError`, a network error in `fetch()` terms, for a URL
/// the document may not load: one of another origin, or `file:` from a page not of `file:`, as
/// a refused CORS request is. A `data:` URL is answered here.
pub(super) fn fetch_start(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let input = args
        .first()
        .unwrap_or(&JsValue::undefined())
        .to_string(context)?
        .to_std_string_lossy();
    let method = args
        .get(1)
        .unwrap_or(&JsValue::undefined())
        .to_string(context)?
        .to_std_string_lossy();

    let (base_url, fetcher, answers, id, before_load) = {
        let mut state = ctx.state.borrow_mut();
        state.next_fetch += 1;
        (
            state.base_url.clone(),
            state.fetcher.clone(),
            state.fetch_answers.clone(),
            state.next_fetch,
            state.ready_state != crate::state::ReadyState::Complete,
        )
    };
    let url = match &base_url {
        Some(base) => base.join(&input),
        None => Url::parse(&input),
    }
    .map_err(|_| JsNativeError::typ().with_message(format!("Failed to parse URL from {input}")))?;
    let refused =
        |why: &str| JsNativeError::typ().with_message(format!("Failed to fetch {url}: {why}"));
    let answer = FetchAnswer { id, answers };
    let origin = match url.scheme() {
        "data" => {
            answer.send(data(&url));
            return Ok(JsValue::from(id as f64));
        }
        "file" if document_may_load(base_url.as_ref(), &url) => None,
        "file" => return Err(refused("a page not of file: may not read files").into()),
        "http" | "https" => {
            let origin = url.origin();
            if base_url.as_ref().map(Url::origin) != Some(origin.clone()) {
                return Err(refused("another origin than the page's").into());
            }
            Some(origin)
        }
        scheme => return Err(refused(&format!("no {scheme}: here")).into()),
    };
    let fetcher =
        fetcher.ok_or_else(|| JsNativeError::typ().with_message("fetch is unavailable"))?;
    let request = ScriptRequest {
        url: url.clone(),
        method,
        origin,
        before_load,
    };
    fetcher.borrow().fetch_async(request, answer);
    Ok(JsValue::from(id as f64))
}

/// A `data:` URL's text, as its answer.
fn data(url: &Url) -> Result<ScriptResponse, String> {
    let data_url = data_url::DataUrl::process(url.as_str()).map_err(|err| format!("{err:?}"))?;
    let (bytes, _) = data_url.decode_to_vec().map_err(|err| format!("{err:?}"))?;
    Ok(ScriptResponse {
        status: 200,
        url: url.to_string(),
        headers: Vec::new(),
        text: String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// `__blitz_fetch_register(settle)`: the bootstrap hands over its function settling a
/// `fetch()`'s promise, once, and deletes this global after.
pub(super) fn fetch_register(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let mut state = ctx.state.borrow_mut();
    if state.fetch_settle.is_none() {
        state.fetch_settle = args
            .first()
            .and_then(JsValue::as_object)
            .filter(|f| f.is_callable());
    }
    Ok(JsValue::undefined())
}

impl ScriptRuntime {
    /// Settle the `fetch()`es whose answers have come, in the order they came, then drain the
    /// jobs that settling queued. Past the deadline, those left wait for the next poll. Returns
    /// whether any was settled.
    pub fn settle_fetches(&mut self) -> bool {
        let settle = self.ctx.state.borrow().fetch_settle.clone();
        let answers = self.ctx.state.borrow().fetch_answers.clone();
        let Some(settle) = settle else { return false };
        let mut settled = false;
        while !self.past_deadline() {
            let Some((number, result)) = answers.lock().ok().and_then(|mut a| a.pop_front()) else {
                break;
            };
            let id = JsValue::from(number as f64);
            let args = match result.clone() {
                Ok(response) => {
                    let headers = response.headers.into_iter().map(|(name, value)| {
                        JsArray::from_iter(
                            [JsString::from(name).into(), JsString::from(value).into()],
                            &mut self.context,
                        )
                        .into()
                    });
                    let headers =
                        JsArray::from_iter(headers.collect::<Vec<_>>(), &mut self.context);
                    [
                        id,
                        JsValue::from(response.status),
                        JsString::from(response.url).into(),
                        JsString::from(response.text).into(),
                        headers.into(),
                    ]
                }
                Err(why) => [
                    id,
                    JsValue::null(),
                    JsValue::undefined(),
                    JsString::from(why).into(),
                    JsValue::undefined(),
                ],
            };
            if let Err(error) = settle.call(&JsValue::undefined(), &args, &mut self.context) {
                // Nitrox: an answer a stop cut short is settled again at the next poll; settling
                // one already settled does nothing.
                if self.past_deadline()
                    && let Ok(mut answers) = answers.lock()
                {
                    answers.push_front((number, result));
                }
                report_js_error(&self.ctx, &mut self.context, "fetch", &error);
            }
            settled = true;
        }
        if settled {
            self.run_jobs("fetch microtasks");
        }
        settled
    }
}
