#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use netlog::{Ask, NAMES, Output, RawEvent, Rules, Side, Tracker};
use serde_json::Value;
use time::UtcOffset;
use time::macros::offset;

struct Log {
    tracker: Tracker,
    out: Vec<Output>,
}

impl Log {
    fn new(change: impl FnOnce(&mut Rules)) -> Self {
        let mut rules = Rules {
            offset: |_| -> UtcOffset { offset!(+8) },
            ..Rules::default()
        };
        change(&mut rules);
        Self {
            tracker: Tracker::new(rules),
            out: Vec::new(),
        }
    }

    fn say(&mut self, at: u64, name: &str, json: &str) -> &mut Self {
        self.from("", at, name, json)
    }

    fn from(&mut self, session: &str, at: u64, name: &str, json: &str) -> &mut Self {
        let full = format!("Network.{name}");
        let name = NAMES
            .iter()
            .find(|known| **known == full)
            .expect("a known event");
        let event = RawEvent {
            name,
            session: session.into(),
            json: json.into(),
        };
        self.tracker
            .event(&event, Duration::from_secs(at), &mut self.out);
        self
    }

    fn start(&mut self, at: u64, id: &str) -> &mut Self {
        self.say(at, "requestWillBeSent", &format!(
            r#"{{"requestId":"{id}","type":"Fetch","timestamp":{at},"wallTime":{},"request":{{"url":"https://pos.test/{id}","method":"GET","headers":{{}}}}}}"#,
            1_798_435_159 + at
        ))
    }

