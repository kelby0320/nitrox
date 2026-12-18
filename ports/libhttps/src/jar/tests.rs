use super::*;

const NOW: u64 = 1_800_000_000;

fn uri(s: &str) -> Uri {
    s.parse().unwrap()
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn sent(jar: &Jar, url: &str) -> Option<String> {
    jar.header_at(&uri(url), at(NOW), false)
}

#[test]
fn a_cookie_goes_back_to_its_host_alone_unless_it_names_a_parent() {
    let jar = Jar::new();
    let page = uri("https://www.example.com/a/b");
    jar.set(&page, "host=1", at(NOW), false);
    jar.set(&page, "wide=2; Domain=.Example.com; Path=/", at(NOW), false);
    assert_eq!(sent(&jar, "https://www.example.com/a/c").as_deref(), Some("host=1; wide=2"), "longer path first");
    assert_eq!(sent(&jar, "https://img.example.com/").as_deref(), Some("wide=2"));
    assert_eq!(sent(&jar, "https://example.com/").as_deref(), Some("wide=2"));
    assert_eq!(sent(&jar, "https://notexample.com/"), None);
    assert_eq!(sent(&jar, "https://example.org/"), None);
}

#[test]
fn a_domain_of_one_label_another_sites_or_a_part_of_an_address_is_refused() {
    let jar = Jar::new();
    for (url, line) in [
        ("https://a.example.com/", "x=1; Domain=com"),
        ("https://https.nitrox.test/", "x=1; Domain=test"),
        ("https://a.example.com/", "x=1; Domain=example.org"),
        ("https://a.example.com/", "x=1; Domain=b.a.example.com"),
        ("http://10.0.2.2/", "x=1; Domain=0.2.2"),
        ("http://10.0.2.2/", "x=1; Domain=2.2"),
    ] {
        jar.set(&uri(url), line, at(NOW), false);
        assert!(jar.cookies.lock().unwrap().is_empty(), "{line} from {url}");
    }
    jar.set(&uri("http://10.0.2.2/"), "ip=1; Domain=10.0.2.2", at(NOW), false);
    jar.set(&uri("https://https.nitrox.test/"), "site=1; Domain=nitrox.test", at(NOW), false);
    assert_eq!(sent(&jar, "http://10.0.2.2/").as_deref(), Some("ip=1"));
    assert_eq!(sent(&jar, "http://110.0.2.2/"), None, "an address's cookie is its alone");
    assert_eq!(sent(&jar, "https://other.nitrox.test/").as_deref(), Some("site=1"));
}

#[test]
fn a_path_holds_a_cookie_to_the_requests_under_it() {
    let jar = Jar::new();
    jar.set(&uri("https://x.test/docs/page"), "d=1", at(NOW), false);
    jar.set(&uri("https://x.test/"), "p=1; Path=/docs/", at(NOW), false);
    assert_eq!(sent(&jar, "https://x.test/docs").as_deref(), Some("d=1"));
    assert_eq!(sent(&jar, "https://x.test/docs/a").as_deref(), Some("p=1; d=1"));
    assert_eq!(sent(&jar, "https://x.test/docsx"), None);
    assert_eq!(sent(&jar, "https://x.test/"), None);
    let jar = Jar::new();
    jar.set(&uri("https://x.test/a/b"), "q=1; Path=relative", at(NOW), false);
    assert_eq!(sent(&jar, "https://x.test/a/c").as_deref(), Some("q=1"), "a path not absolute is the default");
    assert_eq!(sent(&jar, "https://x.test/"), None);
}

#[test]
fn a_secure_cookie_is_set_and_sent_over_https_alone() {
    let jar = Jar::new();
    jar.set(&uri("https://x.test/"), "held=1; Secure", at(NOW), false);
    jar.set(&uri("http://x.test/"), "plain=1; Secure", at(NOW), false);
    jar.set(&uri("https://x.test/"), "open=1", at(NOW), false);
    assert_eq!(sent(&jar, "http://x.test/").as_deref(), Some("open=1"));
    assert_eq!(sent(&jar, "https://x.test/").as_deref(), Some("held=1; open=1"));
}

#[test]
fn a_cookie_ends_at_its_max_age_or_its_date_and_a_later_one_replaces_it() {
    let (jar, page) = (Jar::new(), uri("https://x.test/"));
    jar.set(&page, "a=1; Max-Age=60; Expires=Wed, 21 Oct 2015 07:28:00 GMT", at(NOW), false);
    assert_eq!(jar.header_at(&page, at(NOW + 59), false).as_deref(), Some("a=1"), "Max-Age before Expires");
    assert_eq!(jar.header_at(&page, at(NOW + 60), false), None);
    jar.set(&page, "b=1; Expires=Wed, 21 Oct 2015 07:28:00 GMT", at(NOW), false);
    assert!(jar.cookies.lock().unwrap().is_empty(), "set already expired");
    jar.set(&page, "c=1; Expires=Wed, 21 Oct 2037 07:28:00 GMT", at(NOW), false);
    assert_eq!(jar.header_at(&page, at(2_139_722_879), false).as_deref(), Some("c=1"));
    assert_eq!(jar.header_at(&page, at(2_139_722_880), false), None);
    jar.set(&page, "d=1", at(NOW), false);
    jar.set(&page, "e=1", at(NOW), false);
    jar.set(&page, "d=2", at(NOW), false);
    assert_eq!(sent(&jar, "https://x.test/").as_deref(), Some("d=2; e=1"), "set again, in its first place");
    jar.set(&page, "e=; Max-Age=0", at(NOW), false);
    jar.set(&page, "d=; Max-Age=0", at(NOW), false);
    assert_eq!(sent(&jar, "https://x.test/"), None);
}

#[test]
fn a_cookies_date_is_read_in_each_of_its_forms() {
    let when = Some(at(1_445_412_480));
    assert_eq!(date("Wed, 21 Oct 2015 07:28:00 GMT"), when);
    assert_eq!(date("Wednesday, 21-Oct-15 07:28:00 GMT"), when);
    assert_eq!(date("Wed Oct 21 07:28:00 2015"), when);
    assert_eq!(date("Fri, 31 Dec 99 23:59:59 GMT"), Some(at(946_684_799)));
    for wrong in ["21 Oct 2015", "Wed, 32 Oct 2015 07:28:00 GMT", "Wed, 21 Foo 2015 07:28:00", "07:28:60 21 Oct 2015"] {
        assert_eq!(date(wrong), None, "{wrong}");
    }
}

#[test]
fn a_jar_holds_its_count_at_most_the_oldest_leaving() {
    let (jar, page) = (Jar::new(), uri("https://x.test/"));
    for i in 0..=MAX_COOKIES {
        jar.set(&page, &format!("c{i}=1"), at(NOW), false);
    }
    let cookies = jar.cookies.lock().unwrap();
    assert_eq!(cookies.len(), MAX_COOKIES);
    assert_eq!(cookies[0].name, "c1");
}

#[test]
fn a_line_with_no_name_or_too_long_sets_nothing() {
    let (jar, page) = (Jar::new(), uri("https://x.test/"));
    for line in ["novalue", "=1", &format!("big={}", "v".repeat(MAX_PAIR))] {
        jar.set(&page, line, at(NOW), false);
    }
    assert!(jar.cookies.lock().unwrap().is_empty());
}

/// **A `Domain` naming the host itself reaches its subdomains** (§ 5.3 step 6), but a one-label
/// host's own name keeps the cookie to that host.
#[test]
fn a_domain_naming_the_host_reaches_its_subdomains() {
    let jar = Jar::new();
    jar.set(&uri("https://example.com/"), "plain=1; Domain=example.com; Path=/", at(NOW), false);
    jar.set(&uri("https://example.com/"), "dotted=2; Domain=.example.com; Path=/", at(NOW), false);
    assert_eq!(sent(&jar, "https://www.example.com/").as_deref(), Some("plain=1; dotted=2"));
    jar.set(&uri("http://localhost/"), "local=3; Domain=localhost; Path=/", at(NOW), false);
    assert_eq!(sent(&jar, "http://localhost/").as_deref(), Some("local=3"));
    assert_eq!(sent(&jar, "http://a.localhost/"), None);
}

/// **A date before 1601 is no date**, so its cookie lasts the session; a date before 1970 has
/// passed, so it removes one.
#[test]
fn a_date_before_1601_is_none_and_one_before_1970_has_passed() {
    assert_eq!(date("Mon, 01 Jan 1600 00:00:00 GMT"), None);
    assert_eq!(date("Wed, 31 Dec 1969 23:59:59 GMT"), Some(UNIX_EPOCH));
    let jar = Jar::new();
    let page = uri("https://example.com/");
    jar.set(&page, "old=1; Expires=Mon, 01 Jan 1600 00:00:00 GMT", at(NOW), false);
    jar.set(&page, "gone=1", at(NOW), false);
    jar.set(&page, "gone=2; Expires=Wed, 31 Dec 1969 23:59:59 GMT", at(NOW), false);
    assert_eq!(sent(&jar, "https://example.com/").as_deref(), Some("old=1"));
}

/// **A script reads no `HttpOnly` cookie and sets none**: RFC 6265 § 5.4 and § 5.3 step 10.
#[test]
fn a_script_reads_no_http_only_cookie_and_sets_none() {
    let (jar, page) = (Jar::new(), uri("https://a.test/"));
    jar.set(&page, "session=s3cret; HttpOnly", at(NOW), false);
    jar.set(&page, "seen=1", at(NOW), false);
    assert_eq!(jar.header_at(&page, at(NOW), true).as_deref(), Some("seen=1"));
    jar.set(&page, "minted=1; HttpOnly", at(NOW), true);
    jar.set(&page, "own=2", at(NOW), true);
    assert_eq!(sent(&jar, "https://a.test/").as_deref(), Some("session=s3cret; seen=1; own=2"));
    assert_eq!(jar.script_cookies(&page), "seen=1; own=2", "and through the jar's own call");
}

/// **A script neither replaces an `HttpOnly` cookie nor, set expired, deletes it**: § 5.3 step
/// 11.2. A cookie of the same name at another path is its own.
#[test]
fn a_script_neither_replaces_nor_deletes_an_http_only_cookie() {
    let (jar, page) = (Jar::new(), uri("https://a.test/"));
    jar.set(&page, "session=s3cret; HttpOnly", at(NOW), false);
    jar.set(&page, "session=evil", at(NOW), true);
    jar.set(&page, "session=; Max-Age=0", at(NOW), true);
    jar.set_by_script(&page, "session=evil");
    assert_eq!(sent(&jar, "https://a.test/").as_deref(), Some("session=s3cret"));
    jar.set(&page, "session=elsewhere; Path=/other", at(NOW), true);
    assert_eq!(sent(&jar, "https://a.test/other").as_deref(), Some("session=elsewhere; session=s3cret"));
}

/// **A script's cookie never pushes an `HttpOnly` one out of a full jar**: it lets go the oldest
/// that is not, or is refused if all are. A server's still lets go the oldest of any.
#[test]
fn a_scripts_cookie_pushes_no_http_only_one_out() {
    let (jar, page) = (Jar::new(), uri("https://a.test/"));
    jar.set(&page, "session=1; HttpOnly", at(NOW), false);
    for i in 1..MAX_COOKIES {
        jar.set(&page, &format!("c{i}=1"), at(NOW), false);
    }
    jar.set(&page, "mine=1", at(NOW), true);
    let held = sent(&jar, "https://a.test/").unwrap();
    assert!(held.starts_with("session=1; c2=1;") && held.ends_with("; mine=1"), "{held}");
    assert_eq!(held.split("; ").count(), MAX_COOKIES);

    let jar = Jar::new();
    for i in 0..MAX_COOKIES {
        jar.set(&page, &format!("h{i}=1; HttpOnly"), at(NOW), false);
    }
    jar.set(&page, "mine=1", at(NOW), true);
    assert!(!sent(&jar, "https://a.test/").unwrap().contains("mine"), "refused");
    jar.set(&page, "theirs=1", at(NOW), false);
    let held = sent(&jar, "https://a.test/").unwrap();
    assert!(held.starts_with("h1=1;") && held.ends_with("; theirs=1"), "{held}");
}
