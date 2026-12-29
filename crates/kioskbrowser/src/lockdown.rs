//! What a visitor must not be able to do, as far as WebView2 decides it.

use std::sync::atomic::{AtomicBool, Ordering};

use netlog::{Handle, Level};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, LaunchingExternalUriSchemeEventHandler,
    PermissionRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_F4, VK_MENU};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{SC_CLOSE, SC_MINIMIZE, WM_SYSCOMMAND};
use windows::core::{Interface, PWSTR, Result};

use crate::settings::{Browser, Feature, Permission};

/// The rest is set while the webview is built (`app.rs`).
pub fn apply(webview: &ICoreWebView2, browser: &Browser, log: &Handle) -> Result<()> {
    unsafe {
        let settings = webview.Settings()?.cast::<ICoreWebView2Settings4>()?;
        settings.SetIsPasswordAutosaveEnabled(browser.allow.contains(&Feature::Autofill))?;
    }
    permissions(webview, browser.allow_permissions.clone(), log.clone())?;
    other_programs(webview, log.clone())
}

/// While on, Alt+F4 closes nothing. A tool that asks the window to close (`WM_CLOSE`) still can.
static LOCKED: AtomicBool = AtomicBool::new(false);

pub fn lock_closing(on: bool) {
    LOCKED.store(on, Ordering::Relaxed);
}

/// Alt+F4 pressed in the page, and in the window around it.
pub fn guard_closing(window: isize, controller: &ICoreWebView2Controller) -> Result<()> {
    let handler = AcceleratorKeyPressedEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut key = 0;
        unsafe {
            args.VirtualKey(&mut key)?;
            if key == u32::from(VK_F4.0)
                && GetKeyState(i32::from(VK_MENU.0)) < 0
                && LOCKED.load(Ordering::Relaxed)
            {
                args.SetHandled(true)?;
            }
        }
        Ok(())
    }));
    let mut token = 0;
    unsafe {
        controller.add_AcceleratorKeyPressed(&handler, &mut token)?;
        SetWindowSubclass(HWND(window as *mut _), Some(window_messages), 1, 0).ok()
    }
}

unsafe extern "system" fn window_messages(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // The last four bits are for Windows' own use.
    if message == WM_SYSCOMMAND
        && matches!(wparam.0 as u32 & 0xFFF0, SC_CLOSE | SC_MINIMIZE)
        && LOCKED.load(Ordering::Relaxed)
    {
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// Never asks the visitor, and never remembers: a changed setting works at the next start.
fn permissions(webview: &ICoreWebView2, allowed: Vec<Permission>, log: Handle) -> Result<()> {
    let handler = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
        unsafe { args.PermissionKind(&mut kind)? };
        let wanted = match kind {
            COREWEBVIEW2_PERMISSION_KIND_CAMERA => Permission::Camera,
            COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => Permission::Microphone,
            COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => Permission::Location,
            COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => Permission::Notifications,
            COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => Permission::ClipboardRead,
            COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => Permission::Sensors,
            _ => Permission::Other,
        };
        let allow = allowed.contains(&wanted);
        let state = if allow {
            COREWEBVIEW2_PERMISSION_STATE_ALLOW
        } else {
            COREWEBVIEW2_PERMISSION_STATE_DENY
        };
        unsafe {
            args.SetState(state)?;
            if let Ok(args) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                args.SetSavesInProfile(false)?;
            }
        }
        if !allow {
            log.event(Level::Warn, format!("permission refused kind={wanted:?}"));
        }
        Ok(())
    }));
    let mut token = 0;
    unsafe { webview.add_PermissionRequested(&handler, &mut token) }
}

/// A `mailto:` or `ms-settings:` link would open another program over the kiosk.
fn other_programs(webview: &ICoreWebView2, log: Handle) -> Result<()> {
    let handler = LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut uri = PWSTR::null();
        unsafe {
            args.SetCancel(true)?;
            args.Uri(&mut uri)?;
        }
        let uri = take_pwstr(uri);
        log.event(
            Level::Warn,
            format!(
                "other program refused scheme={}",
                uri.split(':').next().unwrap_or_default()
            ),
        );
        Ok(())
    }));
    let mut token = 0;
    unsafe {
        webview
            .cast::<ICoreWebView2_18>()?
            .add_LaunchingExternalUriScheme(&handler, &mut token)
    }
}
