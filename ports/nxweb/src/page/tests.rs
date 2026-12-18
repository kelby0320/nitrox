use super::*;

/// **The log takes a line's first line, cut at its limit**, and the console's lines alone.
#[test]
fn the_log_takes_a_first_line_cut_and_the_consoles_alone() {
    let long = "x".repeat(LINE_MAX + 50);
    assert_eq!(cut(&long), format!("{}…", "x".repeat(LINE_MAX)));
    assert_eq!(cut(&"x".repeat(LINE_MAX)), "x".repeat(LINE_MAX));
    assert_eq!(cut("first\nsecond"), "first");
    assert_eq!(cut(&format!("{}é", "x".repeat(LINE_MAX - 1))), format!("{}é", "x".repeat(LINE_MAX - 1)));
    let console = log::MetadataBuilder::new().target("js_console").build();
    let other = log::MetadataBuilder::new().target("blitz_dom").build();
    assert!(log::Log::enabled(&ConsoleLog, &console) && !log::Log::enabled(&ConsoleLog, &other));
}
