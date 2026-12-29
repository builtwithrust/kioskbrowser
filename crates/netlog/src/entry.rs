//! One request as a HAR 1.2 entry, on one line. Secrets are hidden here, so nothing else may write a request.

use serde_json::{Map, Value, json};
use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

use crate::Redactor;
use crate::tracker::{Body, End, Output, Request, Rules, Side, State, number};

const LOCAL: &[BorrowedFormatItem<'_>] = format_description!(
    "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3][offset_hour sign:mandatory]:[offset_minute]"
);

/// None: the rules leave it out.
pub(crate) fn output(request: &Request, end: &End, rules: &Rules) -> Option<Output> {
    if rules.only_xhr && !is_call(request) {
        return None;
    }
    let said_something = request.request["postData"].is_string()
        || request.request["hasPostData"] == true
        || !matches!(request.received, Body::None);
    Some(Output::Entry {
        line: line(request, end, rules),
        urgent: said_something
            || matches!(
                end.state,
                State::Failed | State::Pending | State::Incomplete
            ),
    })
}

/// What a page says to its server: calls by script, live connections, and all that sends something, as a form does.
/// The last because a sale need not go out as a call.
fn is_call(request: &Request) -> bool {
    matches!(
        request.kind.as_str(),
        "XHR" | "Fetch" | "EventSource" | "WebSocket"
    ) || !matches!(text(&request.request["method"]), "GET" | "HEAD" | "OPTIONS")
}

fn line(request: &Request, end: &End, rules: &Rules) -> String {
    let hide = &rules.redactor;
    let sent = request
        .headers_sent
        .as_ref()
        .unwrap_or(&request.request["headers"]);
    let empty = Value::Null;
    let response = request.response.as_ref().unwrap_or(&empty);
    let received = request
        .headers_received
        .as_ref()
        .unwrap_or(&response["headers"]);
    let url = text(&request.request["url"]);
    let protocol = text(&response["protocol"]);
    let total = millis(end.at - request.started).max(0.0);
    let mut marks = Map::new();

    let mut har_request = json!({
        "method": text(&request.request["method"]),
        "url": hide.url(url),
        "httpVersion": protocol,
        "headers": headers(sent, hide),
        "queryString": query(&hide.url(url)),
        "cookies": [],
        "headersSize": -1,
        "bodySize": 0,
    });
    let mime = header(sent, "content-type");
    let inline = request.request["postData"].as_str();
    let (mut missing, mut truncated) = (Map::new(), Map::new());
    let mut said = |body: &Body, inline: Option<&str>, mime: &str, side: &str| {
        let text = match body {
            Body::Got(text) => Some(text.as_str()),
            Body::None => inline,
            Body::Asked => {
                missing.insert(side.into(), "no answer from the browser in time".into());
                None
            }
            Body::Missing(why) => {
                missing.insert(side.into(), why.as_str().into());
                None
            }
        }?;
        let (clean, cut) = cut(hide.body(text, mime), rules.max_body);
        if cut {
            truncated.insert(side.into(), text.len().into());
        }
        Some((clean, text.len()))
    };
    if let Some(body) = inline {
        har_request["bodySize"] = body.len().into();
    } else if request.request["hasPostData"] == true {
        har_request["bodySize"] = header(sent, "content-length")
            .parse()
            .unwrap_or(-1_i64)
            .into();
    }
    let inline = inline.filter(|_| wants_bodies(url, rules) && (mime.is_empty() || is_text(mime)));
    if let Some((text, _)) = said(&request.sent, inline, mime, "request") {
        har_request["postData"] = json!({ "mimeType": mime, "text": text });
    }
    let response_mime = text(&response["mimeType"]);
    let mut content = json!({ "size": end.bytes.unwrap_or(0), "mimeType": response_mime });
    if let Some((text, size)) = said(&request.received, None, response_mime, "response") {
        content["size"] = size.into();
        content["text"] = text.into();
    }
    if !missing.is_empty() {
        marks.insert("_bodyMissing".into(), missing.into());
    }
    if !truncated.is_empty() {
        marks.insert("_truncated".into(), truncated.into());
    }

    let har_response = json!({
        "status": response["status"].as_f64().unwrap_or_default() as i64,
        "statusText": text(&response["statusText"]),
        "httpVersion": protocol,
        "headers": headers(received, hide),
        "cookies": [],
        "content": content,
        "redirectURL": hide.url(header(received, "location")),
        "headersSize": -1,
        "bodySize": -1,
        "_transferSize": end.bytes.unwrap_or(0),
    });

    let mut entry = json!({
        "startedDateTime": local(request.wall, rules.offset),
        "time": total,
        "request": har_request,
        "response": har_response,
        "cache": {},
        "timings": timings(request, response, total),
        "serverIPAddress": text(&response["remoteIPAddress"]),
        "_state": match end.state {
            State::Done => "done",
            State::Failed => "failed",
            State::Cancelled => "cancelled",
            State::Pending => "pending",
            State::Open => "open",
            State::Incomplete => "incomplete",
        },
        "_resourceType": request.kind.to_ascii_lowercase(),
        "_requestId": request.id,
    });
    if let Some(error) = &end.error {
        entry["_error"] = error.as_str().into();
    }
    if let Some(cache) = cache(request, response) {
        entry["_fromCache"] = cache.into();
    }
    if !request.frame.is_empty() {
        entry["_frame"] = request.frame.as_str().into();
    }
    if !request.session.is_empty() {
        entry["_session"] = request.session.as_str().into();
    }
    if request.initiator.is_object() {
        entry["_initiator"] = initiator(&request.initiator, hide);
    }
    if let Some(entry) = entry.as_object_mut() {
        entry.append(&mut marks);
    }
    entry.to_string()
}