    fn finish(&mut self, at: u64, id: &str) -> &mut Self {
        self.say(
            at,
            "loadingFinished",
            &format!(r#"{{"requestId":"{id}","timestamp":{at},"encodedDataLength":9}}"#),
        )
    }

    fn tick(&mut self, at: u64) -> &mut Self {
        self.tracker.tick(Duration::from_secs(at), &mut self.out);
        self
    }

    /// The entries so far as `path state`.
    fn states(&self) -> Vec<String> {
        self.entries()
            .iter()
            .map(|entry| {
                let url = entry["request"]["url"]
                    .as_str()
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .to_owned();
                format!("{url} {}", entry["_state"].as_str().unwrap())
            })
            .collect()
    }

    fn asks(&self) -> Vec<Ask> {
        self.out
            .iter()
            .filter_map(|out| match out {
                Output::Ask(ask) => Some(ask.clone()),
                _ => None,
            })
            .collect()
    }

    fn entries(&self) -> Vec<Value> {
        self.out
            .iter()
            .filter_map(|out| match out {
                Output::Entry { line, .. } => {
                    assert!(!line.contains('\n'));
                    Some(serde_json::from_str(line).unwrap())
                }
                _ => None,
            })
            .collect()
    }
}

/// The made-up POS as WebView2 really reported it.
fn recorded() -> Log {
    recorded_with(|_| {})
}

fn recorded_with(change: impl FnOnce(&mut Rules)) -> Log {
    let mut log = Log::new(change);
    for line in include_str!("samples/fakepos.jsonl").lines() {
        let line: Value = serde_json::from_str(line).unwrap();
        let name = line["name"].as_str().unwrap();
        if let Some(name) = name.strip_prefix("Network.")
            && NAMES
                .iter()
                .any(|known| known.ends_with(&format!(".{name}")))
        {
            log.from(
                line["session"].as_str().unwrap(),
                1,
                name,
                &line["params"].to_string(),
            );
        } else if name == "body" {
            let ask = log
                .asks()
                .into_iter()
                .find(|ask| line["request"] == ask.id.as_str())
                .expect("the recorded answers are the ones asked for");
            log.tracker
                .body(&ask, Ok(line["params"].to_string()), &mut log.out);
        }
    }
    log.tracker.close(Duration::from_secs(9), &mut log.out);
    log
}

#[test]
fn a_real_recording_loses_nothing_and_leaks_nothing() {
    let log = recorded();
    let states = log.states();
    let count = |state: &str| {
        states
            .iter()
            .filter(|line| line.ends_with(&format!(" {state}")))
            .count()
    };
    // 15 requests, one of them a redirect's second half, and one websocket still open at the end.
    assert_eq!(
        (count("done"), count("failed"), count("incomplete")),
        (13, 1, 2),
        "{states:#?}"
    );
    for out in &log.out {
        match out {
            Output::Entry { line, .. } => assert!(!line.contains("S3CRET"), "{line}"),
            Output::Ask(_) => {}
            Output::Problem(text) => panic!("{text}"),
        }
    }
}

#[test]
fn a_sale_can_be_read_from_the_log() {
    let log = recorded();
    let entries = log.entries();
    let sale = entries
        .iter()
        .find(|entry| {
            entry["request"]["url"]
                .as_str()
                .unwrap()
                .contains("checkout")
        })
        .unwrap();
    assert_eq!(sale["startedDateTime"], "2026-12-28T13:19:19.971+08:00");
    assert_eq!(sale["response"]["status"].as_i64(), Some(200));
    assert_eq!(
        sale["request"]["url"],
        "http://localhost:5599/api/checkout?token=[redacted]"
    );
    let body: Value =
        serde_json::from_str(sale["request"]["postData"]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["total"].to_string(), "185.5");
    assert_eq!(body["tendered"].to_string(), "200");
    assert_eq!(body["items"][0]["price"].to_string(), "92.75");
    assert_eq!(body["pin"], "[redacted]");
    let answer = sale["response"]["content"]["text"].as_str().unwrap();
    assert_eq!(
        answer,
        r#"{"order": "ORD-10481", "total": 185.5, "tendered": 200, "change": 14.5}"#
    );
    let names: Vec<_> = sale["request"]["headers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"Cookie"),
        "the headers as really sent: {names:?}"
    );
}

#[test]
fn a_redirect_is_two_entries() {
    let entries = recorded().entries();
    let of = |path: &str| {
        entries
            .iter()
            .find(|e| e["request"]["url"].as_str().unwrap().ends_with(path))
            .unwrap()
            .clone()
    };
    let (old, new) = (of("/old-prices"), of("/new-prices"));
    assert_eq!(
        (
            old["response"]["status"].as_i64(),
            new["response"]["status"].as_i64()
        ),
        (Some(302), Some(200))
    );
    assert_eq!(old["response"]["redirectURL"], "/new-prices");
    assert_eq!(old["_requestId"], new["_requestId"]);
}

#[test]
fn a_failure_says_why() {
    let entries = recorded().entries();
    let failed = entries
        .iter()
        .find(|entry| entry["_state"] == "failed")
        .unwrap();
    assert_eq!(failed["_error"], "net::ERR_NAME_NOT_RESOLVED");

    let mut log = Log::new(|_| {});
    log.start(0, "a").say(
        1,
        "loadingFailed",
        r#"{"requestId":"a","timestamp":1,"errorText":"net::ERR_ABORTED","canceled":true}"#,
    );
    log.start(1, "b").say(2, "loadingFailed", r#"{"requestId":"b","timestamp":2,"errorText":"net::ERR_FAILED","canceled":false,"corsErrorStatus":{"corsError":"MissingAllowOriginHeader"}}"#);
    assert_eq!(log.states(), ["a cancelled", "b failed"]);
    assert_eq!(
        log.entries()[1]["_error"],
        "net::ERR_FAILED (MissingAllowOriginHeader)"
    );
}

#[test]
fn a_request_that_hangs_shows_once_and_again_when_it_ends() {
    let mut log = Log::new(|_| {});
    log.start(0, "slow").tick(29);
    assert!(log.states().is_empty());
    log.tick(30).tick(31).tick(60);
    assert_eq!(log.states(), ["slow pending"]);
    log.finish(75, "slow");
    assert_eq!(log.states(), ["slow pending", "slow done"]);
    assert_eq!(log.entries()[1]["time"].as_f64(), Some(75_000.0));
}

#[test]
fn midnight_loses_no_answer() {
    let mut log = Log::new(|_| {});
    log.start(0, "sale");
    log.tracker.midnight(Duration::from_secs(1), &mut log.out);
    log.finish(2, "sale");
    assert_eq!(log.states(), ["sale pending", "sale done"]);
}

#[test]
fn shutdown_and_too_many_at_once_are_marked() {
    let mut log = Log::new(|rules| rules.max_open = 2);
    log.start(0, "a").start(1, "b").start(2, "c");
    assert_eq!(log.states(), ["a incomplete"]);
    log.tracker.close(Duration::from_secs(5), &mut log.out);
    assert_eq!(
        log.states(),
        ["a incomplete", "b incomplete", "c incomplete"]
    );
    assert_eq!(log.tracker.open_count(), 0);
}

#[test]
fn headers_may_come_early_or_late_or_never() {
    let answer = r#"{"requestId":"a","hasExtraInfo":true,"response":{"status":200,"headers":{"X-Guess":"1"}}}"#;
    let really = r#"{"requestId":"a","headers":{"X-Real":"1"}}"#;
    let name = |log: &Log| {
        log.entries()[0]["response"]["headers"][0]["name"]
            .as_str()
            .unwrap()
            .to_owned()
    };

    let mut early = Log::new(|_| {});
    early
        .say(0, "responseReceivedExtraInfo", really)
        .start(0, "a")
        .say(1, "responseReceived", answer)
        .finish(1, "a");
    assert_eq!(name(&early), "X-Real");

    let mut late = Log::new(|_| {});
    late.start(0, "a")
        .say(1, "responseReceived", answer)
        .finish(1, "a");
    assert!(late.states().is_empty(), "waits for them");
    late.say(1, "responseReceivedExtraInfo", really);
    assert_eq!(name(&late), "X-Real");

    let mut never = Log::new(|_| {});
    never
        .start(0, "a")
        .say(1, "responseReceived", answer)
        .finish(1, "a")
        .tick(2);
    assert!(never.states().is_empty());
    never.tick(3);
    assert_eq!(name(&never), "X-Guess");
}

#[test]
fn the_same_number_in_a_frame_is_another_request() {
    let mut log = Log::new(|_| {});
    log.start(0, "a");
    log.from("frame", 0, "requestWillBeSent", r#"{"requestId":"a","timestamp":0,"wallTime":1,"request":{"url":"https://pay.test/card","method":"POST"}}"#);
    log.from(
        "frame",
        1,
        "loadingFinished",
        r#"{"requestId":"a","timestamp":1}"#,
    );
    assert_eq!(log.states(), ["card done"]);
    assert_eq!(log.entries()[0]["_session"], "frame");
}

#[test]
fn a_websocket_opens_and_closes() {
    let mut log = Log::new(|_| {});
    log.say(
        0,
        "webSocketCreated",
        r#"{"requestId":"s","url":"wss://pos.test/live?token=X1"}"#,
    )
    .say(
        0,
        "webSocketWillSendHandshakeRequest",
        r#"{"requestId":"s","timestamp":5,"wallTime":1798435159,"request":{"headers":{}}}"#,
    )
    .say(
        1,
        "webSocketHandshakeResponseReceived",
        r#"{"requestId":"s","timestamp":6,"response":{"status":101,"headers":{}}}"#,
    )
    .tick(100)
    .say(
        200,
        "webSocketClosed",
        r#"{"requestId":"s","timestamp":205}"#,
    );
    assert_eq!(
        log.states(),
        ["live?token=[redacted] open", "live?token=[redacted] done"]
    );
    assert_eq!(log.entries()[1]["time"].as_f64(), Some(200_000.0));
}

#[test]
fn messages_over_an_open_connection() {
    let open = |log: &mut Log| {
        log.start(5, "a").finish(5, "a").say(
            5,
            "webSocketCreated",
            r#"{"requestId":"s","url":"wss://pos.test/live?token=X1"}"#,
        );
        log.say(6, "requestWillBeSent",
            r#"{"requestId":"e","type":"EventSource","timestamp":6,"wallTime":1798435165,"request":{"url":"https://pos.test/sse","method":"GET","headers":{}}}"#);
        log.out.clear();
    };
    let sale = r#"{\"change\":14.50,\"token\":\"X1\"}"#;
    let mut log = Log::new(|_| {});
    open(&mut log);
    log.say(7, "webSocketFrameSent", &format!(r#"{{"requestId":"s","timestamp":7,"response":{{"opcode":1,"payloadData":"{sale}"}}}}"#))
        .say(8, "webSocketFrameReceived", r#"{"requestId":"s","timestamp":8,"response":{"opcode":2,"payloadData":"AAAAAAAA"}}"#)
        .say(9, "eventSourceMessageReceived", &format!(r#"{{"requestId":"e","timestamp":9.5,"eventName":"paid","eventId":"3","data":"{sale}"}}"#))
        .say(9, "webSocketFrameReceived", r#"{"requestId":"gone","timestamp":9,"response":{"opcode":1,"payloadData":"5.50"}}"#);
    assert_eq!(log.entries().len(), 4, "each at once, none lost");
    let clean = r#"{"change":14.50,"token":"[redacted]"}"#;
    let [sent, binary, event, stray] = &log.entries()[..] else {
        panic!()
    };
    assert_eq!(sent["_webSocketMessages"][0]["data"], clean);
    assert_eq!(sent["_webSocketMessages"][0]["type"], "send");
    assert_eq!(
        sent["request"]["url"],
        "wss://pos.test/live?token=[redacted]"
    );
    assert_eq!(binary["_bodyMissing"]["message"], "not text, about 6 bytes");
    assert_eq!(event["response"]["content"]["text"], clean);
    assert_eq!(event["_event"]["name"], "paid");
    assert_eq!(event["startedDateTime"], {
        let started = log_time(1_798_435_159 + 9);
        started.replace(".000", ".500")
    });
    assert_eq!(stray["_webSocketMessages"][0]["data"], "5.50");

    let mut log = Log::new(|rules| rules.bodies = false);
    open(&mut log);
    log.say(
        7,
        "webSocketFrameSent",
        r#"{"requestId":"s","timestamp":7,"response":{"opcode":1,"payloadData":"5.50"}}"#,
    );
    assert!(log.out.is_empty(), "turned off with the other texts");
}

fn log_time(at: i64) -> String {
    let at = time::OffsetDateTime::from_unix_timestamp(at)
        .unwrap()
        .to_offset(offset!(+8));
    format!(
        "{}T{:02}:{:02}:{:02}.000+08:00",
        at.date(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

#[test]
fn long_and_missing_bodies_are_marked() {
    let post = |body: &str| {
        format!(
            r#"{{"requestId":"a","type":"Fetch","timestamp":0,"wallTime":0,"request":{{"url":"https://pos.test/api/pay","method":"POST","headers":{{"Content-Type":"application/json"}},"hasPostData":true{body}}}}}"#
        )
    };
    // The secret is hidden before the cut, although the cut leaves half a document.
    let long = post(
        r#","postData":"{\"total\":5.50,\"password\":\"X1X1X1X1X1\",\"note\":\"ñññññññññññññññ\"}""#,
    );
    let mut log = Log::new(|rules| rules.max_body = 48);
    log.say(0, "requestWillBeSent", &long).finish(1, "a");
    let entry = &log.entries()[0];
    let text = entry["request"]["postData"]["text"].as_str().unwrap();
    assert!(
        text.starts_with(r#"{"total":5.50,"password":"[redacted]""#) && text.len() <= 48,
        "{text}"
    );
    assert!(entry["_truncated"]["request"].as_i64().unwrap() > 48);

    let mut log = Log::new(|_| {});
    log.say(0, "requestWillBeSent", &post(""))
        .finish(1, "a")
        .tick(3);
    assert_eq!(
        log.entries()[0]["_bodyMissing"]["request"],
        "no answer from the browser in time"
    );

    for off in [
        |rules: &mut Rules| rules.bodies = false,
        |rules: &mut Rules| rules.body_urls = vec!["/other/".into()],
    ] {
        let mut log = Log::new(off);
        log.say(0, "requestWillBeSent", &long).finish(1, "a");
        assert!(log.entries()[0]["request"]["postData"].is_null());
    }
}

#[test]
fn what_cannot_be_read_is_reported_without_its_content() {
    let mut log = Log::new(|_| {});
    log.say(0, "requestWillBeSent", r#"{"S3CRET"#)
        .say(0, "loadingFinished", "{}");
    assert_eq!(log.out.len(), 2);
    assert!(
        log.out
            .iter()
            .all(|out| matches!(out, Output::Problem(text) if !text.contains("S3CRET")))
    );
}

#[test]
fn pictures_inside_the_page_are_not_requests() {
    let mut log = Log::new(|_| {});
    log.say(0, "requestWillBeSent", r#"{"requestId":"d","timestamp":0,"wallTime":0,"request":{"url":"data:image/png;base64,AAAA"}}"#).finish(1, "d");
    assert!(log.out.is_empty());
}

/// A call answered with JSON, up to its end.
fn answered(log: &mut Log, kind: &str, method: &str, mime: &str, status: u16) {
    log.say(
        0,
        "requestWillBeSent",
        &format!(
            r#"{{"requestId":"a","type":"{kind}","timestamp":0,"wallTime":0,"request":{{"url":"https://pos.test/a","method":"{method}"}}}}"#
        ),
    )
    .say(
        1,
        "responseReceived",
        &format!(r#"{{"requestId":"a","type":"{kind}","response":{{"status":{status},"mimeType":"{mime}"}}}}"#),
    )
    .finish(1, "a");
}

#[test]
fn only_answers_that_can_tell_about_a_sale_are_asked_for() {
    for (kind, method, mime, status, asked) in [
        ("Fetch", "GET", "application/json", 200, true),
        ("XHR", "POST", "text/xml", 500, true),
        ("Document", "POST", "text/html", 200, true),
        ("Document", "GET", "text/html", 200, false),
        ("Script", "GET", "text/javascript", 200, false),
        ("Fetch", "GET", "image/png", 200, false),
        ("Fetch", "GET", "application/json", 302, false),
    ] {
        let mut log = Log::new(|_| {});
        answered(&mut log, kind, method, mime, status);
        assert_eq!(
            !log.asks().is_empty(),
            asked,
            "{kind} {method} {mime} {status}"
        );
        assert_eq!(log.entries().is_empty(), asked);
    }
    let mut log = Log::new(|rules| rules.bodies = false);
    answered(&mut log, "Fetch", "GET", "application/json", 200);
    assert!(log.asks().is_empty() && log.entries().len() == 1);
}

#[test]
fn an_answer_that_never_comes_or_cannot_be_had_is_marked() {
    let mut log = Log::new(|_| {});
    answered(&mut log, "Fetch", "GET", "application/json", 200);
    log.tick(2);
    assert!(log.entries().is_empty(), "still waiting");
    log.tick(3);
    assert_eq!(
        log.entries()[0]["_bodyMissing"]["response"],
        "no answer from the browser in time"
    );
    let ask = log.asks().remove(0);
    log.tracker.body(&ask, Ok("{}".into()), &mut log.out);
    assert_eq!(log.entries().len(), 1, "too late: not written twice");

    for (answer, why) in [
        (Err("gone".to_owned()), "gone"),
        (Ok("{".to_owned()), "unreadable answer from the browser"),
        (Ok("{}".to_owned()), "no text in the browser's answer"),
    ] {
        let mut log = Log::new(|_| {});
        answered(&mut log, "Fetch", "GET", "application/json", 200);
        let ask = log.asks().remove(0);
        log.tracker.body(&ask, answer, &mut log.out);
        assert_eq!(log.entries()[0]["_bodyMissing"]["response"], why);
    }
}

#[test]
fn an_answer_in_base64_is_read_and_a_long_one_cut() {
    let mut log = Log::new(|rules| rules.max_body = 10);
    answered(&mut log, "Fetch", "GET", "application/json", 200);
    let ask = log.asks().remove(0);
    // {"total":185.50}
    let answer = r#"{"body":"eyJ0b3RhbCI6MTg1LjUwfQ==","base64Encoded":true}"#;
    log.tracker.body(&ask, Ok(answer.into()), &mut log.out);
    let entry = &log.entries()[0];
    assert_eq!(entry["response"]["content"]["text"], r#"{"total":1"#);
    assert_eq!(entry["response"]["content"]["size"].as_i64(), Some(16));
    assert_eq!(entry["_truncated"]["response"].as_i64(), Some(16));
}

#[test]
fn a_long_request_is_asked_for_and_hidden_too() {
    let mut log = Log::new(|_| {});
    log.say(0, "requestWillBeSent", r#"{"requestId":"a","type":"Fetch","timestamp":0,"wallTime":0,"request":{"url":"https://pos.test/a","method":"POST","hasPostData":true}}"#);
    let ask = log.asks().remove(0);
    assert_eq!(ask.side, Side::Sent);
    log.tracker.body(
        &ask,
        Ok(r#"{"postData":"{\"total\":5.50,\"pin\":\"X1\"}"}"#.into()),
        &mut log.out,
    );
    log.finish(1, "a");
    assert_eq!(
        log.entries()[0]["request"]["postData"]["text"],
        r#"{"total":5.50,"pin":"[redacted]"}"#
    );
}

#[test]
fn only_calls_and_what_is_sent() {
    let kind = |entry: &Value| entry["_resourceType"].as_str().unwrap().to_owned();
    let (all, some) = (recorded(), recorded_with(|rules| rules.only_xhr = true));
    let calls = ["xhr", "fetch", "eventsource", "websocket"];
    let wanted: Vec<_> = all
        .entries()
        .into_iter()
        .filter(|entry| {
            calls.contains(&kind(entry).as_str()) || entry["request"]["method"] == "POST"
        })
        .collect();
    assert!(!wanted.is_empty() && wanted.len() < all.entries().len());
    let short = |entries: &[Value]| -> Vec<String> {
        entries
            .iter()
            .map(|entry| {
                let request = &entry["request"];
                let (method, url) = (&request["method"], &request["url"]);
                format!("{method} {url} {} {}", kind(entry), entry["_state"])
            })
            .collect()
    };
    assert_eq!(short(&some.entries()), short(&wanted));

    let mut log = Log::new(|rules| rules.only_xhr = true);
    for (id, kind, method) in [
        ("page", "Document", "GET"),
        ("form", "Document", "POST"),
        ("picture", "Image", "GET"),
        ("script", "Script", "GET"),
        ("call", "XHR", "GET"),
        ("live", "EventSource", "GET"),
        ("goodbye", "Ping", "POST"),
        ("asks-first", "Preflight", "OPTIONS"),
    ] {
        log.say(1, "requestWillBeSent", &format!(
            r#"{{"requestId":"{id}","type":"{kind}","timestamp":1,"wallTime":1798435160,"request":{{"url":"https://pos.test/{id}","method":"{method}","headers":{{}}}}}}"#
        ));
    }
    // Hanging, then given up: left out as well, or it would be there by its trouble only.
    log.tick(60);
    log.tracker.close(Duration::from_secs(61), &mut log.out);
    assert_eq!(
        log.states(),
        ["form", "call", "live", "goodbye"]
            .map(|id| format!("{id} pending"))
            .into_iter()
            .chain(["form", "call", "live", "goodbye"].map(|id| format!("{id} incomplete")))
            .collect::<Vec<_>>()
    );
}
