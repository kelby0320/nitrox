//! A `std` program that waits for ever until asked to stop, which it then does, as a native stage
//! does: its parent reads a normal exit, `0`.

fn main() {
    println!("std-stop: waiting");
    loop {
        std::thread::park();
    }
}
