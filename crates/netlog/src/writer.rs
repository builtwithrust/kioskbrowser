//! The log's own thread and the queue in front of it. Whoever hands something in never waits: when the queue is
//! full it is dropped and counted, and the count is written into the log.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use time::OffsetDateTime;

use crate::console::Console;
use crate::files::{Files, Folder};
use crate::{Ask, Output, RawEvent, Rules, Tracker};

const MAX_QUEUED: usize = 4096;
/// Also a limit by size: a few very large answers must not eat the kiosk's memory.
const MAX_QUEUED_BYTES: usize = 32 * 1024 * 1024;
const TICK: Duration = Duration::from_secs(1);
const STOP_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Info => "INFO ",
            Self::Warn => "WARN ",
            Self::Error => "ERROR",
        }
    }
}

enum Message {
    Network(RawEvent),
    Body(Ask, Result<String, String>),
    Event(Level, String, SystemTime),
    PageGone,
    Stop,
}

impl Message {
    fn size(&self) -> usize {
        match self {
            Self::Network(event) => event.json.len(),
            Self::Body(_, Ok(text)) | Self::Event(_, text, _) => text.len(),
            Self::Body(_, Err(_)) | Self::PageGone | Self::Stop => 0,
        }
    }
}

/// For handing things to the log, from any thread.
#[derive(Clone)]
pub struct Handle {
    queue: SyncSender<Message>,
    bytes: Arc<AtomicUsize>,
    dropped: Arc<AtomicU64>,
}

impl Handle {
    pub fn network(&self, event: RawEvent) {
        self.send(Message::Network(event));
    }

    /// The browser's answer to what the log asked for.
    pub fn body(&self, ask: Ask, answer: Result<String, String>) {
        self.send(Message::Body(ask, answer));
    }

    /// The page's process is gone: what it had asked for gets no end any more.
    pub fn page_gone(&self) {
        self.send(Message::PageGone);
    }

    /// Something that happened and is not a request: `what key=value ...`. Secrets are hidden in it.
    pub fn event(&self, level: Level, text: impl Into<String>) {
        self.send(Message::Event(level, text.into(), SystemTime::now()));
    }

