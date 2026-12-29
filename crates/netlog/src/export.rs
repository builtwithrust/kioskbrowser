//! Reads day files back and writes the wanted requests as one plain HAR. Line by line, so a big day needs no memory,
//! and it never touches the log itself.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use flate2::read::MultiGzDecoder;
use serde::Deserialize;
use serde_json::Value;
use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use time::{Date, Duration, PrimitiveDateTime, Time};

use crate::archive::{har_end, har_start, trimmed};

const DAY: &[BorrowedFormatItem<'_>] = format_description!("[year]-[month]-[day]");
const MINUTE: &[BorrowedFormatItem<'_>] =
    format_description!("[year]-[month]-[day] [hour]:[minute]");
const SECOND: &[BorrowedFormatItem<'_>] =
    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");
/// An entry's own time without its offset: people ask for the time the kiosk showed, on whatever computer they are.
const STARTED: &[BorrowedFormatItem<'_>] =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond]");
/// More days than this without a log are not worth naming one by one.
const MAX_MISSING: usize = 31;

/// Which requests are wanted. Everything set must fit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// The kiosk's own time. A request that was under way at any moment from `from` up to `to` counts.
    pub from: Option<PrimitiveDateTime>,
    pub to: Option<PrimitiveDateTime>,
    pub failed_only: bool,
    pub url_contains: Option<String>,
    /// In the address or in what was sent or received.
    pub text_contains: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub written: u64,
    /// Lines cut by a power cut. They go along under `_broken`, whatever the filter says.
    pub unreadable: usize,
    /// What the reader must know: a day without a log, a file that ends too early.
    pub problems: Vec<String>,
}

/// `2026-12-28`
pub fn parse_day(text: &str) -> Option<Date> {
    Date::parse(text, DAY).ok()
}

/// `2026-12-28 14:00` or with seconds
pub fn parse_time(text: &str) -> Option<PrimitiveDateTime> {
    let text = text.replacen('T', " ", 1);
    PrimitiveDateTime::parse(&text, MINUTE)
        .or_else(|_| PrimitiveDateTime::parse(&text, SECOND))
        .ok()
}

impl Filter {
    pub fn day(mut self, day: Date) -> Self {
        self.from = Some(day.with_time(Time::MIDNIGHT));
        self.to = Some(day.with_time(Time::MAX));
        self
    }

    /// A request is in the log of the day it ended: one from just before midnight is in the next day's.
    fn may_hold(&self, day: Date) -> bool {
        self.from.is_none_or(|from| day >= from.date())
            && self
                .to
                .is_none_or(|to| Some(day) <= to.date().next_day().or(Some(Date::MAX)))
    }

    fn wants(&self, entry: &Entry<'_>) -> bool {
        self.in_time(entry)
            && (!self.failed_only || entry.failed())
            && self
                .url_contains
                .as_ref()
                .is_none_or(|part| contains(&entry.request.url, part))
            && self
                .text_contains
                .as_ref()
                .is_none_or(|part| entry.mentions(part))
    }

    fn in_time(&self, entry: &Entry<'_>) -> bool {
        if self.from.is_none() && self.to.is_none() {
            return true;
        }
        let started = entry.started.get(..23).unwrap_or(&entry.started);
        let Ok(start) = PrimitiveDateTime::parse(started, STARTED) else {
            // Rather one too many than one missing.
            return true;
        };
        let end = start + Duration::milliseconds(entry.time.clamp(0.0, 1e12) as i64);
        self.from.is_none_or(|from| end >= from) && self.to.is_none_or(|to| start <= to)
    }
}

/// What the filters look at. The line itself is copied as it is.
#[derive(Deserialize)]
struct Entry<'a> {
    #[serde(borrow, rename = "startedDateTime")]
    started: Cow<'a, str>,
    #[serde(default)]
    time: f64,
    #[serde(borrow)]
    request: Request<'a>,
    #[serde(borrow)]
    response: Response<'a>,
    #[serde(borrow, default, rename = "_state")]
    state: Cow<'a, str>,
    #[serde(default, rename = "_error")]
    error: Option<Value>,
    #[serde(default, rename = "_webSocketMessages")]
    messages: Option<Value>,
}

#[derive(Deserialize)]
struct Request<'a> {
    #[serde(borrow)]
    url: Cow<'a, str>,
    #[serde(default, rename = "postData")]
    sent: Option<Value>,
}

#[derive(Deserialize)]
struct Response<'a> {
    #[serde(default)]
    status: i64,
    #[serde(borrow, default)]
    content: Content<'a>,
}

