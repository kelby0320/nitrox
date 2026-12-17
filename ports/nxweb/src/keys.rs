//! Keys as Blitz takes them, and the window's own.

use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};
use libpage::blitz_traits::events::{BlitzKeyEvent, KeyState};
use librsproto::surface::{KEY_DOWN, KEY_REPEAT, KeyEvent, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT};

/// What the window does with a key before the page or the address field sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Alt+Left.
    Back,
    /// Alt+Right.
    Forward,
    /// F5 or Ctrl+R.
    Reload,
    /// Escape: a load stopped, or the address put back.
    Stop,
    /// Ctrl+L: the keyboard to the address field.
    Address,
    /// Ctrl+W.
    Close,
}

/// How far a key scrolls the page down, in pixels: negative is up; `None` for a key that does not
/// scroll. `page` is the page's height; Home and End go further than any page is long.
pub fn scroll_step(key: &KeyEvent, page: u32) -> Option<f64> {
    const LINE: f64 = 40.0;
    let screen = (f64::from(page) - LINE).max(LINE);
    let shift = key.modifiers & MOD_SHIFT != 0;
    match key.keycode {
        KEY_UP_ARROW => Some(-LINE),
        KEY_DOWN_ARROW => Some(LINE),
        KEY_PAGEUP => Some(-screen),
        KEY_PAGEDOWN => Some(screen),
        KEY_SPACE if shift => Some(-screen),
        KEY_SPACE => Some(screen),
        KEY_HOME => Some(f64::MIN),
        KEY_END => Some(f64::MAX),
        _ => None,
    }
}

/// How far a key scrolls the page right: negative is left.
pub fn sideways_step(key: &KeyEvent) -> Option<f64> {
    match key.keycode {
        KEY_LEFT_ARROW => Some(-40.0),
        KEY_RIGHT_ARROW => Some(40.0),
        _ => None,
    }
}

/// The window's own use of a key pressed, if it has one.
pub fn action(key: &KeyEvent) -> Option<Action> {
    if key.pressed != KEY_DOWN {
        return None;
    }
    let (ctrl, alt) = (key.modifiers & MOD_CTRL != 0, key.modifiers & MOD_ALT != 0);
    match key.keycode {
        KEY_LEFT_ARROW if alt => Some(Action::Back),
        KEY_RIGHT_ARROW if alt => Some(Action::Forward),
        KEY_F5 => Some(Action::Reload),
        KEY_R if ctrl => Some(Action::Reload),
        KEY_ESCAPE => Some(Action::Stop),
        KEY_L if ctrl => Some(Action::Address),
        KEY_W if ctrl => Some(Action::Close),
        _ => None,
    }
}

/// `key` as Blitz takes it: its code, its key, either named or the character it types with Shift
/// and the locks alone, so Ctrl+C is `c` to the page, and its modifiers.
pub fn blitz(key: &KeyEvent) -> BlitzKeyEvent {
    let mut modifiers = Modifiers::empty();
    for (bit, modifier) in [
        (MOD_SHIFT, Modifiers::SHIFT),
        (MOD_CTRL, Modifiers::CONTROL),
        (MOD_ALT, Modifiers::ALT),
        (MOD_META, Modifiers::META),
    ] {
        if key.modifiers & bit != 0 {
            modifiers |= modifier;
        }
    }
    let (code, named) = code(key.keycode);
    let typed = libinput::keymap::text(key.keycode, key.modifiers & MOD_SHIFT, key.locks)
        .filter(|b| (0x20..0x7f).contains(b))
        .map(|b| (b as char).to_string());
    let key_value = match (named, &typed) {
        (Some(named), _) => Key::Named(named),
        (None, Some(text)) => Key::Character(text.clone()),
        (None, None) => Key::Named(NamedKey::Unidentified),
    };
    let text =
        typed.filter(|_| modifiers.intersection(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META).is_empty());
    BlitzKeyEvent {
        key: key_value,
        code,
        modifiers,
        location: Location::Standard,
        is_auto_repeating: key.pressed == KEY_REPEAT,
        is_composing: false,
        state: if key.pressed == librsproto::surface::KEY_UP { KeyState::Released } else { KeyState::Pressed },
        text: text.map(Into::into),
    }
}

