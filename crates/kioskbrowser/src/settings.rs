//! `kioskbrowser.toml` and the command line. Only `start_url` is required. A word that is not a setting is an
//! error, so a typing mistake shows at once and not months later.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Item, TableLike, Value};

use crate::agent;

pub const FILE: &str = "kioskbrowser.toml";

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub start_url: String,
    /// Empty: the Windows computer name.
    pub kiosk_name: String,
    /// Start with Windows. Looked after at every start: a missing entry is added.
    pub startup: bool,
    pub window: Window,
    pub second_screen: SecondScreen,
    pub browser: Browser,
    pub log: LogSettings,
}

/// What the second monitor shows. The website is on the other one.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecondScreen {
    pub show: Show,
    /// The folder.
    pub photos: PathBuf,
    pub interval_seconds: u64,
    pub transition: Transition,
    pub website: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    Off,
    Photos,
    Website,
}

/// How a photo takes the place of the one before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Transition {
    None,
    Fade,
    ZoomIn,
    ZoomOut,
    SlideLeft,
    SlideRight,
}

/// Its name in the settings file and in our pages.
pub fn word(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(word)) => word,
        _ => String::new(),
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Window {
    pub fullscreen: bool,
    /// 0 is the main one.
    pub monitor: usize,
    pub exit_hotkey: String,
    pub fullscreen_hotkey: String,
    /// The icon in the system tray, with its menu.
    pub tray: bool,
    pub theme: Theme,
}

/// Of the menus, and what websites are told. Our own windows are always navy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// As Windows, also when that changes.
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Browser {
    /// Which browser websites are told it is.
    pub identify_as: IdentifyAs,
    /// The agent text for `identify_as = "custom"`.
    pub custom_agent: String,
    /// Where the page may go: `pay.example.com`, `*.example.com`. Empty: anywhere.
    pub allowed_hosts: Vec<String>,
    /// What visitors may use after all.
    pub allow: Vec<Feature>,
    pub allow_permissions: Vec<Permission>,
    pub clear_data_on_start: bool,
    /// How often a site that cannot be reached is tried again.
    pub retry_seconds: u64,
    /// `03:00`: the start page is loaded anew each day. Empty: never.
    pub daily_reload_at: String,
    /// Passed to WebView2 as they are.
    pub extra_browser_args: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentifyAs {
    KioskBrowser,
    Edge,
    Chrome,
    Firefox,
    SafariMac,
    ChromeAndroid,
    SafariIphone,
    Custom,
}

/// Off unless listed in `allow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    ContextMenu,
    Devtools,
    ShortcutKeys,
    Zoom,
    Swipe,
    Downloads,
    Autofill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Camera,
    Microphone,
    Location,
    Notifications,
    ClipboardRead,
    Sensors,
    Other,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogSettings {
    /// The network log. The events log is always written.
    pub enabled: bool,
    /// Only calls by script, live messages and what sends something; no pages, scripts, styles, pictures or fonts.
    pub only_xhr: bool,
    pub dir: PathBuf,
    pub compress_closed_days: bool,
    pub max_day_mb: u64,
    pub min_free_mb: u64,
    pub pending_after_seconds: u64,
    pub console_errors: bool,
    pub bodies: bool,
    pub body_urls: Vec<String>,
    pub max_body_kb: usize,
    pub redact_headers: Vec<String>,
    pub redact_fields: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            start_url: String::new(),
            kiosk_name: String::new(),
            startup: true,
            window: Window::default(),
            second_screen: SecondScreen::default(),
            browser: Browser::default(),
            log: LogSettings::default(),
        }
    }
}

impl Default for SecondScreen {
    fn default() -> Self {
        Self {
            show: Show::Off,
            photos: "photos".into(),
            interval_seconds: 10,
            transition: Transition::Fade,
            website: String::new(),
        }
    }
}

impl SecondScreen {
    /// How long a photo stays: from a second to a day.
    pub fn interval(&self) -> u64 {
        self.interval_seconds.clamp(1, 24 * 60 * 60)
    }
}

