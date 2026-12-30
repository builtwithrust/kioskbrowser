//! The small window behind About in the title bar and in the tray menu: who made the program, and which version this is.

use netlog::{Handle, Level};
use tao::dpi::LogicalSize;
use tao::event::WindowEvent;
use tao::event_loop::EventLoopWindowTarget;
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Icon, Window, WindowBuilder};
use wry::{WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

use crate::bar::{self, Bar};
use crate::form::in_the_middle;
use crate::kiosk::Do;
use crate::{screen, system};

const TITLE: &str = "About Kiosk Browser";

pub struct About {
    // In this order: the webview goes before its window.
    view: WebView,
    window: Window,
    bar: Bar,
    _context: WebContext,
}

impl About {
    /// `browser_args`: those of the running webview, as one data folder allows one set of them.
    pub fn open(
        target: &EventLoopWindowTarget<Do>,
        kiosk: &Window,
        browser_args: String,
        data: std::path::PathBuf,
        events: Handle,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let window = WindowBuilder::new()
            .with_title(TITLE)
            .with_window_icon(Icon::from_resource(1, None).ok())
            .with_inner_size(LogicalSize::new(440, 310 + bar::HEIGHT))
            .with_decorations(false)
            .with_undecorated_shadow(true)
            .with_minimizable(false)
            .with_maximizable(false)
            .with_resizable(false)
            // In front of a kiosk that fills the screen; else a link's browser may come in front of it.
            .with_always_on_top(kiosk.fullscreen().is_some())
            .with_owner_window(kiosk.hwnd())
            .with_visible(false)
            .build(target)?;
        let bar = Bar::new(&window, TITLE, false);
        in_the_middle(&window, kiosk.current_monitor());
        let mut context = WebContext::new(Some(data));
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_bounds(bar.below(&window))
            .with_html(screen::about())
            .with_background_color((0x16, 0x21, 0x3f, 255))
            .with_additional_browser_args(browser_args)
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_devtools(false)
            .with_navigation_handler(move |url| {
                if screen::LINKS.contains(&url.as_str()) {
                    events.event(Level::Info, format!("opened from About url={url}"));
                    system::open(url);
                    return false;
                }
                url.starts_with("about:") || url.starts_with("data:")
            })
            .build_as_child(&window)?;
        window.set_visible(true);
        window.set_focus();
        Ok(Self {
            view,
            window,
            bar,
            _context: context,
        })
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn hear(&self, event: &WindowEvent<'_>) {
        self.bar.hear(event, &self.window, &self.view);
    }
}