/// The evdev codes of the keys named here: the US layout's.
const KEY_ESCAPE: u16 = 1;
const KEY_W: u16 = 17;
const KEY_R: u16 = 19;
const KEY_L: u16 = 38;
const KEY_SPACE: u16 = 57;
const KEY_F5: u16 = 63;
const KEY_HOME: u16 = 102;
const KEY_UP_ARROW: u16 = 103;
const KEY_PAGEUP: u16 = 104;
const KEY_LEFT_ARROW: u16 = 105;
const KEY_RIGHT_ARROW: u16 = 106;
const KEY_END: u16 = 107;
const KEY_DOWN_ARROW: u16 = 108;
const KEY_PAGEDOWN: u16 = 109;

/// The physical key an evdev code names, and its name where it types no character.
fn code(keycode: u16) -> (Code, Option<NamedKey>) {
    use Code::*;
    const ROW: [Code; 10] = [Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0];
    const QWERTY: [Code; 10] = [KeyQ, KeyW, KeyE, KeyR, KeyT, KeyY, KeyU, KeyI, KeyO, KeyP];
    const HOME: [Code; 9] = [KeyA, KeyS, KeyD, KeyF, KeyG, KeyH, KeyJ, KeyK, KeyL];
    const BOTTOM: [Code; 7] = [KeyZ, KeyX, KeyC, KeyV, KeyB, KeyN, KeyM];
    const F: [Code; 10] = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10];
    let named = |code: Code, name: NamedKey| (code, Some(name));
    match keycode {
        1 => named(Escape, NamedKey::Escape),
        2..=11 => (ROW[keycode as usize - 2], None),
        12 => (Minus, None),
        13 => (Equal, None),
        14 => named(Backspace, NamedKey::Backspace),
        15 => named(Tab, NamedKey::Tab),
        16..=25 => (QWERTY[keycode as usize - 16], None),
        26 => (BracketLeft, None),
        27 => (BracketRight, None),
        28 | 96 => named(Enter, NamedKey::Enter),
        29 => named(ControlLeft, NamedKey::Control),
        30..=38 => (HOME[keycode as usize - 30], None),
        39 => (Semicolon, None),
        40 => (Quote, None),
        41 => (Backquote, None),
        42 => named(ShiftLeft, NamedKey::Shift),
        43 => (Backslash, None),
        44..=50 => (BOTTOM[keycode as usize - 44], None),
        51 => (Comma, None),
        52 => (Period, None),
        53 => (Slash, None),
        54 => named(ShiftRight, NamedKey::Shift),
        56 => named(AltLeft, NamedKey::Alt),
        57 => (Space, None),
        58 => named(CapsLock, NamedKey::CapsLock),
        59..=68 => named(F[keycode as usize - 59], F_NAMES[keycode as usize - 59]),
        97 => named(ControlRight, NamedKey::Control),
        100 => named(AltRight, NamedKey::Alt),
        KEY_HOME => named(Home, NamedKey::Home),
        KEY_UP_ARROW => named(ArrowUp, NamedKey::ArrowUp),
        KEY_PAGEUP => named(PageUp, NamedKey::PageUp),
        KEY_LEFT_ARROW => named(ArrowLeft, NamedKey::ArrowLeft),
        KEY_RIGHT_ARROW => named(ArrowRight, NamedKey::ArrowRight),
        KEY_END => named(End, NamedKey::End),
        KEY_DOWN_ARROW => named(ArrowDown, NamedKey::ArrowDown),
        KEY_PAGEDOWN => named(PageDown, NamedKey::PageDown),
        110 => named(Insert, NamedKey::Insert),
        111 => named(Delete, NamedKey::Delete),
        125 => named(MetaLeft, NamedKey::Meta),
        126 => named(MetaRight, NamedKey::Meta),
        _ => (Unidentified, None),
    }
}

const F_NAMES: [NamedKey; 10] = [
    NamedKey::F1,
    NamedKey::F2,
    NamedKey::F3,
    NamedKey::F4,
    NamedKey::F5,
    NamedKey::F6,
    NamedKey::F7,
    NamedKey::F8,
    NamedKey::F9,
    NamedKey::F10,
];

#[cfg(test)]
mod tests;
