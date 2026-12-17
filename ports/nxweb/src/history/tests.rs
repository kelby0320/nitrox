use super::*;

fn entry(url: &str) -> Entry {
    Entry { asked: Asked::get(url), scroll: 0.0, answer: None }
}

fn shown(history: &History) -> Option<&str> {
    history.current().map(|e| e.asked.url.as_str())
}

/// **A page entered drops the entries ahead of the one it replaces; back and forward move along.**
#[test]
fn an_entry_drops_those_ahead_and_back_and_forward_move_along() {
    let mut history = History::new();
    assert_eq!((history.back(), history.forward()), (None, None));
    for url in ["a", "b", "c"] {
        history.enter(entry(url));
    }
    assert_eq!((shown(&history), history.back(), history.forward()), (Some("c"), Some(1), None));
    history.keep_scroll(120.0);
    history.arrive(history.back().unwrap());
    assert_eq!((shown(&history), history.forward()), (Some("b"), Some(2)));
    assert_eq!(history.entry(2).map(|e| e.scroll), Some(120.0), "a scroll kept as the page was left");
    history.enter(entry("d"));
    assert_eq!(
        (shown(&history), history.forward(), history.entry(2).map(|e| e.asked.url.as_str())),
        (Some("d"), None, Some("d"))
    );
}

/// **A history holds its count at most, the oldest leaving.**
#[test]
fn a_history_holds_its_count_the_oldest_leaving() {
    let mut history = History::new();
    for i in 0..=MAX_ENTRIES {
        history.enter(entry(&i.to_string()));
    }
    assert_eq!(history.entry(0).map(|e| e.asked.url.as_str()), Some("1"));
    assert_eq!(shown(&history), Some(MAX_ENTRIES.to_string().as_str()));
    assert_eq!(history.back(), Some(MAX_ENTRIES - 2));
}

/// **An entry gone by the time its page is built moves nothing.**
#[test]
fn arriving_at_an_entry_gone_moves_nothing() {
    let mut history = History::new();
    for url in ["a", "b"] {
        history.enter(entry(url));
    }
    history.arrive(5);
    assert_eq!(shown(&history), Some("b"));
}
