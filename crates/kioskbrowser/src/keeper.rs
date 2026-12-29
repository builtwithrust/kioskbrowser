//! What to do when something goes wrong, without a window: decided here, done in `kiosk.rs`.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use time::{OffsetDateTime, Time};

const MINUTE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repair {
    /// Load the start page again.
    Reload,
    /// A new webview in the same window.
    Rebuild,
    /// A new copy of the program.
    Restart,
}

/// Counts crashes: each one within a minute of others calls for more.
#[derive(Default)]
pub struct Crashes(VecDeque<Instant>);

impl Crashes {
    pub fn repair(&mut self, now: Instant) -> Repair {
        self.0.push_back(now);
        while self
            .0
            .front()
            .is_some_and(|first| now.duration_since(*first) >= MINUTE)
        {
            self.0.pop_front();
        }
        match self.0.len() {
            ..=2 => Repair::Reload,
            3 => Repair::Rebuild,
            _ => Repair::Restart,
        }
    }
}

/// Whether the page may go to `url`. The start page's own host always may.
pub fn may_go(url: &str, start_url: &str, allowed: &[String]) -> bool {
    // The program's own screens.
    if url == "about:blank" || url.starts_with("data:text/html") {
        return true;
    }
    let Some(target) = host(url) else {
        return false;
    };
    allowed.is_empty()
        || host(start_url).as_ref() == Some(&target)
        || allowed
            .iter()
            .map(|host| host.trim().to_lowercase())
            .any(|allowed| match allowed.strip_prefix("*.") {
                Some(parent) => target
                    .strip_suffix(parent)
                    .is_some_and(|front| front.is_empty() || front.ends_with('.')),
                None => target == allowed,
            })
}

/// Of a web address, as the browser writes it. None: not one.
fn host(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or(url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    let host = authority.rsplit('@').next()?;
    let end = if host.starts_with('[') {
        host.find(']')? + 1
    } else {
        host.find(':').unwrap_or(host.len())
    };
    Some(host[..end].trim_end_matches('.').to_lowercase())
}

/// The time for the daily reload came between two looks at the clock.
pub fn passed(at: (u8, u8), before: OffsetDateTime, now: OffsetDateTime) -> bool {
    let Ok(time) = Time::from_hms(at.0, at.1, 0) else {
        return false;
    };
    let due = now.replace_time(time);
    before < due && due <= now
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn more_crashes_need_more() {
        let start = Instant::now();
        let mut crashes = Crashes::default();
        let mut at = |second| crashes.repair(start + Duration::from_secs(second));
        assert_eq!(
            [at(0), at(10), at(20), at(30)],
            [
                Repair::Reload,
                Repair::Reload,
                Repair::Rebuild,
                Repair::Restart
            ]
        );
        assert_eq!(at(200), Repair::Reload, "a quiet time makes good");
    }

    #[test]
    fn hosts() {
        let allowed = ["Pay.test".to_owned(), "*.bank.test".to_owned()];
        let may = |url| may_go(url, "https://pos.test:8443/kiosk", &allowed);
        for url in [
            "https://pos.test:8443/a",
            "http://POS.test/",
            "https://pay.test/x?y#z",
            "https://bank.test",
            "https://a.b.bank.test/",
            "about:blank",
            "data:text/html;charset=utf-8;base64,AAAA",
        ] {
            assert!(may(url), "{url}");
        }
        for url in [
            "https://evil.test/",
            "https://evilbank.test/",
            "https://pay.test.evil.test/",
            "https://pay.test@evil.test/",
            "https://evil.test/https://pay.test",
            "https://evil.test\\@pay.test",
            "file:///C:/",
            "edge://settings",
            "javascript:alert(1)",
        ] {
            assert!(!may(url), "{url}");
        }
        assert!(may_go("https://any.test/", "https://pos.test/", &[]));
        assert!(
            !may_go("file:///C:/", "https://pos.test/", &[]),
            "never the kiosk's own files"
        );
    }

    #[test]
    fn once_a_day() {
        let at = (3, 0);
        assert!(passed(
            at,
            datetime!(2026-12-28 02:59:30 +8),
            datetime!(2026-12-28 03:00:10 +8)
        ));
        assert!(!passed(
            at,
            datetime!(2026-12-28 03:00:10 +8),
            datetime!(2026-12-28 03:01:10 +8)
        ));
        assert!(
            passed(
                at,
                datetime!(2026-12-27 23:00 +8),
                datetime!(2026-12-28 09:00 +8)
            ),
            "the kiosk slept"
        );
        assert!(!passed(
            at,
            datetime!(2026-12-28 09:00 +8),
            datetime!(2026-12-28 23:00 +8)
        ));
    }
}
