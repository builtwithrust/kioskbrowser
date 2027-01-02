//! The window and the webview in it, and keeping the website on the screen.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use netlog::{Ask, CONSOLE, Handle, Level, NAMES, Side};
use tao::event::WindowEvent;
use tao::event_loop::EventLoopProxy;
use tao::monitor::MonitorHandle;
use tao::platform::windows::WindowExtWindows;
use tao::window::{Fullscreen, Window};
use time::OffsetDateTime;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{NavigationCompletedEventHandler, ProcessFailedEventHandler};
use windows::core::Interface;
use wry::{
    NewWindowResponse, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows,
    WebViewExtWindows,
};

use crate::agent::Identity;
use crate::bar::Bar;
use crate::keeper::{self, Crashes, Repair};
use crate::settings::{Browser, Feature, Settings, Theme};
use crate::{capture, form, lockdown, screen, second, system, tray};

/// How much the browser keeps for us to ask for. "Durable": outside the page, so an answer is still there when the
/// page moves on to the receipt at once.
const ENABLE: &str = r#"{"maxPostDataSize":65536,"maxResourceBufferSize":4194304,"maxTotalBufferSize":16777216,"enableDurableMessages":true}"#;
/// What `wry` passes by itself; giving arguments of our own would drop them.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
const CLOCK: Duration = Duration::from_secs(30);

pub enum Do {
    /// A newer start of the program wants this one's place.
    Leave,
    /// The log is listening: open the website.
    Open,
    Go(String),
    Ask(Ask),
    Pressed(i32),
    /// From the menu of the tray icon.
    Chosen(tray::Item),
    /// In the window that asks for the settings.
    Form(form::Said),
    /// About the second screen.
    Second(second::Said),
    Loaded(Result<(), String>),
    Failed(COREWEBVIEW2_PROCESS_FAILED_KIND),
}

pub struct Kiosk {
    settings: Settings,
    /// Why the settings can't be used: shown instead of a website.
    problem: Option<String>,
    window: Window,
    bar: Bar,
    monitor: Option<MonitorHandle>,
    fullscreen: bool,
    context: WebContext,
    view: Option<WebView>,
    events: Handle,
    proxy: EventLoopProxy<Do>,
    crashes: Crashes,
    hangs: Crashes,
    /// Since when the website could not be loaded.
    offline: Option<Instant>,
    retry: Option<Instant>,
    rebuild: Option<Instant>,
    clock: Option<(Instant, OffsetDateTime)>,
}

impl Kiosk {
    pub fn new(
        settings: Settings,
        problem: Option<String>,
        window: Window,
        monitor: Option<MonitorHandle>,
        data: PathBuf,
        events: Handle,
        proxy: EventLoopProxy<Do>,
    ) -> Self {
        let clock = settings
            .browser
            .reload_at()
            .ok()
            .flatten()
            .map(|_| (Instant::now() + CLOCK, now()));
        let mut kiosk = Self {
            fullscreen: settings.window.fullscreen,
            context: WebContext::new(Some(data)),
            settings,
            problem,
            bar: Bar::new(&window, "Kiosk Browser", true),
            window,
            monitor,
            view: None,
            events,
            proxy,
            crashes: Crashes::default(),
            hangs: Crashes::default(),
            offline: None,
            retry: None,
            rebuild: None,
            clock,
        };
        kiosk.show();
        kiosk.build();
        kiosk
    }

    /// A webview, or a new one in place of a broken one. Tried again later when it can't be had.
    pub fn build(&mut self) {
        self.view = None;
        self.rebuild = None;
        match self.try_build() {
            Ok(view) => self.view = Some(view),
            Err(error) => {
                self.events.event(
                    Level::Error,
                    format!("no webview, will be tried again error=\"{error}\""),
                );
                self.rebuild = Some(Instant::now() + self.retry_after());
            }
        }
    }

