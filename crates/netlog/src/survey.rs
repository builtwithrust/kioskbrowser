//! What a website uses, worked out from its events: decides whether websocket, frame and worker capture is
//! needed, and which names carry sign-in secrets. Holds names only, never values.

use std::collections::BTreeSet;
use std::fmt;

use serde_json::Value;

#[derive(Debug, Default)]
pub struct Survey {
    pub requests: usize,
    pub failed: usize,
    pub websockets: BTreeSet<String>,
    pub websocket_messages: usize,
    /// Frames and workers with their own session: `type origin`.
    pub other_sessions: BTreeSet<String>,
    pub from_service_worker: usize,
    pub headers_sent: BTreeSet<String>,
    pub headers_received: BTreeSet<String>,
    /// `METHOD origin/path` of each script call or form post.
    pub calls: BTreeSet<String>,
    /// Field names in bodies both ways, websocket messages and URL parameters.
    pub fields: BTreeSet<String>,
    pub unreadable: usize,
}

impl Survey {
    pub fn add(&mut self, name: &str, json: &str) {
        let Ok(event) = serde_json::from_str::<Value>(json) else {
            self.unreadable += 1;
            return;
        };
        match name {
            "Network.requestWillBeSent" => self.request(&event),
            "Network.requestWillBeSentExtraInfo" => {
                names(&event["headers"], &mut self.headers_sent)
            }
            "Network.responseReceived" => {
                if event["response"]["fromServiceWorker"] == true {
                    self.from_service_worker += 1;
                }
                names(&event["response"]["headers"], &mut self.headers_received);
            }
            "Network.responseReceivedExtraInfo" => {
                names(&event["headers"], &mut self.headers_received)
            }
            "Network.loadingFailed" => self.failed += 1,
            "Network.webSocketCreated" => {
                self.websockets
                    .insert(without_query(text(&event["url"])).to_owned());
            }
            "Network.webSocketFrameSent" | "Network.webSocketFrameReceived" => {
                self.websocket_messages += 1;
                // Only text: a binary message arrives as base64.
                if event["response"]["opcode"] == 1 {
                    self.body(text(&event["response"]["payloadData"]));
                }
            }
            "Target.attachedToTarget" => {
                let target = &event["targetInfo"];
                let url = without_query(text(&target["url"]));
                self.other_sessions
                    .insert(format!("{} {url}", text(&target["type"])));
            }
            _ => {}
        }
    }

    /// Any text sent or received: a request, an answer or a websocket message.
    pub fn body(&mut self, body: &str) {
        match serde_json::from_str::<Value>(body) {
            Ok(value) => json_names(&value, &mut self.fields),
            Err(_) => form_names(body, &mut self.fields),
        }
    }

    fn request(&mut self, event: &Value) {
        self.requests += 1;
        let request = &event["request"];
        names(&request["headers"], &mut self.headers_sent);
        let url = text(&request["url"]);
        if url.starts_with("data:") {
            return;
        }
        if let Some((_, query)) = url.split_once('?') {
            // An address may mix flags with fields: `?kiosk&token=...`.
            let names = query.split(['&', '#']).filter_map(form_name);
            self.fields.extend(names.map(str::to_owned));
        }
        let method = text(&request["method"]);
        if matches!(text(&event["type"]), "XHR" | "Fetch") || method == "POST" {
            self.calls
                .insert(format!("{method} {}", without_query(url)));
        }
        if let Some(body) = request["postData"].as_str() {
            self.body(body);
        }
    }
}

impl fmt::Display for Survey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "requests: {} ({} failed)", self.requests, self.failed)?;
        writeln!(
            f,
            "answered by a service worker: {}",
            self.from_service_worker
        )?;
        writeln!(f, "websocket messages: {}", self.websocket_messages)?;
        writeln!(f, "unreadable events: {}", self.unreadable)?;
        for (title, set) in [
            ("websockets", &self.websockets),
            ("other frames and workers", &self.other_sessions),
            ("calls", &self.calls),
            ("headers sent", &self.headers_sent),
            ("headers received", &self.headers_received),
            ("field names", &self.fields),
        ] {
            writeln!(f, "{title}: {}", if set.is_empty() { "none" } else { "" })?;
            for item in set {
                writeln!(f, "  {item}")?;
            }
        }
        Ok(())
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn without_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

