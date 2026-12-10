//! `ask`: the line the host answers, its prompt from wherever it comes, and each way there is none.

use crate::eval::{Interp, Mode};
use crate::host::{MockHost, Unasked};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

fn said(i: &mut Interp, line: &str) -> Result<Option<String>, String> {
    i.run_line(line).map_err(|e| e.message)
}

fn shell(answers: &[Result<&str, Unasked>]) -> Interp {
    let host = answers.iter().fold(MockHost::new(), |h, a| h.with_answer(*a));
    Interp::with_host(Box::new(host), Mode::Repl)
}

#[test]
fn ask_is_the_line_typed_after_its_prompt() {
    let host = MockHost::new().with_answer(Ok("Ada")).with_answer(Ok("Bob")).with_answer(Ok(""));
    let log = host.log();
    let mut i = Interp::with_host(Box::new(host), Mode::Repl);
    assert_eq!(said(&mut i, "let n = ask \"Name? \"\nn"), Ok(Some("Ada\n".into())));
    assert_eq!(said(&mut i, "\"Who? \" | ask"), Ok(Some("Bob\n".into())), "the pipe's prompt");
    assert_eq!(said(&mut i, "let e = ask\ne == \"\""), Ok(Some("true\n".into())), "no prompt, an empty answer");
    assert_eq!(log.borrow().asked, ["Name? ", "Who? ", ""]);
}

#[test]
fn each_way_there_is_no_line_is_an_error_try_catches() {
    let kind = |answer| said(&mut shell(&[Err(answer)]), "try { ask \"x\" } catch (e) { e.kind }");
    assert_eq!(kind(Unasked::Interrupted), Ok(Some("Interrupted\n".into())), "as Ctrl-C anywhere");
    let message = |answer| said(&mut shell(&[Err(answer)]), "ask \"x\"");
    assert_eq!(message(Unasked::Ended), Err("`ask`: the input ended".into()));
    assert_eq!(said(&mut shell(&[]), "ask \"x\""), Err("`ask` has no terminal to ask on".into()));
    let caught = said(&mut shell(&[Err(Unasked::Ended)]), "try { ask \"x\" } catch { \"none\" }");
    assert_eq!(caught, Ok(Some("none\n".into())));
}

#[test]
fn a_prompt_is_a_string() {
    let refused: Vec<_> = ["ask 3", "[1] | ask"].iter().map(|l| said(&mut shell(&[Ok("a")]), l)).collect();
    let err = Err(String::from("`ask`'s prompt is a string, as in `ask \"Name? \"`"));
    assert_eq!(refused, [err.clone(), err]);
}

#[test]
fn a_closed_terminal_leaves_the_script_past_any_catch() {
    let mut i = shell(&[Err(Unasked::Closed)]);
    let e = i.run_line("try { ask \"x\" } catch { \"caught\" }").expect_err("a catch kept it asking");
    assert_eq!((e.is_exit(), e.exit), (true, Some(1)));
}

#[test]
fn ask_and_display_take_one_value() {
    let ask = |l: &str| said(&mut shell(&[Ok("a")]), l);
    assert_eq!(ask("ask \"a\" \"b\""), Err("`ask` takes one value, not 2".into()));
    assert_eq!(ask("\"p\" | ask \"q\""), Err("`ask` takes the value piped to it or an argument, not both".into()));
    assert_eq!(ask("3 | display 4"), Err("`display` takes the value piped to it or an argument, not both".into()));
    assert_eq!(ask("display 3 4"), Err("`display` takes one value, not 2".into()));
}