    fn try_build(&mut self) -> Result<WebView, Box<dyn std::error::Error>> {
        let browser = &self.settings.browser;
        let allows = |feature| browser.allow.contains(&feature);
        let (popups, downloads, moves) = (
            self.events.clone(),
            self.events.clone(),
            self.events.clone(),
        );
        let (may_download, proxy) = (allows(Feature::Downloads), self.proxy.clone());
        let (start_url, hosts) = (
            self.settings.start_url.clone(),
            browser.allowed_hosts.clone(),
        );
        let blank = WebViewBuilder::new_with_web_context(&mut self.context);
        let first = match &self.problem {
            // As the first page: loaded after another one, it now and then loses to it and the screen stays empty.
            Some(problem) => blank.with_html(screen::message(
                "This kiosk is not set up yet",
                "Its settings can't be used. Correct them and start the program again.",
                problem,
            )),
            // No address yet: the log must be listening before the first request.
            None => blank.with_url("about:blank"),
        };
        let identity = system::identity(browser);
        let first = match &identity {
            Some(identity) => first.with_user_agent(&identity.agent),
            None => first,
        };
        let view = first
            .with_bounds(self.bar.below(&self.window))
            .with_devtools(allows(Feature::Devtools))
            .with_hotkeys_zoom(allows(Feature::Zoom))
            .with_back_forward_navigation_gestures(allows(Feature::Swipe))
            .with_general_autofill_enabled(allows(Feature::Autofill))
            .with_default_context_menus(allows(Feature::ContextMenu))
            .with_browser_accelerator_keys(allows(Feature::ShortcutKeys))
            .with_additional_browser_args(browser_args(browser))
            .with_navigation_handler(move |url| {
                let may = keeper::may_go(&url, &start_url, &hosts);
                if !may {
                    moves.event(Level::Warn, format!("navigation refused url={url}"));
                } else if url.starts_with("http") {
                    moves.event(Level::Info, format!("navigation started url={url}"));
                }
                may
            })
            .with_new_window_req_handler(move |url, _| {
                // A kiosk has one page: what wants a window of its own takes its place.
                let page = url.starts_with("http://") || url.starts_with("https://");
                let what = if page { "opened in place" } else { "refused" };
                popups.event(Level::Info, format!("pop-up {what} url={url}"));
                if page {
                    let _ = proxy.send_event(Do::Go(url));
                }
                NewWindowResponse::Deny
            })
            .with_download_started_handler(move |url, _: &mut PathBuf| {
                let what = if may_download { "started" } else { "refused" };
                downloads.event(Level::Info, format!("download {what} url={url}"));
                may_download
            })
            .build_as_child(&self.window)?;

        // Before the first website, which may ask for it at once.
        self.tell_theme(&view);
        let core = view.webview();
        lockdown::guard_closing(self.window.hwnd(), &view.controller())?;
        lockdown::apply(&core, browser, &self.events)?;
        let (loaded, failed) = (self.proxy.clone(), self.proxy.clone());
        watch(
            &core,
            move |result| {
                let _ = loaded.send_event(Do::Loaded(result));
            },
            move |kind| {
                let _ = failed.send_event(Do::Failed(kind));
            },
        )?;
        if let Some(identity) = &identity {
            identify(&core, identity, &self.events)?;
        }
        let _ = view.focus();
        if self.problem.is_none() {
            self.listen(&core)?;
        }
        Ok(view)
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.settings.window.theme = theme;
        if let Some(view) = &self.view {
            self.tell_theme(view);
        }
    }

    /// For all webviews: they share one browser profile, which also remembers it. So it is told each time, and "as Windows" too.
    fn tell_theme(&self, view: &WebView) {
        let theme = match self.settings.window.theme {
            Theme::System => wry::Theme::Auto,
            Theme::Light => wry::Theme::Light,
            Theme::Dark => wry::Theme::Dark,
        };
        if let Err(error) = view.set_theme(theme) {
            self.events.event(
                Level::Warn,
                format!("websites are not told the theme error=\"{error}\""),
            );
        }
    }

    /// Turns the browser's events on, and only then opens the website.
    fn listen(&self, core: &ICoreWebView2) -> windows::core::Result<()> {
        let logged = self.settings.log.enabled;
        if logged {
            let network = self.events.clone();
            capture::listen(core, NAMES, move |event| network.network(event))?;
        }
        if self.settings.log.console_errors {
            let errors = self.events.clone();
            capture::listen(core, CONSOLE, move |event| errors.network(event))?;
            capture::call(core, "", "Runtime.enable", "{}", |_| {})?;
        }
        let (events, proxy) = (self.events.clone(), self.proxy.clone());
        // Off: the browser collects nothing. Asked all the same, so the website opens in the same way either way.
        let (method, how) = if logged {
            ("Network.enable", ENABLE)
        } else {
            ("Network.disable", "{}")
        };
        capture::call(core, "", method, how, move |answer| {
            if let Err(error) = answer
                && logged
            {
                events.event(
                    Level::Error,
                    format!("network log not available error=\"{error}\""),
                );
            }
            // Selling goes on, logged or not.
            let _ = proxy.send_event(Do::Open);
        })
    }

