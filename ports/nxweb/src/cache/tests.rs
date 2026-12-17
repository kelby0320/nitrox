use std::time::{Duration, Instant, SystemTime};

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
    cache.put(get("a"), kept("a", 40), None);
    cache.put(get("b"), kept("b", 40), None);
    assert!(cache.get(&get("a")).is_some(), "a used, so b is now the oldest");
    cache.put(get("c"), kept("c", 40), None);
    assert_eq!((cache.get(&get("b")), cache.get(&get("a")).map(|k| k.url)), (None, Some(String::from("a"))));
    cache.put(get("huge"), kept("huge", 101), None);
    assert_eq!(cache.get(&get("huge")), None, "larger than the whole cache");
    assert!(cache.get(&get("c")).is_some(), "and nothing let go for it");
    cache.put(get("a"), kept("a2", 10), None);
    assert_eq!(cache.get(&get("a")).map(|k| k.url), Some(String::from("a2")), "replaced");
    assert_eq!(cache.bytes, 50);
}

/// **A reload forgets every `GET`, and a `POST`'s answer stays.**
#[test]
fn a_reload_forgets_the_gets_and_keeps_the_posts() {
    let mut cache = Cache::new(100);
    cache.put(get("a"), kept("a", 10), None);
    cache.put(Key::Post(7), kept("answer", 20), None);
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

/// **A body as large as the whole cache is kept**, and one byte larger is not.
#[test]
fn a_body_the_size_of_the_cache_is_kept() {
    let mut cache = Cache::new(100);
    cache.put(get("full"), kept("full", 100), None);
    assert!(cache.get(&get("full")).is_some());
    cache.put(get("over"), kept("over", 101), None);
    assert_eq!(cache.get(&get("over")), None);
}

/// **A `GET` kept is reused while fresh, and shown by history whatever its age.**
#[test]
fn an_answer_is_reused_while_fresh_and_shown_by_history_after() {
    let mut cache = Cache::new(100);
    let now = Instant::now();
    cache.put(get("a"), kept("a", 10), Some(now + Duration::from_secs(60)));
    cache.put(get("b"), kept("b", 10), None);
    assert!(cache.fresh(&get("a"), now).is_some());
    assert_eq!(cache.fresh(&get("a"), now + Duration::from_secs(60)), None, "fresh until, not at");
    assert_eq!(cache.fresh(&get("b"), now), None, "never fresh");
    assert!(cache.get(&get("a")).is_some() && cache.get(&get("b")).is_some(), "history takes either");
}

/// **How long an answer stays fresh**, by RFC 9111 § 4.2: `max-age` over `Expires`, `Age` taken
/// off, and none for `no-cache` or nothing said.
#[test]
fn freshness_is_max_age_else_expires_less_its_date_less_its_age() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let secs = |control: Option<&str>, expires: Option<&str>, date: Option<&str>, age: Option<&str>| {
        freshness(Said { control, expires, date, age }, now).map(|d| d.as_secs())
    };
    let date = Some("Sun, 06 Nov 1994 08:49:37 GMT");
    assert_eq!(secs(Some("max-age=60"), None, None, None), Some(60));
    assert_eq!(
        secs(Some("public, max-age=60, must-revalidate"), Some("Sun, 06 Nov 1994 08:49:38 GMT"), date, None),
        Some(60)
    );
    assert_eq!(secs(Some("max-age=60"), None, None, Some("45")), Some(15));
    assert_eq!(secs(Some("max-age=60"), None, None, Some("60")), None, "all its age used");
    assert_eq!(secs(Some("max-age=0"), None, None, None), None);
    assert_eq!(secs(Some("no-cache, max-age=60"), None, None, None), None);
    assert_eq!(secs(None, Some("Sun, 06 Nov 1994 08:50:37 GMT"), date, None), Some(60));
    assert_eq!(secs(None, Some("0"), date, None), None, "an Expires that is no date has passed");
    assert_eq!(secs(None, None, date, None), None, "nothing said");
    assert_eq!(secs(Some("private"), None, None, None), None);
}
