//! Listens to the browser's own network events, the feed its developer tools use. Everything here runs on the
//! window's thread, so an event is copied and handed over: no parsing, no disk.

use std::rc::Rc;

use netlog::RawEvent;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2_11, ICoreWebView2DevToolsProtocolEventReceivedEventArgs2,
};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
    take_pwstr,
};
use windows::core::{HSTRING, Interface, PWSTR, Result};

/// Calls `sink` with each of the named events, from the page and from any attached session.
pub fn listen(
    webview: &ICoreWebView2,
    names: &[&'static str],
    sink: impl Fn(RawEvent) + 'static,
) -> Result<()> {
    let sink = Rc::new(sink);
    for &name in names {
        let sink = Rc::clone(&sink);
        let handler =
            DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut json = PWSTR::null();
                let mut session = PWSTR::null();
                unsafe { args.ParameterObjectAsJson(&mut json)? };
                let json = take_pwstr(json);
                if let Ok(args) =
                    args.cast::<ICoreWebView2DevToolsProtocolEventReceivedEventArgs2>()
                {
                    unsafe { args.SessionId(&mut session)? };
                }
                sink(RawEvent {
                    name,
                    session: take_pwstr(session),
                    json,
                });
                Ok(())
            }));
        let mut token = 0;
        // The browser keeps the handler for as long as the page lives; it is never removed.
        unsafe {
            webview
                .GetDevToolsProtocolEventReceiver(&HSTRING::from(name))?
                .add_DevToolsProtocolEventReceived(&handler, &mut token)?;
        }
    }
    Ok(())
}

/// Asks the browser for something. `done` gets the answer as JSON, or why it failed.
pub fn call(
    webview: &ICoreWebView2,
    session: &str,
    method: &str,
    params: &str,
    done: impl FnOnce(Result<String>) + 'static,
) -> Result<()> {
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
            done(result.map(|()| json));
            Ok(())
        }));
    let (method, params) = (HSTRING::from(method), HSTRING::from(params));
    unsafe {
        if session.is_empty() {
            webview.CallDevToolsProtocolMethod(&method, &params, &handler)
        } else {
            webview
                .cast::<ICoreWebView2_11>()?
                .CallDevToolsProtocolMethodForSession(
                    &HSTRING::from(session),
                    &method,
                    &params,
                    &handler,
                )
        }
    }
}
