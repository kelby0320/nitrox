//! Nitrox: the native behind `localStorage` and `sessionStorage`.

use boa_engine::{Context, JsResult, JsString, JsValue};

use crate::dom::dom_ctx;

/// `__blitz_storage_op(area, op, a, b)`: `op` on the document's area, `localStorage`'s for 0 and
/// `sessionStorage`'s for 1. `has` says whether the embedder handed the document its areas; a
/// set past the area's most answers `false`.
pub(super) fn storage_op(
    _: &JsValue,
    args: &[JsValue],
    context: &mut Context,
) -> JsResult<JsValue> {
    let ctx = dom_ctx(context)?;
    let arg = |n: usize| args.get(n).cloned().unwrap_or_default();
    let area = arg(0).to_number(context)?;
    let op = arg(1).to_string(context)?.to_std_string_lossy();
    let a = arg(2).to_string(context)?.to_std_string_lossy();
    let b = arg(3).to_string(context)?.to_std_string_lossy();
    let areas = ctx.state.borrow().storage.clone();
    let Some((local, session)) = areas else {
        return Ok(JsValue::from(false));
    };
    let area = if area == 0.0 { local } else { session };
    let text = |text: Option<&str>| text.map_or(JsValue::null(), |t| JsString::from(t).into());
    let mut area = area.borrow_mut();
    Ok(match op.as_str() {
        "has" => JsValue::from(true),
        "length" => JsValue::from(area.len() as f64),
        "key" => text(
            arg(2)
                .to_number(context)
                .ok()
                .filter(|n| *n >= 0.0)
                .and_then(|n| area.key(n as usize)),
        ),
        "get" => text(area.get(&a)),
        "set" => JsValue::from(area.set(&a, &b)),
        "remove" => {
            area.remove(&a);
            JsValue::undefined()
        }
        "clear" => {
            area.clear();
            JsValue::undefined()
        }
        _ => JsValue::undefined(),
    })
}
