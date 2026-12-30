//! The title bar, drawn by the program in the window itself: the page below it is somebody else's website, so nothing of
//! ours goes into that, and a crash of the browser leaves the bar as it is. Windows is told what each part of it is, so
//! moving, snapping and double-clicking work as everywhere.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;

use tao::dpi::{PhysicalPosition, PhysicalSize};
use tao::event::WindowEvent;
use tao::platform::windows::WindowExtWindows;
use tao::window::Window;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontIndirectW,
    CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FillRect, GetDC, GetTextFaceW,
    HDC, LOGFONTW, ReleaseDC, SRCCOPY, ScreenToClient, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    DI_NORMAL, DestroyIcon, DrawIconEx, GetClientRect, HICON, HTCAPTION, HTCLIENT, HTCLOSE, HTHELP,
    HTMAXBUTTON, HTMINBUTTON, HTNOWHERE, IMAGE_ICON, IsZoomed, LR_DEFAULTCOLOR, LoadImageW,
    PostMessageW, SC_CLOSE, SC_CONTEXTHELP, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, WM_NCACTIVATE,
    WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
    WM_NCMOUSEMOVE, WM_PAINT, WM_SIZE, WM_SYSCOMMAND,
};
use windows::core::{HSTRING, PCWSTR, w};
use wry::{Rect, WebView, WebViewExtWindows};

use crate::system::{self, color};

/// In the units of a screen at 100 %.
pub const HEIGHT: i32 = 40;
const BUTTON: i32 = 46;
const WM_NCMOUSELEAVE: u32 = 0x02A2;

/// From the right edge. The last one is About: to Windows the button of a title bar that tells about the window.
const ALL: &[u32] = &[HTCLOSE, HTMAXBUTTON, HTMINBUTTON, HTHELP];
const ONLY_CLOSE: &[u32] = &[HTCLOSE];

struct State {
    title: HSTRING,
    buttons: &'static [u32],
    shown: Cell<bool>,
    active: Cell<bool>,
    /// The button under the mouse, and the one pressed. 0: none.
    over: Cell<u32>,
    down: Cell<u32>,
}

pub struct Bar(Rc<State>);

impl Bar {
    /// For a window without decorations of its own. `all`: with minimize, maximize and About.
    pub fn new(window: &Window, title: &str, all: bool) -> Self {
        let state = Rc::new(State {
            title: title.into(),
            buttons: if all { ALL } else { ONLY_CLOSE },
            shown: Cell::new(true),
            active: Cell::new(true),
            over: Cell::new(0),
            down: Cell::new(0),
        });
        system::border(window.hwnd());
        unsafe {
            let its = Rc::into_raw(Rc::clone(&state));
            let window = HWND(window.hwnd() as *mut _);
            if !SetWindowSubclass(window, Some(messages), 4, its as usize).as_bool() {
                drop(Rc::from_raw(its));
            }
        }
        Self(state)
    }

    /// Not in fullscreen.
    pub fn set_shown(&self, shown: bool) {
        self.0.shown.set(shown);
    }

    /// The place for the page.
    pub fn below(&self, window: &Window) -> Rect {
        let size = window.inner_size();
        let bar = if self.0.shown.get() {
            scaled(HEIGHT, HWND(window.hwnd() as *mut _))
        } else {
            0
        };
        Rect {
            position: PhysicalPosition::new(0, bar).into(),
            size: PhysicalSize::new(size.width, size.height.saturating_sub(bar as u32)).into(),
        }
    }

    pub fn fit(&self, window: &Window, view: &WebView) {
        // Minimized it has no size.
        if window.inner_size().width > 0 {
            let _ = view.set_bounds(self.below(window));
        }
    }

    /// What a page that fills its window gets by itself: its size, the keyboard, and where its lists open.
    pub fn hear(&self, event: &WindowEvent<'_>, window: &Window, view: &WebView) {
        match event {
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.fit(window, view);
            }
            WindowEvent::Moved(_) => {
                let _ = unsafe { view.controller().NotifyParentWindowPositionChanged() };
            }
            WindowEvent::Focused(true) => {
                let _ = view.focus();
            }
            _ => {}
        }
    }
}

fn scaled(length: i32, window: HWND) -> i32 {
    length * unsafe { GetDpiForWindow(window) }.max(96) as i32 / 96
}

/// What is at this place of a bar that wide.
fn part(buttons: &[u32], (x, y): (i32, i32), width: i32, (button, height): (i32, i32)) -> u32 {
    if !(0..height).contains(&y) || !(0..width).contains(&x) {
        return HTNOWHERE;
    }
    let from_right = ((width - 1 - x) / button) as usize;
    buttons.get(from_right).copied().unwrap_or(HTCAPTION)
}

