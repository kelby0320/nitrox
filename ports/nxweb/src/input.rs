//! Input into the page: the pointer, the wheel and the keys as Blitz takes them, and the page
//! scrolled by them or by the scrollbar.

use std::sync::Arc;

use libpage::blitz_dom::Point;
use libpage::blitz_traits::events::{
    BlitzPointerEvent, BlitzPointerId, BlitzWheelDelta, BlitzWheelEvent, BlitzWheelPhase, BlitzWheelSource,
    MouseEventButton, MouseEventButtons, PointerCoords, UiEvent, UiEventData,
};
use librsproto::surface::{
    KeyEvent, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT, POINTER_BUTTON, POINTER_ENTER, POINTER_LEAVE, POINTER_MOTION,
    POINTER_PRESSED, POINTER_WHEEL, PointerEvent,
};

use crate::browser::Browser;
use crate::keys;

/// How many of Blitz's lines a wheel's detent scrolls: Blitz counts a line 20 pixels.
const LINES_A_DETENT: f64 = 3.0;

impl Browser {
    /// A pointer event, window-local, into the page whose top left corner is at `origin`.
    pub fn pointer(&mut self, event: &PointerEvent, origin: (i32, i32)) {
        let (now, turn) = (self.now(), self.turn());
        let Some(shown) = self.shown.as_mut() else { return };
        let scroll = shown.doc.base().viewport_scroll();
        if let Some(data) = ui_pointer(event, origin, scroll) {
            shown.doc.handle_ui_event(UiEvent::new(data, now), turn);
        }
    }

    /// A key, the page holding the keyboard: Blitz's first, then a key that scrolls scrolls the
    /// page unless a text field in it holds the keyboard.
    pub fn key(&mut self, event: &KeyEvent) {
        let (now, turn) = (self.now(), self.turn());
        let height = self.size.1;
        let Some(shown) = self.shown.as_mut() else { return };
        let blitz = keys::blitz(event);
        let pressed = blitz.state.is_pressed();
        let data = if pressed { UiEventData::KeyDown(blitz) } else { UiEventData::KeyUp(blitz) };
        shown.doc.handle_ui_event(UiEvent::new(data, now), turn);
        let mut base = shown.doc.base_mut();
        let typing = base
            .get_focussed_node_id()
            .and_then(|id| base.get_node(id))
            .is_some_and(|node| node.element_data().is_some_and(|e| e.text_input_data().is_some()));
        if pressed && !typing {
            let down = keys::scroll_step(event, height).unwrap_or(0.0);
            let right = keys::sideways_step(event).unwrap_or(0.0);
            if down != 0.0 || right != 0.0 {
                base.scroll_viewport_by(-right, -down);
            }
        }
    }

    /// The clipboard's text, which Blitz asked for, into the text field holding the keyboard.
    pub fn paste(&mut self, text: String) {
        let (now, turn) = (self.now(), self.turn());
        if let Some(shown) = self.shown.as_mut() {
            shown.doc.handle_ui_event(UiEvent::new(UiEventData::Paste(text), now), turn);
        }
    }

    /// Scroll the page to `y` pixels down, as far as it goes.
    pub fn scroll_to(&mut self, y: f64) {
        if let Some(shown) = self.shown.as_mut() {
            let mut base = shown.doc.base_mut();
            let now = base.viewport_scroll().y;
            base.scroll_viewport_by(0.0, now - y);
        }
    }

    /// How far down the page is scrolled, how tall the page is, and how tall its document.
    pub fn scrolled(&self) -> (f64, f64, f64) {
        let page = f64::from(self.size.1);
        self.shown.as_ref().map_or((0.0, page, page), |s| {
            let base = s.doc.base();
            (base.viewport_scroll().y, page, libpage::extent(&base).1.max(page))
        })
    }
}

/// `event` as Blitz takes it, the page at `origin` scrolled by `scroll`: the pointer moved, a button
/// pressed or let go, the page left, or the wheel turned three lines a detent. `None` for an event
/// Blitz has no use for.
pub fn ui_pointer(event: &PointerEvent, origin: (i32, i32), scroll: Point<f64>) -> Option<UiEventData> {
    let (client_x, client_y) = ((event.x - origin.0) as f32, (event.y - origin.1) as f32);
    let coords = PointerCoords {
        page_x: client_x + scroll.x as f32,
        page_y: client_y + scroll.y as f32,
        screen_x: client_x,
        screen_y: client_y,
        client_x,
        client_y,
    };
    let mut mods = keyboard_types::Modifiers::empty();
    for (bit, modifier) in [
        (MOD_SHIFT, keyboard_types::Modifiers::SHIFT),
        (MOD_CTRL, keyboard_types::Modifiers::CONTROL),
        (MOD_ALT, keyboard_types::Modifiers::ALT),
        (MOD_META, keyboard_types::Modifiers::META),
    ] {
        if event.modifiers & bit != 0 {
            mods |= modifier;
        }
    }
    let buttons = MouseEventButtons::from_bits_truncate(event.buttons as u8);
    let button = match event.button {
        libkern::abi::BTN_RIGHT => MouseEventButton::Secondary,
        libkern::abi::BTN_MIDDLE => MouseEventButton::Auxiliary,
        _ => MouseEventButton::Main,
    };
    let pointer = BlitzPointerEvent {
        id: BlitzPointerId::MOUSE,
        is_primary: true,
        coords,
        button,
        buttons,
        mods,
        details: Default::default(),
        element: Default::default(),
        active_pointers: Arc::default(),
    };
    Some(match event.kind {
        POINTER_MOTION | POINTER_ENTER => UiEventData::PointerMove(pointer),
        POINTER_BUTTON if event.flags & POINTER_PRESSED != 0 => UiEventData::PointerDown(pointer),
        POINTER_BUTTON => UiEventData::PointerUp(pointer),
        POINTER_LEAVE => UiEventData::PointerLeave(pointer),
        POINTER_WHEEL => UiEventData::Wheel(BlitzWheelEvent {
            delta: BlitzWheelDelta::Lines(0.0, -f64::from(event.wheel) * LINES_A_DETENT),
            phase: BlitzWheelPhase::Moved,
            source: BlitzWheelSource::Wheel,
            coords,
            buttons,
            mods,
            element: Default::default(),
        }),
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
