//! Opens a website, records its network events and says what the site uses. For the builder, never for a kiosk:
//! THE RECORDING HOLDS SECRETS AS THEY ARE. It goes to recordings/, which git ignores.
//!
//!   cargo run -p kioskbrowser --example probe -- <url> [seconds]
//!
//! Without seconds it runs until the window is closed.

use std::cell::RefCell;
use std::collections::HashSet;
use std::error::Error;
use std::fs::{File, create_dir_all};
use std::io::{BufWriter, Write};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kioskbrowser::capture;
use netlog::{RawEvent, survey::Survey};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::{WebContext, WebViewBuilder, WebViewExtWindows};

/// Not in the log yet, but the survey counts them.
const MORE: &[&str] = &[
    "Network.webSocketFrameSent",
    "Network.webSocketFrameReceived",
    "Target.attachedToTarget",
];
const ENABLE: &str = r#"{"maxPostDataSize":262144}"#;
const ATTACH: &str = r#"{"autoAttach":true,"waitForDebuggerOnStart":false,"flatten":true}"#;

enum Do {
    Open,
    Attached(String),
    /// Session and request whose answer is ready.
    Answered(String, String),
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let url = args.next().ok_or("usage: probe <url> [seconds]")?;
    let end = match args.next() {
        Some(seconds) => Some(Instant::now() + Duration::from_secs(seconds.parse()?)),
        None => None,
    };

    create_dir_all("recordings")?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let path = format!("recordings/{stamp}.jsonl");
    let file = RefCell::new(BufWriter::new(File::create(&path)?));

    let event_loop = EventLoopBuilder::<Do>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("Kiosk Browser probe")
        .build(&event_loop)?;
    let mut context = WebContext::new(Some("data/probe".into()));
    // No address yet: events must be on before the first request.
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_url("about:blank")
        .build(&window)?;
    let core = view.webview();

    let survey = Rc::new(RefCell::new(Survey::default()));
    let file = Rc::new(file);
    let proxy = event_loop.create_proxy();
    let calls = RefCell::new(HashSet::new());
    let recording = Rc::clone(&file);
    let seen = Rc::clone(&survey);
    capture::listen(
        &core,
        &[netlog::NAMES, MORE].concat(),
        move |RawEvent {
                  name,
                  session,
                  json,
              }| {
            seen.borrow_mut().add(name, &json);
            let mut file = recording.borrow_mut();
            let _ = writeln!(
                file,
                r#"{{"name":"{name}","session":"{session}","params":{json}}}"#
            );
            let _ = file.flush();
            let Ok(event) = serde_json::from_str::<serde_json::Value>(&json) else {
                return;
            };
            let id = event["requestId"].as_str().unwrap_or_default().to_owned();
            match name {
                "Target.attachedToTarget" => {
                    if let Some(id) = event["sessionId"].as_str() {
                        let _ = proxy.send_event(Do::Attached(id.to_owned()));
                    }
                }
                "Network.requestWillBeSent"
                    if matches!(event["type"].as_str(), Some("Fetch" | "XHR")) =>
                {
                    calls.borrow_mut().insert(id);
                }
                "Network.loadingFinished" if calls.borrow_mut().remove(&id) => {
                    let _ = proxy.send_event(Do::Answered(session, id));
                }
                _ => {}
            }
        },
    )?;
    let proxy = event_loop.create_proxy();
    capture::call(&core, "", "Target.setAutoAttach", ATTACH, |r| {
        println!("auto-attach: {r:?}")
    })?;
    capture::call(&core, "", "Network.enable", ENABLE, move |r| {
        println!("network events: {r:?}");
        let _ = proxy.send_event(Do::Open);
    })?;

    let mut done = false;
    event_loop.run(move |event, _, flow| {
        *flow = end.map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        let closed = matches!(
            event,
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
        );
        match event {
            Event::UserEvent(Do::Open) => {
                if let Err(error) = view.load_url(&url) {
                    println!("cannot open {url}: {error}");
                }
            }
            Event::UserEvent(Do::Attached(id)) => {
                let label = id.clone();
                let _ = capture::call(&core, &id, "Network.enable", ENABLE, move |r| {
                    println!("session {label}: {r:?}");
                });
            }
            Event::UserEvent(Do::Answered(session, id)) => {
                let (survey, file) = (Rc::clone(&survey), Rc::clone(&file));
                let params = serde_json::json!({ "requestId": id }).to_string();
                let _ = capture::call(
                    &core,
                    &session,
                    "Network.getResponseBody",
                    &params,
                    move |answer| match answer {
                        Ok(json) => {
                            let _ = writeln!(
                                file.borrow_mut(),
                                r#"{{"name":"body","request":"{id}","params":{json}}}"#
                            );
                            let answer: serde_json::Value =
                                serde_json::from_str(&json).unwrap_or_default();
                            survey.borrow_mut().body(
                                answer["body"]
                                    .as_str()
                                    .filter(|_| answer["base64Encoded"] == false)
                                    .unwrap_or_default(),
                            );
                        }
                        Err(error) => println!("no body for {id}: {error}"),
                    },
                );
            }
            _ => {}
        }
        if done {
            return;
        }
        if closed || end.is_some_and(|end| Instant::now() >= end) {
            done = true;
            println!("\n{}\nrecorded (secrets included): {path}", survey.borrow());
            *flow = ControlFlow::Exit;
        }
    });
}
