//! A first `std` program: a thread-local counted, and a line printed.

// TODO(std-start): `main`, once `std` starts a program on Nitrox; until then it is linked, not run.
#![no_main]

use std::cell::Cell;

thread_local! {
    static RUNS: Cell<u32> = const { Cell::new(0) };
}

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    RUNS.with(|runs| runs.set(runs.get() + 1));
    println!("hello from std, run {}", RUNS.with(Cell::get));
    std::process::exit(0)
}
