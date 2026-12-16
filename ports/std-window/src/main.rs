//! **A `std` program's window**: `libui` beside `std`, opened through the namespace `std` gives. It
//! says where its swatch, its button, its close button and its title bar are on the screen; a click
//! on the button turns the swatch green, a key blue, its title bar moves it, and the close button or
//! the desktop's request ends it. Each line follows the commit of the frame it describes;
//! `check-terminal` runs it from the shell and samples the swatch.

use std::process::ExitCode;

use libdraw::format::Rgb;
use libdraw::geom::{Rect, Size};
use libdraw::text::{Font, load_ui_font};
use libkern::handle::{RawHandle, Rights};
use libos::{Namespace, NsReadOnly, Ref};
use librsproto::surface::{KEY_DOWN, Role};
use libsurface::ipc::ChannelTransport;
use libsurface::{Session, WindowEvent};
use libui::element::{Element, Insets, column, fill, padding, sized};
use libui::layout::{layout, locate};
use libui::paint::FontMetrics;
use libui::widget::{TITLE_CLOSE_KEY, Theme, TitleButtons, WidgetState, button, title_bar, window_frame};
use libui::window::Child;

const SIZE: Size = Size::new(320, 200);
const GREY: Rgb = Rgb::new(0x80, 0x80, 0x80);
const GREEN: Rgb = Rgb::new(0x00, 0xA0, 0x00);
const BLUE: Rgb = Rgb::new(0x00, 0x00, 0xC0);
const TITLE_KEY: u64 = 1;
const SWATCH_KEY: u64 = 2;
const BUTTON_KEY: u64 = 3;

#[derive(Clone, PartialEq)]
enum Msg {
    Green,
    Close,
    Drag,
}

/// What the window shows.
struct View {
    swatch: Rgb,
    focused: bool,
}

impl View {
    fn element(&self, hovered: Option<u64>, theme: &Theme) -> Element<Msg> {
        let close = TitleButtons { close: Some(Msg::Close), ..TitleButtons::default() };
        let title = title_bar("std-window", None, self.focused, Msg::Drag, close, hovered, theme).key(TITLE_KEY);
        let content = column(vec![
            sized(Size::new(0, 96), fill(self.swatch)).key(SWATCH_KEY),
            padding(Insets::all(8), button("Turn green", Msg::Green, WidgetState::default(), theme)).key(BUTTON_KEY),
        ]);
        window_frame(title, content, self.focused, theme)
    }
}

fn main() -> ExitCode {
    let Some(raw) = std::os::nitrox::namespace::root() else {
        eprintln!("std-window: no namespace");
        return ExitCode::FAILURE;
    };
    // SAFETY: `std` holds the namespace's handle open for the program's life and never closes it;
    // this borrows it, and a `Ref` closes nothing.
    let root: Ref<'static, Namespace, NsReadOnly> = unsafe { Ref::from_raw(RawHandle(raw), Rights::LOOKUP) };
    match run(root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("std-window: {why}");
            ExitCode::FAILURE
        }
    }
}

fn run(root: Ref<'static, Namespace, NsReadOnly>) -> Result<(), &'static str> {
    let theme = Theme::light();
    let (font, _) = load_ui_font(root, &theme, b"std-window").map_err(|_| "no font")?;
    let transport = ChannelTransport::open(root).map_err(|_| "no compositor")?;
    let mut session = Session::new(Box::new(transport));
    let mut view = View { swatch: GREY, focused: false };
    let first = view.element(None, &theme);
    let mut top =
        Child::open_sized(&mut session, Role::Normal, (0, 0), SIZE, &first, &font, &theme, 2).ok_or("no window")?;
    let origin = session.window(top.id()).and_then(|w| w.configured()).ok_or("never configured")?;
    let targets = [("swatch", SWATCH_KEY), ("button", BUTTON_KEY), ("close", TITLE_CLOSE_KEY), ("title", TITLE_KEY)];
    for (what, key) in targets {
        let (x, y) = centre(&first, &font, &theme, key).ok_or("a target not laid out")?;
        println!("std-window: {what} at {},{}", origin.x + x, origin.y + y);
    }
    loop {
        let (_, event) = session.wait_event().map_err(|_| "the compositor went away")?;
        if let WindowEvent::Focus(f) = event {
            view.focused = f;
        }
        let said = match event {
            WindowEvent::Key(k) if k.pressed == KEY_DOWN => {
                view.swatch = BLUE;
                Some(format!("std-window: key {}", k.keycode))
            }
            _ => None,
        };
        let shown = view.element(top.hovered_key(), &theme);
        let mut clicked = false;
        let mut msgs = top.route(&shown, &font, &theme, &event);
        if let WindowEvent::CloseRequested = event {
            println!("std-window: asked to close");
            msgs.push(Msg::Close);
        }
        for msg in msgs {
            match msg {
                Msg::Green => {
                    view.swatch = GREEN;
                    clicked = true;
                }
                Msg::Close => {
                    println!("std-window: closed");
                    top.close(&mut session);
                    return Ok(());
                }
                Msg::Drag => {
                    if let Some(mut w) = session.window(top.id())
                        && w.start_move().is_err()
                    {
                        eprintln!("std-window: the compositor refused the move");
                    }
                }
            }
        }
        if !top.present(&mut session, &view.element(top.hovered_key(), &theme), &font, &theme) {
            return Err("a frame not drawn");
        }
        if clicked {
            println!("std-window: clicked");
        }
        if let Some(line) = said {
            println!("{line}");
        }
    }
}

/// The centre of the element keyed `key` in `content` laid out at the window's size, from the
/// window's origin.
fn centre(content: &Element<Msg>, font: &Font, theme: &Theme, key: u64) -> Option<(i32, i32)> {
    let l = layout(content, Rect::new(0, 0, SIZE.w, SIZE.h), &FontMetrics::new(font, theme.font_px));
    let r = locate(content, &l, key)?;
    Some((r.origin.x + r.size.w as i32 / 2, r.origin.y + r.size.h as i32 / 2))
}
