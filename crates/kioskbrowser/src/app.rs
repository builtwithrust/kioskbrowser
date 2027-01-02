//! The window with the website in it, and the log beside it.

use std::cell::{Cell, OnceCell};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use netlog::{Folder, Handle, Level, Log, Redactor, Rules};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy};
use tao::monitor::MonitorHandle;
use tao::platform::windows::{
    EventLoopBuilderExtWindows, IconExtWindows, WindowBuilderExtWindows, WindowExtWindows,
};
use tao::window::{Icon, WindowBuilder};

use crate::about::About;
use crate::form::{Form, Now, Outcome};
use crate::instance::Only;
use crate::keeper::Repair;
use crate::kiosk::{Do, Kiosk, browser_args};
use crate::second::Second;
use crate::settings::{self, LogSettings, Options, Settings};
use crate::startup::Startup;
use crate::tray::{Item, Tray};
use crate::{hotkey, system};

const EXIT: i32 = 1;
const FULLSCREEN: i32 = 2;

/// Shows the website until the program is told to stop.
pub fn run(args: Vec<String>) -> Result<(), Box<dyn Error>> {
    let exe = std::env::current_exe()?;
    let home = exe.parent().ok_or("the program has no folder")?.to_owned();
    // The name is another one only for `tools/check.py`, which runs several at once and beside a real one.
    let trial = std::env::var("KIOSKBROWSER_INSTANCE").ok();
    let only = Only::take(trial.as_deref().unwrap_or("kioskbrowser"))?;
    // Windows 11 brings it along; on Windows 10 it can be missing, and then there would only be an empty window.
    if wry::webview_version().is_err() {
        system::ask_for_webview();
        return Ok(());
    }
    let startup = Rc::new(Startup::new(&exe, &args, trial.as_deref()));

    let mut builder = EventLoopBuilder::<Do>::with_user_event();
    let hook: Rc<OnceCell<EventLoopProxy<Do>>> = Rc::default();
    let proxy = Rc::clone(&hook);
    builder.with_msg_hook(move |message| {
        // SAFETY: tao hands over the message it is about to dispatch.
        let id = unsafe { hotkey::pressed(message) };
        id.zip(proxy.get())
            .is_some_and(|(id, proxy)| proxy.send_event(Do::Pressed(id)).is_ok())
    });
    let event_loop = builder.build();
    let _ = hook.set(event_loop.create_proxy());
    let newer = event_loop.create_proxy();
    only.when_replaced(move || {
        let _ = newer.send_event(Do::Leave);
    });

    // Wrong settings are shown on the screen: nobody at a kiosk sees anything else.
    let options = Options::parse(args.clone());
    let missing = options
        .as_ref()
        .ok()
        .and_then(|options| settings::missing(options, &home));
    // Tried with an address on the command line there may be no file: nothing to save then.
    let place = options
        .as_ref()
        .ok()
        .and_then(|options| options.config.clone())
        .unwrap_or_else(|| home.join(settings::FILE));
    let file = place.exists().then(|| place.clone());
    if let Some(file) = missing {
        // The defaults hold already. No log yet: if this fails, the next start tries again and logs it.
        if Settings::default().startup && !startup.is_on() {
            let _ = startup.set(true);
        }
        return first_time(event_loop, only, exe, args, home, file);
    }
    let loaded = options.and_then(|options| settings::load(&options, &home));
    let (settings, problem) = match loaded {
        Ok(settings) => (settings, None),
        // What the file says about startup is not known: leave that as it is.
        Err(problem) => {
            let usual = Settings {
                startup: false,
                ..Settings::default()
            };
            (usual, Some(problem))
        }
    };
    let kiosk = match settings.kiosk_name.as_str() {
        "" => std::env::var("COMPUTERNAME").unwrap_or_default(),
        name => name.to_owned(),
    };
    let log = start_log(&settings.log, &home, &kiosk, event_loop.create_proxy());
    let events = log.handle();
    events.event(
        Level::Info,
        format!(
            "start version={} kiosk=\"{kiosk}\" settings={settings:?}",
            env!("CARGO_PKG_VERSION")
        ),
    );
    let says = system::identity(&settings.browser)
        .map_or("what extra_browser_args says".to_owned(), |identity| {
            identity.agent
        });
    events.event(
        Level::Info,
        format!(
            "identifies as={} agent=\"{says}\"",
            settings::word(settings.browser.identify_as)
        ),
    );
    if let Some(problem) = &problem {
        events.event(Level::Error, format!("settings not usable {problem}"));
    }
    if !settings.log.enabled {
        events.event(
            Level::Warn,
            "network log off by the settings, no request will be logged",
        );
    } else if settings.log.only_xhr {
        events.event(
            Level::Info,
            "network log limited by the settings to calls, live messages and what is sent",
        );
    }

    for (id, text) in [
        (EXIT, &settings.window.exit_hotkey),
        (FULLSCREEN, &settings.window.fullscreen_hotkey),
    ] {
        let taken = hotkey::parse(text).and_then(|keys| match keys {
            Some(keys) => {
                hotkey::register(id, keys).map_err(|error| format!("hotkey \"{text}\": {error}"))
            }
            None => Ok(()),
        });
        if let Err(error) = taken {
            events.event(Level::Error, error);
        }
    }

    let monitor = monitor(&event_loop, settings.window.monitor);
    if monitor.is_none() {
        events.event(
            Level::Warn,
            format!("no monitor {}, using the main one", settings.window.monitor),
        );
    }
    let monitor = monitor.or_else(|| event_loop.primary_monitor());
    let icon = Icon::from_resource(1, None).ok();
    let window = WindowBuilder::new()
        .with_title("Kiosk Browser")
        .with_window_icon(icon)
        // The bar is drawn by the program (`bar.rs`).
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_visible(false)
        .build(&event_loop)?;

    if settings.startup && !startup.is_on() {
        set_startup(&startup, true, &events);
    }
    let theme = Rc::new(Cell::new(settings.window.theme));
    // Also the menu of the title bar, which there is without the tray.
    system::menus(theme.get());
    let tray = settings.window.tray.then(|| {
        let (ticked, chosen) = (Rc::clone(&startup), event_loop.create_proxy());
        let theme = Rc::clone(&theme);
        Tray::new(
            window.hwnd(),
            &settings.window.fullscreen_hotkey,
            move || ticked.is_on(),
            move || theme.get(),
            move |item| {
                let _ = chosen.send_event(Do::Chosen(item));
            },
        )
    });

    let data = home.join("data");
    if settings.browser.clear_data_on_start
        && let Err(error) = std::fs::remove_dir_all(&data)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        events.event(
            Level::Error,
            format!("old browser data not cleared error=\"{error}\""),
        );
    }
    let now = settings.clone();
    let mut kiosk = Kiosk::new(
        settings,
        problem,
        window,
        monitor,
        data,
        events.clone(),
        event_loop.create_proxy(),
    );

    let mut second = Second::new(
        &now.second_screen,
        &home,
        &now.browser,
        trial.is_some(),
        kiosk.window(),
        events.clone(),
        event_loop.create_proxy(),
    );

    let mut running = Some((log, only, tray));
    let mut restart = false;
    let keys = hotkey::parse(&now.window.fullscreen_hotkey).ok().flatten();
    let fullscreen_key = move |on: bool| {
        hotkey::unregister(FULLSCREEN);
        if let Some(keys) = keys.filter(|_| on) {
            // Taken by another program by now: the menu still does it.
            let _ = hotkey::register(FULLSCREEN, keys);
        }
    };
    let log_saved = events.clone();
    let save = move |table: &str, name: &str, value: toml_edit::Value| {
        if let Some(Err(error)) = file
            .as_ref()
            .map(|file| settings::save(file, &[(table, name, value.clone())], false))
        {
            log_saved.event(
                Level::Error,
                format!("setting not saved {name}={value} error=\"{error}\""),
            );
        }
    };
    let asks = event_loop.create_proxy();
    let (mut form, mut args): (Option<Form>, _) = (None, args);
    let mut about: Option<About> = None;
    event_loop.run(move |event, target, flow| {
        if let Event::WindowEvent {
            window_id, event, ..
        } = &event
        {
            if *window_id == kiosk.window().id() {
                kiosk.hear(event);
            } else if let Some(form) = form
                .as_ref()
                .filter(|form| form.window().id() == *window_id)
            {
                form.hear_window(event);
            } else if let Some(about) = about
                .as_ref()
                .filter(|about| about.window().id() == *window_id)
            {
                about.hear(event);
            }
        }
        match event {
            Event::UserEvent(Do::Open) => kiosk.start_page(),
            Event::UserEvent(Do::Go(url)) => kiosk.go(&url),
            Event::UserEvent(Do::Ask(ask)) => kiosk.ask(ask),
            Event::UserEvent(Do::Loaded(result)) => kiosk.loaded(result),
            Event::UserEvent(Do::Second(said)) => {
                if let Some(second) = &mut second {
                    second.hear(said);
                }
            }
            Event::UserEvent(Do::Failed(kind)) => {
                if kiosk.failed(kind) == Some(Repair::Restart) {
                    restart = true;
                    *flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(Do::Pressed(EXIT)) => {
                events.event(Level::Info, "exit hotkey");
                *flow = ControlFlow::Exit;
            }
            // The keys are for now only: the next start is as the settings say.
            Event::UserEvent(Do::Pressed(_)) => {
                kiosk.toggle_fullscreen();
            }
            Event::UserEvent(Do::Chosen(Item::Fullscreen)) => {
                let on = kiosk.toggle_fullscreen();
                fullscreen_key(true);
                save("window", "fullscreen", on.into());
            }
            Event::UserEvent(Do::Chosen(Item::Startup)) => {
                let on = !startup.is_on();
                if set_startup(&startup, on, &events) {
                    save("", "startup", on.into());
                }
            }
            Event::UserEvent(Do::Chosen(Item::Settings)) => {
                if let Some(form) = &form {
                    form.window().set_focus();
                } else {
                    let now = Now {
                        url: &now.start_url,
                        browser: &now.browser,
                        log: &home.join(&now.log.dir),
                        logged: now.log.enabled,
                        only_xhr: now.log.only_xhr,
                        second: &now.second_screen,
                        home: &home,
                        browser_args: browser_args(&now.browser),
                        data: home.join("data"),
                    };
                    match Form::open(target, asks.clone(), now, Some(kiosk.window())) {
                        Ok(opened) => form = Some(opened),
                        Err(error) => events.event(
                            Level::Error,
                            format!("settings window not opened error=\"{error}\""),
                        ),
                    }
                }
            }
            Event::UserEvent(Do::Form(said)) => {
                let outcome = form.as_ref().map(|form| form.hear(said, &place, &home));
                match outcome {
                    Some(Outcome::Saved) => {
                        events.event(Level::Info, "settings changed from the tray menu");
                        form = None;
                        args = without_url(&args);
                        restart = true;
                        *flow = ControlFlow::Exit;
                    }
                    Some(Outcome::Closed) => form = None,
                    Some(Outcome::Open) | None => {}
                }
            }
            Event::UserEvent(Do::Leave) => {
                events.event(Level::Info, "started again elsewhere, making place");
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(Do::Chosen(Item::Hide)) => {
                if let Some(second) = &mut second {
                    second.set_hidden(true);
                }
                if kiosk.hide() {
                    // Other programs may have F11 back meanwhile.
                    fullscreen_key(false);
                    events.event(Level::Info, "window hidden in the tray, still running");
                }
            }
            Event::UserEvent(Do::Chosen(Item::Show)) => {
                kiosk.show();
                if let Some(second) = &mut second {
                    second.set_hidden(false);
                }
                fullscreen_key(true);
            }
            Event::UserEvent(Do::Chosen(Item::About)) => {
                if let Some(about) = &about {
                    about.window().set_focus();
                } else {
                    let (args, data) = (browser_args(&now.browser), home.join("data"));
                    match About::open(target, kiosk.window(), args, data, events.clone()) {
                        Ok(opened) => about = Some(opened),
                        Err(error) => events
                            .event(Level::Error, format!("About not opened error=\"{error}\"")),
                    }
                }
            }
            Event::UserEvent(Do::Chosen(
                item @ (Item::ThemeSystem | Item::ThemeLight | Item::ThemeDark),
            )) => {
                if let Some(chosen) = item.theme() {
                    theme.set(chosen);
                    system::menus(chosen);
                    kiosk.set_theme(chosen);
                    let word = settings::word(chosen);
                    events.event(Level::Info, format!("theme chosen theme={word}"));
                    save("window", "theme", word.into());
                }
            }
            Event::UserEvent(Do::Chosen(Item::Quit)) => {
                events.event(Level::Info, "quit from the tray menu");
                *flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } if form
                .as_ref()
                .is_some_and(|form| form.window().id() == window_id) =>
            {
                form = None;
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } if about
                .as_ref()
                .is_some_and(|about| about.window().id() == window_id) =>
            {
                about = None;
            }
            // Also asked of the second screen: nobody can click that, so it is a tool, and it means the program.
            Event::WindowEvent {
                event: WindowEvent::Focused(true),
                ..
            } => {
                if let Some(second) = &mut second {
                    second.keep_mouse(&kiosk);
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *flow = ControlFlow::Exit,
            Event::LoopDestroyed => {
                events.event(
                    Level::Info,
                    if restart {
                        "stop to start again"
                    } else {
                        "stop"
                    },
                );
                drop(second.take());
                hotkey::unregister(EXIT);
                hotkey::unregister(FULLSCREEN);
                if let Some((log, only, tray)) = running.take() {
                    drop(tray);
                    log.stop();
                    drop(only);
                }
                if restart {
                    let _ = std::process::Command::new(&exe).args(&args).spawn();
                }
            }
            _ => {}
        }
        if *flow != ControlFlow::Exit {
            let next = second
                .as_mut()
                .and_then(|second| second.tick(target, &kiosk));
            *flow = [kiosk.tick(), next]
                .into_iter()
                .flatten()
                .min()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        }
    });
}

/// Not set up yet: asks for what is needed, and starts again with it. Nothing covers the screen until then.
fn first_time(
    event_loop: EventLoop<Do>,
    only: Only,
    exe: PathBuf,
    args: Vec<String>,
    home: PathBuf,
    file: PathBuf,
) -> Result<(), Box<dyn Error>> {
    let usual = Settings::default();
    let now = Now {
        url: "",
        browser: &usual.browser,
        log: &home.join(&usual.log.dir),
        logged: usual.log.enabled,
        only_xhr: usual.log.only_xhr,
        second: &usual.second_screen,
        home: &home,
        browser_args: browser_args(&usual.browser),
        data: home.join("data"),
    };
    let asks = event_loop.create_proxy();
    let mut form = Some(Form::open(&event_loop, asks, now, None)?);
    let (mut only, mut saved) = (Some(only), false);
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        if let (Event::WindowEvent { event, .. }, Some(form)) = (&event, &form) {
            form.hear_window(event);
        }
        let outcome = match event {
            Event::UserEvent(Do::Form(said)) => {
                form.as_ref().map(|form| form.hear(said, &file, &home))
            }
            Event::UserEvent(Do::Leave)
            | Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => Some(Outcome::Closed),
            Event::LoopDestroyed => {
                drop((form.take(), only.take()));
                if saved {
                    let _ = std::process::Command::new(&exe).args(&args).spawn();
                }
                None
            }
            _ => None,
        };
        if matches!(outcome, Some(Outcome::Saved | Outcome::Closed)) {
            saved = outcome == Some(Outcome::Saved);
            *flow = ControlFlow::Exit;
        }
    });
}

/// An address given at the start would win over the one just saved.
fn without_url(args: &[String]) -> Vec<String> {
    let mut rest = args.iter();
    let mut kept = Vec::new();
    while let Some(arg) = rest.next() {
        if arg == "--url" {
            rest.next();
        } else {
            kept.push(arg.clone());
        }
    }
    kept
}

/// Whether it worked.
fn set_startup(startup: &Startup, on: bool, events: &Handle) -> bool {
    match startup.set(on) {
        Ok(()) => events.event(Level::Info, format!("run at startup on={on}")),
        Err(ref error) => {
            events.event(
                Level::Error,
                format!("run at startup not changed error=\"{error}\""),
            );
            return false;
        }
    }
    true
}

fn start_log(
    settings: &LogSettings,
    home: &Path,
    kiosk: &str,
    questions: EventLoopProxy<Do>,
) -> Log {
    const MB: u64 = 1024 * 1024;
    let folder = Folder {
        // A full path in the settings replaces the home.
        dir: home.join(&settings.dir),
        kiosk: kiosk.to_owned(),
        version: env!("CARGO_PKG_VERSION").into(),
        compress: settings.compress_closed_days,
        max_file: settings.max_day_mb.max(1).saturating_mul(MB),
        min_free: settings.min_free_mb.saturating_mul(MB),
        free: system::free_space,
        background: system::background_thread,
    };
    let rules = Rules {
        redactor: Redactor::new(&settings.redact_headers, &settings.redact_fields),
        only_xhr: settings.only_xhr,
        bodies: settings.bodies,
        body_urls: settings.body_urls.clone(),
        max_body: settings.max_body_kb.saturating_mul(1024),
        pending_after: Duration::from_secs(settings.pending_after_seconds.max(1)),
        ..Rules::default()
    };
    Log::start(folder, rules, move |ask| {
        let _ = questions.send_event(Do::Ask(ask));
    })
}

fn monitor(event_loop: &EventLoop<Do>, wanted: usize) -> Option<MonitorHandle> {
    let main = event_loop.primary_monitor();
    if wanted == 0 {
        return main;
    }
    event_loop
        .available_monitors()
        .filter(|monitor| Some(monitor) != main.as_ref())
        .nth(wanted - 1)
}

#[cfg(test)]
mod tests {
    use super::without_url;

    #[test]
    fn a_saved_address_wins_after_the_restart() {
        let args = ["--url", "http://a", "--windowed"].map(str::to_owned);
        assert_eq!(without_url(&args), ["--windowed"]);
    }
}
