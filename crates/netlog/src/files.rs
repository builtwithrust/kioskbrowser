//! The log folder: one network log and one events log per day. Trouble with the disk pauses the log and says so
//! afterwards; it is never passed on to the caller.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use time::{Date, OffsetDateTime};

use crate::archive::archive;
use crate::writer::Level;

const DAY: &[BorrowedFormatItem<'_>] = format_description!("[year]-[month]-[day]");
const STAMP: &[BorrowedFormatItem<'_>] = format_description!(
    "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3][offset_hour sign:mandatory]:[offset_minute]"
);
/// Kept in memory while the disk refuses: enough for a short lock, not enough to weigh on the kiosk.
const MAX_WAITING: usize = 4 * 1024 * 1024;
const MAX_WAITING_EVENTS: usize = 200;
const SPACE_EVERY: Duration = Duration::from_secs(10);
/// Forced onto the disk at most this often: a power cut then costs a sale only within this time.
const SYNC_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
pub struct Folder {
    pub dir: PathBuf,
    /// Which kiosk this is, in every closed day.
    pub kiosk: String,
    pub version: String,
    pub compress: bool,
    /// A day's file above this continues in the next: `net-2026-12-28.2.jsonl`.
    pub max_file: u64,
    /// The network log pauses below this much free space.
    pub min_free: u64,
    /// Free bytes where the folder is. None: not known, go on.
    pub free: fn(&Path) -> Option<u64>,
    /// Called at the start of the thread that compresses: make it a quiet one.
    pub background: fn(),
}

/// One file that is only added to.
#[derive(Default)]
struct Appender {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    waiting: Vec<u8>,
    unsynced: bool,
}

impl Appender {
    fn new(path: PathBuf) -> Self {
        let size = fs::metadata(&path).map_or(0, |meta| meta.len());
        Self {
            path,
            size,
            ..Self::default()
        }
    }

    fn add(&mut self, line: &str) -> bool {
        if !self.waiting.is_empty() && self.waiting.len() + line.len() > MAX_WAITING {
            return false;
        }
        self.waiting.extend_from_slice(line.as_bytes());
        self.waiting.push(b'\n');
        true
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.waiting.is_empty() {
            return Ok(());
        }
        if self.file.is_none() {
            if let Some(dir) = self.path.parent() {
                fs::create_dir_all(dir)?;
            }
            let mut file = OpenOptions::new()
                .read(true)
                .append(true)
                .create(true)
                .open(&self.path)?;
            // A power cut can leave half a line: ours starts on a new one.
            if file.seek(SeekFrom::End(0))? > 0 {
                let mut last = [0];
                file.seek(SeekFrom::End(-1))?;
                file.read_exact(&mut last)?;
                if last != *b"\n" {
                    file.write_all(b"\n")?;
                }
            }
            self.file = Some(file);
        }
        if let Some(file) = &mut self.file {
            while !self.waiting.is_empty() {
                match file.write(&self.waiting) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    // What is written is written, also when the next piece fails.
                    Ok(len) => {
                        self.waiting.drain(..len);
                        self.size += len as u64;
                        self.unsynced = true;
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    fn sync(&mut self) {
        if let Some(file) = &self.file
            && self.unsynced
        {
            let _ = file.sync_data();
            self.unsynced = false;
        }
    }
}

pub(crate) struct Files {
    folder: Folder,
    day: Date,
    net: Appender,
    events: Appender,
    /// Event lines the disk has not taken yet.
    late: VecDeque<String>,
    /// Why nothing goes into the network log now, and how much was lost by it.
    paused: Option<String>,
    lost: u64,
    space_checked: Option<Instant>,
    synced: Option<Instant>,
    sync_wanted: bool,
    archiving: Option<Receiver<Vec<(Level, String)>>>,
}

impl Files {
    /// `now` is local time, here and below.
    pub fn new(folder: Folder, now: OffsetDateTime) -> Self {
        let day = now.date();
        let mut files = Self {
            net: Appender::new(net_path(&folder.dir, day, folder.max_file)),
            events: Appender::new(folder.dir.join(format!("events-{}.log", name(day)))),
            folder,
            day,
            late: VecDeque::new(),
            paused: None,
            lost: 0,
            space_checked: None,
            synced: None,
            sync_wanted: false,
            archiving: None,
        };
        files.check_space(now);
        files.archive_closed_days();
        files
    }

    /// Whether `now` belongs to another day's log. A clock corrected by a little just after midnight stays.
    pub fn is_new_day(&self, now: OffsetDateTime) -> bool {
        let date = now.date();
        date != self.day && !(Some(self.day) == date.next_day() && now.hour() == 23)
    }

    pub fn new_day(&mut self, now: OffsetDateTime) {
        self.write_net(now);
        self.write_events();
        self.net.sync();
        self.events.sync();
        self.day = now.date();
        self.net = Appender::new(net_path(&self.folder.dir, self.day, self.folder.max_file));
        self.events = Appender::new(
            self.folder
                .dir
                .join(format!("events-{}.log", name(self.day))),
        );
        self.archive_closed_days();
    }

    pub fn entry(&mut self, line: &str, urgent: bool, now: OffsetDateTime) {
        if self.paused.is_some() && self.net.waiting.is_empty() || !self.net.add(line) {
            self.lost += 1;
            return;
        }
        if urgent {
            self.sync_wanted = true;
            self.write_net(now);
        }
    }

    pub fn event(&mut self, level: Level, text: &str, now: OffsetDateTime) {
        let stamp = now.format(STAMP).unwrap_or_default();
        let text = text.replace(['\r', '\n'], " ");
        if self.late.len() >= MAX_WAITING_EVENTS {
            self.late.pop_front();
        }
        self.late
            .push_back(format!("{stamp} {} {text}", level.name()));
        self.write_events();
        self.sync_wanted = true;
    }

    /// Call about every second.
    pub fn tick(&mut self, now: OffsetDateTime) {
        if self
            .space_checked
            .is_none_or(|at| at.elapsed() >= SPACE_EVERY)
        {
            self.check_space(now);
        }
        self.write_net(now);
        self.write_events();
        if let Some(done) = &self.archiving
            && let Ok(results) = done.try_recv()
        {
            self.archiving = None;
            for (level, text) in results {
                self.event(level, &text, now);
            }
        }
        if self.sync_wanted && self.synced.is_none_or(|at| at.elapsed() >= SYNC_EVERY) {
            self.sync();
        }
    }

    pub fn close(&mut self, now: OffsetDateTime) {
        self.write_net(now);
        self.write_events();
        self.sync();
    }

    fn sync(&mut self) {
        self.net.sync();
        self.events.sync();
        self.sync_wanted = false;
        self.synced = Some(Instant::now());
    }

    fn write_net(&mut self, now: OffsetDateTime) {
        match self.net.flush() {
            Ok(())
                if self
                    .paused
                    .as_deref()
                    .is_some_and(|why| !why.starts_with("disk")) =>
            {
                self.resume(now)
            }
            Ok(()) => {}
            Err(error) => {
                self.net.file = None;
                self.pause(format!("cannot write: {error}"), now);
            }
        }
        if self.net.size >= self.folder.max_file && self.net.waiting.is_empty() {
            self.net.sync();
            self.net = Appender::new(net_path(&self.folder.dir, self.day, self.folder.max_file));
        }
    }

    fn write_events(&mut self) {
        while let Some(line) = self.late.front() {
            if self.events.waiting.is_empty() && !self.events.add(line) {
                return;
            }
            if self.events.flush().is_err() {
                // The line stays in `late`; only what the file already took must not be repeated.
                self.events.waiting.clear();
                self.events.file = None;
                return;
            }
            self.late.pop_front();
        }
    }

    fn check_space(&mut self, now: OffsetDateTime) {
        self.space_checked = Some(Instant::now());
        // The folder may not exist yet.
        let Some(place) = self.folder.dir.ancestors().find(|dir| dir.is_dir()) else {
            return;
        };
        let Some(free) = (self.folder.free)(place) else {
            return;
        };
        let full = self
            .paused
            .as_deref()
            .is_some_and(|why| why.starts_with("disk"));
        if free < self.folder.min_free {
            self.pause(
                format!("disk nearly full, {} MB free", free / 1024 / 1024),
                now,
            );
        } else if full && free >= self.folder.min_free + self.folder.min_free / 10 {
            self.resume(now);
        }
    }

    fn pause(&mut self, why: String, now: OffsetDateTime) {
        if self.paused.is_none() {
            self.event(
                Level::Error,
                &format!("network log paused reason=\"{why}\""),
                now,
            );
            self.paused = Some(why);
        }
    }

    fn resume(&mut self, now: OffsetDateTime) {
        self.paused = None;
        let lost = std::mem::take(&mut self.lost);
        self.event(
            Level::Warn,
            &format!("network log resumed not_logged={lost}"),
            now,
        );
    }

    /// On a thread of its own: a big day takes a while, and requests keep coming.
    fn archive_closed_days(&mut self) {
        // The one still running has listed its files already; the next start or midnight takes the rest.
        if self.archiving.as_ref().is_some_and(|done| {
            matches!(done.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty))
        }) {
            return;
        }
        let (folder, today) = (self.folder.clone(), name(self.day));
        let (send, receive) = channel();
        let spawned = thread::Builder::new()
            .name("archive".into())
            .spawn(move || {
                (folder.background)();
                let _ = send.send(archive_all(&folder, &today));
            });
        self.archiving = spawned.is_ok().then_some(receive);
    }
}

fn archive_all(folder: &Folder, today: &str) -> Vec<(Level, String)> {
    let Ok(listing) = fs::read_dir(&folder.dir) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for path in listing.flatten().map(|item| item.path()) {
        let Some(file) = path.file_name().and_then(|file| file.to_str()) else {
            continue;
        };
        let Some(rest) = file.strip_prefix("net-").or(file.strip_prefix("events-")) else {
            continue;
        };
        if file.ends_with(".tmp") {
            // Half made when the power went; its day's file is still there.
            let _ = fs::remove_file(&path);
            continue;
        }
        if rest.starts_with(today) {
            continue;
        }
        let mut path = path.clone();
        if let Some(stem) = file.strip_suffix(".old") {
            // The power went while its compressed copy was put in place. Better twice than not at all.
            let ending = if file.starts_with("net-") {
                "jsonl"
            } else {
                "log"
            };
            let back = path.with_file_name(format!("{stem}.{ending}"));
            if back.exists() || fs::rename(&path, &back).is_err() {
                continue;
            }
            path = back;
        }
        if !folder.compress
            || !matches!(
                path.extension().and_then(|end| end.to_str()),
                Some("jsonl" | "log")
            )
        {
            continue;
        }
        let shown = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match archive(&path, &folder.kiosk, &folder.version) {
            Ok((_, 0)) => results.push((Level::Info, format!("day closed file={shown}"))),
            Ok((_, broken)) => {
                results.push((
                    Level::Warn,
                    format!("day closed file={shown} unreadable_lines={broken}"),
                ));
            }
            Err(error) => {
                results.push((
                    Level::Error,
                    format!(
                        "day not compressed, will be tried again file={shown} error=\"{error}\""
                    ),
                ));
            }
        }
    }
    results
}

fn name(day: Date) -> String {
    day.format(DAY).unwrap_or_else(|_| "unknown".into())
}

/// The file to go on with: the day's last one, or the next when that is full.
fn net_path(dir: &Path, day: Date, max_file: u64) -> PathBuf {
    let day = name(day);
    let path = |part: u32, ending: &str| {
        dir.join(if part == 1 {
            format!("net-{day}.{ending}")
        } else {
            format!("net-{day}.{part}.{ending}")
        })
    };
    let mut part = 1;
    for next in 1.. {
        let taken = |part| path(part, "jsonl").exists() || path(part, "har.gz").exists();
        if next > 1 && !taken(next) {
            break;
        }
        part = next;
    }
    let last = path(part, "jsonl");
    let full = fs::metadata(&last).is_ok_and(|meta| meta.len() >= max_file);
    if full || path(part, "har.gz").exists() {
        path(part + 1, "jsonl")
    } else {
        last
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
