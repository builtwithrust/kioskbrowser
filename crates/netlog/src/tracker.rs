//! Follows every request from its start to its end and gives one log entry when it ends. A request that hangs,
//! is cut off by a shutdown, or is one too many still gets its entry, marked so.

use std::collections::VecDeque;
use std::time::Duration;

use serde_json::{Map, Value};
use time::{OffsetDateTime, UtcOffset};

use crate::entry;
use crate::{RawEvent, Redactor};

/// How long an ended request waits for what the browser still owes: the headers as really sent and received,
/// which come as separate events in any order.
const LATE: Duration = Duration::from_secs(2);
/// Headers that arrived before their request, kept this many at most.
const MAX_EARLY: usize = 64;

#[derive(Debug, Clone)]
pub struct Rules {
    pub redactor: Redactor,
    /// Leave out what only builds the page: documents, scripts, styles, pictures, fonts.
    pub only_xhr: bool,
    /// Log what script calls and form posts say.
    pub bodies: bool,
    /// Only for addresses holding one of these. Empty: all.
    pub body_urls: Vec<String>,
    pub max_body: usize,
    /// A request still open after this gets a `pending` entry at once.
    pub pending_after: Duration,
    pub max_open: usize,
    /// The local time zone at a moment.
    pub offset: fn(OffsetDateTime) -> UtcOffset,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            redactor: Redactor::default(),
            only_xhr: false,
            bodies: true,
            body_urls: Vec::new(),
            max_body: 256 * 1024,
            pending_after: Duration::from_secs(30),
            max_open: 2000,
            offset: |at| UtcOffset::local_offset_at(at).unwrap_or(UtcOffset::UTC),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// One line for the network log: a complete HAR entry.
    Entry {
        line: String,
        /// A failure, or a transaction: goes to the disk at once.
        urgent: bool,
    },
    /// The browser must be asked for a text. The answer goes to `Tracker::body`.
    Ask(Ask),
    /// Something the log could not hold, for the events log. Never holds content.
    Problem(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Sent,
    Received,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub session: String,
    pub id: String,
    pub side: Side,
}

/// A text the browser has to be asked for.
#[derive(Debug, Default)]
pub(crate) enum Body {
    /// Not wanted, or it came with the request.
    #[default]
    None,
    Asked,
    Got(String),
    Missing(String),
}

/// What became of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Done,
    Failed,
    Cancelled,
    /// Still going: its last entry follows when it ends.
    Pending,
    /// A websocket that is open. Its last entry follows when it closes.
    Open,
    /// The end was never seen: shutdown, or too many at once.
    Incomplete,
}

/// The end of a request, in the browser's own seconds.
#[derive(Debug, Clone)]
pub(crate) struct End {
    pub at: f64,
    pub state: State,
    pub bytes: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Request {
    pub session: String,
    pub id: String,
    pub kind: String,
    /// Seconds since 1970, and the same moment in the browser's own seconds.
    pub wall: f64,
    pub started: f64,
    pub request: Value,
    pub initiator: Value,
    pub frame: String,
    pub response: Option<Value>,
    pub headers_sent: Option<Value>,
    pub headers_received: Option<Value>,
    pub memory_cache: bool,
    pub end: Option<End>,
    seen: Duration,
    ended: Duration,
    reported: bool,
    owes_response_headers: bool,
    pub sent: Body,
    pub received: Body,
}

impl Request {
    fn is(&self, session: &str, id: &str) -> bool {
        self.id == id && self.session == session
    }
}

enum Headers {
    Sent(Value),
    Received(Value),
}

pub struct Tracker {
    rules: Rules,
    /// Oldest first. A redirect leaves several with the same id.
    open: VecDeque<Request>,
    early: VecDeque<(String, String, Headers)>,
    /// Wall clock minus the browser's own clock, from the latest request.
    epoch: f64,
}

impl Tracker {
    pub fn new(rules: Rules) -> Self {
        Self {
            rules,
            open: VecDeque::new(),
            early: VecDeque::new(),
            epoch: 0.0,
        }
    }