/// One message over a connection that stays open: a websocket, or an event stream from the server.
pub(crate) struct Message<'a> {
    pub session: &'a str,
    pub id: &'a str,
    /// The connection it came over. None: it was opened before the log listened, or is too long ago.
    pub stream: Option<&'a Request>,
    pub wall: f64,
    /// The browser's event, and what is in it.
    pub name: &'a str,
    pub json: &'a Value,
}

/// An entry of its own, written at once: the connection may stay open for days. Without the headers, which are in
/// the connection's own entry.
pub(crate) fn message(message: &Message<'_>, rules: &Rules) -> Option<Output> {
    let hide = &rules.redactor;
    let url = message
        .stream
        .map_or("unknown:", |stream| text(&stream.request["url"]));
    if !wants_bodies(url, rules) {
        return None;
    }
    let events = message.name == "Network.eventSourceMessageReceived";
    let frame = &message.json["response"];
    // 1 is text, 2 is anything else, which comes as base64.
    let binary = !events && frame["opcode"].as_f64() != Some(1.0);
    let whole = if events {
        text(&message.json["data"])
    } else {
        text(&frame["payloadData"])
    };
    let (data, cut) = if binary {
        (String::new(), false)
    } else {
        cut(hide.body(whole, ""), rules.max_body)
    };
    let mut entry = json!({
        "startedDateTime": local(message.wall, rules.offset),
        "time": 0,
        "request": {
            "method": "GET", "url": hide.url(url), "httpVersion": "", "headers": [],
            "queryString": [], "cookies": [], "headersSize": -1, "bodySize": 0,
        },
        "response": {
            "status": if events { 200 } else { 101 }, "statusText": "", "httpVersion": "", "headers": [],
            "cookies": [], "content": { "size": 0, "mimeType": "" }, "redirectURL": "", "headersSize": -1,
            "bodySize": -1,
        },
        "cache": {},
        "timings": timings_none(0.0),
        "_state": "message",
        "_resourceType": if events { "eventsource" } else { "websocket" },
        "_requestId": message.id,
    });
    if events {
        entry["response"]["content"] =
            json!({ "size": whole.len(), "mimeType": "text/event-stream", "text": data });
        entry["_event"] = json!({
            "name": text(&message.json["eventName"]),
            "id": hide.body(text(&message.json["eventId"]), ""),
        });
    } else {
        let sent = message.name == "Network.webSocketFrameSent";
        // The form the browser's own export uses.
        entry["_webSocketMessages"] = json!([{
            "type": if sent { "send" } else { "receive" },
            "time": message.wall,
            "opcode": if binary { 2 } else { 1 },
            "data": data,
        }]);
    }
    if binary {
        entry["_bodyMissing"] =
            json!({ "message": format!("not text, about {} bytes", whole.len() / 4 * 3) });
    }
    if cut {
        entry["_truncated"] = json!({ "message": whole.len() });
    }
    if !message.session.is_empty() {
        entry["_session"] = message.session.into();
    }
    Some(Output::Entry {
        line: entry.to_string(),
        urgent: true,
    })
}

