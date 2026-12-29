//! `kioskbrowser export ...`: the requests somebody asks for, out of the log folder, as a file the browser's own
//! developer tools open. Runs beside a kiosk that is selling, or on another computer with a copy of the folder.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use netlog::{Filter, export, parse_day, parse_time};

use crate::settings::{self, Settings};

pub const HELP: &str = r#"kioskbrowser export: writes requests from the log as a .har file

  --date 2026-12-28              one day, or
  --from "2026-12-28 14:00"      from this time (the kiosk's own time)
  --to "2026-12-28 14:30"        up to this time
  --failed-only                  only what failed, was refused or never answered
  --url-contains /api/checkout   only these addresses
  --text-contains ORD-10482      only requests with this in the address, sent or received
  --out incident.har             the file to write; one that exists is never overwritten
  --log D:\copy\log              another log folder than this kiosk's own
  --config <file>                other settings than kioskbrowser.toml beside the program

Open the file in Edge: F12, Network, Import HAR file."#;

#[derive(Debug, Default, PartialEq, Eq)]
struct Order {
    filter: Filter,
    out: PathBuf,
    log: Option<PathBuf>,
    config: Option<PathBuf>,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Order, String> {
    let mut order = Order::default();
    let mut day = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|value| !value.is_empty())
                .ok_or(format!("{arg} needs a value"))
        };
        let time = |text: String| {
            parse_time(&text).ok_or(format!(
                "{arg} needs a time like \"2026-12-28 14:00\", not \"{text}\""
            ))
        };
        let filter = &mut order.filter;
        match arg.as_str() {
            "--from" => filter.from = Some(time(value()?)?),
            "--to" => filter.to = Some(time(value()?)?),
            "--date" => {
                let text = value()?;
                day = Some(parse_day(&text).ok_or(format!(
                    "--date needs a day like 2026-12-28, not \"{text}\""
                ))?);
            }
            "--failed-only" => filter.failed_only = true,
            "--url-contains" => filter.url_contains = Some(value()?),
            "--text-contains" => filter.text_contains = Some(value()?),
            "--out" => order.out = value()?.into(),
            "--log" => order.log = Some(value()?.into()),
            "--config" => order.config = Some(value()?.into()),
            _ => return Err(format!("unknown option {arg}")),
        }
    }
    let filter = &order.filter;
    match (day, filter.from, filter.to) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
            return Err("give --date, or --from and --to, not both".into());
        }
        (None, None, None) => return Err("say when: --date, or --from and --to".into()),
        (None, Some(from), Some(to)) if from > to => return Err("--from is after --to".into()),
        _ => {}
    }
    if order.out.as_os_str().is_empty() {
        return Err("say where to write: --out incident.har".into());
    }
    if let Some(day) = day {
        order.filter = order.filter.day(day);
    }
    Ok(order)
}

/// What to tell the person, or what went wrong.
pub fn run(args: Vec<String>, home: &Path) -> Result<String, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(HELP.into());
    }
    let order = parse(args).map_err(|error| format!("{error}\n\n{HELP}"))?;
    let log = match &order.log {
        Some(log) => log.clone(),
        None => own_log(order.config.as_deref(), home)?,
    };
    let shown = order.out.display();
    let file = File::create_new(&order.out).map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => format!("{shown} exists already, choose another name"),
        _ => format!("cannot write {shown}: {error}"),
    })?;
    let mut out = BufWriter::new(file);
    let result = export(&log, &order.filter, env!("CARGO_PKG_VERSION"), &mut out)
        .and_then(|summary| out.flush().map(|()| summary));
    drop(out);
    let summary = match result {
        Ok(summary) => summary,
        Err(error) => {
            // Ours, and only half of it.
            let _ = fs::remove_file(&order.out);
            return Err(format!(
                "export from {} to {shown} failed: {error}",
                log.display()
            ));
        }
    };
    let mut notes = summary.problems;
    if summary.unreadable > 0 {
        notes.push(format!(
            "{} lines were cut short (power cut, or being written right now); they are in the file under _broken",
            summary.unreadable
        ));
    }
    let notes: String = notes.iter().map(|note| format!("\nNote: {note}")).collect();
    if summary.written == 0 {
        let _ = fs::remove_file(&order.out);
        return Err(format!(
            "No request in {} fits, nothing written.{notes}",
            log.display()
        ));
    }
    Ok(format!(
        "{} requests written to {shown}{notes}",
        summary.written
    ))
}

