//! **A page whose scripts run**: Blitz's script layer's document, configured as `nxweb` runs it
//! and as the host's render of a scripted page does, with input given as `nxweb` gives it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use blitz_dom::{Document, DocumentConfig, UserAgentStylesheet};
use blitz_html::{HtmlDocument, HtmlProvider};
use blitz_traits::events::{
    BlitzKeyEvent, BlitzPointerEvent, BlitzPointerId, KeyState, MouseEventButton, MouseEventButtons, PointerCoords,
    UiEvent, UiEventData,
};
use blitz_traits::net::Url;
use blitz_traits::time::Timestamp;
use blitz_vibey_script::{FetchError, ScriptDocument, ScriptFetcher};
use keyboard_types::{Code, Key, Location, Modifiers, NamedKey};

use crate::local;

/// How long a page's scripts run in one turn of a loop: past it the script running is stopped,
/// and no more starts until the next turn.
// TODO(builtin-time-limit): read at calls, loop turns and backtracks; a built-in that runs long
// without calling back is not stopped.
pub const LIMIT: Duration = Duration::from_secs(2);

/// The user-agent rule hiding `<noscript>` while scripts run. Blitz hides it under
/// `@media (scripting)`, which Stylo's Servo build does not evaluate, so it was laid out beside
/// what the scripts built.
const NOSCRIPT_HIDDEN: &str = "noscript { display: none !important; }";

/// `html`'s document under `config`, its scripts to run: `<noscript>` hidden, Blitz's HTML parser
/// for `innerHTML` unless `config` names one, and Blitz's timer thread left off, a loop driving its
/// timers. Its scripts run at its first poll.
pub fn scripted(html: &str, mut config: DocumentConfig) -> ScriptDocument {
    config.ua_stylesheets.push(UserAgentStylesheet::parse(NOSCRIPT_HIDDEN));
    config.html_parser_provider.get_or_insert_with(|| Arc::new(HtmlProvider));
    ScriptDocument::from_base_document(HtmlDocument::from_html(html, config).into_inner()).without_timer_thread()
}

/// Run `turn` on `doc` within one turn's [`LIMIT`].
pub fn in_turn<T>(doc: &mut ScriptDocument, turn: impl FnOnce(&mut ScriptDocument) -> T) -> T {
    doc.set_deadline(Some(Instant::now() + LIMIT));
    let done = turn(doc);
    doc.set_deadline(None);
    done
}

/// Scripts and `fetch()`es read through `file:` and `data:`, as a page's other resources are:
/// for the host's render of a page beside its files.
pub struct FilesFetcher;

impl ScriptFetcher for FilesFetcher {
    fn fetch(&self, url: &Url) -> Result<String, FetchError> {
        match local(url) {
            Some(Ok(bytes)) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            Some(Err(why)) => Err(FetchError::InvalidData(why)),
            None => Err(FetchError::UnsupportedScheme(url.scheme().to_string())),
        }
    }
}

/// A press and its release at `at`, in the page's pixels, the pointer moved there first, as
/// `nxweb` gives a click.
pub fn click(doc: &mut ScriptDocument, at: (f32, f32), now: Timestamp) {
    let scroll = doc.inner().viewport_scroll();
    let pointer = |buttons| BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords: PointerCoords {
            page_x: at.0 + scroll.x as f32,
            page_y: at.1 + scroll.y as f32,
            screen_x: at.0,
            screen_y: at.1,
            client_x: at.0,
            client_y: at.1,
        },
        button: MouseEventButton::Main,
        buttons,
        mods: Modifiers::empty(),
        details: Default::default(),
        element: Default::default(),
        active_pointers: Arc::default(),
    };
    let none = MouseEventButtons::empty();
    for data in [
        UiEventData::PointerMove(pointer(none)),
        UiEventData::PointerDown(pointer(MouseEventButtons::Primary)),
        UiEventData::PointerUp(pointer(none)),
    ] {
        in_turn(doc, |doc| doc.handle_ui_event(UiEvent::new(data, now)));
    }
}

/// `text` typed, a key pressed and let go for each character, `\n` as Enter, as `nxweb` gives
/// typed keys.
pub fn typed(doc: &mut ScriptDocument, text: &str, now: Timestamp) {
    for c in text.chars() {
        let (key, code, text) = match c {
            '\n' => (Key::Named(NamedKey::Enter), Code::Enter, None),
            c => (Key::Character(c.to_string()), Code::Unidentified, Some(c.to_string())),
        };
        for state in [KeyState::Pressed, KeyState::Released] {
            let event = BlitzKeyEvent {
                key: key.clone(),
                code,
                modifiers: Modifiers::empty(),
                location: Location::Standard,
                is_auto_repeating: false,
                is_composing: false,
                state,
                text: text.clone().map(Into::into),
            };
            let data = match state {
                KeyState::Pressed => UiEventData::KeyDown(event),
                KeyState::Released => UiEventData::KeyUp(event),
            };
            in_turn(doc, |doc| doc.handle_ui_event(UiEvent::new(data, now)));
        }
    }
}
