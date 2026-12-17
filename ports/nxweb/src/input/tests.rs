use libkern::abi::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};

use super::*;

fn at(kind: u16, x: i32, y: i32) -> PointerEvent {
    PointerEvent { kind, x, y, ..Default::default() }
}

/// **A pointer is the page's less its origin, the scroll added for the page's coordinates.**
#[test]
fn a_pointer_is_the_pages_less_its_origin_with_the_scroll_added() {
    let Some(UiEventData::PointerMove(moved)) =
        ui_pointer(&at(POINTER_MOTION, 110, 230), (10, 30), Point { x: 4.0, y: 500.0 })
    else {
        panic!("not a move");
    };
    let c = moved.coords;
    assert_eq!((c.client_x, c.client_y, c.page_x, c.page_y), (100.0, 200.0, 104.0, 700.0));
}

/// **Each button is Blitz's, pressed or let go; the page left; the wheel three lines a detent.**
#[test]
fn buttons_leaving_and_the_wheel_are_blitzs() {
    let press = |button, buttons| PointerEvent { button, buttons, flags: POINTER_PRESSED, ..at(POINTER_BUTTON, 0, 0) };
    for (button, held, blitz) in [
        (BTN_LEFT, 1, MouseEventButton::Main),
        (BTN_RIGHT, 2, MouseEventButton::Secondary),
        (BTN_MIDDLE, 4, MouseEventButton::Auxiliary),
    ] {
        let Some(UiEventData::PointerDown(down)) = ui_pointer(&press(button, held), (0, 0), Point::ZERO) else {
            panic!("not a press");
        };
        assert_eq!((down.button, down.buttons.bits()), (blitz, held as u8));
    }
    let released = PointerEvent { flags: 0, ..press(BTN_LEFT, 0) };
    assert!(matches!(ui_pointer(&released, (0, 0), Point::ZERO), Some(UiEventData::PointerUp(_))));
    assert!(matches!(ui_pointer(&at(POINTER_LEAVE, 0, 0), (0, 0), Point::ZERO), Some(UiEventData::PointerLeave(_))));
    let wheel = PointerEvent { wheel: 2, modifiers: MOD_SHIFT, ..at(POINTER_WHEEL, 0, 0) };
    let Some(UiEventData::Wheel(turned)) = ui_pointer(&wheel, (0, 0), Point::ZERO) else { panic!("not the wheel") };
    assert!(matches!(turned.delta, BlitzWheelDelta::Lines(x, y) if x == 0.0 && y == -6.0), "{:?}", turned.delta);
    assert_eq!(turned.mods, keyboard_types::Modifiers::SHIFT);
}
