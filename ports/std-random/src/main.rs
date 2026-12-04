//! `HashMap`'s keys: the hash a fresh `RandomState` gives one string, which boot-probe requires to
//! differ between two runs, as keys from the generator do and keys from addresses do not.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};

fn main() {
    let hash = RandomState::new().hash_one("nitrox");
    let mut map = HashMap::new();
    for i in 0..1000 {
        map.insert(i, i * 2);
    }
    assert!((0..1000).all(|i| map[&i] == i * 2));
    println!("a map of 1000 keys");
    println!("hash {hash:016x}");
}