    /// About its own window.
    pub fn hear(&self, event: &WindowEvent<'_>) {
        if let Some(view) = &self.view {
            self.bar.hear(event, &self.window, view);
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn go(&mut self, url: &str) {
        self.retry = None;
        let Some(view) = &self.view else { return };
        if let Err(error) = view.load_url(url) {
            self.events.event(
                Level::Error,
                format!("cannot open the page error=\"{error}\""),
            );
            self.retry = Some(Instant::now() + self.retry_after());
        }
    }

    pub fn start_page(&mut self) {
        let url = self.settings.start_url.clone();
        self.go(&url);
    }

    pub fn ask(&self, ask: Ask) {
        let Some(view) = &self.view else { return };
        let method = match ask.side {
            Side::Sent => "Network.getRequestPostData",
            Side::Received => "Network.getResponseBody",
        };
        let params = format!(r#"{{"requestId":"{}"}}"#, ask.id);
        let (session, answers) = (ask.session.clone(), self.events.clone());
        // If even asking fails, the log notices that no answer came.
        let _ = capture::call(&view.webview(), &session, method, &params, move |answer| {
            answers.body(ask, answer.map_err(|error| error.message()));
        });
    }

    pub fn loaded(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.retry = None;
                if let Some(since) = self.offline.take() {
                    self.events.event(
                        Level::Info,
                        format!("online again after_seconds={}", since.elapsed().as_secs()),
                    );
                }
                self.events.event(Level::Info, "navigation finished");
            }
            Err(why) => {
                self.events.event(
                    Level::Error,
                    format!("the website can't be loaded reason=\"{why}\""),
                );
                self.offline.get_or_insert_with(Instant::now);
                self.retry = Some(Instant::now() + self.retry_after());
                if let Some(view) = &self.view {
                    let _ = view.load_html(&screen::message(
                        "Reconnecting…",
                        "This kiosk can't reach its website right now. It keeps trying by itself.",
                        "",
                    ));
                }
            }
        }
    }

    /// What a failed process of the browser calls for. `Restart` is up to the caller.
    pub fn failed(&mut self, kind: COREWEBVIEW2_PROCESS_FAILED_KIND) -> Option<Repair> {
        let now = Instant::now();
        let (what, repair) = match kind {
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                // The webview is dead with it: a reload is not enough.
                let repair = self.crashes.repair(now);
                (
                    "browser crashed",
                    Some(if repair == Repair::Reload {
                        Repair::Rebuild
                    } else {
                        repair
                    }),
                )
            }
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                ("page crashed", Some(self.crashes.repair(now)))
            }
            COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED => {
                ("frame crashed", Some(self.crashes.repair(now)))
            }
            // Told every few seconds while it lasts. A busy moment is not worth a customer's cart.
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => (
                "page hangs",
                Some(self.hangs.repair(now)).filter(|repair| *repair != Repair::Reload),
            ),
            // The browser replaces its helpers by itself.
            _ => ("helper process ended", None),
        };
        self.events.event(
            Level::Error,
            format!("{what} repair={repair:?} kind={}", kind.0),
        );
        if repair.is_some() {
            self.events.page_gone();
        }
        match repair {
            Some(Repair::Reload) => self.start_page(),
            // Not from within the browser's own message; and it needs a moment to be gone.
            Some(Repair::Rebuild) => self.rebuild = Some(now + Duration::from_millis(500)),
            _ => {}
        }
        repair
    }

    /// Does what is due. Gives the next time to look.
    pub fn tick(&mut self) -> Option<Instant> {
        let now = Instant::now();
        if self.rebuild.is_some_and(|at| at <= now) {
            self.build();
        }
        if self.retry.is_some_and(|at| at <= now) {
            self.start_page();
        }
        if let (Some((at, before)), Ok(Some(reload_at))) =
            (self.clock, self.settings.browser.reload_at())
            && at <= now
        {
            let time = self::now();
            self.clock = Some((now + CLOCK, time));
            if keeper::passed(reload_at, before, time) {
                self.events.event(Level::Info, "daily reload");
                self.start_page();
            }
        }
        [self.rebuild, self.retry, self.clock.map(|(at, _)| at)]
            .into_iter()
            .flatten()
            .min()
    }

    /// Whether it is fullscreen now.
    pub fn toggle_fullscreen(&mut self) -> bool {
        self.fullscreen = !self.fullscreen;
        self.events.event(
            Level::Info,
            format!("fullscreen switched fullscreen={}", self.fullscreen),
        );
        self.show();
        self.fullscreen
    }

    /// Out of sight, with the website still running. False: it was so already.
    pub fn hide(&self) -> bool {
        let was = self.window.is_visible();
        self.window.set_visible(false);
        was
    }

    pub fn show(&self) {
        lockdown::lock_closing(self.fullscreen);
        self.bar.set_shown(!self.fullscreen);
        self.window.set_always_on_top(self.fullscreen);
        self.window.set_fullscreen(
            self.fullscreen
                .then(|| Fullscreen::Borderless(self.monitor.clone())),
        );
        if let Some(view) = &self.view {
            self.bar.fit(&self.window, view);
        }
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
    }

    fn retry_after(&self) -> Duration {
        Duration::from_secs(self.settings.browser.retry_seconds.max(1))
    }
}

