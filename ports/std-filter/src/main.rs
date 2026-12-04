//! A program that speaks bytes, for the shell to pipe into and out of: its arguments a line each,
//! or with none its stdin uppercased, and on stderr how many bytes it read.

use std::io::{Read, Write};
use std::{env, io};

fn main() {
    let words: Vec<String> = env::args().skip(1).collect();
    let mut out = io::stdout();
    if !words.is_empty() {
        for word in words {
            writeln!(out, "{word}").expect("its stdout");
        }
        return;
    }
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input).expect("its stdin");
    out.write_all(&input.to_ascii_uppercase()).expect("its stdout");
    eprintln!("std-filter: read {} bytes", input.len());
}
