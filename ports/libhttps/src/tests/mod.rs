mod authorities;
mod client;
mod wording;

use std::path::Path;
use std::time::Duration;

use crate::{Choices, Client, cpu, trust};

#[test]
fn every_step_of_a_fetch_is_held_to_its_timeout_and_the_whole_to_none() {
    let none = trust::read(Path::new("/nowhere"));
    let timeout = Duration::from_secs(7);
    let choices = Choices { timeout, redirects: 10, statuses_fail: true, gzip: false, user_agent: None };
    let client = Client::new(&none, choices);
    let (config, every) = (client.config(), Some(timeout));
    let timeouts = config.timeouts();
    assert_eq!((timeouts.resolve, timeouts.connect, timeouts.global, timeouts.per_call), (every, every, None, None));
    assert_eq!((config.timeout_per_read(), config.timeout_per_write()), (every, every));
    assert_eq!((config.max_redirects(), config.http_status_as_error()), (0, false), "the client's, not ureq's");
}

#[test]
fn each_feature_graviola_needs_is_detected_as_the_host_says() {
    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap();
    let flags = cpuinfo.lines().find_map(|line| line.strip_prefix("flags")).unwrap();
    let flags: Vec<_> = flags.trim_start_matches([' ', '\t', ':']).split_whitespace().collect();
    for feature in cpu::NEEDED {
        assert_eq!(cpu::detected(feature), flags.contains(&feature), "{feature}");
    }
    assert!(!cpu::detected("a feature no CPU has"));
}

#[test]
fn each_feature_graviola_needs_is_named_when_missing() {
    assert!(cpu::missing(|_| true).is_empty());
    for feature in cpu::NEEDED {
        assert_eq!(cpu::missing(|f| f != feature), [feature]);
    }
    assert!(cpu::NEEDED.contains(&"bmi2"), "graviola's P-256 code runs mulx without asking");
}
