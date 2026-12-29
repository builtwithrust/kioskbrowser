//! Turns a closed day into its compressed form: a real HAR for the network log, the same text for the events log.
//! Line by line, so a big day needs no memory.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::GzEncoder;
use serde::de::IgnoredAny;
use serde_json::json;

/// Compresses `day` beside itself and removes the original once the new file is safely on the disk. Never
/// overwrites a file. Gives the new path and how many lines could not be read (kept in the HAR as `_broken`).
pub fn archive(day: &Path, kiosk: &str, version: &str) -> io::Result<(PathBuf, usize)> {
    let name = day
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let har = name.ends_with(".jsonl");
    let target = free_name(day, name, har);
    let working = target.with_extension("tmp");
    let result = (|| {
        let from = BufReader::new(File::open(day)?);
        let mut to = GzEncoder::new(BufWriter::new(File::create(&working)?), Compression::fast());
        let broken = if har {
            write_har(from, &mut to, kiosk, version)?
        } else {
            copy(from, &mut to)?
        };
        to.finish()?
            .into_inner()
            .map_err(|error| error.into_error())?
            .sync_all()?;
        // Fails while another program holds the day's file open: then nothing has changed, and it is tried again.
        let old = day.with_extension("old");
        fs::rename(day, &old)?;
        fs::rename(&working, &target)?;
        fs::remove_file(&old)?;
        Ok(broken)
    })();
    match result {
        Ok(broken) => Ok((target, broken)),
        Err(error) => {
            let _ = fs::remove_file(&working);
            Err(error)
        }
    }
}

/// `net-2026-12-28.jsonl` becomes `net-2026-12-28.har.gz`, or `.2.har.gz` and so on when that is taken: a clock
/// that was set back must not cost a day.
fn free_name(day: &Path, name: &str, har: bool) -> PathBuf {
    let (stem, ending) = if har {
        (name.trim_end_matches(".jsonl"), "har.gz")
    } else {
        (name.trim_end_matches(".log"), "log.gz")
    };
    let mut target = day.with_file_name(format!("{stem}.{ending}"));
    let base = stem.split('.').next().unwrap_or(stem);
    let mut part = 2;
    while target.exists() {
        target = day.with_file_name(format!("{base}.{part}.{ending}"));
        part += 1;
    }
    target
}

fn copy(mut from: impl BufRead, to: &mut impl Write) -> io::Result<usize> {
    io::copy(&mut from, to).map(|_| 0)
}

fn write_har(
    mut from: impl BufRead,
    to: &mut impl Write,
    kiosk: &str,
    version: &str,
) -> io::Result<usize> {
    har_start(to, kiosk, version)?;
    let mut line = Vec::new();
    let mut broken = Vec::new();
    let mut first = true;
    while from.read_until(b'\n', &mut line)? > 0 {
        let entry = trimmed(&line);
        if serde_json::from_slice::<IgnoredAny>(entry).is_ok() {
            to.write_all(if first { b"\n" } else { b",\n" })?;
            to.write_all(entry)?;
            first = false;
        } else if !entry.is_empty() {
            broken.push(String::from_utf8_lossy(entry).into_owned());
        }
        line.clear();
    }
    har_end(to, &broken)?;
    Ok(broken.len())
}

/// Entries follow, one per line, separated by `,\n`: whoever reads it back can go line by line too.
pub(crate) fn har_start(to: &mut impl Write, kiosk: &str, version: &str) -> io::Result<()> {
    write!(
        to,
        r#"{{"log":{{"version":"1.2","creator":{{"name":"Kiosk Browser","version":{}}},"_kiosk":{},"pages":[],"entries":["#,
        json!(version),
        json!(kiosk)
    )
}

pub(crate) fn har_end(to: &mut impl Write, broken: &[String]) -> io::Result<()> {
    write!(to, "\n],\"_broken\":{}}}}}", json!(broken))
}

/// Without the line's end, and without the zeros a power cut can leave in a file.
pub(crate) fn trimmed(line: &[u8]) -> &[u8] {
    let junk = |byte: &u8| *byte == 0 || byte.is_ascii_whitespace();
    let start = line
        .iter()
        .position(|byte| !junk(byte))
        .unwrap_or(line.len());
    let end = line
        .iter()
        .rposition(|byte| !junk(byte))
        .map_or(start, |last| last + 1);
    &line[start..end]
}
