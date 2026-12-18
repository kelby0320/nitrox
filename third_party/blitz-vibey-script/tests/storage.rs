//! Nitrox: `localStorage` and `sessionStorage`, over areas the embedder keeps.

use blitz_dom::DocumentConfig;
use blitz_vibey_script::{AREA_MAX, ScriptDocument, SharedArea};

/// A page running `script` with `areas` for its storage, or none.
fn page(script: &str, areas: Option<(&SharedArea, &SharedArea)>) -> ScriptDocument {
    let config = DocumentConfig {
        base_url: Some("https://a.example/".into()),
        ..Default::default()
    };
    let html = format!("<script>{script}</script>");
    let doc = ScriptDocument::from_html(&html, config);
    let mut doc = match areas {
        Some((local, session)) => doc.with_storage(local.clone(), session.clone()),
        None => doc,
    };
    doc.execute_scripts();
    doc
}

#[test]
fn items_set_read_by_method_and_property_in_the_order_set() {
    let (local, session) = (SharedArea::default(), SharedArea::default());
    let mut doc = page(
        "localStorage.setItem('b', 2); localStorage.a = 'one'; localStorage.setItem('b', 'two'); \
         __blitz_send_message([localStorage.length, localStorage.key(0), localStorage.key(1), \
           localStorage.getItem('a'), localStorage.b, localStorage.getItem('c'), \
           String(localStorage.c), 'a' in localStorage, Object.keys(localStorage).join()].join(' ')); \
         delete localStorage.a; localStorage.removeItem('b'); \
         __blitz_send_message(String(localStorage.length)); \
         localStorage.x = 1; localStorage.clear(); \
         __blitz_send_message(String(localStorage.length));",
        Some((&local, &session)),
    );
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    assert_eq!(
        doc.take_messages(),
        ["2 b a one two  undefined true b,a", "0", "0"]
    );
}

#[test]
fn an_area_is_shared_by_its_documents_and_local_is_apart_from_session() {
    let (local, session) = (SharedArea::default(), SharedArea::default());
    page(
        "localStorage.kept = 'local'; sessionStorage.kept = 'session';",
        Some((&local, &session)),
    );
    let mut doc = page(
        "__blitz_send_message(localStorage.kept + ' ' + sessionStorage.kept);",
        Some((&local, &session)),
    );
    assert_eq!(doc.take_messages(), ["local session"]);
    let other = (SharedArea::default(), SharedArea::default());
    let mut doc = page(
        "__blitz_send_message(String(localStorage.kept));",
        Some((&other.0, &other.1)),
    );
    assert_eq!(doc.take_messages(), ["undefined"]);
}

#[test]
fn an_area_holds_five_mebibytes_and_a_unit_more_is_refused() {
    let (local, session) = (SharedArea::default(), SharedArea::default());
    // A key of one unit and a value filling the rest: two bytes a unit.
    let fits = (AREA_MAX - 2) / 2;
    let mut doc = page(
        &format!(
            "localStorage.setItem('k', 'v'.repeat({fits})); __blitz_send_message('fits'); \
             localStorage.setItem('k', 'w'.repeat({fits})); __blitz_send_message('replaced'); \
             try {{ localStorage.setItem('l', ''); }} \
             catch (e) {{ __blitz_send_message(e.name); }} \
             __blitz_send_message(localStorage.getItem('k')[0] + ' ' + localStorage.length);"
        ),
        Some((&local, &session)),
    );
    assert_eq!(
        doc.take_messages(),
        ["fits", "replaced", "QuotaExceededError", "w 1"]
    );
    assert_eq!(local.borrow().bytes(), AREA_MAX);
}

#[test]
fn a_document_of_no_origin_is_denied_storage() {
    let mut doc = page(
        "for (const name of ['localStorage', 'sessionStorage']) \
         try { globalThis[name].length; } catch (e) { __blitz_send_message(e.name); }",
        None,
    );
    assert_eq!(doc.take_messages(), ["SecurityError", "SecurityError"]);
}

#[test]
fn the_native_behind_storage_is_out_of_reach() {
    let (local, session) = (SharedArea::default(), SharedArea::default());
    let mut doc = page(
        "__blitz_send_message(typeof __blitz_storage_op); \
         try { new Storage(); } catch (e) { __blitz_send_message(e.name); }",
        Some((&local, &session)),
    );
    assert_eq!(doc.take_messages(), ["undefined", "TypeError"]);
}
