use super::*;

fn kept(url: &str, len: usize) -> Kept {
    Kept { url: url.to_string(), kind: None, body: Arc::new(vec![b'x'; len]) }
}

fn get(url: &str) -> Key {
    Key::Get(url.to_string())
}

/// **The cache holds its limit at most, the one used longest ago leaving first.**
#[test]
fn the_cache_holds_its_limit_the_least_recently_used_leaving() {
    let mut cache = Cache::new(100);
    cache.put(get("a"), kept("a", 40));
    cache.put(get("b"), kept("b", 40));
    assert!(cache.get(&get("a")).is_some(), "a used, so b is now the oldest");
    cache.put(get("c"), kept("c", 40));
    assert_eq!((cache.get(&get("b")), cache.get(&get("a")).map(|k| k.url)), (None, Some(String::from("a"))));
    cache.put(get("huge"), kept("huge", 101));
    assert_eq!(cache.get(&get("huge")), None, "larger than the whole cache");
    assert!(cache.get(&get("c")).is_some(), "and nothing let go for it");
    cache.put(get("a"), kept("a2", 10));
    assert_eq!(cache.get(&get("a")).map(|k| k.url), Some(String::from("a2")), "replaced");
    assert_eq!(cache.bytes, 50);
}

/// **A reload forgets every `GET`, and a `POST`'s answer stays.**
#[test]
fn a_reload_forgets_the_gets_and_keeps_the_posts() {
    let mut cache = Cache::new(100);
    cache.put(get("a"), kept("a", 10));
    cache.put(Key::Post(7), kept("answer", 20));
    cache.forget_gets();
    assert_eq!((cache.get(&get("a")), cache.get(&Key::Post(7)).map(|k| k.url)), (None, Some(String::from("answer"))));
    assert_eq!(cache.bytes, 20);
}

/// **Only a 200 not marked `no-store` is kept.**
#[test]
fn only_a_200_not_marked_no_store_is_kept() {
    assert!(keeps(200, None));
    assert!(keeps(200, Some("max-age=60")));
    assert!(!keeps(200, Some("private, No-Store")));
    assert!(!keeps(404, None));
    assert!(!keeps(206, None));
}
