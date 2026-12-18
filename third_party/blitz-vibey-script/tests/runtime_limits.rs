use blitz_dom::DocumentConfig;
use blitz_vibey_script::ScriptDocument;

fn doc_with_loop_limit(limit: u64) -> ScriptDocument {
    let mut doc = ScriptDocument::from_html("<p>limits</p>", DocumentConfig::default());
    doc.runtime_limits_mut().set_loop_iteration_limit(limit);
    doc
}

#[test]
fn loop_iteration_limit_stops_an_infinite_loop() {
    let mut doc = doc_with_loop_limit(10_000);
    doc.eval("while (true) {}");
    let errors = doc.take_js_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("RuntimeLimitError"), "{errors:?}");

    // The document is still usable afterwards.
    doc.eval("__blitz_send_message(String(1 + 1))");
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    assert_eq!(doc.take_messages(), vec!["2".to_string()]);
}

#[test]
fn loop_iteration_limit_cannot_be_caught() {
    let mut doc = doc_with_loop_limit(10_000);
    doc.eval("var caught = false; try { while (true) {} } catch (e) { caught = true; }");
    assert_eq!(doc.take_js_errors().len(), 1);
    doc.eval("__blitz_send_message(String(caught))");
    assert_eq!(doc.take_messages(), vec!["false".to_string()]);
}

#[test]
fn loops_below_the_limit_run_normally() {
    let mut doc = doc_with_loop_limit(10_000);
    doc.eval(
        "var s = 0; for (var i = 0; i < 5000; i++) { s += i; } __blitz_send_message(String(s))",
    );
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    assert_eq!(doc.take_messages(), vec!["12497500".to_string()]);
}

// Nitrox: the deadline Boa takes from its host (`third_party/boa_engine/PATCHES.md`). A deadline
// already passed stops a script at the next read of the clock, so these read no time.

fn doc_past_its_deadline() -> ScriptDocument {
    let mut doc = ScriptDocument::from_html("<p>limits</p>", DocumentConfig::default());
    doc.runtime_limits_mut()
        .set_deadline(Some(std::time::Instant::now()));
    doc
}

/// Whether the errors since the last call are the one a deadline makes.
fn stopped(doc: &mut ScriptDocument) -> bool {
    let errors = doc.take_js_errors();
    errors.len() == 1 && errors[0].contains("ran past its time limit")
}

#[test]
fn a_deadline_passed_stops_a_loop_uncaught_and_its_finally_unrun() {
    let mut doc = doc_past_its_deadline();
    doc.eval(
        "var caught = false, finished = false; \
         try { while (true) {} } catch (e) { caught = true; } finally { finished = true; }",
    );
    assert!(stopped(&mut doc));
    doc.runtime_limits_mut().set_deadline(None);
    doc.eval("__blitz_send_message(caught + ' ' + finished)");
    assert_eq!(doc.take_messages(), vec!["false false".to_string()]);
}

#[test]
fn a_deadline_passed_stops_a_loop_of_calls_to_a_loop() {
    let mut doc = doc_past_its_deadline();
    doc.eval("function f() { for (let i = 0; i < 100; i++) {} } for (;;) f();");
    assert!(stopped(&mut doc));
}

#[test]
fn a_deadline_passed_stops_calls_with_no_loop() {
    let mut doc = doc_past_its_deadline();
    doc.eval("function f() { Promise.resolve().then(f); } f();");
    assert!(stopped(&mut doc));
}

#[test]
fn a_deadline_to_come_stops_nothing() {
    let mut doc = ScriptDocument::from_html("<p>limits</p>", DocumentConfig::default());
    doc.runtime_limits_mut().set_deadline(Some(
        std::time::Instant::now() + std::time::Duration::from_secs(600),
    ));
    doc.eval(
        "var s = 0; for (var i = 0; i < 1e5; i++) { s += i; } __blitz_send_message(String(s))",
    );
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    assert_eq!(doc.take_messages(), vec!["4999950000".to_string()]);
}

// Nitrox: a module stopped by a limit before its top-level `await` is a script error, where Boa's
// `execute_async` ended the program at an `.expect` (`third_party/boa_engine/PATCHES.md`).

#[test]
fn a_module_stopped_before_its_await_is_a_script_error() {
    let mut doc = ScriptDocument::from_html(
        "<script type=module>for (;;) {} await 0;</script>",
        DocumentConfig::default(),
    );
    doc.runtime_limits_mut()
        .set_deadline(Some(std::time::Instant::now()));
    doc.execute_scripts();
    assert!(stopped(&mut doc));
    doc.runtime_limits_mut().set_deadline(None);
    doc.eval("__blitz_send_message('on')");
    assert_eq!(doc.take_messages(), vec!["on".to_string()]);
}

#[test]
fn a_module_past_the_recursion_limit_before_its_await_is_a_script_error() {
    let mut doc = ScriptDocument::from_html(
        "<script type=module>function f() { f(); } f(); await 0;</script>",
        DocumentConfig::default(),
    );
    doc.execute_scripts();
    let errors = doc.take_js_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("recursive calls"), "{errors:?}");
}

// Nitrox: a regular expression reads the deadline too, as `regress` backtracks in one call
// (`third_party/regress/PATCHES.md`).

#[test]
fn a_deadline_passed_stops_a_backtracking_expression_uncaught() {
    let mut doc = doc_past_its_deadline();
    doc.eval(
        "var caught = false; \
         try { /(a+)+$/.test('a'.repeat(40) + '!'); } catch (e) { caught = true; }",
    );
    assert!(stopped(&mut doc));
    doc.runtime_limits_mut().set_deadline(None);
    doc.eval("__blitz_send_message(String(caught))");
    assert_eq!(doc.take_messages(), vec!["false".to_string()]);
}

#[test]
fn expressions_within_their_deadline_answer() {
    let mut doc = ScriptDocument::from_html("<p>limits</p>", DocumentConfig::default());
    doc.runtime_limits_mut().set_deadline(Some(
        std::time::Instant::now() + std::time::Duration::from_secs(600),
    ));
    doc.eval(
        "__blitz_send_message(/(a+)+$/.test('aaaa!') + ' ' + /a+/.exec('baaa')[0] + ' ' + \
         'x1y22'.replace(/\\d+/g, '#'))",
    );
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    assert_eq!(doc.take_messages(), vec!["false aaa x#y#".to_string()]);
}
