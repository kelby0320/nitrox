//! The window on the compositor: its title bar, toolbar, page and scrollbar, and the loop that drives
//! the browser from what comes. It waits on two handles: the compositor's channel, and a channel of
//! its own the fetching threads and Blitz ring.

use std::path::Path;
use std::sync::Arc;

use libdraw::framebuffer::{Framebuffer, MemFramebuffer};
use libdraw::geom::{Rect, Size};
use libdraw::text::{Font, load_ui_font};
use libkern::handle::{RawHandle, Rights};
use libos::{Carried, Channel, Deadline, Handle, Namespace, NsReadOnly, Only, Ref, WaitSet};
use librsproto::clipboard::{CLIP_ANY_SERIAL, CLIP_KIND_TEXT, Clipboard, MAX_CLIP_BYTES};
use librsproto::surface::{
    KEY_DOWN, KeyEvent, MOD_CTRL, POINTER_BUTTON, POINTER_LEAVE, POINTER_PRESSED, PointerEvent, Role,
    WINDOW_STATE_MAXIMIZED, WINDOW_STATE_MINIMIZED, WINDOW_STATE_NORMAL,
};
use libsurface::ipc::ChannelTransport;
use libsurface::{Session, WindowEvent};
use libui::element::{Element, Insets, column, custom, padding, row, sized, with_spacing};
use libui::layout::{Layout, layout, locate};
use libui::paint::FontMetrics;
use libui::widget::{
    ScrollGrab, ScrollState, TITLE_BAR_H, TextFieldState, Theme, TitleButtons, WINDOW_FRAME_H, WINDOW_FRAME_W,
    WidgetState, button, scrollbar, text_field, title_bar, window_frame,
};
use libui::window::Child;

use crate::Args;
use crate::browser::Browser;
use crate::keys::{self, Action};
use crate::net::{Net, Ring};

const SIZE: Size = Size::new(1024, 640);
const BUFFERS: usize = 3;
const TOOLBAR_H: u32 = 36;
const BAR_W: u32 = 12;
const FONTS: &str = "/system/fonts";
const PAGE_KIND: u32 = 1;
const TITLE_KEY: u64 = 1;
const BACK_KEY: u64 = 2;
const FORWARD_KEY: u64 = 3;
const RELOAD_KEY: u64 = 4;
const ADDRESS_KEY: u64 = 5;
const PAGE_KEY: u64 = 6;
const BAR_KEY: u64 = 7;
const SCRIPTS_KEY: u64 = 8;

/// What the window's widgets send.
#[derive(Clone, PartialEq)]
enum Act {
    Back,
    Forward,
    Reload,
    Stop,
    Scripts,
    Address,
    Bar(PointerEvent),
    Drag,
    Minimise,
    Maximise,
    Close,
}

/// Which holds the keyboard: the address field, or the page.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    Address,
    Page,
}

/// The ring: an empty message on a channel of depth one, so a full one is a wake already waiting.
struct ChannelRing(Handle<Channel, Only>);

impl Ring for ChannelRing {
    fn ring(&self) {
        let _ = self.0.send(&libos::Msg::new(), &mut Carried::new());
    }
}

/// The window's own state, beside the browser's.
struct Chrome {
    theme: Theme,
    owner: Owner,
    field: TextFieldState,
    editing: bool,
    focused: bool,
    grab: ScrollGrab,
    maximised: bool,
    size: Size,
    page: Vec<u8>,
    in_page: bool,
    captured: bool,
    closed: bool,
    said: String,
}

/// The page's size in a window of `size`: what the frame, title bar, toolbar and scrollbar leave.
fn page_size(size: Size) -> (u32, u32) {
    let width = size.w.saturating_sub(WINDOW_FRAME_W + BAR_W).max(1);
    (width, size.h.saturating_sub(WINDOW_FRAME_H + TITLE_BAR_H + TOOLBAR_H).max(1))
}

