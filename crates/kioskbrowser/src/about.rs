//! The small window behind About in the tray menu: who made the program, and which version this is.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_USERICON, MSGBOXPARAMSW, MessageBoxIndirectW,
};
use windows::core::{HSTRING, PCWSTR, w};

const TEXT: &str = concat!(
    "Kiosk Browser\nVersion ",
    env!("CARGO_PKG_VERSION"),
    "\n\nAuthor: ",
    env!("CARGO_PKG_AUTHORS"),
    "\nGitHub: ",
    env!("CARGO_PKG_REPOSITORY")
);

/// On a thread of its own: the website and its log go on meanwhile. One at a time.
pub fn show() {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if OPEN.swap(true, Ordering::Relaxed) {
        return;
    }
    let shown = thread::Builder::new().name("about".into()).spawn(|| {
        let text = HSTRING::from(TEXT);
        let about = MSGBOXPARAMSW {
            cbSize: size_of::<MSGBOXPARAMSW>() as u32,
            hInstance: unsafe { GetModuleHandleW(None) }
                .map(Into::into)
                .unwrap_or_default(),
            lpszText: PCWSTR(text.as_ptr()),
            lpszCaption: w!("About Kiosk Browser"),
            // In front of a kiosk that fills the screen too.
            dwStyle: MB_OK | MB_USERICON | MB_TOPMOST | MB_SETFOREGROUND,
            // Number 1 in the program's resources (`build.rs`).
            lpszIcon: PCWSTR(std::ptr::without_provenance(1)),
            ..Default::default()
        };
        unsafe { MessageBoxIndirectW(&about) };
        OPEN.store(false, Ordering::Relaxed);
    });
    if shown.is_err() {
        OPEN.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_names_the_author_and_the_version() {
        let version = format!("Version {}\n", env!("CARGO_PKG_VERSION"));
        assert!(super::TEXT.contains(&version));
        let readme = include_str!("../../../README.txt");
        for known in [
            "Author: builtwithrust@gmail.com",
            "GitHub: https://github.com/builtwithrust/kioskbrowser",
        ] {
            assert!(super::TEXT.contains(known) && readme.contains(known));
        }
    }
}