/// A call or a form was sent whose text did not come with the event.
pub(crate) fn sent_body_wanted(request: &Request, rules: &Rules) -> bool {
    let mime = header(&request.request["headers"], "content-type");
    request.request["hasPostData"] == true
        && !request.request["postData"].is_string()
        && wants_bodies(text(&request.request["url"]), rules)
        && (mime.is_empty() || is_text(mime))
}

/// The answer to a script's call, or to a form that was sent: a page made by the server can be the receipt.
pub(crate) fn received_body_wanted(request: &Request, rules: &Rules) -> bool {
    let Some(response) = &request.response else {
        return false;
    };
    let redirect = (300..400).contains(&(response["status"].as_f64().unwrap_or_default() as i64));
    let form = request.kind == "Document" && request.request["method"] != "GET";
    !redirect
        && (form || matches!(request.kind.as_str(), "Fetch" | "XHR"))
        && wants_bodies(text(&request.request["url"]), rules)
        && is_text(text(&response["mimeType"]))
}

/// The text in the browser's answer.
pub(crate) fn answered(answer: &str, side: Side) -> Result<String, String> {
    let mut answer: Value =
        serde_json::from_str(answer).map_err(|_| "unreadable answer from the browser")?;
    let key = match side {
        Side::Sent => "postData",
        Side::Received => "body",
    };
    let Value::String(body) = answer[key].take() else {
        return Err("no text in the browser's answer".into());
    };
    if answer["base64Encoded"] == true {
        // Text in a letter set the browser did not recognise.
        return base64(&body)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .ok_or("unreadable text".into());
    }
    Ok(body)
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut held) = (0_u32, 0);
    for byte in text.bytes().filter(|byte| *byte != b'=') {
        let six = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(six);
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    Some(out)
}

pub(crate) fn wants_bodies(url: &str, rules: &Rules) -> bool {
    rules.bodies
        && (rules.body_urls.is_empty()
            || rules
                .body_urls
                .iter()
                .any(|part| url.contains(part.as_str())))
}

pub(crate) fn is_text(mime: &str) -> bool {
    let mime = mime.to_ascii_lowercase();
    [
        "text/",
        "json",
        "xml",
        "x-www-form-urlencoded",
        "multipart/form-data",
        "javascript",
        "graphql",
    ]
    .iter()
    .any(|kind| mime.contains(kind))
}

/// At most `max` bytes, never through the middle of a letter. Whether it was cut.
pub(crate) fn cut(mut text: String, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let end = (0..=max)
        .rev()
        .find(|at| text.is_char_boundary(*at))
        .unwrap_or(0);
    text.truncate(end);
    (text, true)
}

