<div align="center">

<img src="assets/icon.svg" alt="" width="128" height="128">

# Kiosk Browser

**One website, fullscreen on a Windows 11 kiosk, with a record of every sale.**

Shows a website, such as a point of sale, on the whole screen, and keeps a daily record of what it sends and receives.
When a customer or a cashier says the amount or the change was wrong, the record shows what really happened.

[![CI](https://img.shields.io/github/actions/workflow/status/builtwithrust/kioskbrowser/build.yml?branch=main&label=CI&logo=github)](https://github.com/builtwithrust/kioskbrowser/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/builtwithrust/kioskbrowser)](https://github.com/builtwithrust/kioskbrowser/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/builtwithrust/kioskbrowser/total)](https://github.com/builtwithrust/kioskbrowser/releases)
[![Platform: Windows 11](https://img.shields.io/badge/platform-Windows%2011-0078D4)](#install)
[![Rust 1.92 or newer](https://img.shields.io/badge/rust-1.92%2B-E43717)](#build)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

</div>

- One small exe, portable or with an installer. Nothing else is needed: it uses the WebView2 that comes with Windows 11.
- Fullscreen on the main or a second monitor, with menus, shortcut keys and downloads off. Pop-ups open in place of the
  page.
- A second monitor can show photos or a web page to the customer, such as adverts or a menu.
- Comes back by itself after a crash or a lost connection, and starts with Windows.
- One log per day in HAR form. Passwords, sign-in data and card numbers are hidden before they reach the disk; amounts,
  items and order numbers stay readable.
- Finds a sale by order number or time and writes it as a `.har` that Edge and Chrome open.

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

They hold sales. Never attach one to an issue here: everybody can read it. The program never deletes a log, so plan how
old ones are cleaned up.

## Build

Needs Rust 1.92 or newer on Windows.

```
cargo test
cargo build --release
```

How it works inside: [docs/DESIGN.md](docs/DESIGN.md).

## License

[MIT](LICENSE)
