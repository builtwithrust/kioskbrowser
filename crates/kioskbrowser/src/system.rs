//! The few things asked of Windows directly.

use std::path::Path;

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::Storage::FileSystem::{
    FILE_TYPE_DISK, FILE_TYPE_PIPE, GetDiskFreeSpaceExW, GetFileType,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    SetStdHandle,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONINFORMATION, MB_SETFOREGROUND, MB_YESNO, MessageBoxW, SW_SHOWNORMAL,
};
use windows::core::{HSTRING, PCSTR, w};

use crate::agent::{self, Identity};
use crate::settings::{Browser, Theme};

/// Of the title bar (`bar.rs`). Our own pages are a little lighter (`screen.rs`).
pub const NAVY: u32 = 0x0f_18_30;

/// The thin line around a window, and its menu, in the colours of the title bar.
pub fn border(window: isize) {
    let window = HWND(window as *mut _);
    let set = |what, value: u32| unsafe {
        // Only looks: without it they are as Windows makes it.
        let _ = DwmSetWindowAttribute(window, what, std::ptr::from_ref(&value).cast(), 4);
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_BORDER_COLOR, color(0x3a_4a_75).0);
}

/// The colours of the menus Windows draws for us. It has no documented way to choose them, so these are the functions of its
/// own programs, by number, as `tao` uses them too. Without them the menus are as Windows makes them. Asked again before a menu
/// opens, as Windows keeps the old colours when its theme changes.
pub fn menus(theme: Theme) {
    /// Before this build, number 135 is another function.
    const FIRST_BUILD: u32 = 18_362;
    const SET_PREFERRED_APP_MODE: usize = 135;
    const REFRESH_COLORS: usize = 104;
    const FLUSH_MENU_THEMES: usize = 136;
    if windows_build() < FIRST_BUILD {
        return;
    }
    unsafe {
        let Ok(library) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return;
        };
        let find = |number| GetProcAddress(library, PCSTR(std::ptr::without_provenance(number)));
        let (Some(set), Some(refresh), Some(flush)) = (
            find(SET_PREFERRED_APP_MODE),
            find(REFRESH_COLORS),
            find(FLUSH_MENU_THEMES),
        ) else {
            return;
        };
        // SAFETY: what they take and give since that build; `tao` calls the first two in the same way.
        let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
        let refresh: unsafe extern "system" fn() = std::mem::transmute(refresh);
        let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
        set(app_mode(theme));
        refresh();
        flush();
    }
}

/// Windows' own numbers: 1 allows dark, 2 is always dark, 3 always light.
fn app_mode(theme: Theme) -> i32 {
    match theme {
        Theme::System => 1,
        Theme::Dark => 2,
        Theme::Light => 3,
    }
}

/// Written as on a web page, red first; Windows wants blue first.
pub fn color(rgb: u32) -> COLORREF {
    COLORREF(rgb.swap_bytes() >> 8)
}

/// In the program Windows uses for it: the browser, or the one for mail. On a thread of its own, as that may take long to
/// start and the website goes on.
pub fn open(address: String) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let address = HSTRING::from(address);
        ShellExecuteW(None, w!("open"), &address, None, None, SW_SHOWNORMAL);
        if com {
            CoUninitialize();
        }
    })
}

const WEBVIEW: &str = "Kiosk Browser needs the Microsoft Edge WebView2 Runtime, which is not on this computer.

It is free, from Microsoft. Open the download page now? Install the \"Evergreen\" one, then start Kiosk Browser again.";

/// Says that the part of Windows that shows websites is missing, and where to get it.
pub fn ask_for_webview() {
    let how = MB_YESNO | MB_ICONINFORMATION | MB_SETFOREGROUND;
    unsafe {
        let answer = MessageBoxW(None, &HSTRING::from(WEBVIEW), w!("Kiosk Browser"), how);
        if answer == IDYES {
            // Waited for: the program ends after this.
            let _ = open("https://developer.microsoft.com/microsoft-edge/webview2/".into()).join();
        }
    }
}

/// Which browser websites are told this is. None: the browser's own arguments say it.
pub fn identity(browser: &Browser) -> Option<Identity> {
    let webview = wry::webview_version().unwrap_or_default();
    agent::identity(browser, &webview, windows_build())
}

/// 0: not known.
fn windows_build() -> u32 {
    let mut text = [0u16; 16];
    let mut size = size_of_val(&text) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let text = String::from_utf16_lossy(&text);
    read.ok()
        .ok()
        .and_then(|()| text.trim_end_matches('\0').parse().ok())
        .unwrap_or_default()
}

/// Bytes this user may still write where `dir` is.
pub fn free_space(dir: &Path) -> Option<u64> {
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir), Some(&mut free), None, None).ok()? };
    Some(free)
}

/// Lets everything else on the machine go first, on the disk too.
pub fn background_thread() {
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

/// Lets text reach the console the program was started from: a program with a window has none of its own.
pub fn use_console() {
    unsafe {
        // Attaching puts the console in place of a file or another program the text was sent to: put those back.
        let sent = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|which| {
            let to = GetStdHandle(which)
                .ok()
                .filter(|to| matches!(GetFileType(*to), FILE_TYPE_DISK | FILE_TYPE_PIPE));
            (which, to)
        });
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        for (which, to) in sent {
            if let Some(to) = to {
                let _ = SetStdHandle(which, to);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_turned_around() {
        assert_eq!(color(0x12_34_56).0, 0x56_34_12);
    }

    #[test]
    fn every_theme_is_a_mode_of_windows() {
        let modes = [Theme::System, Theme::Dark, Theme::Light].map(app_mode);
        assert_eq!(modes, [1, 2, 3]);
    }

    #[test]
    fn windows_tells_its_build() {
        assert!(windows_build() >= 10_240, "{}", windows_build());
    }

    #[test]
    fn free_space_is_known_here_and_not_elsewhere() {
        assert!(free_space(&std::env::temp_dir()).is_some_and(|free| free > 0));
        assert!(free_space(Path::new(r"C:\no\such\folder")).is_none());
    }
}
