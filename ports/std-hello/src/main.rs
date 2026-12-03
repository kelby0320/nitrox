//! A first `std` program: it prints its arguments and its environment, a line each, then how many
//! lines it printed, counted in a thread-local that starts at 100, and ends with 72, from `main`.

use std::cell::Cell;
use std::process::ExitCode;

thread_local! {
    static LINES: Cell<u32> = const { Cell::new(100) };
}

fn line(text: String) {
    println!("{text}");
    LINES.with(|lines| lines.set(lines.get() + 1));
}

fn main() -> ExitCode {
    for (i, arg) in std::env::args().enumerate() {
        line(format!("arg {i}: {arg}"));
    }
    let mut vars: Vec<(String, String)> = std::env::vars().collect();
    vars.sort();
    for (name, value) in vars {
        line(format!("env {name}={value}"));
    }
    println!("lines {}", LINES.with(Cell::get));
    ExitCode::from(72)
}
