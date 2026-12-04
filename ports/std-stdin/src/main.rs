//! stdin read to its end, a line at a time, each printed with its length; then which of stdin and
//! stdout are terminals. boot-probe feeds it once from a channel and once from a terminal it plays.

use std::io::{self, BufRead, IsTerminal};

fn main() {
    for line in io::stdin().lock().lines() {
        let line = line.expect("a line");
        println!("read {} bytes: {line}", line.len());
    }
    println!("stdin is a terminal: {}", io::stdin().is_terminal());
    println!("stdout is a terminal: {}", io::stdout().is_terminal());
}