#[derive(Default, Deserialize)]
struct Content<'a> {
    #[serde(borrow, default)]
    text: Cow<'a, str>,
}

impl Entry<'_> {
    /// Also what never got its answer: that is what a disputed sale can look like.
    fn failed(&self) -> bool {
        self.error.is_some()
            || self.response.status >= 400
            || !matches!(&*self.state, "done" | "open" | "message" | "")
    }

    fn mentions(&self, part: &str) -> bool {
        contains(&self.request.url, part)
            || contains(&self.response.content.text, part)
            || self.request.sent.as_ref().is_some_and(|v| holds(v, part))
            || self.messages.as_ref().is_some_and(|v| holds(v, part))
    }
}

/// Capitals don't matter.
fn contains(text: &str, part: &str) -> bool {
    text.contains(part) || text.to_lowercase().contains(&part.to_lowercase())
}

fn holds(value: &Value, part: &str) -> bool {
    match value {
        Value::String(text) => contains(text, part),
        Value::Array(items) => items.iter().any(|item| holds(item, part)),
        Value::Object(fields) => fields.values().any(|field| holds(field, part)),
        _ => false,
    }
}

/// Writes what `filter` wants from the log folder `dir` to `out`. Works while the kiosk is writing there.
pub fn export(
    dir: &Path,
    filter: &Filter,
    version: &str,
    out: &mut impl Write,
) -> io::Result<Summary> {
    let mut files = day_files(dir)?;
    files.retain(|(day, ..)| filter.may_hold(*day));
    let mut summary = Summary {
        problems: missing_days(filter, &files.iter().map(|(day, ..)| *day).collect()),
        ..Summary::default()
    };
    har_start(out, &kiosk_name(dir, &files), version)?;
    let mut broken = Vec::new();
    for (_, _, path) in &files {
        let mut trouble = |error: io::Error| {
            summary.problems.push(format!(
                "{} could not be read to its end, requests may be missing: {error}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        };
        let mut reader = match open(path) {
            Ok(reader) => reader,
            Err(error) => {
                trouble(error);
                continue;
            }
        };
        let mut line = Vec::new();
        loop {
            line.clear();
            let ended = match reader.read_until(b'\n', &mut line) {
                Ok(len) => len == 0,
                Err(error) => {
                    trouble(error);
                    true
                }
            };
            match read(trimmed(&line)) {
                Line::Entry(text, entry) => {
                    if filter.wants(&entry) {
                        out.write_all(if summary.written == 0 { b"\n" } else { b",\n" })?;
                        out.write_all(text)?;
                        summary.written += 1;
                    }
                }
                Line::Broken(mut lines) => broken.append(&mut lines),
                Line::Frame => {}
            }
            if ended {
                break;
            }
        }
    }
    har_end(out, &broken)?;
    summary.unreadable = broken.len();
    Ok(summary)
}

enum Line<'a> {
    Entry(&'a [u8], Box<Entry<'a>>),
    Broken(Vec<String>),
    /// The start or the end of a closed day's HAR, or an empty line.
    Frame,
}

fn read(line: &[u8]) -> Line<'_> {
    if line.is_empty() || line.starts_with(br#"{"log":"#) {
        return Line::Frame;
    }
    if let Some(rest) = line.strip_prefix(br#"],"_broken":"#) {
        let list = rest.strip_suffix(b"}}").unwrap_or(rest);
        return Line::Broken(serde_json::from_slice(list).unwrap_or_default());
    }
    let text = line.strip_suffix(b",").unwrap_or(line);
    match serde_json::from_slice(text) {
        Ok(entry) => Line::Entry(text, entry),
        Err(_) => Line::Broken(vec![String::from_utf8_lossy(text).into_owned()]),
    }
}

fn open(path: &Path) -> io::Result<Box<dyn BufRead>> {
    let file = File::open(path)?;
    Ok(if path.extension().is_some_and(|end| end == "gz") {
        Box::new(BufReader::with_capacity(
            64 * 1024,
            MultiGzDecoder::new(file),
        ))
    } else {
        Box::new(BufReader::with_capacity(64 * 1024, file))
    })
}

/// The network logs in the folder, oldest first: day, part of the day, path.
fn day_files(dir: &Path) -> io::Result<Vec<(Date, u32, PathBuf)>> {
    let mut files: Vec<_> = fs::read_dir(dir)?
        .flatten()
        .filter_map(|item| {
            let name = item.file_name().into_string().ok()?;
            let rest = name.strip_prefix("net-")?;
            let day = parse_day(rest.get(..10)?)?;
            let (part, ending) = match rest.get(10..)?.strip_prefix('.')?.split_once('.') {
                Some((part, ending)) if part.parse::<u32>().is_ok() => (part.parse().ok()?, ending),
                _ => (1, rest.get(11..)?),
            };
            let stem = name.strip_suffix(ending)?;
            let wanted = match ending {
                "jsonl" | "har.gz" => true,
                // Left when the power went while a day was being closed; else its compressed copy is there.
                "old" => !dir.join(format!("{stem}har.gz")).exists(),
                _ => false,
            };
            wanted.then(|| (day, part, item.path()))
        })
        .collect();
    files.sort();
    Ok(files)
}

fn missing_days(filter: &Filter, there: &BTreeSet<Date>) -> Vec<String> {
    let (Some(from), Some(to)) = (filter.from, filter.to) else {
        return if there.is_empty() {
            vec!["there is no network log for this time".into()]
        } else {
            Vec::new()
        };
    };
    std::iter::successors(Some(from.date()), |day| day.next_day())
        .take_while(|day| *day <= to.date())
        .filter(|day| !there.contains(day))
        .take(MAX_MISSING)
        .map(|day| {
            format!(
                "there is no network log for {}",
                day.format(DAY).unwrap_or_default()
            )
        })
        .collect()
}

/// Closed days carry it; for today's it is in the events log, where the program last started.
fn kiosk_name(dir: &Path, files: &[(Date, u32, PathBuf)]) -> String {
    #[derive(Deserialize)]
    struct Head {
        #[serde(rename = "_kiosk")]
        kiosk: String,
    }
    let from_har = files
        .iter()
        .filter(|(.., path)| path.extension().is_some_and(|end| end == "gz"))
        .find_map(|(.., path)| {
            let mut line = Vec::new();
            open(path)
                .ok()?
                .take(64 * 1024)
                .read_until(b'\n', &mut line)
                .ok()?;
            // `{"log":{...,"pages":[],"entries":[` closed by hand is a whole document.
            let head = trimmed(&line).strip_prefix(br#"{"log":"#)?;
            let closed = [head, b"]}"].concat();
            Some(serde_json::from_slice::<Head>(&closed).ok()?.kiosk)
        });
    from_har
        .or_else(|| name_in_events(dir))
        .unwrap_or_else(|| "unknown".into())
}

fn name_in_events(dir: &Path) -> Option<String> {
    let mut logs: Vec<_> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|item| item.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("events-")
                        && (name.ends_with(".log") || name.ends_with(".log.gz"))
                })
        })
        .collect();
    logs.sort();
    logs.iter().rev().find_map(|path| {
        open(path)
            .ok()?
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| {
                let (_, rest) = line.split_once(" INFO  start version=")?;
                let (_, rest) = rest.split_once("kiosk=\"")?;
                Some(rest.split_once('"')?.0.to_owned())
            })
            .last()
    })
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
