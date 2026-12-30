//! The second monitor: photos or a web page for the customer, beside the website on the main one. It only displays,
//! and whatever goes wrong here must not reach the website: no monitor, no photos or a crash leave that alone.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use netlog::{Handle, Level};
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Window, WindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass, StrCmpLogicalW};
use windows::Win32::UI::WindowsAndMessaging::{
    ClipCursor, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, HWND_TOPMOST,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetWindowPos, WM_DISPLAYCHANGE,
};
use windows::core::{HSTRING, Interface, w};
use wry::{
    NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder,
    WebViewBuilderExtWindows, WebViewExtWindows,
};

use crate::agent::Identity;
use crate::kiosk::{Do, Kiosk};
use crate::settings::{self, Browser, SecondScreen, Show};
use crate::{kiosk, lockdown, screen, system};

/// What the browser can show.
const KINDS: [&str; 7] = ["jpg", "jpeg", "png", "webp", "gif", "bmp", "avif"];
/// The website comes first: the second screen waits a moment at the start.
const FIRST: Duration = Duration::from_secs(2);
/// After Windows told of a change: monitors come and go in several steps.
const SETTLE: Duration = Duration::from_secs(1);
const AFTER_CRASH: Duration = Duration::from_secs(10);
const FOLDER: Duration = Duration::from_secs(15);
const MOUSE: Duration = Duration::from_secs(2);

pub enum Said {
    /// The addresses of the photos in the folder, now and at every change.
    Photos(Vec<String>),
    /// By the page of photos: "ready", or which one can't be shown.
    Page(String),
    /// Any page is there, also the empty first one.
    Finished,
    Loaded(Result<(), String>),
    Failed(COREWEBVIEW2_PROCESS_FAILED_KIND),
    /// A monitor came, went or changed.
    Monitors,
}

type Place = (i32, i32, i32, i32);

struct Shown {
    // In this order: the webview goes before its window.
    view: WebView,
    window: Window,
    _context: WebContext,
    place: Place,
    /// Past the empty first page.
    opened: bool,
}

pub struct Second {
    settings: SecondScreen,
    folder: PathBuf,
    data: PathBuf,
    browser_args: String,
    identity: Option<Identity>,
    retry_after: Duration,
    /// A test copy shows it in a small window when there is no second monitor.
    trial: bool,
    events: Handle,
    proxy: EventLoopProxy<Do>,
    photos: Vec<String>,
    shown: Option<Shown>,
    look: Option<Instant>,
    retry: Option<Instant>,
    mouse: Option<Instant>,
    mouse_kept: bool,
    hidden: bool,
    /// Whether it was said that there is no second monitor.
    told: bool,
}

impl Second {
    /// None: turned off, or it can't be shown as set.
    pub fn new(
        settings: &SecondScreen,
        home: &Path,
        browser: &Browser,
        trial: bool,
        kiosk: &Window,
        events: Handle,
        proxy: EventLoopProxy<Do>,
    ) -> Option<Self> {
        let mut settings = settings.clone();
        let folder = home.join(&settings.photos);
        match settings.show {
            Show::Off => return None,
            Show::Photos => watch_folder(folder.clone(), proxy.clone()),
            Show::Website => match settings::web_address(&settings.website) {
                Ok(url) => settings.website = url,
                Err(why) => {
                    events.event(Level::Error, format!("second screen not shown: {why}"));
                    return None;
                }
            },
        }
        watch_monitors(kiosk.hwnd(), proxy.clone());
        Some(Self {
            settings,
            folder,
            data: home.join("data"),
            browser_args: kiosk::browser_args(browser),
            identity: system::identity(browser),
            retry_after: Duration::from_secs(browser.retry_seconds.max(1)),
            trial,
            events,
            proxy,
            photos: Vec::new(),
            shown: None,
            look: Some(Instant::now() + FIRST),
            retry: None,
            mouse: None,
            mouse_kept: false,
            hidden: false,
            told: false,
        })
    }