impl Default for Window {
    fn default() -> Self {
        Self {
            fullscreen: true,
            monitor: 0,
            exit_hotkey: "Ctrl+Alt+Shift+Q".into(),
            fullscreen_hotkey: "F11".into(),
            tray: true,
            theme: Theme::System,
        }
    }
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            identify_as: IdentifyAs::KioskBrowser,
            custom_agent: String::new(),
            allowed_hosts: Vec::new(),
            allow: Vec::new(),
            allow_permissions: Vec::new(),
            clear_data_on_start: false,
            retry_seconds: 10,
            daily_reload_at: String::new(),
            extra_browser_args: String::new(),
        }
    }
}

impl Browser {
    /// Hour and minute of the daily reload.
    pub fn reload_at(&self) -> Result<Option<(u8, u8)>, String> {
        if self.daily_reload_at.is_empty() {
            return Ok(None);
        }
        self.daily_reload_at
            .split_once(':')
            .and_then(|(hour, minute)| Some((hour.parse().ok()?, minute.parse().ok()?)))
            .filter(|(hour, minute)| *hour < 24 && *minute < 60)
            .map(Some)
            .ok_or(format!(
                "daily_reload_at must be a time like \"03:00\", it is \"{}\"",
                self.daily_reload_at
            ))
    }
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            only_xhr: false,
            dir: "logs".into(),
            compress_closed_days: true,
            max_day_mb: 500,
            min_free_mb: 200,
            pending_after_seconds: 30,
            console_errors: true,
            bodies: true,
            body_urls: Vec::new(),
            max_body_kb: 256,
            redact_headers: Vec::new(),
            redact_fields: Vec::new(),
        }
    }
}

/// The command line.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub config: Option<PathBuf>,
    pub url: Option<String>,
    pub windowed: bool,
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            match arg.as_str() {
                "--config" => options.config = Some(value()?.into()),
                "--url" => options.url = Some(value()?),
                "--windowed" => options.windowed = true,
                _ => return Err(format!("unknown option {arg}")),
            }
        }
        Ok(options)
    }
}

/// The settings file that should be there, when there is none and no address was given either: the program was only
/// opened, not set up. A file with a mistake in it is something else: that is a kiosk, and it stays locked.
pub fn missing(options: &Options, home: &Path) -> Option<PathBuf> {
    let path = options.config.clone().unwrap_or_else(|| home.join(FILE));
    let there = path.try_exists().unwrap_or(true);
    (!there && options.url.is_none()).then_some(path)
}

/// One setting to put into the file: `window` for what stands under `[window]`, empty for the top; name; value.
pub type Change<'a> = (&'a str, &'a str, Value);

/// A new file: the defaults people ask about stand in it, to be seen and changed.
const NEW: &str = r#"# Kiosk Browser. The website, the log folder and the second screen can be changed from the icon in the system tray.
start_url = ""
startup = true

[window]
fullscreen = true

[log]
enabled = true
only_xhr = false
dir = "logs"
"#;