/// This kiosk's own log folder. Its settings need not be complete: an investigator may have only the program.
fn own_log(config: Option<&Path>, home: &Path) -> Result<PathBuf, String> {
    let path = config.map_or_else(|| home.join(settings::FILE), Path::to_owned);
    let settings = match settings::read(&path) {
        Ok(settings) => settings,
        Err(_) if config.is_none() && !path.exists() => Settings::default(),
        Err(error) => return Err(format!("{error}\nOr name the log folder with --log")),
    };
    Ok(home.join(settings.log.dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split('|').map(str::to_owned).collect()
    }

    #[test]
    fn the_readme_gives_commands_that_work() {
        let readme = include_str!("../../../README.txt");
        let commands: Vec<_> = readme
            .lines()
            .filter_map(|line| line.trim().strip_prefix("kioskbrowser export --"))
            .filter(|rest| *rest != "help")
            .collect();
        assert_eq!(commands.len(), 3);
        for command in commands {
            // Quoted parts hold a space: every second piece.
            let args = format!("--{command}")
                .split('"')
                .enumerate()
                .flat_map(|(at, part)| match at % 2 {
                    0 => part.split_whitespace().map(str::to_owned).collect(),
                    _ => vec![part.to_owned()],
                })
                .collect::<Vec<_>>();
            assert!(parse(args).is_ok(), "{command}");
        }
        assert!(readme.contains("--log ") && HELP.contains("--log "));
    }

    #[test]
    fn options() {
        let order = parse(args(
            "--from|2026-12-28 14:00|--to|2026-12-28 14:30|--out|a.har|--failed-only",
        ))
        .unwrap();
        assert!(order.filter.failed_only && order.filter.from < order.filter.to);
        assert!(
            parse(args("--date|2026-12-28|--out|a.har"))
                .unwrap()
                .filter
                .to
                .is_some()
        );
        for (text, says) in [
            ("--out|a.har", "say when"),
            ("--date|2026-12-28", "--out"),
            ("--date|yesterday|--out|a", "yesterday"),
            ("--from|14:00|--out|a", "14:00"),
            (
                "--date|2026-12-28|--to|2026-12-28 10:00|--out|a",
                "not both",
            ),
            (
                "--from|2026-12-28 11:00|--to|2026-12-28 10:00|--out|a",
                "after",
            ),
            ("--day|2026-12-28", "--day"),
            ("--date", "needs a value"),
        ] {
            let error = parse(args(text)).unwrap_err();
            assert!(error.contains(says), "{text}: {error}");
        }
    }

    #[test]
    fn writes_once_and_never_over_a_file() {
        let home = std::env::temp_dir().join(format!("kiosk-export-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("logs")).unwrap();
        fs::write(
            home.join("logs/net-2026-12-28.jsonl"),
            r#"{"startedDateTime":"2026-12-28T08:00:00.000+08:00","time":1,"request":{"url":"https://pos.test/a"},"response":{"status":200}}"#,
        )
        .unwrap();
        let out = home.join("a.har");
        let order = |day: &str| args(&format!("--date|{day}|--out|{}", out.display()));
        let nothing = run(order("2026-12-27"), &home).unwrap_err();
        assert!(
            nothing.contains("no network log for 2026-12-27"),
            "{nothing}"
        );
        assert!(!out.exists());
        assert!(
            run(order("2026-12-28"), &home)
                .unwrap()
                .starts_with("1 requests")
        );
        let before = fs::read(&out).unwrap();
        assert!(
            run(order("2026-12-28"), &home)
                .unwrap_err()
                .contains("exists already")
        );
        assert_eq!(fs::read(&out).unwrap(), before);
        let _ = fs::remove_dir_all(home);
    }
}