impl Chrome {
    fn view(&self, browser: &Browser, hovered: Option<u64>) -> Element<Act> {
        let theme = &self.theme;
        let state = |key| WidgetState { hovered: hovered == Some(key), ..Default::default() };
        let buttons =
            TitleButtons { minimise: Some(Act::Minimise), maximise: Some(Act::Maximise), close: Some(Act::Close) };
        let title = title_bar(browser.title(), None, self.focused, Act::Drag, buttons, hovered, theme).key(TITLE_KEY);
        let (label, reload) = if browser.loading() { ("\u{2715}", Act::Stop) } else { ("\u{21bb}", Act::Reload) };
        let field = WidgetState { active: self.owner == Owner::Address && self.focused, ..Default::default() };
        let tools = with_spacing(
            row(vec![
                button("\u{2190}", Act::Back, state(BACK_KEY), theme).key(BACK_KEY),
                button("\u{2192}", Act::Forward, state(FORWARD_KEY), theme).key(FORWARD_KEY),
                button(label, reload, state(RELOAD_KEY), theme).key(RELOAD_KEY),
                text_field(&self.field, false, field, theme).on_press(Act::Address).key(ADDRESS_KEY).flex(1),
                // Held down while pages' scripts run.
                button("JS", Act::Scripts, WidgetState { pressed: browser.scripts(), ..state(SCRIPTS_KEY) }, theme)
                    .key(SCRIPTS_KEY),
            ]),
            6,
        );
        let toolbar = sized(Size::new(0, TOOLBAR_H), padding(Insets { top: 4, right: 6, bottom: 4, left: 6 }, tools));
        let (width, height) = page_size(self.size);
        let (offset, visible, total) = browser.scrolled();
        let bar = ScrollState { offset: offset as u32, visible: visible as u32, total: total as u32 };
        let body = row(vec![
            sized(Size::new(width, height), custom(PAGE_KIND, Size::new(width, height))).key(PAGE_KEY),
            scrollbar(bar, BAR_W, height, theme).on_pointer(Act::Bar).key(BAR_KEY),
        ]);
        window_frame(title, column(vec![toolbar, body]), self.focused, theme)
    }

    fn laid_out(&self, ui: &Element<Act>, font: &Font) -> Layout {
        layout(ui, Rect::new(0, 0, self.size.w, self.size.h), &FontMetrics::new(font, self.theme.font_px))
    }

