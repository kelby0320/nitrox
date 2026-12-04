//! The clocks through `std::time`: `Instant` moves forward through a sleep, and `SystemTime` is the
//! wall clock's, which boot-probe holds near its own.

use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn main() {
    let start = Instant::now();
    sleep(Duration::from_millis(30));
    let slept = start.elapsed();
    assert!(slept >= Duration::from_millis(30), "slept {slept:?}");
    assert!(Instant::now() > start);
    println!("an instant moved forward through a 30 ms sleep");
    let now = SystemTime::now();
    let since = now.duration_since(UNIX_EPOCH).expect("after the epoch");
    assert!(SystemTime::now() >= now - Duration::from_secs(1));
    println!("wall clock: {} s since the epoch", since.as_secs());
}
