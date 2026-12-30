# Kiosk Browser: instructions for coding agents

A small Rust program for Windows 10 and 11 kiosks. It shows a website fullscreen in WebView2 and records every network request
the page makes into `logs/`, one log per day, to be opened as a HAR file. Its main purpose is debugging a website on the
machine where it goes wrong. A second monitor covers special setups such as a point of sale: one use of many, so don't
describe the program as one for sales.

**This repo stands alone.** This file holds all the rules for it. Rules, boards, scripts and names of any other project
on the same computer don't apply here, and nothing here applies to them.

**Read first:** `docs/DESIGN.md`. When a change makes it untrue, change it in the same commit.

## This repo is public

Everything pushed is readable by everybody, for good. Before every push:

- **Never in the repo, an issue, a commit message or a release:** real logs or recordings, the address or field names of
  a real website, a client's name, passwords, keys, tokens, names of computers, private network addresses, paths of
  somebody's own folders, or a mention of any other project or company of the author.
- **Author and committer** are `builtwithrust <builtwithrust@gmail.com>`, set in this repo's own git config. Check it with
  `git config user.email` before the first commit in a new clone.
- Samples and examples come from the made-up POS (`tools/fakepos.py`) only.
- A `pre-push` hook in the author's clone refuses other authors and a private list of words. Never go around it
  (`--no-verify`). A refusal is a leak that was stopped: remove it from the commits, not only from the last one.

## Work, issues and releases

- **GitHub is the only place for them:** <https://github.com/builtwithrust/kioskbrowser>. No other board or tracker.
- Every piece of work has an issue. Look for an existing one first. The pull request says `Closes #<n>`.
- **Never commit or push to `main`.** One branch per issue, from the newest `main`: `feature/<n>-<slug>`, or
  `bugfix/<n>-<slug>` for a fix. Push it, open a pull request, wait for the green `build`, squash-merge it on GitHub,
  delete the branch. The rules are in `.github/rulesets/main.json` (change them there and import it in the settings);
  hooks in the author's clone refuse commits on `main` too.
- Never force-push, and never move a tag.
- Commit messages and pull requests have no `Co-Authored-By` or "generated with" lines.
- Every change adds or updates unit tests, and they pass before it reaches `main`. A bug fix starts with a failing test.
- **A release makes itself:** `.github/workflows/build.yml` tests every push. When `version` in the root `Cargo.toml` on
  `main` has no release yet, it builds the zip and the installers and publishes `v<version>`. So raise the version only when a release is
  wanted, and give it a dated section in `CHANGELOG.md` in the same commit: that becomes the release text, and without it
  the build fails. Small features and fixes raise the last number.
- Never make a release or a tag by hand, and never replace the files of one that is out: raise the version.
- **Dependabot** opens pull requests for newer libraries and actions (`.github/dependabot.yml`). A green build is not
  enough for `tao`, `wry`, `webview2-com` and `windows`: run `tools/check.py` on a real window before merging.
  It skips `windows` 0.63 and newer until `wry` uses it: then remove that rule and raise them together.

## Rules for the program

- **Logging never slows or stops the website.** The window's thread only copies an event into the queue: no parsing and no
  disk there. No async runtime. A full disk or a locked file pauses the log, never the page.
- **No silent gap.** Whatever could not be logged leaves a mark in the log.
- **Secrets are hidden before anything reaches disk** (cookies, authorization, tokens, passwords, card fields). Amounts,
  items and order numbers stay readable.
- **The program never deletes a log.** Another tool cleans up.
- `crates/netlog` holds no Windows code, so its tests run anywhere.
- People should not have to edit the settings file: what they need is in the setup window and the tray menu.
- Say what was tried on a real window and what was not. Passing tests don't show that the page appears or the log fills.
- Ask the author before adding printing, log deletion, idle reset or log upload.

## Layout

| Path | What |
| --- | --- |
| `crates/netlog/` | Library: browser events in, HAR lines out; redaction, daily files, export |
| `crates/kioskbrowser/` | The exe: window, WebView2, capture |
| `crates/kioskbrowser/src/kiosk.rs`, `keeper.rs` | The window, webview and recovery; the rules for it, without Windows code |
| `crates/kioskbrowser/src/agent.rs` | Which browser websites are told it is. Raise its Firefox and Safari versions now and then |
| `crates/kioskbrowser/src/second.rs` | The second monitor: photos or a web page. A test copy shows it in a small window when there is no second monitor |
| `crates/kioskbrowser/src/instance.rs` | One at a time, the newest wins. Set `KIOSKBROWSER_INSTANCE` to any name to run a test copy beside a real one; it also keeps the copy out of the real startup list, which it would join by default |
| `crates/kioskbrowser/src/form.rs`, `screen.rs` | The setup window (website, logs, second screen); the pages of our own |
| `crates/kioskbrowser/src/tray.rs`, `about.rs`, `startup.rs` | The tray icon and its menu; the About window; the entry that starts it with Windows |
| `crates/kioskbrowser/examples/probe.rs` | Records a site's raw events and says what it uses. The recording holds secrets and stays in `recordings/`, which git ignores |
| `crates/netlog/tests/samples/` | Recorded events for tests, from the made-up POS only |
| `kioskbrowser.example.toml` | Every setting with its default; a test keeps it true |
| `README.txt` | For the people who set up and look after a kiosk; goes out beside the exe. Tests keep its commands and settings true |
| `README.md` | The front page on GitHub |
| `assets/icon.svg`, `.ico` | The logo. `tools/icon.py` draws both from the same shapes: change them there |
| `crates/kioskbrowser/src/bar.rs` | The title bar of all our windows |
| `tools/check.py` | The check on a real window: extend it with every change to what is logged or shown |
| `crates/kioskbrowser/src/setup.rs` | `kioskbrowser close`, which the installers run |
| `installer/` | The setup.exe (Inno Setup 6) and the .msi (WiX 3). Never change their ids: updates find the version before by them |
| `tools/package.py` | Makes the zip, both installers and the release text in `dist/`; the workflow runs the same script |
| `tools/try_installers.py` | Installs, updates and removes both; the workflow runs it before every release. It changes the computer, and stops where Kiosk Browser is in use |
| `tools/devtools_import.py` | Feeds an exported `.har` to the import code of Edge's developer tools |
| `tools/fakepos.py` | A made-up POS website to try things on. Every secret in it contains `S3CRET` |

## Build and test

```bash
cargo test
cargo clippy --all-targets -- -D warnings
python tools/fakepos.py      # http://localhost:5599/?auto&ws&frame&sw&bad
cargo run -- --windowed --url "http://localhost:5599/?auto"      # logs/ and data/ land in target/debug/
cargo run -- export --date 2026-12-28 --failed-only --out failed.har      # `export --help` lists the rest
python tools/check.py        # after cargo build: runs the program on a real window and reads its log. Not on GitHub: it needs a desktop
cargo run -p kioskbrowser --example probe -- "http://localhost:5599/?auto" 10
cargo build --release && python tools/package.py      # the release in dist/; `zip` for only the zip, else it needs Inno Setup and WiX
```