    /// The page's pixels, RGBA, kept as the window's `XRGB8888`: its bytes B, G, R, X.
    fn take_page(&mut self, rgba: &[u8]) {
        self.page.clear();
        self.page.extend(rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 0xff]));
    }

    /// Act on `event`; `true` if the page may have changed.
    fn event(
        &mut self,
        session: &mut Session<Box<ChannelTransport>>,
        top: &mut Child,
        browser: &mut Browser,
        font: &Font,
        root: Root,
        event: WindowEvent,
    ) -> bool {
        let ui = self.view(browser, top.hovered_key());
        match event {
            WindowEvent::Configure { width, height, .. } => {
                if top.resize(Size::new(width, height)) == Some(true) {
                    self.size = Size::new(width, height);
                    browser.resize(page_size(self.size));
                }
                true
            }
            WindowEvent::Focus(focused) => {
                self.focused = focused;
                top.route(&ui, font, &self.theme, &event);
                false
            }
            WindowEvent::CloseRequested => {
                self.closed = true;
                false
            }
            WindowEvent::State(state) => {
                self.maximised = state == WINDOW_STATE_MAXIMIZED;
                false
            }
            WindowEvent::InputLost => {
                (self.grab, self.captured) = (ScrollGrab::new(), false);
                false
            }
            WindowEvent::Key(key) => self.key(browser, root, &key),
            WindowEvent::Pointer(pointer) => {
                let acts = top.route(&ui, font, &self.theme, &WindowEvent::Pointer(pointer));
                let mut changed = false;
                for act in acts {
                    changed |= self.act(session, top, browser, act);
                }
                changed | self.pointer(browser, &ui, font, &pointer)
            }
            _ => false,
        }
    }

    fn act(
        &mut self,
        session: &mut Session<Box<ChannelTransport>>,
        top: &Child,
        browser: &mut Browser,
        act: Act,
    ) -> bool {
        match act {
            Act::Back => browser.back(),
            Act::Forward => browser.forward(),
            Act::Reload => browser.reload(),
            Act::Scripts => browser.switch_scripts(),
            Act::Stop => browser.stop(),
            Act::Address => {
                if self.owner != Owner::Address {
                    self.field = TextFieldState::with_text(browser.url());
                }
                self.owner = Owner::Address;
                self.editing = true;
                return false;
            }
            Act::Bar(pointer) => {
                let (offset, visible, total) = browser.scrolled();
                let state = ScrollState { offset: offset as u32, visible: visible as u32, total: total as u32 };
                if let Some(to) = self.grab.apply(state, page_size(self.size).1, pointer) {
                    browser.scroll_to(f64::from(to));
                }
            }
            Act::Drag => {
                if let Some(mut w) = session.window(top.id()) {
                    let _ = w.start_move();
                }
                return false;
            }
            Act::Minimise | Act::Maximise => {
                let state = match act {
                    Act::Minimise => WINDOW_STATE_MINIMIZED,
                    _ if self.maximised => WINDOW_STATE_NORMAL,
                    _ => WINDOW_STATE_MAXIMIZED,
                };
                if let Some(mut w) = session.window(top.id()) {
                    let _ = w.request_state(state);
                }
                return false;
            }
            Act::Close => self.closed = true,
        }
        true
    }

    /// A pointer event over the page, or one the page has captured by a press in it, into Blitz;
    /// leaving it is said to Blitz too.
    fn pointer(&mut self, browser: &mut Browser, ui: &Element<Act>, font: &Font, pointer: &PointerEvent) -> bool {
        let Some(page) = locate(ui, &self.laid_out(ui, font), PAGE_KEY) else { return false };
        let inside = page.contains(pointer.x, pointer.y) && pointer.kind != POINTER_LEAVE;
        let pressed = pointer.kind == POINTER_BUTTON && pointer.flags & POINTER_PRESSED != 0;
        if inside && pressed {
            self.owner = Owner::Page;
            self.editing = false;
        }
        let origin = (page.origin.x, page.origin.y);
        if inside || self.captured {
            self.captured = pointer.buttons != 0 && (self.captured || pressed);
            self.in_page = inside;
            browser.pointer(pointer, origin);
            return true;
        }
        if self.in_page {
            self.in_page = false;
            browser.pointer(&PointerEvent { kind: POINTER_LEAVE, ..*pointer }, origin);
            return true;
        }
        false
    }

    /// A key: the window's own first, then the address field's or the page's.
    fn key(&mut self, browser: &mut Browser, root: Root, key: &KeyEvent) -> bool {
        if let Some(action) = keys::action(key) {
            match action {
                Action::Back => browser.back(),
                Action::Forward => browser.forward(),
                Action::Reload => browser.reload(),
                Action::Stop if self.owner == Owner::Address && self.editing => {
                    self.editing = false;
                    return false;
                }
                Action::Stop => browser.stop(),
                Action::Address => {
                    self.field = TextFieldState::with_text(browser.url());
                    (self.owner, self.editing) = (Owner::Address, true);
                    return false;
                }
                Action::Close => self.closed = true,
            }
            return true;
        }
        if self.owner == Owner::Page {
            browser.key(key);
            return true;
        }
        if key.pressed != KEY_DOWN && key.pressed != librsproto::surface::KEY_REPEAT {
            return false;
        }
        match key.keycode {
            28 | 96 => {
                let typed = self.field.text().to_string();
                (self.owner, self.editing) = (Owner::Page, false);
                browser.open(&typed);
                true
            }
            47 if key.modifiers & MOD_CTRL != 0 => {
                for c in paste(root).unwrap_or_default().chars().filter(|c| !c.is_control()) {
                    self.field.insert(c);
                }
                false
            }
            _ => {
                self.field.apply(key.keycode, key.modifiers, key.locks);
                false
            }
        }
    }
}

type Root = Ref<'static, Namespace, NsReadOnly>;

