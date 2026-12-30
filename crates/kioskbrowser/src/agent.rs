//! Which browser the program says it is. A website is told in three places, which must agree: the agent text, the
//! `Sec-CH-UA` headers, and what scripts read. Without Windows code; `kiosk::identify` does it.

use serde_json::{Value, json};

use crate::settings::{Browser, IdentifyAs};

/// Raise these now and then. Chrome and Edge follow the WebView2 that is installed.
const FIREFOX: &str = "162.0";
const SAFARI: &str = "27.3";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The agent text, sent with every request.
    pub agent: String,
    /// For `Emulation.setUserAgentOverride`: the same text and the rest.
    pub details: String,
}

/// `webview`: the version of WebView2. `build`: of Windows. None: the browser's arguments name an agent already, and
/// somebody who put one there meant it.
pub fn identity(browser: &Browser, webview: &str, build: u32) -> Option<Identity> {
    if browser.extra_browser_args.contains("--user-agent") {
        return None;
    }
    let full = webview.split_whitespace().next().unwrap_or_default();
    let major = full.split('.').next().unwrap_or_default();
    let chrome = |system: &str, end: &str| {
        format!(
            "Mozilla/5.0 ({system}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 {end}"
        )
    };
    let windows = |end: &str| chrome("Windows NT 10.0; Win64; x64", end);
    let edge = format!("Safari/537.36 Edg/{major}.0.0.0");
    let own = env!("CARGO_PKG_VERSION");
    let reduced = format!("{major}.0.0.0");
    let chromium = ("Chromium", reduced.as_str());
    let on_windows = |brands: &[(&str, &str)]| {
        let mut hints = hints(brands);
        hints["platform"] = "Windows".into();
        hints["platformVersion"] = windows_version(build).into();
        hints["architecture"] = "x86".into();
        hints["bitness"] = "64".into();
        Some(hints)
    };
    let (agent, platform, hints) = match browser.identify_as {
        IdentifyAs::KioskBrowser => (
            windows(&format!("{edge} KioskBrowser/{own}")),
            "Win32",
            on_windows(&[chromium, ("Microsoft Edge", full), ("Kiosk Browser", own)]),
        ),
        IdentifyAs::Edge => (
            windows(&edge),
            "Win32",
            on_windows(&[chromium, ("Microsoft Edge", full)]),
        ),
        IdentifyAs::Chrome => (
            windows("Safari/537.36"),
            "Win32",
            on_windows(&[chromium, ("Google Chrome", &reduced)]),
        ),
        IdentifyAs::ChromeAndroid => {
            let mut hints = hints(&[chromium, ("Google Chrome", &reduced)]);
            hints["platform"] = "Android".into();
            hints["platformVersion"] = "16.0.0".into();
            hints["model"] = "Pixel 9".into();
            hints["mobile"] = true.into();
            (
                chrome("Linux; Android 10; K", "Mobile Safari/537.36"),
                "Linux armv81",
                Some(hints),
            )
        }
        // Firefox and Safari send no such headers.
        IdentifyAs::Firefox => (
            format!(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:{FIREFOX}) Gecko/20100101 Firefox/{FIREFOX}"
            ),
            "Win32",
            None,
        ),
        // The system's version stands still in both, on purpose of Apple's.
        IdentifyAs::SafariMac => (
            format!(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/{SAFARI} Safari/605.1.15"
            ),
            "MacIntel",
            None,
        ),
        IdentifyAs::SafariIphone => (
            format!(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/{SAFARI} Mobile/15E148 Safari/604.1"
            ),
            "iPhone",
            None,
        ),
        // Nobody knows what the headers should say to that.
        IdentifyAs::Custom => (browser.custom_agent.trim().to_owned(), "", None),
    };
    let mut details = json!({ "userAgent": agent });
    if !platform.is_empty() {
        details["platform"] = platform.into();
    }
    if let Some(hints) = hints {
        details["userAgentMetadata"] = hints;
    }
    Some(Identity {
        agent,
        details: details.to_string(),
    })
}