/// What pressing it asks of the window: the same as the buttons of Windows, so the tray and the lock hear it too.
fn command(button: u32, maximized: bool) -> Option<u32> {
    match button {
        HTCLOSE => Some(SC_CLOSE),
        // The tray hears it and opens About (`tray.rs`).
        HTHELP => Some(SC_CONTEXTHELP),
        HTMINBUTTON => Some(SC_MINIMIZE),
        HTMAXBUTTON if maximized => Some(SC_RESTORE),
        HTMAXBUTTON => Some(SC_MAXIMIZE),
        _ => None,
    }
}

unsafe extern "system" fn messages(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    state: usize,
) -> LRESULT {
    let its = state as *const State;
    if message == WM_NCDESTROY {
        // SAFETY: the count taken in `Bar::new`; no message comes after this one.
        drop(unsafe { Rc::from_raw(its) });
        return unsafe { DefSubclassProc(window, message, wparam, lparam) };
    }
    // SAFETY: there until the message above.
    let state = unsafe { &*its };
    let next = || unsafe { DefSubclassProc(window, message, wparam, lparam) };
    if !state.shown.get() {
        return next();
    }
    let hit = wparam.0 as u32;
    let on_button = state.buttons.contains(&hit);
    match message {
        WM_NCHITTEST => {
            let answer = next();
            // The edges stay for sizing.
            if ![HTCLIENT as isize, HTCAPTION as isize, HTNOWHERE as isize].contains(&answer.0) {
                return answer;
            }
            let (mut at, mut all) = (
                POINT {
                    x: i32::from(lparam.0 as i16),
                    y: i32::from((lparam.0 >> 16) as i16),
                },
                RECT::default(),
            );
            let sizes = (scaled(BUTTON, window), scaled(HEIGHT, window));
            unsafe {
                let _ = ScreenToClient(window, &mut at);
                let _ = GetClientRect(window, &mut all);
            }
            match part(state.buttons, (at.x, at.y), all.right, sizes) {
                none if none == HTNOWHERE => answer,
                part => LRESULT(part as isize),
            }
        }
        WM_NCMOUSEMOVE => {
            let over = if on_button { hit } else { 0 };
            if state.over.replace(over) != over {
                paint(window, state);
            }
            let mut leaving = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE | TME_NONCLIENT,
                hwndTrack: window,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut leaving) };
            next()
        }
        WM_NCMOUSELEAVE => {
            state.over.set(0);
            state.down.set(0);
            paint(window, state);
            next()
        }
        // Windows would draw its own old buttons here.
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if on_button => {
            state.down.set(hit);
            paint(window, state);
            LRESULT(0)
        }
        WM_NCLBUTTONUP if on_button => {
            if state.down.replace(0) == hit
                && let Some(command) = command(hit, unsafe { IsZoomed(window) }.as_bool())
            {
                state.over.set(0);
                let command = WPARAM(command as usize);
                let _ = unsafe { PostMessageW(Some(window), WM_SYSCOMMAND, command, LPARAM(0)) };
            }
            paint(window, state);
            LRESULT(0)
        }
        WM_PAINT | WM_SIZE | WM_NCACTIVATE => {
            let answer = next();
            if message == WM_NCACTIVATE {
                state.active.set(wparam.0 != 0);
            }
            paint(window, state);
            answer
        }
        _ => next(),
    }
}

/// All at once from memory, so it never flickers.
fn paint(window: HWND, state: &State) {
    let mut all = RECT::default();
    unsafe {
        if GetClientRect(window, &mut all).is_err() || all.right <= 0 {
            return;
        }
        let height = scaled(HEIGHT, window);
        let screen = GetDC(Some(window));
        let memory = CreateCompatibleDC(Some(screen));
        let picture = CreateCompatibleBitmap(screen, all.right, height);
        let before = SelectObject(memory, picture.into());
        draw(memory, window, state, all.right, height);
        let _ = BitBlt(screen, 0, 0, all.right, height, Some(memory), 0, 0, SRCCOPY);
        SelectObject(memory, before);
        let _ = DeleteObject(picture.into());
        let _ = DeleteDC(memory);
        ReleaseDC(Some(window), screen);
    }
}

/// Windows 10 has only the older font. Asked for one it lacks, Windows gives another that shows empty boxes.
fn signs(on: HDC) -> PCWSTR {
    static NEW: OnceLock<bool> = OnceLock::new();
    let new = w!("Segoe Fluent Icons");
    let there = *NEW.get_or_init(|| unsafe {
        let wanted = LOGFONTW {
            lfCharSet: DEFAULT_CHARSET,
            lfFaceName: {
                let mut name = [0; 32];
                name[..new.len()].copy_from_slice(new.as_wide());
                name
            },
            ..Default::default()
        };
        let font = CreateFontIndirectW(&wanted);
        let before = SelectObject(on, font.into());
        let mut name = [0; 32];
        let length = GetTextFaceW(on, Some(&mut name)).max(1) as usize - 1;
        SelectObject(on, before);
        let _ = DeleteObject(font.into());
        name[..length] == *new.as_wide()
    });
    if there { new } else { w!("Segoe MDL2 Assets") }
}