    /// `now` is any clock that only moves forward.
    pub fn event(&mut self, event: &RawEvent, now: Duration, out: &mut Vec<Output>) {
        let Ok(mut json) = serde_json::from_str::<Value>(&event.json) else {
            out.push(Output::Problem(format!("unreadable event {}", event.name)));
            return;
        };
        let Some(id) = json["requestId"].as_str().map(str::to_owned) else {
            out.push(Output::Problem(format!(
                "event without a request {}",
                event.name
            )));
            return;
        };
        let session = event.session.as_str();
        match event.name {
            "Network.requestWillBeSent" => self.started(session, id, json, now, out),
            "Network.requestWillBeSentExtraInfo" => {
                self.headers(session, id, Headers::Sent(json["headers"].take()), out);
            }
            "Network.responseReceivedExtraInfo" => {
                self.headers(session, id, Headers::Received(json["headers"].take()), out);
            }
            "Network.requestServedFromCache" => {
                if let Some(request) = self.latest(session, &id) {
                    request.memory_cache = true;
                }
            }
            "Network.responseReceived" => {
                let owes = json["hasExtraInfo"] == true;
                if let Some(request) = self.latest(session, &id) {
                    request.response = Some(json["response"].take());
                    request.owes_response_headers = owes;
                    if let Some(kind) = json["type"].as_str() {
                        request.kind = kind.to_owned();
                    }
                }
            }
            "Network.loadingFinished" => {
                let end = End {
                    at: number(&json["timestamp"]),
                    state: State::Done,
                    bytes: json["encodedDataLength"].as_f64().map(|bytes| bytes as i64),
                    error: None,
                };
                self.ended(session, &id, end, now, out);
            }
            "Network.loadingFailed" => {
                let cancelled = json["canceled"] == true;
                let reason = ["blockedReason", "corsErrorStatus"]
                    .iter()
                    .find_map(|key| json[*key].as_str().or(json[*key]["corsError"].as_str()));
                let mut error = json["errorText"].as_str().unwrap_or("unknown").to_owned();
                if let Some(reason) = reason {
                    error = format!("{error} ({reason})");
                }
                let end = End {
                    at: number(&json["timestamp"]),
                    state: if cancelled {
                        State::Cancelled
                    } else {
                        State::Failed
                    },
                    bytes: None,
                    error: Some(error),
                };
                self.ended(session, &id, end, now, out);
            }
            "Network.webSocketCreated" => self.socket_created(session, id, json, now, out),
            "Network.webSocketWillSendHandshakeRequest" => {
                if let Some(request) = self.latest(session, &id) {
                    request.wall = number(&json["wallTime"]);
                    request.started = number(&json["timestamp"]);
                    request.headers_sent = Some(json["request"]["headers"].take());
                }
            }
            "Network.webSocketHandshakeResponseReceived" => {
                let at = number(&json["timestamp"]);
                if let Some(index) = self.position(session, &id) {
                    let request = &mut self.open[index];
                    request.response = Some(json["response"].take());
                    request.reported = true;
                    let end = End {
                        at,
                        state: State::Open,
                        bytes: None,
                        error: None,
                    };
                    out.extend(entry::output(request, &end, &self.rules));
                }
            }
            "Network.webSocketFrameError" => {
                let error = json["errorMessage"]
                    .as_str()
                    .unwrap_or("unknown")
                    .to_owned();
                let end = End {
                    at: number(&json["timestamp"]),
                    state: State::Failed,
                    bytes: None,
                    error: Some(error),
                };
                self.ended(session, &id, end, now, out);
            }
            "Network.webSocketClosed" => {
                let end = End {
                    at: number(&json["timestamp"]),
                    state: State::Done,
                    bytes: None,
                    error: None,
                };
                self.ended(session, &id, end, now, out);
            }
            "Network.webSocketFrameSent"
            | "Network.webSocketFrameReceived"
            | "Network.eventSourceMessageReceived" => {
                let wall = self.epoch + number(&json["timestamp"]);
                let message = entry::Message {
                    session,
                    id: &id,
                    stream: self.position(session, &id).map(|index| &self.open[index]),
                    wall,
                    name: event.name,
                    json: &json,
                };
                out.extend(entry::message(&message, &self.rules));
            }
            _ => {}
        }
    }