    pub fn hear(&mut self, said: Said) {
        match said {
            Said::Photos(photos) => {
                self.events.event(
                    if photos.is_empty() {
                        Level::Warn
                    } else {
                        Level::Info
                    },
                    format!(
                        "second screen photos={} folder=\"{}\"",
                        photos.len(),
                        self.folder.display()
                    ),
                );
                self.photos = photos;
                self.hand_over();
            }
            Said::Page(text) if text == "ready" => self.hand_over(),
            Said::Page(name) => self.events.event(
                Level::Warn,
                format!("second screen photo can't be shown name=\"{name}\""),
            ),
            Said::Finished => self.first_page(),
            Said::Loaded(Ok(())) => {
                self.retry = None;
                self.events.event(Level::Info, "second screen page loaded");
            }
            Said::Loaded(Err(why)) => {
                if self.retry.is_none() {
                    self.events.event(
                        Level::Warn,
                        format!("second screen page can't be loaded reason=\"{why}\""),
                    );
                }
                self.retry = Some(Instant::now() + self.retry_after);
                if let Some(shown) = &self.shown {
                    let _ = shown.view.load_html(&screen::second_failed(&why));
                }
            }
            Said::Failed(kind) => {
                if matches!(
                    kind,
                    COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                        | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                ) {
                    self.events.event(
                        Level::Error,
                        format!("second screen crashed kind={}", kind.0),
                    );
                    self.shown = None;
                    self.look = Some(Instant::now() + AFTER_CRASH);
                }
            }
            Said::Monitors => self.look = Some(Instant::now() + SETTLE),
        }
    }

    /// Only now: a page loaded while the empty one is on its way now and then loses to it, and the screen stays empty.
    fn first_page(&mut self) {
        let Some(shown) = self.shown.as_mut().filter(|shown| !shown.opened) else {
            return;
        };
        shown.opened = true;
        let settings = &self.settings;
        let _ = if settings.show == Show::Photos {
            shown.view.load_html(&screen::photos(
                &self.folder.to_string_lossy(),
                settings.transition,
                settings.interval(),
            ))
        } else {
            shown.view.load_url(&settings.website)
        };
    }

    fn hand_over(&self) {
        if let Some(shown) = &self.shown {
            let list = serde_json::Value::from(self.photos.clone());
            let _ = shown.view.evaluate_script(&format!("photos({list})"));
        }
    }