fn draw(to: HDC, window: HWND, state: &State, width: i32, height: i32) {
    let size = |length| scaled(length, window);
    let fill = |left, right, with| unsafe {
        let brush = CreateSolidBrush(color(with));
        let place = RECT {
            left,
            top: 0,
            right,
            bottom: height,
        };
        FillRect(to, &place, brush);
        let _ = DeleteObject(brush.into());
    };
    let write =
        |text: &HSTRING, font: PCWSTR, tall, weight, with: COLORREF, mut place: RECT, how| unsafe {
            let font = CreateFontW(
                -size(tall),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                Default::default(),
                Default::default(),
                Default::default(),
                CLEARTYPE_QUALITY,
                0,
                font,
            );
            let before = SelectObject(to, font.into());
            SetBkMode(to, TRANSPARENT);
            SetTextColor(to, with);
            let how = how | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX;
            DrawTextW(to, &mut text.to_vec(), &mut place, how);
            SelectObject(to, before);
            let _ = DeleteObject(font.into());
        };
    let ink = if state.active.get() {
        0xff_ff_ff
    } else {
        0x9a_a5_c4
    };
    fill(0, width, system::NAVY);

    let (icon, buttons) = (size(20), size(BUTTON) * state.buttons.len() as i32);
    unsafe {
        let program = GetModuleHandleW(None).ok().map(HINSTANCE::from);
        // Number 1 in the program's resources (`build.rs`).
        let number = PCWSTR(std::ptr::without_provenance(1));
        if let Ok(image) = LoadImageW(program, number, IMAGE_ICON, icon, icon, LR_DEFAULTCOLOR) {
            let image = HICON(image.0);
            let top = (height - icon) / 2;
            let _ = DrawIconEx(to, size(12), top, image, icon, icon, 0, None, DI_NORMAL);
            let _ = DestroyIcon(image);
        }
    }
    let place = RECT {
        left: size(12) + icon + size(8),
        top: 0,
        right: width - buttons - size(8),
        bottom: height,
    };
    write(
        &state.title,
        w!("Segoe UI"),
        14,
        600,
        color(ink),
        place,
        DT_END_ELLIPSIS,
    );

    for (at, button) in (1..).zip(state.buttons) {
        let left = width - at * size(BUTTON);
        let place = RECT {
            left,
            top: 0,
            right: left + size(BUTTON),
            bottom: height,
        };
        let (over, down) = (state.over.get() == *button, state.down.get() == *button);
        if over || down {
            fill(
                place.left,
                place.right,
                match (*button == HTCLOSE, down) {
                    (true, false) => 0xc4_2b_1c,
                    (true, true) => 0xa3_24_18,
                    (false, false) => 0x2a_38_63,
                    (false, true) => 0x22_2f_55,
                },
            );
        }
        // The signs of Windows itself: both fonts have them at the same places.
        let sign = match *button {
            HTCLOSE => "\u{E8BB}",
            HTMINBUTTON => "\u{E921}",
            HTHELP => "\u{E946}",
            _ if unsafe { IsZoomed(window) }.as_bool() => "\u{E923}",
            _ => "\u{E922}",
        };
        let ink = color(if over { 0xff_ff_ff } else { ink });
        let tall = if *button == HTHELP { 14 } else { 10 };
        write(&sign.into(), signs(to), tall, 400, ink, place, DT_CENTER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_is_what_it_looks_like() {
        let at = |x, y| part(ALL, (x, y), 800, (46, 40));
        assert_eq!(
            [at(799, 0), at(754, 39)],
            [HTCLOSE; 2],
            "to the very corner"
        );
        assert_eq!([at(753, 5), at(708, 5)], [HTMAXBUTTON; 2]);
        assert_eq!([at(707, 5), at(662, 5)], [HTMINBUTTON; 2]);
        assert_eq!([at(661, 5), at(616, 5)], [HTHELP; 2], "About");
        assert_eq!([at(615, 5), at(0, 0)], [HTCAPTION; 2]);
        for (x, y) in [(5, 40), (5, -1), (-1, 5), (800, 5)] {
            assert_eq!(at(x, y), HTNOWHERE, "the page, or outside");
        }
        assert_eq!(part(ONLY_CLOSE, (753, 5), 800, (46, 40)), HTCAPTION);
    }

    #[test]
    fn buttons_ask_what_those_of_windows_ask() {
        assert_eq!(command(HTCLOSE, false), Some(SC_CLOSE));
        assert_eq!(command(HTMINBUTTON, true), Some(SC_MINIMIZE));
        assert_eq!(command(HTMAXBUTTON, false), Some(SC_MAXIMIZE));
        assert_eq!(command(HTMAXBUTTON, true), Some(SC_RESTORE));
        assert_eq!(command(HTHELP, false), Some(SC_CONTEXTHELP));
        assert_eq!(command(HTCAPTION, false), None);
    }
}