fn local(wall: f64, offset: fn(OffsetDateTime) -> UtcOffset) -> String {
    let millis = (wall * 1000.0).round() as i128;
    OffsetDateTime::from_unix_timestamp_nanos(millis * 1_000_000)
        .ok()
        .and_then(|at| at.to_offset(offset(at)).format(LOCAL).ok())
        .unwrap_or_else(|| "1970-01-01T00:00:00.000+00:00".to_owned())
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn headers(headers: &Value, hide: &Redactor) -> Value {
    let Some(headers) = headers.as_object() else {
        return json!([]);
    };
    headers
        .iter()
        .flat_map(|(name, value)| {
            // The same header sent twice arrives as lines of one value.
            text(value)
                .split('\n')
                .map(move |value| json!({ "name": name, "value": hide.header(name, value) }))
        })
        .collect()
}

pub(crate) fn header<'a>(headers: &'a Value, wanted: &str) -> &'a str {
    headers
        .as_object()
        .and_then(|headers| {
            headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
        })
        .map(|(_, value)| text(value))
        .unwrap_or_default()
}

fn query(clean_url: &str) -> Value {
    let query = clean_url
        .split('#')
        .next()
        .and_then(|url| url.split_once('?'))
        .map(|(_, query)| query);
    query
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            json!({ "name": name, "value": value })
        })
        .collect()
}

fn cache(request: &Request, response: &Value) -> Option<&'static str> {
    if request.memory_cache {
        return Some("memory");
    }
    [
        ("fromDiskCache", "disk"),
        ("fromServiceWorker", "service-worker"),
        ("fromPrefetchCache", "prefetch"),
    ]
    .into_iter()
    .find(|(key, _)| response[*key] == true)
    .map(|(_, name)| name)
}

fn initiator(initiator: &Value, hide: &Redactor) -> Value {
    let first = &initiator["stack"]["callFrames"][0];
    let url = initiator["url"]
        .as_str()
        .unwrap_or_else(|| text(&first["url"]));
    let line = initiator["lineNumber"]
        .as_i64()
        .or(first["lineNumber"].as_i64());
    let mut out = json!({ "type": text(&initiator["type"]) });
    if !url.is_empty() {
        out["url"] = hide.url(url).into();
    }
    if let Some(line) = line {
        out["lineNumber"] = line.into();
    }
    out
}

/// How HAR splits the time, worked out the way the browser's own export does.
fn timings(request: &Request, response: &Value, total: f64) -> Value {
    let timing = &response["timing"];
    let step = |from: &str, to: &str| {
        let (from, to) = (
            timing[from].as_f64().unwrap_or(-1.0),
            timing[to].as_f64().unwrap_or(-1.0),
        );
        if from >= 0.0 && to >= from {
            round(to - from)
        } else {
            -1.0
        }
    };
    if !timing.is_object() {
        return timings_none(total);
    }
    let first = ["dnsStart", "connectStart", "sendStart"]
        .iter()
        .filter_map(|key| timing[*key].as_f64())
        .find(|start| *start >= 0.0)
        .unwrap_or(0.0);
    let blocked = (millis(number(&timing["requestTime"]) - request.started) + first).max(0.0);
    let (dns, connect, ssl) = (
        step("dnsStart", "dnsEnd"),
        step("connectStart", "connectEnd"),
        step("sslStart", "sslEnd"),
    );
    let (send, wait) = (
        step("sendStart", "sendEnd").max(0.0),
        step("sendEnd", "receiveHeadersEnd").max(0.0),
    );
    let before = blocked + dns.max(0.0) + connect.max(0.0) + send + wait;
    json!({
        "blocked": round(blocked), "dns": dns, "connect": connect, "ssl": ssl, "send": send, "wait": wait,
        "receive": round((total - before).max(0.0)),
    })
}

fn timings_none(total: f64) -> Value {
    json!({ "blocked": -1, "dns": -1, "connect": -1, "ssl": -1, "send": 0, "wait": total, "receive": 0 })
}

fn millis(seconds: f64) -> f64 {
    round(seconds * 1000.0)
}

fn round(millis: f64) -> f64 {
    (millis * 1000.0).round() / 1000.0
}