    fn send(&self, message: Message) {
        let size = message.size();
        let queued = self.bytes.fetch_add(size, Ordering::Relaxed);
        if queued + size > MAX_QUEUED_BYTES && queued > 0 || self.queue.try_send(message).is_err() {
            self.bytes.fetch_sub(size, Ordering::Relaxed);
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub struct Log {
    handle: Handle,
    thread: Option<JoinHandle<()>>,
}

impl Log {
    /// Never fails: a folder that cannot be written is tried again and again. `ask` is called on the log's thread
    /// and must not wait: it passes the question on to the browser.
    pub fn start(folder: Folder, rules: Rules, ask: impl Fn(Ask) + Send + 'static) -> Self {
        let (queue, receive) = sync_channel(MAX_QUEUED);
        let handle = Handle {
            queue,
            bytes: Arc::default(),
            dropped: Arc::default(),
        };
        let (bytes, dropped) = (Arc::clone(&handle.bytes), Arc::clone(&handle.dropped));
        let thread = thread::Builder::new()
            .name("log".into())
            .spawn(move || Writer::new(folder, rules, Box::new(ask), receive, bytes, dropped).run())
            .ok();
        Self { handle, thread }
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    /// Writes what is still queued or open, but never holds up the program for long.
    pub fn stop(mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        let end = Instant::now() + STOP_WAIT;
        while self.handle.queue.try_send(Message::Stop).is_err()
            && !thread.is_finished()
            && Instant::now() < end
        {
            thread::sleep(Duration::from_millis(20));
        }
        while !thread.is_finished() && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

struct Writer {
    files: Files,
    tracker: Tracker,
    console: Console,
    rules: Rules,
    ask: Box<dyn Fn(Ask)>,
    receive: Receiver<Message>,
    bytes: Arc<AtomicUsize>,
    dropped: Arc<AtomicU64>,
    since: Instant,
    ticked: Instant,
    out: Vec<Output>,
}

impl Writer {
    fn new(
        folder: Folder,
        rules: Rules,
        ask: Box<dyn Fn(Ask)>,
        receive: Receiver<Message>,
        bytes: Arc<AtomicUsize>,
        dropped: Arc<AtomicU64>,
    ) -> Self {
        Self {
            files: Files::new(folder, local(&rules, SystemTime::now())),
            tracker: Tracker::new(rules.clone()),
            console: Console::default(),
            rules,
            ask,
            receive,
            bytes,
            dropped,
            since: Instant::now(),
            ticked: Instant::now(),
            out: Vec::new(),
        }
    }

    fn run(mut self) {
        // A fault in here must cost at most what was being written, never the log, and never the kiosk.
        while catch_unwind(AssertUnwindSafe(|| self.work())).is_err() {
            self.out.clear();
            let open = self.tracker.open_count();
            self.tracker = Tracker::new(self.rules.clone());
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let text =
                    format!("log fault, one event and the open requests were lost open={open}");
                self.files.event(Level::Error, &text, self.now());
            }));
        }
    }

    fn work(&mut self) {
        loop {
            let wait = TICK.saturating_sub(self.ticked.elapsed());
            let message = self.receive.recv_timeout(wait);
            if let Ok(message) = &message {
                self.bytes.fetch_sub(message.size(), Ordering::Relaxed);
            }
            match message {
                Ok(Message::Network(event)) if event.name.starts_with("Runtime.") => {
                    if let Some(text) =
                        self.console
                            .line(&event.json, self.since.elapsed(), &self.rules.redactor)
                    {
                        self.files.event(Level::Error, &text, self.now());
                    }
                }
                Ok(Message::Network(event)) => {
                    self.tracker
                        .event(&event, self.since.elapsed(), &mut self.out);
                    self.write();
                }
                Ok(Message::PageGone) => {
                    self.tracker.close(self.since.elapsed(), &mut self.out);
                    self.write();
                }
                Ok(Message::Body(ask, answer)) => {
                    self.tracker.body(&ask, answer, &mut self.out);
                    self.write();
                }
                Ok(Message::Event(level, text, at)) => {
                    let text = self.rules.redactor.line(&text);
                    self.files.event(level, &text, local(&self.rules, at));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    self.tracker.close(self.since.elapsed(), &mut self.out);
                    self.write();
                    self.report_dropped();
                    self.files.close(self.now());
                    return;
                }
            }
            if self.ticked.elapsed() >= TICK {
                self.tick();
            }
        }
    }

    fn tick(&mut self) {
        self.ticked = Instant::now();
        let now = self.now();
        if self.files.is_new_day(now) {
            self.tracker.midnight(self.since.elapsed(), &mut self.out);
            self.write();
            self.files.new_day(now);
        }
        self.tracker.tick(self.since.elapsed(), &mut self.out);
        self.write();
        self.report_dropped();
        self.files.tick(now);
    }

    fn write(&mut self) {
        let now = self.now();
        for output in self.out.drain(..) {
            match output {
                Output::Entry { line, urgent } => self.files.entry(&line, urgent, now),
                Output::Ask(ask) => (self.ask)(ask),
                Output::Problem(text) => self.files.event(Level::Warn, &text, now),
            }
        }
    }

    fn report_dropped(&mut self) {
        let dropped = self.dropped.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            self.files.event(
                Level::Error,
                &format!("too busy, events not logged dropped={dropped}"),
                self.now(),
            );
        }
    }

    fn now(&self) -> OffsetDateTime {
        local(&self.rules, SystemTime::now())
    }
}

fn local(rules: &Rules, at: SystemTime) -> OffsetDateTime {
    let at = OffsetDateTime::from(at);
    at.to_offset((rules.offset)(at))
}

#[cfg(test)]
#[path = "writer_tests.rs"]
mod tests;