/// Tells how loading went and when a process of the browser is gone.
pub fn watch(
    core: &ICoreWebView2,
    on_loaded: impl Fn(Result<(), String>) + 'static,
    on_failed: impl Fn(COREWEBVIEW2_PROCESS_FAILED_KIND) + 'static,
) -> windows::core::Result<()> {
    let loaded = NavigationCompletedEventHandler::create(Box::new(move |core, args| {
        let (Some(core), Some(args)) = (core, args) else {
            return Ok(());
        };
        let (mut ok, mut why, mut http) = (
            Default::default(),
            COREWEBVIEW2_WEB_ERROR_STATUS::default(),
            0,
        );
        let mut source = windows::core::PWSTR::null();
        unsafe {
            args.IsSuccess(&mut ok)?;
            args.WebErrorStatus(&mut why)?;
            if let Ok(args) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
                args.HttpStatusCode(&mut http)?;
            }
            core.Source(&mut source)?;
        }
        // Our own screens have no web address.
        let website = webview2_com::take_pwstr(source).starts_with("http");
        let result = if http >= 500 {
            Err(format!("http status {http}"))
        } else if ok.as_bool() || http > 0 {
            Ok(())
        } else if why == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
            // Replaced by another page, refused, or a download: what was there is still there.
            return Ok(());
        } else {
            Err(reason(why).to_owned())
        };
        if website || result.is_err() {
            on_loaded(result);
        }
        Ok(())
    }));
    let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        unsafe { args.ProcessFailedKind(&mut kind)? };
        on_failed(kind);
        Ok(())
    }));
    let mut token = 0;
    unsafe {
        core.add_NavigationCompleted(&loaded, &mut token)?;
        core.add_ProcessFailed(&failed, &mut token)
    }
}

/// The agent text is in the webview's settings already, which hold for every request, also of frames and workers. This
/// adds what goes with it, for the page itself. Before the first website: the browser does one after the other.
pub fn identify(
    core: &ICoreWebView2,
    identity: &Identity,
    events: &Handle,
) -> windows::core::Result<()> {
    let events = events.clone();
    capture::call(
        core,
        "",
        "Emulation.setUserAgentOverride",
        &identity.details,
        move |answer| {
            if let Err(error) = answer {
                events.event(
                    Level::Error,
                    format!("only the agent text says which browser this is error=\"{error}\""),
                );
            }
        },
    )
}

pub fn browser_args(browser: &Browser) -> String {
    format!("{BROWSER_ARGS} {}", browser.extra_browser_args)
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc())
}

fn reason(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> &'static str {
    match status {
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT => {
            "certificate is for another name"
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED => "certificate expired",
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED => "certificate revoked",
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID => "certificate not valid",
        COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS => {
            "client certificate not valid"
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE => "server unreachable",
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => "timeout",
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED => "connection aborted",
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET => "connection reset",
        COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => "no network",
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT => "cannot connect",
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => "name not found",
        COREWEBVIEW2_WEB_ERROR_STATUS_REDIRECT_FAILED => "redirect failed",
        COREWEBVIEW2_WEB_ERROR_STATUS_ERROR_HTTP_INVALID_SERVER_RESPONSE => "unreadable answer",
        _ => "unknown, see the network log",
    }
}