/// Open the window and drive the browser until it is closed.
pub fn run(asked: Args) -> Result<(), String> {
    let raw = std::os::nitrox::namespace::root().ok_or("no namespace")?;
    // SAFETY: `std` holds the namespace's handle open for the program's life and never closes it;
    // this borrows it, and a `Ref` closes nothing.
    let root: Root = unsafe { Ref::from_raw(RawHandle(raw), Rights::LOOKUP) };
    let theme = Theme::light();
    let (font, _) = load_ui_font(root, &theme, b"nxweb").map_err(|_| "no font for the window")?;
    let level = libpage::level(asked.simd.as_deref())?;
    let fonts = libpage::fonts(FONTS)?;
    let trust = libhttps::trust::read(Path::new(libhttps::AUTHORITIES));
    for refused in &trust.refused {
        eprintln!("nxweb: {refused}");
    }
    let missing = libhttps::cpu::missing(libhttps::cpu::detected);
    let (ring_end, rung) = Handle::<Channel, Only>::pair(1).map_err(|_| "no channel to ring the window on")?;
    let ring: Arc<dyn Ring> = Arc::new(ChannelRing(ring_end));
    let net = Net::start(trust, missing, ring.clone());
    let transport = ChannelTransport::open(root).map_err(|_| "no compositor")?;
    let mut session = Session::new(Box::new(transport));
    let owner = if asked.url.is_some() { Owner::Page } else { Owner::Address };
    let mut chrome = Chrome {
        theme,
        owner,
        field: TextFieldState::new(),
        editing: owner == Owner::Address,
        focused: false,
        grab: ScrollGrab::new(),
        maximised: false,
        size: SIZE,
        page: Vec::new(),
        in_page: false,
        captured: false,
        closed: false,
        said: String::new(),
    };
    let mut browser = Browser::new(net, fonts, level, page_size(SIZE), ring, asked.report);
    browser.set_scripts(!asked.no_scripts);
    browser.open(asked.url.as_deref().unwrap_or("about:blank"));
    let first = chrome.view(&browser, None);
    let mut top = Child::open_sized(&mut session, Role::Normal, (0, 0), SIZE, &first, &font, &chrome.theme, BUFFERS)
        .ok_or("no window")?;
    let (mut title, mut ipc) = (String::new(), libos::Msg::new());
    loop {
        let mut page_changed = false;
        while rung.recv(&mut ipc).is_ok() {
            page_changed = true;
        }
        page_changed |= browser.take();
        loop {
            match session.poll_event() {
                Ok(Some((_, event))) => {
                    page_changed |= chrome.event(&mut session, &mut top, &mut browser, &font, root, event)
                }
                Ok(None) => break,
                Err(_) => return Err(String::from("the compositor went away")),
            }
        }
        if chrome.closed {
            top.close(&mut session);
            return Ok(());
        }
        if let Some(text) = browser.copied() {
            copy(root, &text);
        }
        if browser.wants_paste()
            && let Some(text) = paste(root)
        {
            browser.paste(text);
        }
        let mut damage = None;
        if browser.needs_frame(page_changed)
            && let Some(rgba) = browser.frame()
        {
            chrome.take_page(rgba);
            damage = Some(());
        }
        let now = browser.title();
        if now != title {
            if let Some(mut w) = session.window(top.id()) {
                let _ = w.set_title(&now);
            }
            title = now;
        }
        if !chrome.editing {
            chrome.field = TextFieldState::with_text(browser.url());
        }
        let ui = chrome.view(&browser, top.hovered_key());
        let l = chrome.laid_out(&ui, &font);
        let page = locate(&ui, &l, PAGE_KEY);
        let extra = damage.and(page);
        let (pixels, (width, _)) = (&chrome.page, page_size(chrome.size));
        let drawn =
            top.present_custom(&mut session, &ui, &l, &font, &chrome.theme, extra, &mut |kind, rect, clip, fb| {
                if kind == PAGE_KIND {
                    blit(fb, pixels, width, rect, clip);
                }
            });
        if !drawn {
            return Err(String::from("a frame not drawn"));
        }
        if asked.report {
            say_where(&mut chrome, &mut session, &top, &ui, &l);
        }
        // The window's place is said before any page's line, as a reader takes them in order: a
        // page can settle before the compositor has configured the window.
        if !asked.report || !chrome.said.is_empty() {
            for line in browser.said.drain(..) {
                println!("{line}");
            }
        }
        let deadline = browser
            .wake_at()
            .map(|at| at.saturating_duration_since(browser.now()).as_nanos() as u64)
            .and_then(|ns| Deadline::after(ns.max(1)).ok())
            .unwrap_or(Deadline::NEVER);
        let mut set = WaitSet::<2>::new();
        set.add(session.waitable()).map_err(|_| "no wait on the compositor")?;
        set.add(&rung).map_err(|_| "no wait on the ring")?;
        let _ = set.wait(deadline);
    }
}

