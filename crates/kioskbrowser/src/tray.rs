//! The icon in the system tray and its menu. In fullscreen the kiosk covers it, so it is out of a visitor's reach.

use std::sync::OnceLock;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    SetWindowSubclass, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuRadioItem, CreatePopupMenu, DestroyMenu, GetCursorPos, GetSystemMetrics,
    HICON, IMAGE_ICON, IsWindowVisible, LR_SHARED, LoadImageW, MF_BYCOMMAND, MF_CHECKED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, PostMessageW, RegisterWindowMessageW, SC_CLOSE, SC_CONTEXTHELP,
    SC_MINIMIZE, SM_CXSMICON, SM_CYSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_SYSCOMMAND,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::settings::Theme;
use crate::system;

/// What Windows sends the window when somebody uses the icon.
const USED: u32 = WM_APP + 1;
const NAME: &str = "Kiosk Browser";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Fullscreen = 1,
    Startup,
    Settings,
    Quit,
    /// In the menu while the window is hidden; also a click on the icon.
    Show,
    About,
    /// Not in the menu: the window's X and its minimize button.
    Hide,
    ThemeSystem,
    ThemeLight,
    ThemeDark,
}

/// The menu in the menu, in its order.
const THEMES: [(Item, Theme, PCWSTR); 3] = [
    (Item::ThemeSystem, Theme::System, w!("Same as Windows")),
    (Item::ThemeLight, Theme::Light, w!("Light")),
    (Item::ThemeDark, Theme::Dark, w!("Dark")),
];

impl Item {
    /// The theme it chooses, if it is one of those.
    pub fn theme(self) -> Option<Theme> {
        THEMES
            .iter()
            .find(|(item, ..)| *item == self)
            .map(|(_, theme, _)| *theme)
    }
}

struct Menu {
    fullscreen: HSTRING,
    startup: Box<dyn Fn() -> bool>,
    theme: Box<dyn Fn() -> Theme>,
    chosen: Box<dyn Fn(Item)>,
}

/// Gone from the tray when dropped.
pub struct Tray(HWND);

impl Tray {
    /// `startup` says whether that item is ticked and `theme` which one is chosen, asked each time the menu opens.
    pub fn new(
        window: isize,
        fullscreen_keys: &str,
        startup: impl Fn() -> bool + 'static,
        theme: impl Fn() -> Theme + 'static,
        chosen: impl Fn(Item) + 'static,
    ) -> Self {
        let window = HWND(window as *mut _);
        // Lives as long as the program: the window can ask for it until the very end.
        let menu = Box::leak(Box::new(Menu {
            fullscreen: HSTRING::from(label("Toggle Fullscreen", fullscreen_keys)),
            startup: Box::new(startup),
            theme: Box::new(theme),
            chosen: Box::new(chosen),
        }));
        unsafe {
            let _ = SetWindowSubclass(window, Some(messages), 2, std::ptr::from_ref(menu) as usize);
        }
        // Too early after sign-in this fails; Windows then tells when the taskbar is there.
        add(window);
        Self(window)
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &about(self.0)) };
    }
}

/// The keys stand at the right edge, as in any menu.
fn label(text: &str, keys: &str) -> String {
    match keys.trim() {
        "" => text.to_owned(),
        keys => format!("{text}\t{keys}"),
    }
}

fn about(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        ..Default::default()
    }
}

fn add(window: HWND) {
    let mut icon = about(window);
    icon.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    icon.uCallbackMessage = USED;
    for (to, from) in icon.szTip.iter_mut().zip(NAME.encode_utf16()) {
        *to = from;
    }
    unsafe {
        let program = GetModuleHandleW(None).ok().map(HINSTANCE::from);
        let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        // Number 1 in the program's resources (`build.rs`).
        let number = PCWSTR(std::ptr::without_provenance(1));
        if let Ok(image) = LoadImageW(program, number, IMAGE_ICON, width, height, LR_SHARED) {
            icon.hIcon = HICON(image.0);
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &icon);
    }
}

