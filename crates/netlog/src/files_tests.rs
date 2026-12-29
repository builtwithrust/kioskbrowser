use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::read::GzDecoder;
use time::macros::datetime;

use super::*;

const NOON: OffsetDateTime = datetime!(2026-12-28 12:00 +8);
const NEXT: OffsetDateTime = datetime!(2026-12-29 00:00:01 +8);

/// A folder of its own for each test, removed afterwards.
struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("netlog-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir.join("log"))
    }

    fn folder(&self) -> Folder {
        Folder {
            dir: self.0.clone(),
            kiosk: "KIOSK-1".into(),
            version: "1.2.3".into(),
            compress: true,
            max_file: 1024 * 1024,
            min_free: 0,
            free: |_| None,
            background: || {},
        }
    }

    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file))
            .unwrap_or_else(|error| panic!("{file}: {error}, have {:?}", self.list()))
    }

    fn unzip(&self, file: &str) -> String {
        let mut text = String::new();
        GzDecoder::new(File::open(self.0.join(file)).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    fn write(&self, file: &str, bytes: &[u8]) {
        fs::create_dir_all(&self.0).unwrap();
        fs::write(self.0.join(file), bytes).unwrap();
    }

    fn list(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .map(|dir| {
                dir.flatten()
                    .map(|file| file.file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Until the compressing thread has reported.
fn settle(files: &mut Files, now: OffsetDateTime) {
    for _ in 0..500 {
        files.tick(now);
        if files.archiving.is_none() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("the day was never compressed");
}

#[test]
fn midnight_starts_a_new_file_and_makes_a_har_of_the_old() {
    let place = Place::new("midnight");
    let mut files = Files::new(place.folder(), NOON);
    files.entry(r#"{"total":185.50}"#, false, NOON);
    files.entry(r#"{"total":2}"#, false, NOON);
    files.event(Level::Info, "start\nversion=1", NOON);
    files.tick(NOON);
    assert_eq!(
        place.read("net-2026-12-28.jsonl"),
        "{\"total\":185.50}\n{\"total\":2}\n"
    );
    assert_eq!(
        place.read("events-2026-12-28.log"),
        "2026-12-28T12:00:00.000+08:00 INFO  start version=1\n"
    );

    settle(&mut files, NOON);
    assert!(!files.is_new_day(NOON) && files.is_new_day(NEXT));
    files.new_day(NEXT);
    files.entry(r#"{"total":3}"#, false, NEXT);
    settle(&mut files, NEXT);
    files.tick(NEXT);
    assert_eq!(
        place.list(),
        [
            "events-2026-12-28.log.gz",
            "events-2026-12-29.log",
            "net-2026-12-28.har.gz",
            "net-2026-12-29.jsonl"
        ]
    );
    let har = place.unzip("net-2026-12-28.har.gz");
    assert!(
        har.contains("\n{\"total\":185.50},\n{\"total\":2}\n"),
        "one entry a line, digits kept: {har}"
    );
    let har: serde_json::Value = serde_json::from_str(&har).unwrap();
    assert_eq!(har["log"]["version"], "1.2");
    assert_eq!(har["log"]["_kiosk"], "KIOSK-1");
    assert_eq!(har["log"]["entries"].as_array().unwrap().len(), 2);
}

#[test]
fn a_start_after_a_power_cut_goes_on_and_loses_nothing() {
    let place = Place::new("powercut");
    place.write("net-2026-12-28.jsonl", b"{\"a\":1}\n{\"half\":");
    place.write(
        "net-2026-12-27.jsonl",
        b"{\"b\":1}\n{\"sale\":18\0\0\0\n\0\0\0{\"b\":2}\n\0\0",
    );
    place.write("net-2026-12-26.tmp", b"junk");
    place.write("net-2026-12-25.old", b"{\"c\":1}\n");
    let mut files = Files::new(place.folder(), NOON);
    files.entry(r#"{"a":2}"#, true, NOON);
    settle(&mut files, NOON);
    assert_eq!(
        place.read("net-2026-12-28.jsonl"),
        "{\"a\":1}\n{\"half\":\n{\"a\":2}\n"
    );
    let har: serde_json::Value =
        serde_json::from_str(&place.unzip("net-2026-12-27.har.gz")).unwrap();
    assert_eq!(har["log"]["entries"].as_array().unwrap().len(), 2);
    assert_eq!(
        har["log"]["_broken"][0], "{\"sale\":18",
        "the cut line is kept as it is"
    );
    assert!(place.unzip("net-2026-12-25.har.gz").contains("{\"c\":1}"));
    assert!(
        place
            .read("events-2026-12-28.log")
            .contains("unreadable_lines=1")
    );
    assert!(
        !place
            .list()
            .iter()
            .any(|name| name.ends_with(".tmp") || name.ends_with(".old"))
    );
}

#[test]
fn a_clock_set_back_overwrites_no_day() {
    let place = Place::new("clock");
    place.write("net-2026-12-27.har.gz", b"earlier");
    place.write("net-2026-12-27.jsonl", b"{\"b\":1}\n");
    place.write("net-2026-12-28.har.gz", b"earlier");
    let mut files = Files::new(place.folder(), NOON);
    files.entry("{}", true, NOON);
    settle(&mut files, NOON);
    assert_eq!(place.read("net-2026-12-27.har.gz"), "earlier");
    assert!(place.unzip("net-2026-12-27.2.har.gz").contains("{\"b\":1}"));
    assert_eq!(place.read("net-2026-12-28.2.jsonl"), "{}\n");
    // A few seconds back over midnight is still the new day.
    files.new_day(NEXT);
    assert!(!files.is_new_day(datetime!(2026-12-28 23:59:58 +8)));
    assert!(files.is_new_day(datetime!(2026-12-28 10:00 +8)));
}

#[test]
fn a_big_day_goes_on_in_a_second_file() {
    let place = Place::new("big");
    let folder = Folder {
        max_file: 10,
        ..place.folder()
    };
    let mut files = Files::new(folder.clone(), NOON);
    for line in [
        "{\"aaaaaaa\":1}",
        "{\"b\":1}",
        "{\"ccccccc\":1}",
        "{\"d\":1}",
    ] {
        files.entry(line, true, NOON);
    }
    drop(files);
    Files::new(folder, NOON).entry("{\"e\":1}", true, NOON);
    assert_eq!(place.read("net-2026-12-28.jsonl"), "{\"aaaaaaa\":1}\n");
    assert_eq!(
        place.read("net-2026-12-28.2.jsonl"),
        "{\"b\":1}\n{\"ccccccc\":1}\n"
    );
    assert_eq!(
        place.read("net-2026-12-28.3.jsonl"),
        "{\"d\":1}\n{\"e\":1}\n"
    );
}

#[test]
fn a_nearly_full_disk_pauses_the_log_and_says_what_is_missing() {
    static FREE: AtomicU64 = AtomicU64::new(1000);
    let place = Place::new("full");
    let folder = Folder {
        min_free: 500,
        free: |_| Some(FREE.load(Ordering::Relaxed)),
        ..place.folder()
    };
    let mut files = Files::new(folder, NOON);
    files.entry("{\"a\":1}", true, NOON);
    let set = |free, files: &mut Files| {
        FREE.store(free, Ordering::Relaxed);
        files.space_checked = None;
        files.tick(NOON);
    };
    set(400, &mut files);
    files.entry("{\"b\":1}", true, NOON);
    files.entry("{\"c\":1}", true, NOON);
    set(510, &mut files);
    files.entry("{\"d\":1}", true, NOON);
    set(600, &mut files);
    files.entry("{\"e\":1}", true, NOON);
    assert_eq!(place.read("net-2026-12-28.jsonl"), "{\"a\":1}\n{\"e\":1}\n");
    let events = place.read("events-2026-12-28.log");
    assert!(
        events.contains("ERROR network log paused reason=\"disk nearly full"),
        "{events}"
    );
    assert!(
        events.contains("network log resumed not_logged=3"),
        "{events}"
    );
}

#[test]
fn a_folder_that_cannot_be_written_holds_lines_until_it_can() {
    let place = Place::new("blocked");
    // A file where the folder should be.
    fs::create_dir_all(place.0.parent().unwrap()).unwrap();
    fs::write(&place.0, "in the way").unwrap();
    let mut files = Files::new(place.folder(), NOON);
    files.entry("{\"a\":1}", true, NOON);
    files.entry("{\"b\":1}", true, NOON);
    fs::remove_file(&place.0).unwrap();
    files.tick(NOON);
    assert_eq!(place.read("net-2026-12-28.jsonl"), "{\"a\":1}\n{\"b\":1}\n");
    let events = place.read("events-2026-12-28.log");
    assert!(
        events.contains("paused") && events.contains("resumed not_logged=0"),
        "{events}"
    );
}

#[test]
fn compressing_can_be_switched_off() {
    let place = Place::new("plain");
    place.write("net-2026-12-27.jsonl", b"{}\n");
    let mut files = Files::new(
        Folder {
            compress: false,
            ..place.folder()
        },
        NOON,
    );
    settle(&mut files, NOON);
    assert_eq!(place.list(), ["net-2026-12-27.jsonl"]);
}
