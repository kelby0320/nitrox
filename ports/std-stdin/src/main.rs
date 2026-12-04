//! stdin read to its end, a line at a time, each printed with its length; then which of stdin and
//! stdout are terminals. boot-probe feeds it once from a channel and once from a terminal it plays.
//! With `--ask-while-reading`, a thread asks whether stdin is a terminal while it is being read.

use std::io::{self, BufRead, IsTerminal};
use std::thread;
use std::time::Duration;

fn main() {
    let asker = std::env::args().any(|a| a == "--ask-while-reading").then(|| {
        thread::spawn(|| {
            thread::sleep(Duration::from_millis(50));
            println!("asked while stdin was read: {}", io::stdin().is_terminal());
        })
    });
    for line in io::stdin().lock().lines() {
        let line = line.expect("a line");
        println!("read {} bytes: {line}", line.len());
    }
    if let Some(asker) = asker {
        asker.join().expect("the asker ended");
    }
    println!("stdin is a terminal: {}", io::stdin().is_terminal());
    println!("stdout is a terminal: {}", io::stdout().is_terminal());
}
