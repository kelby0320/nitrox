//! A `std` program that overflows its stack: its main thread runs into the guard below it, and its
//! parent reads it crashed on that fault, a segment fault, as the kernel reports every page fault.

#[expect(unconditional_recursion, reason = "it recurses until its stack runs out, on purpose")]
fn deeper(depth: u64) -> u64 {
    let frame = std::hint::black_box([depth; 64]);
    deeper(depth + 1).wrapping_add(frame[0])
}

fn main() {
    println!("std-overflow: recursing");
    println!("{}", deeper(0));
}