unsafe extern "system" fn messages(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    menu: usize,
) -> LRESULT {
    static TASKBAR: OnceLock<u32> = OnceLock::new();
    let taskbar = *TASKBAR.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    // SAFETY: leaked in `Tray::new`, so it is always there.
    let menu = unsafe { &*(menu as *const Menu) };
    if message == USED {
        let item = match lparam.0 as u32 {
            WM_LBUTTONUP => Some(Item::Show),
            WM_RBUTTONUP => unsafe { ask(window, menu) },
            _ => None,
        };
        if let Some(item) = item {
            (menu.chosen)(item);
        }
        return LRESULT(0);
    }
    // The X, Alt+F4 or minimize in a window; in fullscreen `lockdown` has stopped them before. Not `WM_CLOSE`: a tool
    // that asks the program to close means it.
    if message == WM_SYSCOMMAND
        && let Some(item) = asked_by_the_window(wparam.0 as u32)
    {
        (menu.chosen)(item);
        return LRESULT(0);
    }
    if message == taskbar {
        // The taskbar is new, or was started again: it knows no icons.
        add(window);
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// What a button of the title bar, or its key, asks for. About is the bar's own button (`bar.rs`); left to Windows it
/// would turn the mouse into a question mark.
fn asked_by_the_window(command: u32) -> Option<Item> {
    match command & 0xFFF0 {
        SC_CLOSE | SC_MINIMIZE => Some(Item::Hide),
        SC_CONTEXTHELP => Some(Item::About),
        _ => None,
    }
}

unsafe fn ask(window: HWND, menu: &Menu) -> Option<Item> {
    let theme = (menu.theme)();
    system::menus(theme);
    unsafe {
        let list = CreatePopupMenu().ok()?;
        if !IsWindowVisible(window).as_bool() {
            let _ = AppendMenuW(list, MF_STRING, Item::Show as usize, w!("Show"));
        }
        let tick = if (menu.startup)() {
            MF_CHECKED
        } else {
            MF_STRING
        };
        let quit = w!("Quit");
        let _ = AppendMenuW(list, MF_STRING, Item::Fullscreen as usize, &menu.fullscreen);
        let _ = AppendMenuW(
            list,
            tick,
            Item::Startup as usize,
            w!("Run on System Startup"),
        );
        // Goes with the menu it is in.
        if let Ok(themes) = CreatePopupMenu() {
            for (item, of, name) in THEMES {
                let id = item as u32;
                let _ = AppendMenuW(themes, MF_STRING, id as usize, name);
                if of == theme {
                    let _ = CheckMenuRadioItem(themes, id, id, id, MF_BYCOMMAND.0);
                }
            }
            // Its letter is H: T is Toggle Fullscreen.
            let _ = AppendMenuW(list, MF_POPUP, themes.0 as usize, w!("T&heme"));
        }
        let settings = w!("Website, Logs and Second Screen…");
        let _ = AppendMenuW(list, MF_STRING, Item::Settings as usize, settings);
        let _ = AppendMenuW(list, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(list, MF_STRING, Item::About as usize, w!("About"));
        let _ = AppendMenuW(list, MF_STRING, Item::Quit as usize, quit);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without these two a click beside the menu does not close it.
        let _ = SetForegroundWindow(window);
        let how = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
        let picked = TrackPopupMenu(list, how, at.x, at.y, None, window, None).0;
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(list);
        [
            Item::Show,
            Item::Fullscreen,
            Item::Startup,
            Item::Settings,
            Item::About,
            Item::Quit,
        ]
        .into_iter()
        .chain(THEMES.map(|(item, ..)| item))
        .find(|item| *item as i32 == picked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_names_the_keys_that_work() {
        assert_eq!(label("Toggle Fullscreen", "F11"), "Toggle Fullscreen\tF11");
        assert_eq!(label("Toggle Fullscreen", " "), "Toggle Fullscreen");
    }

    #[test]
    fn every_theme_can_be_chosen() {
        for theme in [Theme::System, Theme::Light, Theme::Dark] {
            let items = THEMES
                .iter()
                .filter(|(item, ..)| item.theme() == Some(theme));
            assert_eq!(items.count(), 1, "{theme:?}");
        }
        assert_eq!(Item::Quit.theme(), None);
    }

    #[test]
    fn the_title_bar_hides_the_window_or_opens_about() {
        assert_eq!(asked_by_the_window(SC_CLOSE), Some(Item::Hide));
        assert_eq!(
            asked_by_the_window(SC_MINIMIZE | 2),
            Some(Item::Hide),
            "with the mouse"
        );
        assert_eq!(asked_by_the_window(SC_CONTEXTHELP), Some(Item::About));
        assert_eq!(
            asked_by_the_window(0xF030),
            None,
            "maximize is Windows' own"
        );
    }
}
