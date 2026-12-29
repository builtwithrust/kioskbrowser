use std::fs;
use std::path::PathBuf;

use super::*;

fn folder(name: &str) -> (PathBuf, Folder) {
    let dir = std::env::temp_dir().join(format!("netlog-writer-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let folder = Folder {
        dir: dir.clone(),
        kiosk: "KIOSK-1".into(),
        version: "1".into(),
        compress: true,
        max_file: u64::MAX,
        min_free: 0,
        free: |_| None,
        background: || {},
    };
    (dir, folder)
}

fn read(dir: &PathBuf, start: &str) -> String {
    let file = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .find(|file| file.file_name().to_string_lossy().starts_with(start))
        .unwrap_or_else(|| panic!("no {start}"));
    fs::read_to_string(file.path()).unwrap()
}

fn start_of(id: usize) -> RawEvent {
    RawEvent {
        name: "Network.requestWillBeSent",
        session: String::new(),
        json: format!(
            r#"{{"requestId":"{id}","timestamp":1,"wallTime":1798435159,"request":{{"url":"https://pos.test/{id}?token=X1","method":"GET"}}}}"#
        ),
    }
}

#[test]
fn everything_handed_in_is_in_the_files_after_a_stop() {
    let (dir, folder) = folder("stop");
    let log = Log::start(folder, Rules::default(), |_| {});
    let handle = log.handle();
    for id in 0..500 {
        handle.network(start_of(id));
    }
    handle.event(Level::Info, "navigation url=https://pos.test/?token=X1 ok");
    log.stop();
    let net = read(&dir, "net-");
    assert_eq!(net.lines().count(), 500);
    assert!(
        net.lines()
            .all(|line| line.contains("\"_state\":\"incomplete\""))
    );
    let events = read(&dir, "events-");
    assert!(
        events.contains("token=[redacted] ok") && !net.contains("X1"),
        "{events}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_full_queue_drops_counts_and_never_waits() {
    let (queue, _receive) = sync_channel(2);
    let handle = Handle {
        queue,
        bytes: Arc::default(),
        dropped: Arc::default(),
    };
    for id in 0..5 {
        handle.network(start_of(id));
    }
    assert_eq!(handle.dropped.load(Ordering::Relaxed), 3);

    let (queue, _receive) = sync_channel(99);
    let handle = Handle {
        queue,
        bytes: Arc::default(),
        dropped: Arc::default(),
    };
    for _ in 0..3 {
        handle.event(Level::Info, "x".repeat(MAX_QUEUED_BYTES / 2));
    }
    assert_eq!(handle.dropped.load(Ordering::Relaxed), 1);
}

#[test]
fn what_was_dropped_is_in_the_log() {
    let (dir, folder) = folder("dropped");
    let log = Log::start(folder, Rules::default(), |_| {});
    log.handle().dropped.store(7, Ordering::Relaxed);
    log.stop();
    assert!(read(&dir, "events-").contains("dropped=7"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_fault_in_the_log_is_noted_and_the_log_goes_on() {
    let (dir, folder) = folder("fault");
    static FAULTS: AtomicU64 = AtomicU64::new(0);
    // The time zone is asked for each entry: the first one fails.
    let rules = Rules {
        offset: |at| {
            if at.unix_timestamp() == 1_798_435_159 && FAULTS.fetch_add(1, Ordering::Relaxed) == 0 {
                panic!("made up");
            }
            time::UtcOffset::UTC
        },
        max_open: 1,
        ..Rules::default()
    };
    let log = Log::start(folder, rules, |_| {});
    for id in 0..4 {
        log.handle().network(start_of(id));
    }
    log.stop();
    assert!(read(&dir, "events-").contains("log fault"));
    assert!(read(&dir, "net-").contains("pos.test/3"));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn an_answer_is_asked_for_and_written_with_the_request() {
    let (dir, folder) = folder("ask");
    let (send, asked) = std::sync::mpsc::channel();
    let log = Log::start(folder, Rules::default(), move |ask| send.send(ask).unwrap());
    let handle = log.handle();
    let say = |name, json: &str| {
        handle.network(RawEvent {
            name,
            session: String::new(),
            json: json.into(),
        })
    };
    say(
        "Network.requestWillBeSent",
        r#"{"requestId":"1","type":"Fetch","timestamp":1,"wallTime":1798435159,"request":{"url":"https://pos.test/pay","method":"POST"}}"#,
    );
    say(
        "Network.responseReceived",
        r#"{"requestId":"1","type":"Fetch","response":{"status":200,"mimeType":"application/json"}}"#,
    );
    say(
        "Network.loadingFinished",
        r#"{"requestId":"1","timestamp":2}"#,
    );
    let ask = asked.recv_timeout(Duration::from_secs(5)).unwrap();
    handle.body(
        ask,
        Ok(r#"{"body":"{\"change\":14.50,\"token\":\"X1\"}","base64Encoded":false}"#.into()),
    );
    log.stop();
    let net = read(&dir, "net-");
    assert!(
        net.contains(r#"{\"change\":14.50,\"token\":\"[redacted]\"}"#),
        "{net}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_page_that_is_gone_leaves_its_open_requests_in_the_log() {
    let (dir, folder) = folder("gone");
    let log = Log::start(folder, Rules::default(), |_| {});
    log.handle().network(start_of(1));
    log.handle().page_gone();
    log.handle().event(Level::Info, "after");
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end
        && !fs::read_dir(&dir).is_ok_and(|mut dir| {
            dir.any(|file| {
                file.is_ok_and(|file| file.file_name().to_string_lossy().starts_with("net-"))
            })
        })
    {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        read(&dir, "net-").contains("incomplete"),
        "written at once, not at the stop"
    );
    log.stop();
    let _ = fs::remove_dir_all(dir);
}