/// Name and full version of each, and the made-up one every Chromium adds so that nobody counts on the list.
fn hints(brands: &[(&str, &str)]) -> Value {
    let list = |full: bool| -> Vec<Value> {
        brands
            .iter()
            .chain(&[("Not/A)Brand", "8.0.0.0")])
            .map(|&(brand, version)| {
                let major = version.split('.').next().unwrap_or_default();
                json!({ "brand": brand, "version": if full { version } else { major } })
            })
            .collect()
    };
    json!({ "brands": list(false), "fullVersionList": list(true), "platform": "", "platformVersion": "",
        "architecture": "", "model": "", "mobile": false })
}

/// As browsers tell it: 13 and more is Windows 11.
fn windows_version(build: u32) -> &'static str {
    match build {
        26_100.. => "19.0.0",
        22_621.. => "15.0.0",
        22_000.. => "14.0.0",
        _ => "10.0.0",
    }
}

/// What somebody typed as an agent of their own. It goes into a header, so only plain letters and signs.
pub fn custom(text: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Type the browser text to identify with, or choose one from the list".into());
    }
    if text.len() > 512 || !text.chars().all(|c| c == ' ' || c.is_ascii_graphic()) {
        return Err(
            "The browser text can only have English letters, digits and signs, up to 512".into(),
        );
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(identify_as: IdentifyAs) -> (String, Value) {
        let browser = Browser {
            identify_as,
            custom_agent: " Till/2 (test) ".into(),
            ..Browser::default()
        };
        let identity = identity(&browser, "159.0.4402.78", 26_300).unwrap();
        let details: Value = serde_json::from_str(&identity.details).unwrap();
        assert_eq!(details["userAgent"], identity.agent.as_str());
        (identity.agent, details)
    }

    #[test]
    fn it_says_its_own_name_unless_told_otherwise() {
        let (agent, details) = of(Browser::default().identify_as);
        let own = env!("CARGO_PKG_VERSION");
        assert_eq!(
            agent,
            format!(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 Edg/159.0.0.0 KioskBrowser/{own}"
            )
        );
        let brands = details["userAgentMetadata"]["fullVersionList"].to_string();
        assert!(brands.contains("Kiosk Browser") && brands.contains("159.0.4402.78"));
        assert_eq!(details["userAgentMetadata"]["platformVersion"], "19.0.0");
    }

    #[test]
    fn the_others_never_name_us_and_agree_with_themselves() {
        for (chosen, says, platform, brand) in [
            (IdentifyAs::Edge, "Edg/159.0.0.0", "Win32", "Microsoft Edge"),
            (
                IdentifyAs::Chrome,
                "Chrome/159.0.0.0",
                "Win32",
                "Google Chrome",
            ),
            (
                IdentifyAs::ChromeAndroid,
                "Android 10; K",
                "Linux armv81",
                "Google Chrome",
            ),
            (IdentifyAs::Firefox, "Firefox/", "Win32", ""),
            (IdentifyAs::SafariMac, "Macintosh", "MacIntel", ""),
            (IdentifyAs::SafariIphone, "iPhone OS", "iPhone", ""),
        ] {
            let (agent, details) = of(chosen);
            assert!(agent.contains(says), "{agent}");
            assert_eq!(details["platform"], platform);
            assert!(!details.to_string().contains("Kiosk"));
            assert_eq!(agent.contains("Edg/"), chosen == IdentifyAs::Edge);
            let hints = &details["userAgentMetadata"];
            assert_eq!(hints.is_null(), brand.is_empty(), "{agent}");
            assert!(hints["brands"].to_string().contains(brand) || brand.is_empty());
            assert_eq!(hints["mobile"] == true, chosen == IdentifyAs::ChromeAndroid);
        }
    }

    #[test]
    fn a_text_of_ones_own_is_sent_as_it_is() {
        let (agent, details) = of(IdentifyAs::Custom);
        assert_eq!(agent, "Till/2 (test)");
        assert_eq!(details, json!({ "userAgent": "Till/2 (test)" }));
        assert_eq!(custom(" a b/1 "), Ok("a b/1".into()));
        for wrong in ["", "  ", "a\nb: c", "caf\u{e9}", &"x".repeat(513)] {
            assert!(custom(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn an_agent_in_the_browser_arguments_stays() {
        let browser = Browser {
            extra_browser_args: "--user-agent=mine".into(),
            ..Browser::default()
        };
        assert_eq!(identity(&browser, "159.0.1.2", 19_045), None);
        assert_eq!(windows_version(19_045), "10.0.0");
        assert_eq!(windows_version(22_631), "15.0.0");
    }
}