    /// The browser's answer to an `Output::Ask`, as it gave it, or why there is none.
    pub fn body(&mut self, ask: &Ask, answer: Result<String, String>, out: &mut Vec<Output>) {
        let index = self.open.iter().position(|request| {
            request.id == ask.id
                && match ask.side {
                    Side::Sent => {
                        matches!(request.sent, Body::Asked) && request.session == ask.session
                    }
                    Side::Received => matches!(request.received, Body::Asked),
                }
        });
        // None: it was written without, after waiting too long.
        let Some(index) = index else { return };
        let body = match answer.and_then(|answer| entry::answered(&answer, ask.side)) {
            Ok(text) => Body::Got(text),
            Err(why) => Body::Missing(why),
        };
        match ask.side {
            Side::Sent => self.open[index].sent = body,
            Side::Received => self.open[index].received = body,
        }
        self.finish_if_ready(index, out);
    }

    /// Call about every second: writes what has waited long enough.
    pub fn tick(&mut self, now: Duration, out: &mut Vec<Output>) {
        let mut index = 0;
        while index < self.open.len() {
            let request = &mut self.open[index];
            let waited = now.saturating_sub(request.ended);
            if request.end.is_some() && waited >= LATE {
                self.finish(index, out);
                continue;
            }
            if now.saturating_sub(request.seen) >= self.rules.pending_after {
                report(request, now, &self.rules, out);
            }
            index += 1;
        }
    }

    /// Before the day's log is closed: what is still going shows in it as `pending`, and is followed on into the
    /// next day, so an answer that comes after midnight is not lost.
    pub fn midnight(&mut self, now: Duration, out: &mut Vec<Output>) {
        for request in &mut self.open {
            report(request, now, &self.rules, out);
        }
    }

    /// Writes everything still open, for good: at shutdown.
    pub fn close(&mut self, now: Duration, out: &mut Vec<Output>) {
        while !self.open.is_empty() {
            self.give_up(0, now, out);
        }
        self.early.clear();
    }

    pub fn open_count(&self) -> usize {
        self.open.len()
    }

