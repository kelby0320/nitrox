use blitz_dom::{Document, DocumentConfig};
use blitz_traits::events::{DomEvent, EventDispatchSource};
use blitz_vibey_script::ScriptDocument;
use keyboard_types::Modifiers;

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
    doc.eval("function f(n) { if (n) { f(n - 1); f(n - 1); } } f(40);");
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
    soon(&mut doc);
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

// Nitrox: one deadline for each turn of the embedder's loop. Past it, nothing more starts in that
// turn, and what did not start waits for the next. Each test gives a looping callback a deadline
// 200 ms away, and reads nothing of the time but that it passes.

fn soon(doc: &mut ScriptDocument) {
    doc.set_deadline(Some(
        std::time::Instant::now() + std::time::Duration::from_millis(200),
    ));
}

#[test]
fn past_the_deadline_no_queued_job_starts_and_the_others_wait() {
    let mut doc = ScriptDocument::from_html("<p>limits</p>", DocumentConfig::default());
    soon(&mut doc);
    doc.eval(
        "Promise.resolve().then(() => { for (;;) {} }); \
         (async () => { await null; __blitz_send_message('resumed'); })(); \
         Promise.resolve().then(() => __blitz_send_message('later'));",
    );
    assert!(stopped(&mut doc));
    assert_eq!(
        doc.take_messages(),
        Vec::<String>::new(),
        "nothing started past the deadline"
    );
    // A turn whose deadline has passed before any job starts starts none.
    doc.set_deadline(Some(std::time::Instant::now()));
    doc.poll(None);
    assert_eq!(doc.take_js_errors(), Vec::<String>::new());
    assert_eq!(doc.take_messages(), Vec::<String>::new());
    doc.set_deadline(None);
    doc.poll(None);
    assert_eq!(
        doc.take_messages(),
        vec!["resumed".to_string(), "later".to_string()]
    );
}

#[test]
fn past_the_deadline_no_due_timer_starts_and_the_others_wait() {
    let mut doc = ScriptDocument::from_html(
        "<script>setTimeout(() => { for (;;) {} }, 0); \
         setTimeout(() => __blitz_send_message('two'), 0); \
         setTimeout(() => __blitz_send_message('three'), 0);</script>",
        DocumentConfig::default(),
    )
    .with_virtual_time();
    doc.execute_scripts();
    doc.advance_clock_to(doc.clock_now() + std::time::Duration::from_millis(1));
    soon(&mut doc);
    doc.poll(None);
    assert!(stopped(&mut doc));
    assert_eq!(
        doc.take_messages(),
        Vec::<String>::new(),
        "nothing started past the deadline"
    );
    doc.set_deadline(None);
    doc.poll(None);
    assert_eq!(
        doc.take_messages(),
        vec!["two".to_string(), "three".to_string()]
    );
}

#[test]
fn past_the_deadline_no_script_of_the_load_starts() {
    let mut doc = ScriptDocument::from_html(
        "<script>for (;;) {}</script><script>__blitz_send_message('two')</script>",
        DocumentConfig::default(),
    );
    soon(&mut doc);
    doc.execute_scripts();
    let errors = doc.take_js_errors();
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("ran past its time limit"), "{errors:?}");
    assert!(
        errors[1].contains("not run: the page's time ran out"),
        "{errors:?}"
    );
    assert_eq!(doc.take_messages(), Vec::<String>::new());
}

#[test]
fn past_the_deadline_no_listener_starts() {
    let mut doc = ScriptDocument::from_html(
        "<button id=b>b</button><script>
            b.addEventListener('click', () => { for (;;) {} });
            b.addEventListener('click', () => __blitz_send_message('second'));
         </script>",
        DocumentConfig::default(),
    );
    doc.execute_scripts();
    let click = {
        let inner = doc.inner();
        let b = inner.query_selector("#b").unwrap().unwrap();
        DomEvent::new(
            b,
            inner
                .get_node(b)
                .unwrap()
                .synthetic_click_event(Modifiers::empty()),
            EventDispatchSource::UserAgent,
            doc.clock_now(),
        )
    };
    soon(&mut doc);
    doc.dispatch_dom_event(click);
    assert!(stopped(&mut doc));
    assert_eq!(doc.take_messages(), Vec::<String>::new());
}

#[test]
fn a_job_past_the_recursion_limit_lets_the_others_run() {
    let mut doc = ScriptDocument::from_html("<p>limits</p>", DocumentConfig::default());
    doc.eval(
        "Promise.resolve().then(() => { function f() { f(); } f(); }); \
         Promise.resolve().then(() => __blitz_send_message('later'));",
    );
    let errors = doc.take_js_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(doc.take_messages(), vec!["later".to_string()]);
}