/// Puts what somebody chose into the file. The rest stays as it was, comments too. `create`: also without a file.
pub fn save(path: &Path, changes: &[Change<'_>], create: bool) -> Result<(), String> {
    let failed = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
    let old = match std::fs::read_to_string(path) {
        Err(error) if create && error.kind() == std::io::ErrorKind::NotFound => NEW.to_owned(),
        text => text.map_err(|error| failed(&error))?,
    };
    let mut new = old.clone();
    for change in changes {
        new = with(&new, change).map_err(|error| failed(&error))?;
    }
    if new == old {
        return Ok(());
    }
    // Whole or not at all: a kiosk that loses power now must still find its settings.
    let working = path.with_extension("toml.tmp");
    let written = std::fs::File::create(&working)
        .and_then(|mut file| {
            file.write_all(new.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&working, path));
    written.map_err(|error| {
        let _ = std::fs::remove_file(&working);
        failed(&error)
    })
}

fn with(text: &str, (table, name, new): &Change<'_>) -> Result<String, String> {
    let bare = text.trim_start_matches('\u{feff}');
    let mark = &text[..text.len() - bare.len()];
    let mut file: DocumentMut = bare.parse().map_err(|error| format!("{error}"))?;
    let place: &mut dyn TableLike = if table.is_empty() {
        file.as_table_mut()
    } else {
        file.entry(table)
            .or_insert_with(toml_edit::table)
            .as_table_like_mut()
            .ok_or_else(|| format!("{table} is not a table"))?
    };
    match place.get_mut(name).and_then(Item::as_value_mut) {
        Some(old)
            if old.as_bool() == new.as_bool()
                && old.as_str() == new.as_str()
                && old.as_integer() == new.as_integer() =>
        {
            return Ok(text.to_owned());
        }
        Some(old) => {
            // The comment behind it belongs to the old value.
            let around = old.decor().clone();
            *old = new.clone();
            *old.decor_mut() = around;
        }
        None => {
            place.insert(name, toml_edit::value(new.clone()));
        }
    }
    let mut out = file.to_string();
    if text.contains("\r\n") {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    Ok(format!("{mark}{out}"))
}

/// What somebody typed as the website, made into an address that works. `www.example.com` is enough.
pub fn web_address(text: &str) -> Result<String, String> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://").unwrap_or(("https", text));
    let scheme = scheme.to_ascii_lowercase();
    if rest.is_empty() || rest.starts_with(['/', '?', '#', ':']) {
        return Err("Type the address of the website, like https://www.example.com".into());
    }
    if !matches!(scheme.as_str(), "https" | "http") {
        return Err("The address must begin with https:// or http://".into());
    }
    if rest.contains(|c: char| c.is_whitespace() || c == '\\') {
        return Err("The address can't have spaces or backslashes in it".into());
    }
    Ok(format!("{scheme}://{rest}"))
}

/// What somebody typed or picked as the log folder, as it goes into the file. Makes the folder and tries it out:
/// a log that can't be written must show now, not after the first dispute.
pub fn log_folder(text: &str, home: &Path) -> Result<String, String> {
    let text = text.trim().trim_matches('"');
    let usual = LogSettings::default().dir;
    let folder = home.join(if text.is_empty() {
        usual.as_path()
    } else {
        Path::new(text)
    });
    let trial = folder.join(format!("kioskbrowser-{}.tmp", std::process::id()));
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&trial, "trial"))
        .and_then(|()| std::fs::remove_file(&trial))
        .map_err(|error| format!("Can't write logs to {}: {error}", folder.display()))?;
    Ok(kept(folder, usual, home))
}

/// What somebody typed or picked as the photo folder, as it goes into the file. `make`: it is going to be used.
pub fn photo_folder(text: &str, home: &Path, make: bool) -> Result<String, String> {
    let text = text.trim().trim_matches('"');
    let usual = SecondScreen::default().photos;
    let folder = home.join(if text.is_empty() {
        usual.as_path()
    } else {
        Path::new(text)
    });
    if make {
        std::fs::create_dir_all(&folder)
            .and_then(|()| std::fs::read_dir(&folder))
            .map_err(|error| {
                format!("Can't open the photo folder {}: {error}", folder.display())
            })?;
    }
    Ok(kept(folder, usual, home))
}

/// Beside the program a folder moves along with it.
fn kept(folder: PathBuf, usual: PathBuf, home: &Path) -> String {
    let kept = if folder == home.join(&usual) {
        usual
    } else {
        folder
    };
    kept.to_string_lossy().into_owned()
}

/// What the file says, complete or not.
pub fn read(path: &Path) -> Result<Settings, String> {
    let shown = path.display();
    let text = std::fs::read_to_string(path).map_err(|error| format!("{shown}: {error}"))?;
    // Notepad can put a mark in front that is not part of the text.
    toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|error| format!("{shown}: {error}"))
}

