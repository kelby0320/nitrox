use super::*;
use librsproto::surface::{KEY_UP, LOCK_CAPS};

fn pressed(keycode: u16, modifiers: u16) -> KeyEvent {
    KeyEvent { window: 1, keycode, pressed: KEY_DOWN, modifiers, locks: 0 }
}

/// **A character is the one Shift and the locks type, Ctrl or not; only a plain key types text.**
#[test]
fn a_key_is_its_character_and_types_text_only_without_ctrl() {
    let a = blitz(&pressed(30, 0));
    assert_eq!((a.key, a.code, a.text.as_deref()), (Key::Character("a".into()), Code::KeyA, Some("a")));
    let shifted = blitz(&pressed(30, MOD_SHIFT));
    assert_eq!((shifted.key, shifted.text.as_deref()), (Key::Character("A".into()), Some("A")));
    let caps = blitz(&KeyEvent { locks: LOCK_CAPS, ..pressed(30, 0) });
    assert_eq!(caps.key, Key::Character("A".into()));
    let copy = blitz(&pressed(46, MOD_CTRL));
    assert_eq!((copy.key, copy.modifiers, copy.text), (Key::Character("c".into()), Modifiers::CONTROL, None));
    let space = blitz(&pressed(57, 0));
    assert_eq!((space.key, space.text.as_deref()), (Key::Character(" ".into()), Some(" ")));
}

/// **Keys that type nothing are named**, the keypad's Enter too, and a release and a repeat said so.
#[test]
fn keys_that_type_nothing_are_named_and_their_state_kept() {
    for (keycode, name, code) in [
        (28, NamedKey::Enter, Code::Enter),
        (96, NamedKey::Enter, Code::Enter),
        (14, NamedKey::Backspace, Code::Backspace),
        (15, NamedKey::Tab, Code::Tab),
        (105, NamedKey::ArrowLeft, Code::ArrowLeft),
        (111, NamedKey::Delete, Code::Delete),
        (63, NamedKey::F5, Code::F5),
    ] {
        let event = blitz(&pressed(keycode, 0));
        assert_eq!((event.key, event.code, event.text), (Key::Named(name), code, None), "{keycode}");
    }
    let up = blitz(&KeyEvent { pressed: KEY_UP, ..pressed(30, 0) });
    assert_eq!(up.state, KeyState::Released);
    assert!(blitz(&KeyEvent { pressed: KEY_REPEAT, ..pressed(30, 0) }).is_auto_repeating);
}

/// **The window's own keys**, on a press alone.
#[test]
fn the_windows_own_keys_are_taken_on_a_press() {
    for (keycode, modifiers, action) in [
        (105, MOD_ALT, Action::Back),
        (106, MOD_ALT, Action::Forward),
        (63, 0, Action::Reload),
        (19, MOD_CTRL, Action::Reload),
        (1, 0, Action::Stop),
        (38, MOD_CTRL, Action::Address),
        (17, MOD_CTRL, Action::Close),
    ] {
        assert_eq!(super::action(&pressed(keycode, modifiers)), Some(action), "{keycode}");
    }
    for (keycode, modifiers) in [(105, 0), (19, 0), (38, 0), (17, MOD_SHIFT)] {
        assert_eq!(super::action(&pressed(keycode, modifiers)), None, "{keycode}");
    }
    assert_eq!(super::action(&KeyEvent { pressed: KEY_UP, ..pressed(63, 0) }), None);
}

/// **A page key scrolls the page less a line, and never less than a line.**
#[test]
fn a_page_key_scrolls_the_page_less_a_line_and_never_less_than_one() {
    assert_eq!(scroll_step(&pressed(109, 0), 600), Some(560.0));
    assert_eq!(scroll_step(&pressed(104, 0), 600), Some(-560.0));
    assert_eq!(scroll_step(&pressed(57, 0), 600), Some(560.0));
    assert_eq!(scroll_step(&pressed(57, MOD_SHIFT), 600), Some(-560.0));
    assert_eq!(scroll_step(&pressed(109, 0), 30), Some(40.0), "a page shorter than a line");
    assert_eq!(scroll_step(&pressed(108, 0), 600), Some(40.0));
    assert_eq!(scroll_step(&pressed(102, 0), 600), Some(f64::MIN));
    assert_eq!(scroll_step(&pressed(30, 0), 600), None);
    assert_eq!(sideways_step(&pressed(106, 0)), Some(40.0));
}
