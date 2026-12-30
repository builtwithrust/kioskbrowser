//! The window that asks for the website, the log folder and the second screen: before the first start, and later from the tray menu.
//! A page of our own in a webview: it brings up the touch keyboard, which a kiosk may have instead of a real one.

use std::path::{Path, PathBuf};
use std::thread;

use serde::Deserialize;
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::WindowEvent;
use tao::event_loop::{EventLoopProxy, EventLoopWindowTarget};
use tao::monitor::MonitorHandle;
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Icon, Window, WindowBuilder};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use wry::{WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

use crate::bar::{self, Bar};
use crate::kiosk::Do;
use crate::settings::{Browser, IdentifyAs, SecondScreen, Show, Transition};
use crate::{agent, screen, settings};

pub enum Said {
    /// By the page, as JSON.
    Page(String),
    /// Picked in the folder window.
    Folder(PathBuf),
}

/// What the page tells.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Wish {
    Save {
        url: String,
        identify_as: IdentifyAs,
        agent: String,
        log: String,
        logged: bool,
        only_xhr: bool,
        second: Second,
    },
    Browse,
    Close,
}

/// The second screen as the page tells it.
#[derive(Debug, Deserialize)]
struct Second {
    show: Show,
    photos: String,
    /// As typed.
    seconds: String,
    transition: Transition,
    website: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Open,
    Closed,
    /// The settings are in the file: start again.
    Saved,
}

pub struct Form {
    // In this order: the webview goes before its window.
    view: WebView,
    window: Window,
    bar: Bar,
    _context: WebContext,
    proxy: EventLoopProxy<Do>,
}

pub struct Now<'a> {
    pub url: &'a str,
    pub browser: &'a Browser,
    pub log: &'a Path,
    pub logged: bool,
    pub only_xhr: bool,
    pub second: &'a SecondScreen,
    pub home: &'a Path,
    /// Which must be the running webview's: one data folder allows one set of arguments.
    pub browser_args: String,
    pub data: PathBuf,
}