    fn started(
        &mut self,
        session: &str,
        id: String,
        mut json: Value,
        now: Duration,
        out: &mut Vec<Output>,
    ) {
        let started = number(&json["timestamp"]);
        let wall = number(&json["wallTime"]);
        self.epoch = wall - started;
        // Another start with the same id is a redirect: the one before ends here.
        if json["redirectResponse"].is_object() {
            let response = json["redirectResponse"].take();
            let owes = json["redirectHasExtraInfo"] == true;
            let bytes = response["encodedDataLength"]
                .as_f64()
                .map(|bytes| bytes as i64);
            if let Some(before) = self.latest(session, &id) {
                before.response = Some(response);
                before.owes_response_headers = owes;
                self.ended(
                    session,
                    &id,
                    End {
                        at: started,
                        state: State::Done,
                        bytes,
                        error: None,
                    },
                    now,
                    out,
                );
            }
        }
        let request = json["request"].take();
        // Pictures and such written into the page itself: no network, and they can be huge.
        if request["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("data:"))
        {
            return;
        }
        self.open_request(session, id, json, request, (wall, started), now, out);
    }

    fn socket_created(
        &mut self,
        session: &str,
        id: String,
        mut json: Value,
        now: Duration,
        out: &mut Vec<Output>,
    ) {
        let mut request = Map::new();
        request.insert("method".into(), "GET".into());
        request.insert("url".into(), json["url"].take());
        json["type"] = "WebSocket".into();
        // No time in this event; the handshake that follows has it.
        let started = OffsetDateTime::now_utc().unix_timestamp_nanos() as f64 / 1e9;
        self.open_request(
            session,
            id,
            json,
            request.into(),
            (started, started - self.epoch),
            now,
            out,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn open_request(
        &mut self,
        session: &str,
        id: String,
        mut json: Value,
        request: Value,
        (wall, started): (f64, f64),
        now: Duration,
        out: &mut Vec<Output>,
    ) {
        while self.open.len() >= self.rules.max_open.max(1) {
            self.give_up(0, now, out);
        }
        let mut request = Request {
            session: session.to_owned(),
            kind: json["type"].as_str().unwrap_or("Other").to_owned(),
            wall,
            started,
            request,
            initiator: json["initiator"].take(),
            frame: json["frameId"].as_str().unwrap_or_default().to_owned(),
            response: None,
            headers_sent: None,
            headers_received: None,
            memory_cache: false,
            end: None,
            seen: now,
            ended: now,
            reported: false,
            owes_response_headers: false,
            sent: Body::None,
            received: Body::None,
            id,
        };
        // Too long to come with the event.
        if entry::sent_body_wanted(&request, &self.rules) {
            request.sent = Body::Asked;
            out.push(Output::Ask(Ask {
                session: request.session.clone(),
                id: request.id.clone(),
                side: Side::Sent,
            }));
        }
        let mut index = 0;
        while index < self.early.len() {
            let (session, id, headers) = &self.early[index];
            let free = match headers {
                Headers::Sent(_) => request.headers_sent.is_none(),
                Headers::Received(_) => request.headers_received.is_none(),
            };
            if free
                && request.is(session, id)
                && let Some((_, _, headers)) = self.early.remove(index)
            {
                give(&mut request, headers);
            } else {
                index += 1;
            }
        }
        self.open.push_back(request);
    }

    /// Headers belong to the oldest request with that id that still lacks them.
    fn headers(&mut self, session: &str, id: String, headers: Headers, out: &mut Vec<Output>) {
        let index = self.open.iter().position(|request| {
            request.is(session, &id)
                && match headers {
                    Headers::Sent(_) => request.headers_sent.is_none(),
                    Headers::Received(_) => request.headers_received.is_none(),
                }
        });
        match index {
            Some(index) => {
                give(&mut self.open[index], headers);
                self.finish_if_ready(index, out);
            }
            None => {
                if self.early.len() >= MAX_EARLY {
                    self.early.pop_front();
                }
                self.early.push_back((session.to_owned(), id, headers));
            }
        }
    }

    fn ended(&mut self, session: &str, id: &str, end: End, now: Duration, out: &mut Vec<Output>) {
        if let Some(index) = self.position(session, id) {
            let request = &mut self.open[index];
            if request.end.is_none() {
                if end.state == State::Done && entry::received_body_wanted(request, &self.rules) {
                    request.received = Body::Asked;
                    let (session, id) = (session.to_owned(), id.to_owned());
                    out.push(Output::Ask(Ask {
                        session,
                        id,
                        side: Side::Received,
                    }));
                }
                request.end = Some(end);
                request.ended = now;
                self.finish_if_ready(index, out);
            }
        }
    }

    fn finish_if_ready(&mut self, index: usize, out: &mut Vec<Output>) {
        let request = &self.open[index];
        let waiting = request.owes_response_headers && request.headers_received.is_none()
            || matches!(request.sent, Body::Asked)
            || matches!(request.received, Body::Asked);
        if request.end.is_some() && !waiting {
            self.finish(index, out);
        }
    }

    fn finish(&mut self, index: usize, out: &mut Vec<Output>) {
        if let Some(request) = self.open.remove(index)
            && let Some(end) = &request.end
        {
            out.extend(entry::output(&request, end, &self.rules));
        }
    }

    fn give_up(&mut self, index: usize, now: Duration, out: &mut Vec<Output>) {
        let request = &mut self.open[index];
        if request.end.is_none() {
            let at = request.started + now.saturating_sub(request.seen).as_secs_f64();
            request.end = Some(End {
                at,
                state: State::Incomplete,
                bytes: None,
                error: None,
            });
        }
        self.finish(index, out);
    }

    fn latest(&mut self, session: &str, id: &str) -> Option<&mut Request> {
        self.position(session, id)
            .map(|index| &mut self.open[index])
    }

    /// The latest with that id. The page asks for a frame's document, but its end is reported by the frame's own
    /// session, so without a match there any session will do: the ids start with the process, or are random.
    fn position(&self, session: &str, id: &str) -> Option<usize> {
        self.open
            .iter()
            .rposition(|request| request.is(session, id))
            .or_else(|| self.open.iter().rposition(|request| request.id == id))
    }
}

/// Writes a request that is still going, once.
fn report(request: &mut Request, now: Duration, rules: &Rules, out: &mut Vec<Output>) {
    if request.end.is_none() && !request.reported {
        request.reported = true;
        let at = request.started + now.saturating_sub(request.seen).as_secs_f64();
        let end = End {
            at,
            state: State::Pending,
            bytes: None,
            error: None,
        };
        out.extend(entry::output(request, &end, rules));
    }
}

fn give(request: &mut Request, headers: Headers) {
    match headers {
        Headers::Sent(headers) => request.headers_sent = Some(headers),
        Headers::Received(headers) => request.headers_received = Some(headers),
    }
}

pub(crate) fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default()
}
