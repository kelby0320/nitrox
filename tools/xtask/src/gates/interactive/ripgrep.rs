//! `test-interactive`'s `rg`: ripgrep, built unmodified, over the manual a session reads at
//! `/system/manual`, each answer computed from the pages staged there.

use super::quietly;
use crate::*;
use std::time::Duration;

/// Ten copies of a `format` argument.
const TEN: &str = "{0}{0}{0}{0}{0}{0}{0}{0}{0}{0}";

/// 99 characters, a tenth of a tenth of each line the long search reads.
const PHRASE: &str =
    "the quick brown fox jumps over the lazy dog, the quick brown fox jumps over the lazy dog: on and on";

/// The manual's pages as a session reads them, by name in `/system/manual`, each with its text.
fn staged_pages() -> R<Vec<(String, String)>> {
    let pages = crate::manual::pages()?.into_iter();
    pages.map(|(section, name, from)| Ok((format!("{name}.{section}.md"), fs::read_to_string(from)?))).collect()
}

/// The ripgrep steps: its version, a match, `-c`, `-i`, a count of its lines, typed lines searched
/// through `-`, the walk on several threads by its own count, and `Ctrl-C` during a long search.
pub(crate) fn interactive_ripgrep(s: &mut Session) -> R<usize> {
    let pages = staged_pages()?;
    let synopses = pages.iter().filter(|(_, text)| text.contains("Synopsis")).count();
    let lines_page = &pages.iter().find(|(p, _)| p == "lines.1.md").ok_or("no lines.1.md staged")?.1;
    let lines = |holds: &dyn Fn(&str) -> bool| lines_page.lines().filter(|l| holds(l)).count();
    let table = lines(&|l| l.contains("Table"));
    let any_case = lines(&|l| l.to_lowercase().contains("table"));
    if any_case == table || any_case == lines(&|l| l.contains("TABLE")) {
        return Err("lines(1) no longer tells `rg -i` from a case-sensitive search".into());
    }
    let title = lines_page.lines().next().and_then(|l| l.strip_prefix("# lines ")).ok_or("lines(1)'s title")?;
    let mut steps = 0;

    // **Its version, a match, `-c` and `-i`**, each said to the terminal, as `rg` writes it. A
    // count is the whole rest of its line: `:1` is a prefix of `:12`.
    s.send("rg --version")?;
    s.expect(&format!("ripgrep {}", crate::ports::ripgrep::VERSION))?;
    s.expect("/home>")?;
    s.send("rg -N \"^# lines \" /system/manual/lines.1.md")?;
    s.expect(title)?;
    s.expect("/home>")?;
    for (typed, want) in [("rg -c Table", table), ("rg -i -c TABLE", any_case)] {
        let from = s.transcript().len();
        s.send(&format!("{typed} /system/manual"))?;
        let count = |rest: &str| rest.parse() == Ok(want);
        s.line_since(from, "/system/manual/lines.1.md:", count, Duration::from_secs(45))?;
        s.expect("/home>")?;
    }
    steps += 1;

    // **Its lines, counted**, a file a line, and **a table and lines typed into it** through `-`:
    // with no path it searches `./`, as it cannot tell a pipe from a terminal here.
    let counted = [
        ("rg -c Synopsis /system/manual", synopses),
        ("list /system/manual | rg -F .1.md -", pages.iter().filter(|(p, _)| p.ends_with(".1.md")).count()),
        ("open ./rg-in.txt | rg gamma -", 2),
    ];
    quietly(s, "[\"alpha\", \"beta gamma\", \"gamma\"] | save ./rg-in.txt", "/home>")?;
    for (typed, want) in counted {
        quietly(s, &format!("let n = {typed} | count"), "/home>")?;
        s.send("format(\"counted={}\", n)")?;
        s.expect(&format!("counted={want}\r"))?;
        s.expect("/home>")?;
    }
    steps += 1;

    // **The walk on several threads, by its own count**, which `--debug` says on stderr.
    let from = s.transcript().len();
    s.send("rg --debug -c Synopsis /system/manual")?;
    let said = s.line_since(from, "using ", |rest| rest.contains("thread(s)"), Duration::from_secs(45))?;
    s.expect("/home>")?;
    match said.split_whitespace().next().and_then(|n| n.parse::<usize>().ok()) {
        Some(threads) if threads > 1 => println!("  ok: rg walked on {threads} threads"),
        _ => return Err(format!("rg walked on one thread, or said no number: `using {said}`").into()),
    }
    steps += 1;

    // **`Ctrl-C` stops a long search**: its DFA starved, the regex's NFA takes about 100 s a file
    // on a host core, so it ends within the expect's 45 s only if stopped. It says its threads'
    // count before it searches.
    quietly(s, "mkdir ./rg-long", "/home>")?;
    quietly(s, &format!("let a = format(\"{TEN}\", \"{PHRASE}\")"), "/home>")?;
    quietly(s, &format!("let b = format(\"{TEN}\", a)"), "/home>")?;
    quietly(s, "0..200 | map { |i| b } | save ./rg-long/a.txt", "/home>")?;
    for copy in ["b", "c", "d"] {
        quietly(s, &format!("copy ./rg-long/a.txt ./rg-long/{copy}.txt"), "/home>")?;
    }
    let from = s.transcript().len();
    s.send("rg --debug --dfa-size-limit 1 \".{5000}[^ -~]\" ./rg-long")?;
    s.line_since(from, "using ", |rest| rest.contains("thread(s)"), Duration::from_secs(45))?;
    s.send_raw("\x03")?;
    s.expect("interrupted")?;
    s.expect("/home>")?;
    quietly(s, "remove --recursive ./rg-long ./rg-in.txt", "/home>")?;
    steps += 1;

    // **A port in a view**: `with`'s note says its streams are its program's, so `lines` follows
    // it, and what it writes at the prompt is shown as it is.
    s.send("with --forget")?;
    s.expect(&format!("view: {DEMO_USER} — remembered passwords forgotten"))?;
    s.send("let m = with admin rg -c Synopsis /system/manual | count")?;
    s.expect("[with admin] password (1 of 3): ")?;
    s.send(DEMO_PASSWORD)?;
    s.expect("/home>")?;
    s.send("format(\"counted={}\", m)")?;
    s.expect(&format!("counted={synopses}\r"))?;
    s.expect("/home>")?;
    super::with_admin_asked(s, "rg -N \"^# lines \" /system/manual/lines.1.md")?;
    s.expect(title)?;
    s.expect("/home>")?;
    // **And it is told its output is shown**, as it would be without `with`: `rg` numbers lines then.
    let line = lines_page.lines().position(|l| l.contains("Synopsis")).ok_or("lines(1) has no synopsis")? + 1;
    super::with_admin_asked(s, "rg Synopsis /system/manual/lines.1.md")?;
    s.expect(&format!("{line}:## Synopsis"))?;
    s.expect("/home>")?;
    steps += 1;
    Ok(steps)
}