impl Form {
    /// `kiosk`: the window it belongs in front of. None: the program is not set up yet.
    pub fn open(
        target: &EventLoopWindowTarget<Do>,
        proxy: EventLoopProxy<Do>,
        now: Now<'_>,
        kiosk: Option<&Window>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut window = WindowBuilder::new()
            .with_title("Kiosk Browser")
            .with_window_icon(Icon::from_resource(1, None).ok())
            .with_inner_size(LogicalSize::new(640, 680 + bar::HEIGHT))
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_minimizable(false)
            .with_maximizable(false)
            .with_resizable(false)
            .with_visible(false);
        if let Some(kiosk) = kiosk {
            // Always in front of it, also when it fills the screen.
            window = window.with_owner_window(kiosk.hwnd());
        }
        let window = window.build(target)?;
        let bar = Bar::new(&window, "Kiosk Browser", false);
        let screen = kiosk
            .and_then(Window::current_monitor)
            .or_else(|| target.primary_monitor());
        in_the_middle(&window, screen);
        let mut context = WebContext::new(Some(now.data));
        let said = proxy.clone();
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_bounds(bar.below(&window))
            .with_background_color((0x16, 0x21, 0x3f, 255))
            .with_html(screen::form(
                now.url,
                (now.browser.identify_as, &now.browser.custom_agent),
                &now.log.to_string_lossy(),
                (now.logged, now.only_xhr),
                (
                    now.second,
                    &now.home.join(&now.second.photos).to_string_lossy(),
                ),
                kiosk.is_none(),
            ))
            .with_additional_browser_args(now.browser_args)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_devtools(false)
            // Nothing but our own page may talk to the program from here.
            .with_navigation_handler(|url| url.starts_with("about:") || url.starts_with("data:"))
            .with_ipc_handler(move |message| {
                let _ = said.send_event(Do::Form(Said::Page(message.into_body())));
            })
            .build_as_child(&window)?;
        window.set_visible(true);
        window.set_focus();
        let _ = view.focus();
        Ok(Self {
            view,
            window,
            bar,
            _context: context,
            proxy,
        })
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    /// About its own window.
    pub fn hear_window(&self, event: &WindowEvent<'_>) {
        self.bar.hear(event, &self.window, &self.view);
    }

    /// Does what was asked for. `file`: where the settings go.
    pub fn hear(&self, said: Said, file: &Path, home: &Path) -> Outcome {
        let wish = match said {
            Said::Folder(folder) => {
                self.tell("picked", &folder.to_string_lossy());
                return Outcome::Open;
            }
            Said::Page(text) => serde_json::from_str(&text),
        };
        match wish {
            Ok(Wish::Save {
                url,
                identify_as,
                agent,
                log,
                logged,
                only_xhr,
                second,
            }) => match save(
                &url,
                (identify_as, &agent),
                &log,
                (logged, only_xhr),
                &second,
                file,
                home,
            ) {
                Ok(()) => return Outcome::Saved,
                Err(why) => self.tell("failed", &why),
            },
            Ok(Wish::Browse) => self.browse(),
            Ok(Wish::Close) => return Outcome::Closed,
            Err(_) => {}
        }
        Outcome::Open
    }

    fn tell(&self, function: &str, text: &str) {
        let text = serde_json::Value::from(text);
        let _ = self.view.evaluate_script(&format!("{function}({text})"));
    }

    /// On a thread of its own: the kiosk behind it may be selling, and its log must go on.
    fn browse(&self) {
        let (owner, proxy) = (self.window.hwnd(), self.proxy.clone());
        thread::spawn(move || {
            if let Some(folder) = pick_folder(owner) {
                let _ = proxy.send_event(Do::Form(Said::Folder(folder)));
            }
        });
    }
}

pub fn in_the_middle(window: &Window, screen: Option<MonitorHandle>) {
    let Some(screen) = screen else { return };
    let (at, all, own) = (screen.position(), screen.size(), window.outer_size());
    let middle = |all: u32, own: u32| all.saturating_sub(own) as i32 / 2;
    window.set_outer_position(PhysicalPosition::new(
        at.x + middle(all.width, own.width),
        at.y + middle(all.height, own.height),
    ));
}

fn save(
    url: &str,
    (identify_as, agent): (IdentifyAs, &str),
    log: &str,
    (logged, only_xhr): (bool, bool),
    second: &Second,
    file: &Path,
    home: &Path,
) -> Result<(), String> {
    let url = settings::web_address(url)?;
    let agent = match agent::custom(agent) {
        Err(why) if identify_as == IdentifyAs::Custom => return Err(why),
        agent => agent.unwrap_or_default(),
    };
    let of_second = |why: String| format!("Second screen: {why}");
    // What is not going to be shown need not be right.
    let website = match settings::web_address(&second.website) {
        Err(why) if second.show == Show::Website => return Err(of_second(why)),
        website => website.unwrap_or_default(),
    };
    let seconds = match second.seconds.trim().parse::<u32>() {
        Ok(seconds @ 1..=86_400) => seconds,
        _ if second.show != Show::Photos => 10,
        _ => {
            return Err(of_second(
                "Type how many seconds a photo stays, from 1 to 86400".into(),
            ));
        }
    };
    let photos = settings::photo_folder(&second.photos, home, second.show == Show::Photos)
        .map_err(of_second)?;
    let log = settings::log_folder(log, home)?;
    let changes = [
        ("", "start_url", url.into()),
        ("browser", "identify_as", settings::word(identify_as).into()),
        ("browser", "custom_agent", agent.into()),
        ("log", "enabled", logged.into()),
        ("log", "only_xhr", only_xhr.into()),
        ("log", "dir", log.into()),
        ("second_screen", "show", settings::word(second.show).into()),
        ("second_screen", "photos", photos.into()),
        (
            "second_screen",
            "interval_seconds",
            i64::from(seconds).into(),
        ),
        (
            "second_screen",
            "transition",
            settings::word(second.transition).into(),
        ),
        ("second_screen", "website", website.into()),
    ];
    settings::save(file, &changes, true)
}

fn pick_folder(owner: isize) -> Option<PathBuf> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let picked = (|| {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            dialog.Show(Some(HWND(owner as *mut _)))?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let folder = PathBuf::from(String::from_utf16_lossy(name.as_wide()));
            CoTaskMemFree(Some(name.0.cast()));
            windows::core::Result::Ok(folder)
        })();
        CoUninitialize();
        picked.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: (IdentifyAs, &str) = (IdentifyAs::KioskBrowser, "");

