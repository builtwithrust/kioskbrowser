<div align="center">

<img src="assets/icon.svg" alt="" width="128" height="128">

# Kiosk Browser

**Runs a website fullscreen on Windows and logs its network traffic, so you can debug it afterwards.**

Some bugs only show up on the machine in the lobby, when nobody has the developer tools open. Kiosk Browser shows your
website and keeps a log of its requests in the background. When someone says "it broke around two", export that half
hour as a HAR file and open it in Edge or Chrome.

[![CI](https://img.shields.io/github/actions/workflow/status/builtwithrust/kioskbrowser/build.yml?branch=main&label=CI&logo=github)](https://github.com/builtwithrust/kioskbrowser/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/builtwithrust/kioskbrowser)](https://github.com/builtwithrust/kioskbrowser/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/builtwithrust/kioskbrowser/total)](https://github.com/builtwithrust/kioskbrowser/releases)
[![Platform: Windows 10 and 11](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4)](#install)
[![Rust 1.92 or newer](https://img.shields.io/badge/rust-1.92%2B-E43717)](#build)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

</div>

## What it does

- **Logs the website while people use it.** What was sent, what came back, how long it took and why it failed, along
  with the page's own console errors. There is one log per day.
- **Gives you a HAR file.** Pick a time, a word that was in the request, or only the failures, and load the file into the
  Network tab of Edge or Chrome.
- **Hides secrets first.** Passwords, sign-in data and card numbers are taken out before anything is written to disk.
- **Keeps the website on the screen.** It starts with Windows and comes back after a crash or a lost connection. Downloads,
  shortcut keys and right-click menus are off unless you allow them.
- **Says which browser it is.** Websites are told it's Kiosk Browser. If one needs to hear something else, pick Chrome,
  Firefox, Safari, a phone, or type your own user agent.
- **Uses a second monitor if you have one.** Show photos or another web page there while the website runs on the main one.

It's one small exe for 64-bit Windows 10 and 11. The only thing it needs is Microsoft's WebView2, which Windows 11 has and
most Windows 10 computers do too. If it's missing, the program tells you where to get it.

It's built and tested on Windows 11. If something looks off on Windows 10, please
[open an issue](https://github.com/builtwithrust/kioskbrowser/issues).

## What people can use it for

Any website that has to stay open on a screen: a check-in desk, a ticket machine, an info point, a dashboard on the
wall, or a test machine where you're chasing a bug that won't show up on your own.

The second monitor is there for the less common setups. A point of sale is a good example: the till runs on one screen,
the customer sees a menu or adverts on the other, and if the change was wrong you can look up what really happened.

## Install

1. Get one of these from the [latest release](https://github.com/builtwithrust/kioskbrowser/releases/latest):
   - **setup.exe**: for most kiosks. No administrator rights needed.
   - **.msi**: for IT, to install on many kiosks without questions.
   - **.zip**: portable. Unzip it to a folder the program may write to, such as `C:\KioskBrowser`, and open
     `kioskbrowser.exe`.
2. Fill in the website address. The program is not signed: if Windows shows "Windows protected your PC", choose **More
   info**, then **Run anyway**.

**Ctrl+Alt+Shift+Q** closes it, **F11** leaves fullscreen until the next start. Everything else is in the
[wiki](https://github.com/builtwithrust/kioskbrowser/wiki) and in [README.txt](README.txt), which comes along in every download. Every setting is in
[kioskbrowser.example.toml](kioskbrowser.example.toml).

## The logs are confidential

They hold whatever people did on your website: names, orders, amounts. Never attach one to an issue here, because everybody
can read it. The program never deletes a log either, so plan how old ones get cleaned up.

## Build

Needs Rust 1.92 or newer on Windows.

```
cargo test
cargo build --release
```

How it works inside: [docs/DESIGN.md](docs/DESIGN.md).

## License

[MIT](LICENSE)