/// The settings to run with: the file beside the program, then the command line over it.
pub fn load(options: &Options, home: &Path) -> Result<Settings, String> {
    let path = options.config.clone().unwrap_or_else(|| home.join(FILE));
    let shown = path.display();
    // An address on the command line is enough for a try.
    let bare = options.url.is_some() && options.config.is_none() && !path.exists();
    let mut settings = if bare {
        // Only a try: it must not take the place of the real one in the startup list.
        Settings {
            startup: false,
            ..Settings::default()
        }
    } else {
        read(&path)?
    };
    if let Some(url) = &options.url {
        settings.start_url.clone_from(url);
    }
    if options.windowed {
        settings.window.fullscreen = false;
    }
    if settings.start_url.is_empty() {
        return Err(format!(
            "{shown}: start_url is missing. Example: start_url = \"https://www.example.com\""
        ));
    }
    if !["http://", "https://"]
        .iter()
        .any(|start| settings.start_url.starts_with(start))
    {
        return Err(format!(
            "start_url must begin with https:// or http://, it is \"{}\"",
            settings.start_url
        ));
    }
    settings.browser.reload_at()?;
    if settings.browser.identify_as == IdentifyAs::Custom {
        agent::custom(&settings.browser.custom_agent)
            .map_err(|why| format!("custom_agent: {why}"))?;
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str, args: &[&str]) -> Result<Settings, String> {
        let dir = std::env::temp_dir().join(format!(
            "kiosk-settings-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        let _ = std::fs::remove_file(&file);
        if !text.is_empty() {
            std::fs::write(&file, text).unwrap();
        }
        let options = Options::parse(args.iter().map(|arg| (*arg).to_owned())).unwrap();
        let settings = load(&options, &dir);
        let _ = std::fs::remove_dir_all(dir);
        settings
    }

    #[test]
    fn an_address_is_enough() {
        let settings = read("\u{feff}start_url = \"https://pos.test\"", &[]).unwrap();
        assert!(
            settings.window.fullscreen && settings.log.bodies && settings.browser.allow.is_empty()
        );
        assert_eq!(settings.window.exit_hotkey, "Ctrl+Alt+Shift+Q");
        assert_eq!(settings.log.max_body_kb, 256);
    }

    #[test]
    fn the_example_file_says_what_is_the_default() {
        let example: Settings =
            toml::from_str(include_str!("../../../kioskbrowser.example.toml")).unwrap();
        let usual = format!("{:?}", Settings::default());
        assert_eq!(format!("{example:?}"), usual);
        let new: Settings = toml::from_str(NEW).unwrap();
        assert_eq!(format!("{new:?}"), usual, "a new file says the same");
    }

    #[test]
    fn the_defaults() {
        let settings = Settings::default();
        assert!(settings.startup && settings.window.fullscreen);
        assert_eq!(settings.log.dir, Path::new("logs"));
        assert_eq!(settings.start_url, "");
        let file = |text: &str| read(&format!("start_url = \"https://a\"\n{text}"), &[]).unwrap();
        assert!(file("").startup && !file("startup = false").startup);
        let tried = read("", &["--url", "http://localhost:1/"]).unwrap();
        assert!(!tried.startup, "only a try");
    }

    #[test]
    fn the_readme_says_what_the_program_does() {
        let readme = include_str!("../../../README.txt").replace("\r\n", "\n");
        let usual = Settings::default();
        let keys = usual.window.exit_hotkey.replace('+', " + ");
        assert!(readme.contains(&keys) && readme.contains(&usual.window.fullscreen_hotkey));
        let logs = format!("\"{}\", beside", usual.log.dir.display());
        assert!(readme.contains(&logs), "{logs}");
        // Its settings, as somebody would put them in.
        let part = readme.split("Some useful ones:").nth(1).unwrap();
        let part = part.split("Lines like").next().unwrap();
        let lines = part
            .lines()
            .map(|line| line.trim().split("  ").next().unwrap());
        let text: Vec<_> = lines
            .filter(|line| line.starts_with('[') || line.contains(" = "))
            .collect();
        assert_eq!(text.len(), 9);
        let settings: Settings = toml::from_str(&text.join("\n")).unwrap();
        assert_eq!(settings.kiosk_name, "Lobby 2");
        assert!(settings.browser.reload_at().unwrap().is_some());
    }

    #[test]
    fn a_switch_is_saved_and_nothing_else_changes() {
        let text = "\u{feff}# our kiosk\r\nstart_url = \"https://pos.test\" # the shop\r\n\r\n[window]\r\nfullscreen = true   # fills it\r\nmonitor = 0\r\n";
        assert_eq!(
            with(text, &("window", "fullscreen", false.into())).unwrap(),
            text.replace("fullscreen = true ", "fullscreen = false ")
        );
        assert_eq!(
            with(text, &("window", "fullscreen", true.into())).unwrap(),
            text
        );
        let added = with(text, &("", "startup", true.into())).unwrap();
        assert_eq!(
            added,
            text.replace("# the shop\r\n", "# the shop\r\nstartup = true\r\n")
        );
        let bare = "start_url = \"https://pos.test\"\n";
        assert_eq!(
            with(bare, &("window", "fullscreen", false.into())).unwrap(),
            format!("{bare}\n[window]\nfullscreen = false\n")
        );
        assert!(with("a mistake", &("", "startup", true.into())).is_err());

        let dir = std::env::temp_dir().join(format!("kiosk-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        assert!(
            save(&file, &[("", "startup", true.into())], false).is_err(),
            "no file made up"
        );
        assert!(!file.exists());
        std::fs::write(&file, bare).unwrap();
        let changes = [
            ("", "startup", true.into()),
            ("window", "fullscreen", false.into()),
        ];
        save(&file, &changes, false).unwrap();
        let settings = super::read(&file).unwrap();
        assert!(settings.startup && !settings.window.fullscreen);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no leftovers");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_first_settings_are_made_from_what_was_typed() {
        let home = std::env::temp_dir().join(format!("kiosk-first-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let url = web_address(" pos.test/shop?till=3 ").unwrap();
        let logs = log_folder(&format!("\"{}\"", home.join("my logs").display()), &home).unwrap();
        let changes = [("", "start_url", url.into()), ("log", "dir", logs.into())];
        save(&home.join(FILE), &changes, true).unwrap();
        let settings = load(&Options::default(), &home).unwrap();
        assert_eq!(settings.start_url, "https://pos.test/shop?till=3");
        assert_eq!(settings.log.dir, home.join("my logs"));
        assert!(settings.window.fullscreen, "the rest as usual");
        let text = std::fs::read_to_string(home.join(FILE)).unwrap();
        assert!(text.contains("\nstartup = true\n") && text.contains("\nfullscreen = true\n"));

        for usual in ["", "logs", "./logs", &home.join("logs").to_string_lossy()] {
            assert_eq!(log_folder(usual, &home).unwrap(), "logs");
        }
        std::fs::write(home.join("a file"), "").unwrap();
        assert!(log_folder("a file", &home).unwrap_err().contains("a file"));
        assert_eq!(
            std::fs::read_dir(home.join("logs")).unwrap().count(),
            0,
            "no leftovers"
        );
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn the_theme_is_that_of_windows_until_somebody_chooses() {
        let file = |text: &str| {
            let text = format!("start_url = \"https://a\"\n[window]\n{text}");
            read(&text, &[]).map(|settings| settings.window.theme)
        };
        assert_eq!(file("").unwrap(), Theme::System);
        assert!(file("theme = \"pink\"").unwrap_err().contains("pink"));
        for theme in [Theme::System, Theme::Light, Theme::Dark] {
            let old = "start_url = \"https://a\"\n[window]\ntheme = \"\" # ours\n";
            let new = with(old, &("window", "theme", word(theme).into())).unwrap();
            assert!(new.ends_with(" # ours\n"), "{new}");
            assert_eq!(read(&new, &[]).unwrap().window.theme, theme);
        }
    }

    #[test]
    fn the_second_screen_is_off_until_somebody_sets_it() {
        let file = |text: &str| {
            let text = format!("start_url = \"https://a\"\n[second_screen]\n{text}");
            read(&text, &[]).map(|settings| settings.second_screen)
        };
        let usual = file("").unwrap();
        assert_eq!(
            (usual.show, usual.transition),
            (Show::Off, Transition::Fade)
        );
        assert_eq!((usual.interval(), usual.photos), (10, "photos".into()));
        let set =
            file("show = \"photos\"\ntransition = \"slide_left\"\ninterval_seconds = 0").unwrap();
        assert_eq!(
            (set.show, set.transition),
            (Show::Photos, Transition::SlideLeft)
        );
        assert_eq!(set.interval(), 1, "never without a pause");
        assert!(file("transition = \"spin\"").unwrap_err().contains("spin"));
        assert_eq!(word(Transition::ZoomOut), "zoom_out");
    }

    #[test]
    fn a_number_is_saved() {
        let text = "start_url = \"https://a\"\n[second_screen]\ninterval_seconds = 10 # slow\n";
        let change =
            |to: i64| with(text, &("second_screen", "interval_seconds", to.into())).unwrap();
        assert_eq!(change(4), text.replace("10", "4"));
        assert_eq!(change(10), text);
    }

    #[test]
    fn the_photo_folder_is_made_when_it_is_used() {
        let home = std::env::temp_dir().join(format!("kiosk-photo-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        assert_eq!(photo_folder("", &home, false).unwrap(), "photos");
        assert!(!home.join("photos").exists());
        let full = home.join("photos").to_string_lossy().into_owned();
        assert_eq!(photo_folder(&full, &home, true).unwrap(), "photos");
        assert!(home.join("photos").exists());
        std::fs::write(home.join("a file"), "").unwrap();
        assert!(
            photo_folder("a file", &home, true)
                .unwrap_err()
                .contains("a file")
        );
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn addresses_people_type() {
        for (typed, meant) in [
            ("https://pos.test", "https://pos.test"),
            ("HTTP://10.0.0.5:8080/a", "http://10.0.0.5:8080/a"),
            ("localhost:5000", "https://localhost:5000"),
        ] {
            assert_eq!(web_address(typed).unwrap(), meant);
        }
        for wrong in [
            "",
            "https://",
            "ftp://a",
            "my shop",
            "C:\\pos",
            "file:///c:/a",
        ] {
            assert!(web_address(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_network_log_is_on_unless_turned_off() {
        let log = |text: &str| {
            let text = format!("start_url = \"https://pos.test\"\n[log]\n{text}");
            read(&text, &[]).unwrap().log.enabled
        };
        assert!(log("") && log("enabled = true") && !log("enabled = false"));
    }

    #[test]
    fn the_command_line_wins() {
        let settings = read(
            "start_url = \"https://pos.test\"",
            &["--url", "http://localhost:1/", "--windowed"],
        )
        .unwrap();
        assert_eq!(settings.start_url, "http://localhost:1/");
        assert!(!settings.window.fullscreen);
        assert!(
            read("", &["--url", "http://localhost:1/"]).is_ok(),
            "no file needed then"
        );
    }

    #[test]
    fn only_a_missing_file_counts_as_not_set_up() {
        let home = std::env::temp_dir().join(format!("kiosk-missing-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let options = |args: &[&str]| Options::parse(args.iter().map(|a| (*a).to_owned())).unwrap();
        assert_eq!(missing(&options(&[]), &home), Some(home.join(FILE)));
        assert_eq!(missing(&options(&["--url", "http://a"]), &home), None);
        std::fs::write(home.join(FILE), "a mistake").unwrap();
        assert_eq!(missing(&options(&[]), &home), None, "a kiosk: stays locked");
        assert!(missing(&options(&["--config", "Z:/no/such.toml"]), &home).is_some());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn mistakes_are_named() {
        for (text, says) in [
            ("", FILE),
            ("[window]\nfullscreen = true", "start_url is missing"),
            ("start_url = \"pos.test\"", "must begin with"),
            (
                "start_url = \"https://a\"\n[window]\nfulscreen = true",
                "fulscreen",
            ),
            (
                "start_url = \"https://a\"\n[browser]\nallow = [\"printing\"]",
                "printing",
            ),
            ("start_url = https://a", "line 1"),
            (
                "start_url = \"https://a\"\n[browser]\ndaily_reload_at = \"24:00\"",
                "24:00",
            ),
            (
                "start_url = \"https://a\"\n[browser]\nidentify_as = \"custom\"",
                "custom_agent",
            ),
            (
                "start_url = \"https://a\"\n[browser]\nidentify_as = \"opera\"",
                "opera",
            ),
        ] {
            let error = read(text, &[]).unwrap_err();
            assert!(error.contains(says), "{error}");
        }
        assert!(
            Options::parse(["--url".to_owned()])
                .unwrap_err()
                .contains("needs a value")
        );
        assert!(
            Options::parse(["--kiosk".to_owned()])
                .unwrap_err()
                .contains("--kiosk")
        );
    }
}