    #[test]
    fn what_the_page_says_is_understood() {
        let text = r#"{"do":"save","url":"pos.test","identify_as":"safari_iphone","agent":"","log":"C:\\logs","logged":false,"only_xhr":true,"second":{"show":"photos","photos":"","seconds":"5","transition":"zoom_in","website":""}}"#;
        assert!(matches!(
            serde_json::from_str(text),
            Ok(Wish::Save { url, identify_as: IdentifyAs::SafariIphone, agent, log, logged: false, only_xhr: true, second })
                if url == "pos.test" && agent.is_empty() && log == r"C:\logs" && second.transition == Transition::ZoomIn
        ));
        assert!(matches!(
            serde_json::from_str(r#"{"do":"browse"}"#),
            Ok(Wish::Browse)
        ));
        assert!(serde_json::from_str::<Wish>(r#"{"do":"format"}"#).is_err());
    }

    fn second(show: Show, website: &str, seconds: &str) -> Second {
        Second {
            show,
            photos: String::new(),
            seconds: seconds.into(),
            transition: Transition::SlideRight,
            website: website.into(),
        }
    }

    #[test]
    fn the_second_screen_is_saved_as_chosen() {
        let home = std::env::temp_dir().join(format!("kiosk-second-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let file = home.join(settings::FILE);
        for (chosen, seconds) in [
            (second(Show::Photos, "half typed ", "7"), 7),
            (second(Show::Website, "menu.test", "x"), 10),
        ] {
            save("pos.test", OWN, "", (true, false), &chosen, &file, &home).unwrap();
            let saved = settings::read(&file).unwrap().second_screen;
            assert_eq!((saved.show, saved.interval_seconds), (chosen.show, seconds));
            assert_eq!(saved.transition, Transition::SlideRight);
            let website = if seconds == 7 {
                ""
            } else {
                "https://menu.test"
            };
            assert_eq!(saved.website, website);
        }
        assert!(home.join("photos").is_dir(), "made for the photos");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn the_browser_it_says_it_is_is_saved() {
        let home = std::env::temp_dir().join(format!("kiosk-agent-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let file = home.join(settings::FILE);
        let off = second(Show::Off, "", "");
        let save = |chosen| save("pos.test", chosen, "", (true, false), &off, &file, &home);
        assert!(save((IdentifyAs::Custom, " ")).is_err() && !file.exists());
        for (chosen, kept) in [
            ((IdentifyAs::Custom, " Till/2 "), "Till/2"),
            // Kept for when it is chosen again; dropped when it could never be used.
            ((IdentifyAs::Firefox, "Till/2"), "Till/2"),
            ((IdentifyAs::Chrome, "caf\u{e9}"), ""),
        ] {
            save(chosen).unwrap();
            let saved = settings::read(&file).unwrap().browser;
            assert_eq!(
                (saved.identify_as, saved.custom_agent.as_str()),
                (chosen.0, kept)
            );
        }
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn nothing_is_saved_when_something_is_wrong() {
        let home = std::env::temp_dir().join(format!("kiosk-form-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let file = home.join(settings::FILE);
        std::fs::write(home.join("taken"), "").unwrap();
        assert!(
            save(
                "no address",
                OWN,
                "",
                (true, false),
                &second(Show::Off, "", ""),
                &file,
                &home
            )
            .is_err()
        );
        assert!(
            save(
                "pos.test",
                OWN,
                "taken",
                (true, false),
                &second(Show::Off, "", ""),
                &file,
                &home
            )
            .is_err()
        );
        for wrong in [
            second(Show::Website, "", "5"),
            second(Show::Photos, "", "0"),
            second(Show::Photos, "", "soon"),
        ] {
            let why = save("pos.test", OWN, "", (true, false), &wrong, &file, &home).unwrap_err();
            assert!(why.starts_with("Second screen"), "{why}");
        }
        assert!(!file.exists());
        for logged in [true, false, true] {
            save(
                "pos.test",
                OWN,
                "",
                (logged, !logged),
                &second(Show::Off, "", ""),
                &file,
                &home,
            )
            .unwrap();
            let log = settings::read(&file).unwrap().log;
            assert_eq!((log.enabled, log.only_xhr), (logged, !logged));
        }
        let _ = std::fs::remove_dir_all(home);
    }
}