fn names(headers: &Value, into: &mut BTreeSet<String>) {
    if let Some(headers) = headers.as_object() {
        into.extend(headers.keys().map(|name| name.to_ascii_lowercase()));
    }
}

fn form_names(form: &str, into: &mut BTreeSet<String>) {
    // Only if all of it looks like a form. A bare token, `dGVzdA==`, must not pass for a name.
    let names: Option<Vec<_>> = form.split('&').map(form_name).collect();
    into.extend(names.into_iter().flatten().map(str::to_owned));
}

fn form_name(pair: &str) -> Option<&str> {
    let (name, value) = pair.split_once('=')?;
    (is_name(name) && !value.chars().all(|c| c == '=')).then_some(name)
}

/// Looks like something a programmer named, not like an identifier or a token used as one.
fn is_name(name: &str) -> bool {
    name.len() <= 40
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.[]%$".contains(c))
        && name.chars().filter(char::is_ascii_digit).count() <= 4
}

fn json_names(value: &Value, into: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (name, value) in map {
                if is_name(name) {
                    into.insert(name.clone());
                }
                json_names(value, into);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| json_names(item, into)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sale_gives_names_and_never_values() {
        let mut survey = Survey::default();
        survey.add(
            "Network.requestWillBeSent",
            r#"{"type":"Fetch","request":{"url":"https://pos.test/api/checkout?kiosk&token=S3CRET","method":"POST",
               "headers":{"X-Auth":"S3CRET"},"postData":"{\"pin\":\"S3CRET\",\"items\":[{\"price\":45}]}"}}"#,
        );
        survey.add(
            "Network.requestWillBeSentExtraInfo",
            r#"{"headers":{"Cookie":"sid=S3CRET"}}"#,
        );
        assert_eq!(survey.requests, 1);
        assert!(survey.calls.contains("POST https://pos.test/api/checkout"));
        for name in ["token", "pin", "items", "price"] {
            assert!(survey.fields.contains(name), "{name}");
        }
        assert!(survey.headers_sent.contains("cookie") && survey.headers_sent.contains("x-auth"));
        assert!(!survey.to_string().contains("S3CRET"));
    }

    #[test]
    fn sockets_frames_and_workers_are_noticed() {
        let mut survey = Survey::default();
        survey.add(
            "Network.webSocketCreated",
            r#"{"url":"wss://pos.test/live?access_token=S3CRET"}"#,
        );
        survey.add(
            "Network.webSocketFrameReceived",
            r#"{"response":{"opcode":1,"payloadData":"{\"change\":14.5}"}}"#,
        );
        survey.add(
            "Target.attachedToTarget",
            r#"{"targetInfo":{"type":"iframe","url":"https://pay.test/card?key=S3CRET"}}"#,
        );
        survey.add(
            "Network.responseReceived",
            r#"{"response":{"fromServiceWorker":true,"headers":{}}}"#,
        );
        assert!(survey.websockets.contains("wss://pos.test/live"));
        assert_eq!(survey.websocket_messages, 1);
        assert!(survey.fields.contains("change"));
        assert!(
            survey
                .other_sessions
                .contains("iframe https://pay.test/card")
        );
        assert_eq!(survey.from_service_worker, 1);
        assert!(!survey.to_string().contains("S3CRET"));
    }

    #[test]
    fn a_bare_token_is_not_a_field_name() {
        let mut survey = Survey::default();
        for body in [
            "dGVzdA==",
            "dGVzdA=",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmN=x",
            "amount=5&dGVzdA==",
            r#"{"9f86d081884c7d659a2feaa0c55ad015":{}}"#,
        ] {
            survey.body(body);
        }
        survey.add(
            "Network.webSocketFrameReceived",
            r#"{"response":{"opcode":2,"payloadData":"a=b"}}"#,
        );
        assert!(survey.fields.is_empty(), "{:?}", survey.fields);
        survey.body("amount=5&card[cvv]=1");
        assert_eq!(survey.fields.len(), 2);
    }

    #[test]
    fn an_unreadable_event_is_counted() {
        let mut survey = Survey::default();
        survey.add("Network.loadingFailed", "{");
        assert_eq!((survey.unreadable, survey.failed), (1, 0));
    }
}
