use serde_json::json;

use super::*;
use crate::archive::archive;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("netlog-export-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, name: &str, lines: &[String]) {
        fs::write(self.0.join(name), lines.join("\n") + "\n").unwrap();
    }
    fn close(&self, name: &str) {
        archive(&self.0.join(name), "Kiosk 3", "1.0.0").unwrap();
    }
    /// The addresses' last parts, and the rest of what came out.
    fn export(&self, filter: &Filter) -> (Vec<String>, Value, Summary) {
        let mut out = Vec::new();
        let summary = export(&self.0, filter, "1.0.0", &mut out).unwrap();
        let har: Value = serde_json::from_slice(&out).unwrap();
        let entries = har["log"]["entries"].as_array().unwrap();
        assert_eq!(entries.len() as u64, summary.written);
        let names = entries
            .iter()
            .map(|entry| {
                let url = entry["request"]["url"].as_str().unwrap();
                url.rsplit('/').next().unwrap().to_owned()
            })
            .collect();
        (names, har, summary)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn entry(started: &str, name: &str, more: Value) -> String {
    let mut entry = json!({
        "startedDateTime": format!("{started}+08:00"), "time": 40.5,
        "request": {"method": "POST", "url": format!("https://pos.test/{name}")},
        "response": {"status": 200, "content": {"size": 2, "text": "{}"}},
        "_state": "done",
    });
    for (key, value) in more.as_object().unwrap() {
        entry[key] = value.clone();
    }
    entry.to_string()
}

fn plain(started: &str, name: &str) -> String {
    entry(started, name, json!({}))
}

fn between(from: &str, to: &str) -> Filter {
    Filter {
        from: Some(parse_time(from).unwrap()),
        to: Some(parse_time(to).unwrap()),
        ..Filter::default()
    }
}

fn on(day: &str) -> Filter {
    Filter::default().day(parse_day(day).unwrap())
}

#[test]
fn a_time_range_over_closed_days_parts_and_today() {
    let dir = Dir::new("range");
    dir.write(
        "net-2026-12-27.jsonl",
        &[
            plain("2026-12-27T13:00:00.000", "early"),
            plain("2026-12-27T23:00:00.000", "a"),
        ],
    );
    dir.close("net-2026-12-27.jsonl");
    dir.write(
        "net-2026-12-27.2.jsonl",
        &[plain("2026-12-27T23:30:00.000", "b")],
    );
    dir.close("net-2026-12-27.2.jsonl");
    dir.write(
        "net-2026-12-28.jsonl",
        &[
            plain("2026-12-28T09:00:00.000", "c"),
            plain("2026-12-28T09:30:00.001", "late"),
        ],
    );
    let (names, har, summary) = dir.export(&between("2026-12-27 22:00", "2026-12-28 09:30"));
    assert_eq!(names, ["a", "b", "c"]);
    assert_eq!(har["log"]["_kiosk"], "Kiosk 3");
    assert_eq!(summary.problems, Vec::<String>::new());
    assert_eq!(dir.export(&Filter::default()).0.len(), 5, "no filter: all");
}

#[test]
fn a_request_belongs_to_every_moment_it_was_under_way() {
    let dir = Dir::new("midnight");
    let over = entry(
        "2026-12-27T23:59:59.500",
        "over-midnight",
        json!({"time": 1500.0}),
    );
    dir.write("net-2026-12-27.jsonl", &[]);
    dir.write(
        "net-2026-12-28.jsonl",
        &[over, plain("2026-12-28T08:00:00.000", "morning")],
    );
    assert_eq!(dir.export(&on("2026-12-27")).0, ["over-midnight"]);
    assert_eq!(
        dir.export(&on("2026-12-28")).0,
        ["over-midnight", "morning"]
    );
}

#[test]
fn a_line_is_copied_as_it_is() {
    let dir = Dir::new("exact");
    let line = plain("2026-12-28T08:00:00.000", "x").replace("40.5", "185.50");
    dir.write("net-2026-12-28.jsonl", std::slice::from_ref(&line));
    let mut out = Vec::new();
    export(&dir.0, &Filter::default(), "1", &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains(&line));
}

#[test]
fn only_failures() {
    let dir = Dir::new("failed");
    let at = "2026-12-28T08:00:00.000";
    dir.write(
        "net-2026-12-28.jsonl",
        &[
            plain(at, "fine"),
            entry(at, "500", json!({"response": {"status": 500}})),
            entry(
                at,
                "gone",
                json!({"_state": "failed", "_error": "net::ERR_FAILED"}),
            ),
            entry(at, "no-answer", json!({"_state": "incomplete"})),
            entry(at, "socket", json!({"_state": "open"})),
        ],
    );
    let filter = Filter {
        failed_only: true,
        ..Filter::default()
    };
    assert_eq!(dir.export(&filter).0, ["500", "gone", "no-answer"]);
}

#[test]
fn an_order_by_its_number() {
    let dir = Dir::new("text");
    let at = "2026-12-28T08:00:00.000";
    dir.write(
        "net-2026-12-28.jsonl",
        &[
            plain(at, "other"),
            plain(at, "ORD-10482"),
            entry(
                at,
                "sent",
                json!({"request": {"url": "https://pos.test/sent",
                "postData": {"text": "{\"order\":\"ORD-10482\"}"}}}),
            ),
            entry(
                at,
                "received",
                json!({"response": {"status": 200,
                "content": {"text": "{\"order\":\"ord-10482\",\"note\":\"é \\\"x\\\"\"}"}}}),
            ),
        ],
    );
    let text = |part: &str| Filter {
        text_contains: Some(part.into()),
        ..Filter::default()
    };
    assert_eq!(
        dir.export(&text("ORD-10482")).0,
        ["ORD-10482", "sent", "received"]
    );
    assert_eq!(dir.export(&text("É \\\"X")).0, ["received"]);
    let url = Filter {
        url_contains: Some("/Sent".into()),
        ..Filter::default()
    };
    assert_eq!(dir.export(&url).0, ["sent"]);
}

#[test]
fn what_is_missing_is_said() {
    let dir = Dir::new("missing");
    dir.write(
        "net-2026-12-26.jsonl",
        &[plain("2026-12-26T08:00:00.000", "a"), "{\"cut".into()],
    );
    dir.close("net-2026-12-26.jsonl");
    // Today: the last line is only half written.
    fs::write(
        dir.0.join("net-2026-12-28.jsonl"),
        plain("2026-12-28T08:00:00.000", "b") + "\n{\"star",
    )
    .unwrap();
    let (names, har, summary) = dir.export(&between("2026-12-26 00:00", "2026-12-28 23:00"));
    assert_eq!(names, ["a", "b"]);
    assert_eq!(har["log"]["_broken"], json!(["{\"cut", "{\"star"]));
    assert_eq!(summary.unreadable, 2);
    assert_eq!(
        summary.problems,
        ["there is no network log for 2026-12-27".to_owned()]
    );

    // A copy that ends too early.
    let path = dir.0.join("net-2026-12-26.har.gz");
    let bytes = fs::read(&path).unwrap();
    fs::write(&path, &bytes[..bytes.len() - 12]).unwrap();
    let (_, _, summary) = dir.export(&on("2026-12-26"));
    assert!(
        summary.problems[0].contains("net-2026-12-26.har.gz could not be read to its end"),
        "{:?}",
        summary.problems
    );
}

#[test]
fn a_day_caught_while_it_was_being_closed() {
    let dir = Dir::new("old");
    dir.write(
        "net-2026-12-27.old",
        &[plain("2026-12-27T08:00:00.000", "a")],
    );
    dir.write("net-2026-12-27.har.tmp", &["half".into()]);
    assert_eq!(dir.export(&on("2026-12-27")).0, ["a"]);
    dir.write(
        "net-2026-12-27.jsonl",
        &[plain("2026-12-27T08:00:00.000", "a")],
    );
    dir.close("net-2026-12-27.jsonl");
    dir.write(
        "net-2026-12-27.old",
        &[plain("2026-12-27T08:00:00.000", "a")],
    );
    assert_eq!(dir.export(&on("2026-12-27")).0, ["a"], "not twice");
}

#[test]
fn the_kiosk_of_a_day_still_open() {
    let dir = Dir::new("name");
    dir.write(
        "net-2026-12-28.jsonl",
        &[plain("2026-12-28T08:00:00.000", "a")],
    );
    assert_eq!(dir.export(&Filter::default()).1["log"]["_kiosk"], "unknown");
    dir.write(
        "events-2026-12-20.log",
        &[
            "2026-12-20T08:00:00.000+08:00 INFO  start version=1.0.0 kiosk=\"Lobby 2\" settings=x"
                .into(),
        ],
    );
    dir.write(
        "events-2026-12-28.log",
        &["2026-12-28T08:00:00.000+08:00 INFO  navigation finished".into()],
    );
    assert_eq!(dir.export(&Filter::default()).1["log"]["_kiosk"], "Lobby 2");
}

#[test]
fn times_as_people_write_them() {
    assert!(
        parse_time("2026-12-28 14:00").is_some() && parse_time("2026-12-28T14:00:05").is_some()
    );
    assert!(parse_time("14:00").is_none() && parse_day("28-12-2026").is_none());
}