    /// Together with the kiosk's own window.
    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
        self.mouse = None;
        if let Some(shown) = &self.shown {
            let how = if hidden {
                SWP_HIDEWINDOW
            } else {
                SWP_SHOWWINDOW
            };
            let how = how | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
            unsafe {
                let _ = SetWindowPos(HWND(shown.window.hwnd() as *mut _), None, 0, 0, 0, 0, how);
            }
        }
    }

    /// Does what is due. Gives the next time to look.
    pub fn tick(&mut self, target: &EventLoopWindowTarget<Do>, kiosk: &Kiosk) -> Option<Instant> {
        let now = Instant::now();
        if self.look.is_some_and(|at| at <= now) {
            self.look = None;
            self.look(target, kiosk.window());
        }
        if self.retry.is_some_and(|at| at <= now) {
            // Due again if no answer comes at all.
            self.retry = Some(now + self.retry_after.max(Duration::from_secs(60)));
            if let Some(shown) = &self.shown {
                let _ = shown.view.load_url(&self.settings.website);
            }
        }
        if self.mouse.is_none_or(|at| at <= now) {
            self.keep_mouse(kiosk);
            self.mouse = self.shown.is_some().then(|| now + MOUSE);
        }
        [self.look, self.retry, self.mouse]
            .into_iter()
            .flatten()
            .min()
    }

    /// The first monitor the kiosk is not on: shows it there, or takes it away when there is none.
    fn look(&mut self, target: &EventLoopWindowTarget<Do>, kiosk: &Window) {
        let taken = kiosk.current_monitor();
        let place = target
            .available_monitors()
            .find(|monitor| Some(monitor) != taken.as_ref())
            .map(|monitor| {
                let (at, size) = (monitor.position(), monitor.size());
                (at.x, at.y, size.width as i32, size.height as i32)
            })
            .or(self.trial.then_some((40, 40, 640, 360)));
        if self.shown.as_ref().map(|shown| shown.place) == place && place.is_some() {
            return;
        }
        self.shown = None;
        let Some(place) = place else {
            if !self.told {
                self.events.event(
                    Level::Warn,
                    "second screen not shown: Windows has no second monitor, or shows the same on both",
                );
            }
            self.told = true;
            return;
        };
        self.told = false;
        match self.open(target, place) {
            Ok(shown) => {
                self.shown = Some(shown);
                self.set_hidden(self.hidden);
                self.events.event(
                    Level::Info,
                    format!(
                        "second screen shown show={:?} at={place:?}, its requests are not logged",
                        self.settings.show
                    ),
                );
            }
            Err(error) => {
                self.events.event(
                    Level::Error,
                    format!("second screen not shown, will be tried again error=\"{error}\""),
                );
                self.look = Some(Instant::now() + AFTER_CRASH);
            }
        }
    }

    fn open(
        &self,
        target: &EventLoopWindowTarget<Do>,
        place: Place,
    ) -> Result<Shown, Box<dyn std::error::Error>> {
        let window = WindowBuilder::new()
            .with_title("Kiosk Browser, second screen")
            .with_decorations(false)
            .with_undecorated_shadow(false)
            .with_resizable(false)
            .with_skip_taskbar(true)
            .with_always_on_top(true)
            .with_focusable(false)
            .with_focused(false)
            .with_visible(false)
            .build(target)?;
        // Touches and clicks go nowhere, so what is typed or scanned always goes to the website.
        window.set_enable(false);
        let put = || unsafe {
            let window = HWND(window.hwnd() as *mut _);
            let (x, y, width, height) = place;
            SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE,
            )
        };
        put()?;
        // Once more: on a monitor with another scale Windows has just changed the size.
        put()?;

        let photos = self.settings.show == Show::Photos;
        // A web page that names no background means white.
        let empty = if photos { 0 } else { 255 };
        let mut context = WebContext::new(Some(self.data.clone()));
        let (page, finished) = (self.proxy.clone(), self.proxy.clone());
        let mut view = WebViewBuilder::new_with_web_context(&mut context);
        if let Some(identity) = &self.identity {
            view = view.with_user_agent(&identity.agent);
        }
        let view = view
            .with_url("about:blank")
            .with_background_color((empty, empty, empty, 255))
            .with_focused(false)
            .with_additional_browser_args(self.browser_args.clone())
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_devtools(false)
            .with_general_autofill_enabled(false)
            .with_navigation_handler(move |url| {
                let own = url.starts_with("about:") || url.starts_with("data:");
                own || !photos && (url.starts_with("https://") || url.starts_with("http://"))
            })
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = finished.send_event(Do::Second(Said::Finished));
                }
            })
            .with_ipc_handler(move |message| {
                if photos {
                    let _ = page.send_event(Do::Second(Said::Page(message.into_body())));
                }
            })
            .build(&window)?;
        let core = view.webview();
        lockdown::apply(&core, &Browser::default(), &self.events)?;
        if let Some(identity) = &self.identity {
            kiosk::identify(&core, identity, &self.events)?;
        }
        let (loaded, failed) = (self.proxy.clone(), self.proxy.clone());
        kiosk::watch(
            &core,
            move |result| {
                let _ = loaded.send_event(Do::Second(Said::Loaded(result)));
            },
            move |kind| {
                let _ = failed.send_event(Do::Second(Said::Failed(kind)));
            },
        )?;
        if photos {
            // Only the photos can be read there, and only by this page.
            unsafe {
                core.cast::<ICoreWebView2_3>()?
                    .SetVirtualHostNameToFolderMapping(
                        w!("photos.example"),
                        &HSTRING::from(self.folder.as_path()),
                        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
                    )?;
            }
        }
        Ok(Shown {
            view,
            window,
            _context: context,
            place,
            opened: false,
        })
    }

    /// With two monitors the mouse would wander off the website: it stays there while that is fullscreen and in front.
    /// Windows forgets it at every change of window, so it is said again and again.
    pub fn keep_mouse(&mut self, kiosk: &Kiosk) {
        let ours = || unsafe {
            let mut process = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process));
            process == std::process::id()
        };
        let keep = self.shown.is_some() && !self.hidden && kiosk.is_fullscreen() && ours();
        if keep {
            let mut place = RECT::default();
            unsafe {
                let window = HWND(kiosk.window().hwnd() as *mut _);
                if GetWindowRect(window, &mut place).is_ok() {
                    let _ = ClipCursor(Some(&place));
                }
            }
        } else if self.mouse_kept {
            free_mouse();
        }
        self.mouse_kept = keep;
    }
}

