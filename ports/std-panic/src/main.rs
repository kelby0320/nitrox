//! A `std` program that panics: its message on stderr, and its parent reads it crashed.

fn main() {
    println!("std-panic: about to panic");
    panic!("std-panic panics on purpose");
}
