# Kiosk Browser

[![Build](https://github.com/builtwithrust/kioskbrowser/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/builtwithrust/kioskbrowser/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/builtwithrust/kioskbrowser)](https://github.com/builtwithrust/kioskbrowser/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/builtwithrust/kioskbrowser/total)](https://github.com/builtwithrust/kioskbrowser/releases)
[![Windows 11](https://img.shields.io/badge/Windows-11%2064--bit-0078D4)](#install)
[![Rust](https://img.shields.io/badge/Rust-2024-B7410E)](#build)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

Shows one website, such as a point of sale, on the whole screen of a Windows 11 kiosk, and keeps a daily record of what
the website sends and receives. When a customer or a cashier says the amount or the change was wrong, the record shows
what really happened.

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

Needs Rust on Windows.

```
cargo test
cargo build --release
```

How it works inside: [docs/DESIGN.md](docs/DESIGN.md).

## License

[MIT](LICENSE)