impl Drop for Second {
    fn drop(&mut self) {
        if self.mouse_kept {
            free_mouse();
        }
    }
}

fn free_mouse() {
    let _ = unsafe { ClipCursor(None) };
}

/// Looks into the folder now and then, on a thread of its own: it may be large, or on a slow stick.
fn watch_folder(folder: PathBuf, proxy: EventLoopProxy<Do>) {
    thread::spawn(move || {
        system::background_thread();
        let mut before = None;
        loop {
            let now = photos_in(&folder);
            if before.as_ref() != Some(&now) {
                if proxy
                    .send_event(Do::Second(Said::Photos(now.clone())))
                    .is_err()
                {
                    return;
                }
                before = Some(now);
            }
            thread::sleep(FOLDER);
        }
    });
}

/// Their addresses for the page, in the order File Explorer shows them. A changed photo has a new address.
fn photos_in(folder: &Path) -> Vec<String> {
    let mut found: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let kind = Path::new(&name).extension()?.to_str()?.to_ascii_lowercase();
            let about = entry.metadata().ok()?;
            let changed = about
                .modified()
                .ok()?
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |since| since.as_millis());
            (about.is_file() && KINDS.contains(&kind.as_str())).then_some((name, changed))
        })
        .collect();
    let wide = |name: &str| -> Vec<u16> {
        Path::new(name)
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect()
    };
    found.sort_by(|(a, _), (b, _)| {
        let (a, b) = (wide(a), wide(b));
        // SAFETY: both end with a zero and live until it returns.
        let order = unsafe {
            StrCmpLogicalW(
                windows::core::PCWSTR(a.as_ptr()),
                windows::core::PCWSTR(b.as_ptr()),
            )
        };
        order.cmp(&0)
    });
    found
        .into_iter()
        .map(|(name, changed)| format!("https://photos.example/{}?{changed}", in_address(&name)))
        .collect()
}

fn in_address(name: &str) -> String {
    name.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn watch_monitors(window: isize, proxy: EventLoopProxy<Do>) {
    // Lives as long as the program, like the window.
    let proxy = Box::leak(Box::new(proxy));
    unsafe {
        let window = HWND(window as *mut _);
        let _ = SetWindowSubclass(
            window,
            Some(messages),
            3,
            std::ptr::from_ref(proxy) as usize,
        );
    }
}

unsafe extern "system" fn messages(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    proxy: usize,
) -> LRESULT {
    if message == WM_DISPLAYCHANGE {
        // SAFETY: leaked in `watch_monitors`, so it is always there.
        let proxy = unsafe { &*(proxy as *const EventLoopProxy<Do>) };
        let _ = proxy.send_event(Do::Second(Said::Monitors));
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_come_in_the_order_people_see_them() {
        let dir = std::env::temp_dir().join(format!("kiosk-photos-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("folder.jpg")).unwrap();
        for name in [
            "10 menu.PNG",
            "2 café & tea.jpg",
            "1.webp",
            "notes.txt",
            "Thumbs.db",
            "a#b?.jpg".replace('?', "%").as_str(),
        ] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let photos = photos_in(&dir);
        let names: Vec<_> = photos
            .iter()
            .map(|url| url.split('?').next().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "https://photos.example/1.webp",
                "https://photos.example/2%20caf%C3%A9%20%26%20tea.jpg",
                "https://photos.example/10%20menu.PNG",
                "https://photos.example/a%23b%25.jpg",
            ]
        );
        assert_eq!(photos, photos_in(&dir), "nothing changed");
        let file = std::fs::File::options()
            .write(true)
            .open(dir.join("1.webp"))
            .unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(5))
            .unwrap();
        assert!(
            photos_in(&dir)[0].ends_with("?5000"),
            "another photo under the same name"
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(photos_in(&dir).is_empty(), "no folder is no photos");
    }
}