// Nitrox: a stop at any step of the layer's own construction leaves nothing set. A fresh document
// counts steps from its first deadline, so one already passed stops the script at its 1,024th:
// the loop's length moves that stop through building a `DOMRect`.
#[test]
fn a_stop_anywhere_in_building_a_rect_leaves_rects_whole() {
    let mut stops = 0;
    for turns in 1004..1024 {
        let mut doc = ScriptDocument::from_html("<p id=p>limits</p>", DocumentConfig::default());
        doc.set_deadline(Some(std::time::Instant::now()));
        doc.eval(&format!(
            "for (let i = 0; i < {turns}; i++) {{}} p.getBoundingClientRect();"
        ));
        stops += usize::from(stopped(&mut doc));
        doc.set_deadline(None);
        doc.eval("__blitz_send_message(String(new DOMRect(1, 2, 3, 4).width))");
        assert_eq!(doc.take_messages(), vec!["3".to_string()], "{turns} turns");
    }
    // Some turns stop and some do not, so the stop moved through the whole call.
    assert!((1..20).contains(&stops), "{stops} stopped");
}

// Nitrox: the same for the stylesheets' construction, whose classes a page may not construct.
#[test]
fn a_stop_anywhere_in_listing_style_sheets_leaves_their_constructors_closed() {
    let mut stops = 0;
    for turns in 996..1024 {
        let mut doc = ScriptDocument::from_html(
            "<style>p { color: red }</style><p>limits</p>",
            DocumentConfig::default(),
        );
        doc.set_deadline(Some(std::time::Instant::now()));
        doc.eval(&format!(
            "for (let i = 0; i < {turns}; i++) {{}} document.styleSheets;"
        ));
        stops += usize::from(stopped(&mut doc));
        doc.set_deadline(None);
        doc.eval(
            "try { new StyleSheetList(); __blitz_send_message('constructed'); } \
             catch (e) { __blitz_send_message(e.message); }",
        );
        assert_eq!(
            doc.take_messages(),
            vec!["Illegal constructor".to_string()],
            "{turns} turns"
        );
    }
    assert!((1..28).contains(&stops), "{stops} stopped");
}

// Nitrox: past the deadline a regular expression tries no later start: each would scan forward
// before its first backtrack gave up, which is quadratic in its input.

#[test]
fn past_the_deadline_an_expression_tries_no_later_start() {
    let mut doc = ScriptDocument::from_html("<p>limits</p>", DocumentConfig::default());
    doc.set_deadline(Some(
        std::time::Instant::now() + std::time::Duration::from_millis(50),
    ));
    let started = std::time::Instant::now();
    doc.eval("/a+$/.test('a'.repeat(16000) + '!')");
    assert!(stopped(&mut doc));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
}

/// A click on `#b`, as the user agent dispatches one.
fn click(doc: &ScriptDocument) -> DomEvent {
    let inner = doc.inner();
    let b = inner.query_selector("#b").unwrap().unwrap();
    DomEvent::new(
        b,
        inner
            .get_node(b)
            .unwrap()
            .synthetic_click_event(Modifiers::empty()),
        EventDispatchSource::UserAgent,
        doc.clock_now(),
    )
}

#[test]
fn a_once_listener_the_deadline_skips_is_kept_for_the_next_event() {
    let mut doc = ScriptDocument::from_html(
        "<button id=b>b</button><script>
            b.addEventListener('click', () => { if (!window.looped) { window.looped = true; for (;;) {} } });
            b.addEventListener('click', () => __blitz_send_message('once'), { once: true });
         </script>",
        DocumentConfig::default(),
    );
    doc.execute_scripts();
    for told in [&[][..], &["once"], &[]] {
        soon(&mut doc);
        doc.dispatch_dom_event(click(&doc));
        doc.take_js_errors();
        assert_eq!(doc.take_messages(), told);
    }
}

#[test]
fn a_call_says_whether_it_ended_past_its_deadline() {
    let mut doc = ScriptDocument::from_html(
        "<button id=b>b</button><script>b.addEventListener('click', () => { for (;;) {} });</script>",
        DocumentConfig::default(),
    );
    doc.execute_scripts();
    soon(&mut doc);
    doc.eval("for (;;) {}");
    assert!(doc.ran_out(), "a call stopped at its deadline");
    doc.set_deadline(Some(
        std::time::Instant::now() + std::time::Duration::from_millis(50),
    ));
    doc.eval("1");
    assert!(!doc.ran_out(), "a call that ended within it");
    std::thread::sleep(std::time::Duration::from_millis(60));
    assert!(!doc.ran_out(), "the deadline passed after the call ended");
    doc.poll(None);
    assert!(doc.ran_out(), "a poll begun past it");
    doc.set_deadline(Some(
        std::time::Instant::now() + std::time::Duration::from_millis(50),
    ));
    doc.poll(None);
    assert!(!doc.ran_out(), "a poll that ended within it");
    soon(&mut doc);
    doc.dispatch_dom_event(click(&doc));
    assert!(doc.ran_out(), "an event whose listener was stopped");
}
