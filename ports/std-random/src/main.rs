//! Random bytes: a `RandomState`'s hash of one string, and two buffers `getrandom` fills; run as
//! `no-generator`, in a namespace with no `/dev/entropy`, `getrandom`'s refusal.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("no-generator") {
        return no_generator();
    }
    let hash = RandomState::new().hash_one("nitrox");
    let mut map = HashMap::new();
    for i in 0..1000 {
        map.insert(i, i * 2);
    }
    assert!((0..1000).all(|i| map[&i] == i * 2));
    println!("a map of 1000 keys");
    println!("hash {hash:016x}");
    let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
    getrandom::fill(&mut a).expect("getrandom refused");
    getrandom::fill(&mut b).expect("getrandom refused");
    println!("bytes {} {}", hex(&a), hex(&b));
}

fn no_generator() {
    let mut a = [0u8; 32];
    match getrandom::fill(&mut a) {
        Ok(()) => println!("no generator, and yet bytes {}", hex(&a)),
        Err(e) => {
            let kind = e.raw_os_error().map(|code| std::io::Error::from_raw_os_error(code).kind());
            println!("no generator: getrandom refused, {kind:?}");
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
