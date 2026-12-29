//! Errors the page itself reports: "the page threw an error at 14:03" is often the answer.

use std::time::Duration;

use serde_json::Value;

use crate::Redactor;
use crate::entry::cut;

/// The browser events for it. Handed in the same way as the network's.
pub const CONSOLE: &[&str] = &["Runtime.exceptionThrown", "Runtime.consoleAPICalled"];

/// A page that fails over and over must not fill the disk.
const PER_MINUTE: u32 = 30;
const MAX_TEXT: usize = 2000;

#[derive(Default)]
pub(crate) struct Console {
    minute: u64,
    seen: u32,
}

impl Console {
    pub fn line(&mut self, json: &str, now: Duration, hide: &Redactor) -> Option<String> {
        let text = describe(&serde_json::from_str(json).ok()?)?;
        let minute = now.as_secs() / 60;
        if minute != self.minute {
            (self.minute, self.seen) = (minute, 0);
        }
        self.seen += 1;
        match self.seen {
            ..=PER_MINUTE => Some(format!(
                "page error {}",
                cut(hide.body(&text, ""), MAX_TEXT).0
            )),
            seen if seen == PER_MINUTE + 1 => {
                Some("page error, more of them not logged this minute".into())
            }
            _ => None,
        }
    }
}

fn describe(event: &Value) -> Option<String> {
    let details = &event["exceptionDetails"];
    if details.is_object() {
        let text = details["exception"]["description"]
            .as_str()
            .or(details["text"].as_str())
            .unwrap_or("unknown");
        return Some(format!("uncaught {text}"));
    }
    if !matches!(event["type"].as_str(), Some("error" | "assert")) {
        return None;
    }
    let parts: Vec<_> = event["args"]
        .as_array()?
        .iter()
        .map(
            |part| match (&part["value"], part["description"].as_str()) {
                (Value::String(text), _) => text.clone(),
                (_, Some(text)) => text.to_owned(),
                (value, None) => value.to_string(),
            },
        )
        .collect();
    Some(parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(json: &str) -> Option<String> {
        Console::default().line(json, Duration::ZERO, &Redactor::default())
    }

    #[test]
    fn errors_are_told_and_chatter_is_not() {
        let thrown = r#"{"exceptionDetails":{"text":"Uncaught","exception":{"description":"TypeError: x is null\n at pay"}}}"#;
        assert_eq!(
            line(thrown).as_deref(),
            Some("page error uncaught TypeError: x is null\n at pay")
        );
        let said = r#"{"type":"error","args":[{"value":"cannot pay"},{"value":5},{"description":"Error: no"}]}"#;
        assert_eq!(
            line(said).as_deref(),
            Some("page error cannot pay 5 Error: no")
        );
        assert_eq!(line(r#"{"type":"log","args":[{"value":"hello"}]}"#), None);
        assert_eq!(line("{"), None);
    }

    #[test]
    fn secrets_are_hidden_and_floods_stopped() {
        let json = r#"{"type":"error","args":[{"value":"login failed password=X1"}]}"#;
        let mut console = Console::default();
        let mut lines =
            |second| console.line(json, Duration::from_secs(second), &Redactor::default());
        let told: Vec<_> = (0..100).filter_map(|_| lines(1)).collect();
        assert_eq!(told.len(), PER_MINUTE as usize + 1);
        assert!(told.iter().all(|line| !line.contains("X1")) && told[30].contains("more of them"));
        assert!(lines(61).is_some(), "a new minute");
    }
}