/// The page's rows that `clip` holds, from `pixels` `width` wide, into `fb` at `rect`.
fn blit(fb: &mut MemFramebuffer, pixels: &[u8], width: u32, rect: Rect, clip: Rect) {
    let pitch = fb.geometry().pitch;
    let bytes = fb.bytes_mut();
    let (x0, x1) =
        (clip.origin.x.max(rect.origin.x), (clip.origin.x + clip.size.w as i32).min(rect.origin.x + width as i32));
    let y1 = (clip.origin.y + clip.size.h as i32).min(rect.origin.y + rect.size.h as i32);
    for y in clip.origin.y.max(rect.origin.y)..y1 {
        let (from, to) = ((y - rect.origin.y) as usize * width as usize, y as usize * pitch);
        let (sx, ex) = ((x0 - rect.origin.x) as usize, (x1 - rect.origin.x) as usize);
        let (Some(src), Some(dst)) =
            (pixels.get((from + sx) * 4..(from + ex) * 4), bytes.get_mut(to + x0 as usize * 4..to + x1 as usize * 4))
        else {
            continue;
        };
        dst.copy_from_slice(src);
    }
}

/// Where the page and the toolbar's buttons are on the screen, said when it changes.
fn say_where(
    chrome: &mut Chrome,
    session: &mut Session<Box<ChannelTransport>>,
    top: &Child,
    ui: &Element<Act>,
    l: &Layout,
) {
    let Some(at) = session.window(top.id()).and_then(|w| w.configured()) else { return };
    let centre = |key| {
        locate(ui, l, key).map(|r| (at.x + r.origin.x + r.size.w as i32 / 2, at.y + r.origin.y + r.size.h as i32 / 2))
    };
    let (Some(page), Some(back), Some(forward), Some(reload), Some(address), Some(scripts)) = (
        locate(ui, l, PAGE_KEY),
        centre(BACK_KEY),
        centre(FORWARD_KEY),
        centre(RELOAD_KEY),
        centre(ADDRESS_KEY),
        centre(SCRIPTS_KEY),
    ) else {
        return;
    };
    let line = format!(
        "nxweb: page at {},{} {}x{}; back at {},{}; forward at {},{}; reload at {},{}; address at {},{}; \
         scripts at {},{}",
        at.x + page.origin.x,
        at.y + page.origin.y,
        page.size.w,
        page.size.h,
        back.0,
        back.1,
        forward.0,
        forward.1,
        reload.0,
        reload.1,
        address.0,
        address.1,
        scripts.0,
        scripts.1
    );
    if line != chrome.said {
        println!("{line}");
        chrome.said = line;
    }
}

/// Put `text` on the clipboard, connecting for it: a session kept would cost the server a slot.
fn copy(root: Root, text: &str) {
    let mut ipc = libos::Msg::new();
    if let Ok(mut clip) = Clipboard::resolve(root, &mut ipc) {
        let _ = clip.copy(CLIP_KIND_TEXT, &text.as_bytes()[..text.len().min(MAX_CLIP_BYTES)]);
        clip.close();
    }
}

/// The clipboard's newest text, if it holds any.
fn paste(root: Root) -> Option<String> {
    let mut ipc = libos::Msg::new();
    let mut clip = Clipboard::resolve(root, &mut ipc).ok()?;
    let mut out = vec![0u8; MAX_CLIP_BYTES];
    let pasted = clip.paste(0, CLIP_ANY_SERIAL, &mut out);
    clip.close();
    let (_, _, len) = pasted.ok()?;
    Some(String::from_utf8_lossy(&out[..len.min(out.len())]).into_owned())
}
