# Kiosk Browser: design

## 1. What it is and why

A small Windows program that shows one website fullscreen on a kiosk and records every network request the page makes
into its own `logs/` folder.

The main purpose is **debugging a website where it is used**. When it misbehaves (blank screen, slow page, failed call,
wrong answer), someone exports the log as a HAR file and sees **what happened and when**: which request, at what time,
what was sent, what the server answered, or why it failed.

A second monitor can show photos or another web page, for special setups. A **point of sale** is the most demanding one:
customers check out on one screen and see a menu on the other, and a disputed transaction (wrong amount, wrong change)
has to be proven. Much below is decided with that case in mind, because what is good enough for it is good enough for
the others.

## 2. Goals, non-goals, anti-goals

Goals

- Show the website fullscreen and keep it showing (recover from crashes and lost network).
- Record every request with times, sizes, status, failure reason, and for transaction calls **what was sent
  and what came back**, in a form that opens in Chrome/Edge DevTools as a HAR.
- Survive power cuts: what was logged before the cut is still readable.
- Add as little as possible on top of what the website itself costs.

Non-goals

- Not a general browser: no tabs, address bar, bookmarks, downloads or extensions.
- Not the Windows lockdown. Hiding the desktop, blocking Ctrl+Alt+Del and auto-logon are Windows' job
  (Shell Launcher on Enterprise/Education/IoT editions; on Home/Pro, auto-logon plus a startup entry).
- No log clean-up, upload, remote viewer or central server.
- No idle reset between customers (the website does it).
- No printing, no Linux or macOS build.
- **Not tamper-proof.** The logs are plain files; anyone with access to the kiosk's disk can edit them. They
  show what happened; they are not sealed evidence. Sealing (each line carrying a hash of the one before) is a
  possible later step.

Anti-goals (it has failed if any of these happen, even when it "works")

- Logging slows the page or makes it stutter.
- A transaction happened and its request or response is missing from the log, with nothing saying so.
- Passwords, tokens or session cookies are readable in the log by default.
- A power cut leaves a log file that can't be opened.
- A logging problem (full disk, locked file) stops the kiosk from selling.

## 3. Constraints

- Windows 10 and 11, x64 build; tried on Windows 11 only. The WebView2 runtime ships with Windows 11. On Windows 10 it can be
  missing: the program then says so and offers the download page. Older Windows has no current WebView2.
- The exe is unsigned. A kiosk with Smart App Control, AppLocker or WDAC would refuse it; code signing
  would then be needed.
- The heavy part is WebView2 itself (Chromium) plus the website: expect a few hundred MB of RAM whatever we
  do. Our own process is what we control. Targets, **to be measured on real kiosks, not promised**:
  exe under 5 MB, our process under 20 MB RAM, about 0% CPU when the page is idle, no parsing or disk write on
  the UI thread.
- One portable folder, no installer, no admin rights to run. Installed in a writable folder such as
  `C:\KioskBrowser\` (not `Program Files`, where `logs/` could not be written).
- Works the same on every edition of Windows.

## 4. Approaches considered

| | Approach | Result |
|---|---|---|
| A | Rust window + WebView2, reading the browser's own network events (Chrome DevTools Protocol, "CDP") through WebView2's API. Window and webview from `tao` + `wry`. | **Chosen** |
| B | Same, with raw Win32 + `webview2-com` and no `wry`. | Fallback if `wry` blocks something. More unsafe code, no visible gain. |
| C | Full Tauri 2. | Rejected: brings a front-end build and plugin system for a program with no UI of its own. |
| D | Microsoft Edge in `--kiosk` mode, with a Rust logger attached to its remote-debugging port. | Rejected: an open debugging port on a kiosk, a full browser's weight, little control over crashes and keys. |
| E | Local proxy that the webview goes through. | Rejected: needs a root certificate to read HTTPS, loses browser timings and cache information, another moving part that can stop sales. |
| F | Script injected into the page that wraps `fetch`/XHR. | Rejected: sees only script requests, misses page loads, redirects and connection failures, and the page could interfere with it. |

Why A: CDP's `Network` events are the same data DevTools uses to build a HAR, so the log is complete and the
timings are the browser's own. Nothing sits between the page and the network, so capture cannot break a sale.

## 5. Shape of the program

One exe, three parts. Only the first two touch Windows, so the third can be unit tested anywhere.

```
kioskbrowser.exe
├─ shell      window, fullscreen, WebView2 settings, crash/offline recovery, hotkeys      (Windows only)
├─ capture    subscribes to CDP events, pushes the raw JSON strings into a bounded queue;
│             fetches a body when the writer asks for one                                 (Windows only)
└─ netlog     (library crate, no Windows code) builds one record per request, redacts,
              writes the daily file, rotates, compresses, exports HAR
```

Threads: the UI thread (window + WebView2 callbacks) and one writer thread. **No async runtime** (no tokio):
`std::thread` and a bounded `std::sync::mpsc::sync_channel`.

```
WebView2 (UI thread) ──raw event JSON──▶ bounded queue ──▶ writer thread ──▶ logs/net-2026-12-28.jsonl
        ▲                                                       │
        └──────────── "fetch the body of request X" ────────────┘
```

The UI-thread callback does one thing: copy the event string into the queue (`try_send`). Parsing, matching
request to response, redaction and disk writes all happen on the writer thread. If the queue is full
(4,096 events or 32 MB), the event is dropped and the writer logs a `dropped: N` line, so a gap in the log
is visible instead of silent.

Repo layout: a Cargo workspace with `crates/netlog` (library + tests) and `crates/kioskbrowser`
(the exe). Release profile: `opt-level = "s"`, `lto = true`, `codegen-units = 1`, `strip = true`. Not `panic = "abort"`
a fault in the log thread is caught, noted in the log, and must not close the kiosk.

Dependencies, kept short: `tao`, `wry`, `webview2-com` + `windows` (same versions `wry` uses),
`serde` + `serde_json`, `toml`, `time`, `flate2`, and a build-time crate to embed the icon. No logging
framework, no HTTP client.

## 6. The window (shell)

- One borderless window. `fullscreen = true` covers the chosen monitor and stays on top; `false` gives a normal
  window for testing on a desk. `--windowed` on the command line overrides the settings.
- In a window the title bar is the program's own (`bar.rs`), 40 pixels at 100 % scale, above the webview; in fullscreen
  there is none. It is drawn with GDI, not as a second webview: it needs no browser process, stays when the browser crashes, and
  nothing of ours is drawn into the website. Windows is told which part is what (`WM_NCHITTEST`), so dragging, snapping and
  double-clicking are Windows' own, and its buttons send the usual `WM_SYSCOMMAND`. Left of minimize is About (`HTHELP`, which sends `SC_CONTEXTHELP`; `tray.rs` opens the
  About window on it). Setup and About have the same bar with only an X.
- Starts on the configured URL. `start_url` is the only required setting.
- **No settings file** (and no `--url`): a setup window asks for the website, which browser to identify as, the log folder, whether to log requests and what the second screen shows, saves them and starts
  the kiosk. People should not have to edit the file. The same
  window opens from the tray menu, and saving there starts the program again. It checks the address and tries out the
  folder before it saves. Until the first setup nothing is logged: there is no folder yet. A settings file with a
  mistake is a kiosk: the mistake is shown fullscreen and locked, so a customer never reaches the desktop.
- Single instance, and the newest start wins, from whatever folder: the running one is asked to
  close and finishes its log; if it hasn't after 8 seconds it is ended.
- In fullscreen Alt+F4 does nothing; a tool that asks the window to close (`WM_CLOSE`) still can.
- Links that open another program (`mailto:`, `ms-settings:`) are refused and logged.
- An **icon** is embedded in the exe (Explorer, taskbar, window). It is an original drawing made
  for this product, simple enough to read at 16 px, kept in the repo as SVG plus the generated `.ico`.
- WebView2 user data (cache, cookies) in `data/` beside the exe, so the POS site keeps its device
  sign-in across restarts. `clear_data_on_start = true` wipes it for kiosks that must start clean.

**Which browser websites are told it is** (`agent.rs`, `identify_as`). Its own name by default: Edge's agent text with
`KioskBrowser/<version>` behind it, so websites that look for Edge or Chrome still work. A website can ask for another one,
so others can be chosen, or a text typed.

- A website is told in three places, and they must agree: the agent text, the `Sec-CH-UA` headers, and what scripts read
  (`navigator`). The text is a WebView2 setting, which holds for every request, also of workers and frames. The rest is
  `Emulation.setUserAgentOverride`, called before the first website. Firefox, Safari and a text of one's own send no `Sec-CH-UA`.
- Not covered, because these run in sessions of their own (section 7): a script in a frame from another site that asks
  `navigator.userAgentData`, or a service worker that asks `navigator`, still sees Edge. The agent text of all their requests is right.
- Rejected: `--user-agent` as a browser argument. The headers would still say Edge, and one data folder allows only one set of
  arguments, so a changed one could fail at the restart. If `extra_browser_args` has one, it is left alone.
- Chrome and Edge follow the installed WebView2's version. Firefox and Safari stand in `agent.rs` and are raised by hand.

Locked down by default, each a WebView2 setting, each can be switched in the settings:

| Off by default | Why |
|---|---|
| Right-click menu, DevTools, browser shortcut keys (F5, Ctrl+P, Ctrl+F...), status bar | a customer can't leave the page or open tools |
| Pinch/Ctrl zoom, swipe back/forward | touch screens |
| New windows and pop-ups | opened in the same view instead |
| Downloads, password saving, form autofill | nothing left behind by one customer for the next |
| Camera, microphone, location and other permission prompts | denied without a prompt; `allow_permissions = [...]` lets named ones through |

Optional `allowed_hosts`: when set, the main page may only navigate to those hosts; anything else is blocked
and logged. Empty means no limit.

Staying up:

- **Page process crash** (WebView2 `ProcessFailed`): log it, reload. If it crashes 3 times in a minute, recreate
  the webview; after that, restart the program. The exe restarts itself (starts a new copy, then
  exits), so this works on every Windows edition. When the browser process itself is gone the webview is recreated at
  once, a reload can't help. A page that only hangs is left alone until WebView2 has said so three times in a minute, so
  a busy moment doesn't cost a customer's cart. Requests still open when a page dies are logged as `incomplete`
 .
- **Page can't load** (navigation fails, e.g. no network): show a built-in "Reconnecting…" page (HTML inside
  the exe) and retry every `retry_seconds` (10) until it loads. A page answered
  with HTTP 500 or higher counts as not loaded. The retry opens the start page, never the page that failed: that could
  be a payment sent twice.
- **Scheduled reload** (optional, off by default): reload the page daily at a set time, e.g. `03:00`, to clear
  memory a long-running page may have leaked.
- **Leaving**: `exit_hotkey` (`Ctrl+Alt+Shift+Q`) closes it; `fullscreen_hotkey` (`F11`)
  toggles fullscreen for a technician. Both can be set to empty to disable.
- **Defaults**: starts with Windows, fullscreen, logs in `logs/` beside the program, no website
  address. They hold without a settings file too, so the setup window's first start already adds the startup entry, and
  a file the program makes has them written in it. A try with `--url` and no file, or a file with a mistake in it,
  leaves the startup list alone.
- **The X hides**: in a window the X, Alt+F4 and minimize hide it in the tray, off the
  taskbar, and the website runs on; in fullscreen none of them does anything. A
  click on the icon or Show in its menu brings it back. Quit closes the program; so do `exit_hotkey`, for when the kiosk
  covers the tray, and a tool that asks it to (`WM_CLOSE`). With `tray = false` the X closes it.
- **Tray icon**: its menu has Toggle Fullscreen, Theme, Website, Logs and Second Screen…, Run on System Startup (an entry for the signed-in
  Windows user, the one Task Manager shows), About (logo, version, and the author's mail address and GitHub repo, which open in the programs of Windows; nothing else opens from there) and Quit. Fullscreen and startup are saved in `kioskbrowser.toml` too,
  comments kept. The F11 key saves nothing: the next start is as the settings say. With `startup = true` every start adds the entry if it is
  missing or was switched off in Task Manager; `false` removes nothing by itself. In fullscreen the kiosk covers the tray. A visitor with a keyboard
  could press F11 and reach it: such a kiosk needs `fullscreen_hotkey = ""`, or `tray = false`.
- **Theme** (tray menu: Same as Windows, Light, Dark; saved as `theme`): works at once, without loading the page again. It sets the
  colours of the menus and what websites are told (`prefers-color-scheme`), on the second screen too: all webviews share one
  profile. The title bar, the setup window and About stay navy. Websites and their right-click menu use WebView2's `PreferredColorScheme`. For the
  tray menu Windows has no documented way, so `system.rs` calls functions of `uxtheme.dll` by number, as `tao` does; if they are
  missing, or before Windows 10 1903, that menu stays as Windows makes it. They are called again before the menu opens, or it would keep the old
  colours after Windows changes. Rejected: drawing the menu ourselves (keyboard, scaling and screen readers would be ours to do),
  and forcing dark colours on websites (it changes the page somebody is debugging).

The second screen (`second.rs`, off by default):

- Shows **photos** from a folder or a **web page** in a borderless window on the first monitor the website is not on. It
  knows nothing of the sale: the website stays an ordinary page to this program.
- **It only displays.** The window is disabled and never takes the keyboard, so a scanner's input can't end up there.
  Pop-ups, downloads and permissions are refused.
- **It never disturbs the website.** It opens two seconds after it. No second monitor (or a mirrored one) is a line in
  the events log. When Windows tells of a change of monitors the window goes, moves or comes back, so it can't end up over the
  website. A page that can't be loaded is replaced by a message with the reason and is tried again every `retry_seconds`; after a crash
  only this webview is built anew.
- **Photos**: listed on a background thread every 15 seconds, in File Explorer's order. The browser reads them from the
  folder itself (a virtual host only this page can use). Whole, never cropped; at most two are held; the transitions
  use only opacity and transform, which the graphics chip does. One that can't be shown is skipped and logged.
- It shares the browser processes and the profile with the website: less memory, and a customer page of the same website
  works with the same sign-in.
- **Its requests are not in the network log**, which is the record of the sales. The events log says so.
- With two monitors the mouse would wander off, so while the website is fullscreen and in front the pointer is kept on
  its monitor (`ClipCursor`, renewed every two seconds because Windows drops it). F11 or hiding frees it.

All of the above (start, stop, navigation, crash, reload, blocked navigation, offline/online) is written to the
events log (section 8) with a timestamp.

## 7. Capturing the network

At startup, after the webview exists, call CDP `Network.enable` through WebView2
(`CallDevToolsProtocolMethod`) and subscribe (`GetDevToolsProtocolEventReceiver`, one per event name) to:

| Event | Gives |
|---|---|
| `Network.requestWillBeSent` | id, URL, method, headers, body sent (when small), wall-clock time, resource type, who started it, redirect chain |
| `Network.requestWillBeSentExtraInfo` | the headers actually sent |
| `Network.responseReceived` | status, headers, MIME type, protocol, server IP, from-cache, detailed timing |
| `Network.responseReceivedExtraInfo` | the headers actually received |
| `Network.loadingFinished` | end time, bytes over the wire |
| `Network.loadingFailed` | error text (`net::ERR_...`), cancelled or blocked reason |
| `Network.webSocketCreated` / `webSocketClosed` / `webSocketFrameError` | websocket open, close, errors |

Not subscribed, on purpose: `Network.dataReceived` (one event per chunk, pure noise for this use).

`Network.enable` is called with small buffer limits (`maxPostDataSize`, `maxResourceBufferSize`,
`maxTotalBufferSize`) so the browser keeps only as much body data as the log can use.

The writer thread keeps a table of requests in flight, keyed by request id, and writes **one line when a request
ends** (finished or failed). Rules:

- A redirect closes the current record (status 30x) and opens the next, as HAR does.
- A request still open after `pending_after_seconds` (30) gets a `pending` line written once, so a
  hung request shows in the log even if the kiosk is then switched off. Its final line follows when it ends.
- The table is capped (2,000). Past that, the oldest is written as `incomplete` and dropped.
- On shutdown, every open request is written as `incomplete`. At midnight it is written as `pending` in the old day and
  followed on, so an answer that comes just after midnight is in the new day's log instead of lost.
- An ended request waits up to 2 seconds for the headers as really received, a separate event that can come late.
- A frame's document is asked for by the page but ended by the frame's own session: matched by id.
- Times: CDP gives a wall-clock time at request start and monotonic times after. Each record's start is the
  wall-clock time; durations come from the monotonic ones. The kiosk's clock is the source of "when", so the
  events log records the Windows time zone at start; keeping the clock right is the kiosk's set-up.

### Bodies: what the transaction said

The log has to show the transaction. So bodies are **on by default for the calls the page's
scripts make**, and off for everything else:

- **Logged:** request and response bodies of `XHR` and `Fetch` requests, and form posts, whose content is text:
  JSON, XML, plain text, form data. Up to `max_body_kb` each (256); longer ones are cut and marked
  `_truncated` with the full size.
- **Not logged:** pages, scripts, styles, images, fonts, media (size and type only). They are large and say
  nothing about a sale.
- `only_xhr = true` (off by default, also a switch in the setup window) leaves requests out altogether that only build
  the page: documents, scripts, styles, images, fonts. Kept: XHR, fetch, event streams, websockets, and any request
  that sends something (a form, a beacon), because a sale need not go out as XHR. The events log says so at the start.
- `body_urls` narrows it to matching URLs (e.g. only `/api/`) if the default proves too wide; `bodies = false`
  turns it off.

How: the request body comes with `Network.requestWillBeSent` (or `Network.getRequestPostData` when it was too
big to be included). For the response, when the writer thread sees a request finish that qualifies, it asks the
UI thread (a message to the window's event loop) to call `Network.getResponseBody` for that id; the answer
comes back through the same queue and the record is written. If the answer does not come within 2 seconds, the record is written without it and marked `_bodyMissing`, so a missing body is never silent.
`_bodyMissing` and `_truncated` name the side (`request`, `response`) and the reason or full size. The browser is asked
to keep answers outside the page (`enableDurableMessages`), so one is still there when the page leaves for the receipt
at once. A page answered to a sent form is logged too: it can be the receipt.

### Hiding sign-in secrets

Done on the writer thread, before anything reaches disk. By default, replaced with `[redacted]`:

- the values of the headers `Cookie`, `Set-Cookie`, `Authorization`, `Proxy-Authorization`, and any header
  whose name contains `token`, `secret` or `api-key`;
- URL parameters and JSON or form body fields named (any letter case) `password`, `pin`, `token`,
  `access_token`, `refresh_token`, `id_token`, `secret`, `client_secret`, `api_key`, and card fields
  `cardNumber`, `pan`, `cvv`, `cvc`.

Also hidden: names with `sess` in them (`X_SESS_USER`, `phpsessid`), but not a till's `session`.
Also hidden: any field whose name ends in `token` or holds `password` or `secret`; `otp`, `passcode`, `jwt`,
`sessionid`; the same names inside JSON strings, XML, multipart forms and broken JSON; and addresses inside headers
(`Referer`, `Location`). Hiding is done before a long body is cut.
Also hidden: names with `pin`, `pwd`, `passwd`, `passcode`, `passphrase`, `otp`, `cvv`, `cvc` or `csc` as one of their words
(`user_pin`, `pinCode`), not `shipping`; and a value whose name stands beside it: `{"name": "password", "value": "..."}`,
`<input name="password" value="...">`, `<add key="password">...</add>`, `<name>pin</name><value>...</value>` and
`f[0][name]=password&f[0][value]=...`; also where JSON is only a part of the text (Socket.IO, JSONP, a script in a page).

Card numbers are also known by their digits, under any name and in any text: 14 to 19 digits that begin like a card's and
pass its check digit, in one piece or in groups. Barcodes, times and most order numbers don't fit that; an order number of
16 digits that begins like a card's and happens to pass is hidden too. Session ids (`JSESSIONID`) are hidden, but not a
till's own (`pos_session_id`).

Everything else in the bodies (items, prices, totals, tendered, change, order numbers) is written as it was: a body
with nothing to hide is kept byte for byte, and numbers are never rewritten (`185.50` stays `185.50`).
`redact_headers` and `redact_fields` in the settings add names. The right list depends on the POS site's own
field names: check it against the site before relying on it.

### Websockets, other-site frames, service workers

- **Websocket and event stream messages**. Each message is a
  line of its own, `_state` `message`, written at once, with the same size cap and redaction as bodies and following
  `bodies` and `body_urls`. Websocket: in `_webSocketMessages`, as the browser's own export has it; what isn't text is
  only marked. Event stream: in `response.content.text`, with `_event` for its name and id.
- **Frames from another site and service workers** run in separate browser processes with their own CDP
  sessions. To see their requests, call `Target.setAutoAttach` (`flatten: true`) and enable `Network` on each
  attached session (`CallDevToolsProtocolMethodForSession`). Not built yet: the
  requests of the page itself are logged, those of such frames and workers are not.

## 8. The log folder

```
logs/
  net-2026-12-28.jsonl        today: one request per line, appended as requests end
  net-2026-12-27.har.gz       closed days: a real HAR file, compressed
  events-2026-12-28.log       today: program events (start, crash, reload, offline, dropped...)
  events-2026-12-27.log.gz
```

**Why not write a `.har` directly.** A HAR is one JSON document, only valid once its last bracket is written.
A kiosk that loses power would leave a broken file, and keeping a day in memory to write it at the end is the
opposite of low-resource. So today's file is **JSON Lines**: each line is one complete HAR 1.2 `entry` object.
A power cut costs at most the last unflushed second.

**Each line** is a HAR `entry`: `startedDateTime` (local time with offset, milliseconds), `time`, `request`
(with `postData`), `response` (with `content.text`), `timings`, `serverIPAddress`, plus extra fields HAR allows
with an underscore: `_resourceType`, `_initiator`, `_fromCache`, `_protocol`, `_error` (the `net::ERR_...`
text), `_state` (`done`, `failed`, `cancelled`, `pending`, `open` for a websocket, `incomplete`), `_requestId`, `_frame`, `_truncated`,
`_bodyMissing`, `_session` (the frame or worker it came from).

**Daily rotation.** At local midnight (and at startup, for any day left open by a power cut) the writer:

1. closes the day's files and starts the new day's;
2. turns the closed `net-*.jsonl` into `net-*.har.gz`: HAR header (with the kiosk name and program version),
   the lines as the `entries` array, footer, gzip. It is streamed line by line, so memory stays flat, and it
   keeps one entry per line inside the file so the export command can still read it as a stream. The `.jsonl`
   is removed only after the `.har.gz` is complete;
3. gzips the closed events log.

This runs on a short-lived thread of its own at background priority, so a big day never backs up the queue. Nothing is
ever overwritten (a clock set back gives `net-2026-12-27.2.har.gz`), and a line cut by a power cut is kept in the HAR
under `_broken`.

A closed day unzips to a file DevTools opens directly (Network tab → Import HAR).
`compress_closed_days = false` leaves closed days as plain `.jsonl`.

**The program deletes nothing**: cleaning up is the job of another tool, which should leave today's two files alone.

**Kiosk name.** With several kiosks' logs collected in one place, each must say where it came from.
`kiosk_name` (default: the Windows computer name) is written in the events log's start line and in
each HAR header. File names stay as above.

**Safety valves** (so a logging problem never stops sales). If today's file passes `max_day_mb`
(500), it continues in `net-2026-12-28.2.jsonl`. If free disk falls under `min_free_mb`
(200), or the file can't be written, network logging pauses, an event line says so (when it can),
and it resumes by itself. The page keeps running either way.

**Writes.** Buffered; flushed every second, and at once after a failed request, a request with a body, or a
program event. A flush alone does not survive a power cut, so lines with a transaction, failures and
program events are also forced onto the disk, at most every 2 seconds, on the log thread. No `fsync` per line.

**Events log.** Plain lines, `2026-12-28T14:03:22.118+08:00 LEVEL what key=value...`, for the things that are
not requests: start (version, kiosk name, time zone, settings in effect), stop, navigation
started/finished/failed, page crash, reload, offline/online, blocked navigation, dropped events, log paused. Page console errors and uncaught script errors are written here too (`console_errors = true`),
since "the page threw an error at 14:03" is often the answer.

## 9. Getting a HAR for a time range

A whole day can be too big to open in DevTools. The same exe has an export command:

```
kioskbrowser export --from "2026-12-28 14:00" --to "2026-12-28 14:30" --out incident.har
kioskbrowser export --date 2026-12-27 --failed-only --out failed.har
kioskbrowser export --date 2026-12-28 --url-contains /api/checkout --out checkout.har
kioskbrowser export --date 2026-12-28 --text-contains "ORD-10482" --out order.har
```

It streams the day files (today's `.jsonl` and closed `.har.gz`) and writes a plain `.har`. `--text-contains`
searches URLs and bodies, so one order can be pulled out by its number. It can run while the kiosk is showing
the page, and on another PC against a copied `logs/` folder (`--log <folder>`).

Details:

- Times are the kiosk's own clock, wherever the export runs. A request counts when it was under way at any moment of
  the range, so one that started just before still comes along.
- `--failed-only` also takes cancelled and never-answered requests: that is what a disputed sale can look like.
- It says what is missing: days without a log, a file that ends too early, lines cut by a power cut (kept under
  `_broken`). It never overwrites a file, and writes none when nothing fits (exit code 1).
- It runs at background priority. A made-up day of 300 MB takes about a second and 11 MB of memory on a developer PC.
- The program has a window, so Command Prompt doesn't wait for it: the text appears after the prompt is back. In a
  script use `start /wait`.

## 10. Settings

`kioskbrowser.toml` beside the exe. Only `start_url` is required. A missing or broken file shows a plain
error screen naming the problem (and writes it to the events log), not a blank window.

```toml
start_url = "https://pos.example.com/kiosk"
kiosk_name = ""                   # empty = the Windows computer name
startup = true                    # starts with Windows; checked, and set up again if needed, at every start

[window]
fullscreen = true
monitor = 0                       # 0 = primary
exit_hotkey = "Ctrl+Alt+Shift+Q"
fullscreen_hotkey = "F11"         # empty = off: for a kiosk with a keyboard, or a visitor can use it too
tray = true                       # the icon in the system tray, with its menu
theme = "system"                  # as Windows; or "light", "dark": the menus, and what websites are told

[second_screen]
show = "off"                      # "photos" or "website"
photos = "photos"                 # the folder
interval_seconds = 10
transition = "fade"               # "none", "fade", "zoom_in", "zoom_out", "slide_left", "slide_right"
website = ""                      # for show = "website"

[browser]
identify_as = "kiosk_browser"     # what websites are told; or "edge", "chrome", "firefox", "safari_mac", "chrome_android", "safari_iphone", "custom"
custom_agent = ""                 # the user agent for identify_as = "custom"
allowed_hosts = []                # empty = no limit
allow = []                        # what visitors may use after all, e.g. ["zoom", "devtools"]
allow_permissions = []            # e.g. ["camera"]
clear_data_on_start = false
retry_seconds = 10
daily_reload_at = ""              # e.g. "03:00"; empty = off
extra_browser_args = ""           # passed to WebView2 as is

[log]
enabled = true                    # false = no request is logged; the events log stays and says so
only_xhr = false                  # true = only calls, live messages and what is sent
dir = "logs"
compress_closed_days = true
max_day_mb = 500
min_free_mb = 200
pending_after_seconds = 30
console_errors = true
bodies = true                     # script calls and form posts with text content
body_urls = []                    # empty = all of those; else only URLs containing one of these
max_body_kb = 256
redact_headers = []               # added to the built-in list
redact_fields = []                # added to the built-in list
```

Command line: `kioskbrowser [--config <file>] [--url <url>] [--windowed]`, and `kioskbrowser export ...`.

## 11. Installing

A release has a portable zip, a setup.exe (Inno Setup 6) and an .msi (WiX 3), made by `tools/package.py`.

- **For one account, without administrator rights**, because settings, logs and browser data stand beside the exe. The
  usual folder is `%LOCALAPPDATA%\KioskBrowser`, never Program Files: the kiosk's account can't write there.
- Before files are replaced or removed the installer runs `kioskbrowser close`, which takes the running one's place
  as a new start would (section 6), so its log is finished. Then it waits until that process is gone.
- An update finds the folder of the version before and starts the program again at the end, also without questions: a
  kiosk updated from afar must not stay dark.
- Uninstalling removes only what was installed, and the startup entry when it is this copy's. Settings and logs stay: the
  program never deletes a log, and neither does its installer.

## 12. How it is checked

- `netlog` unit tests: recorded event sequences (normal, redirect, failure, cancelled, cached, never-finished,
  out-of-order extra-info events, body arrives late or never) give the expected lines; redaction of headers,
  URL parameters and nested JSON fields, with amounts left untouched; rotation across a faked midnight; a
  truncated last line (power cut) is skipped, not fatal; export filters.
- **The transaction test:** make a sale on a kiosk, then find it in the log by order number and read the
  items, total, amount tendered and change from the logged bodies. No password, token or cookie value appears
  anywhere in the day's files (searched for).
- A closed day's `.har.gz`, unzipped, and an exported `.har` both import into Edge DevTools without errors.
- `tools/try_installers.py` installs, updates and removes both installers on GitHub's machine before every release.
- By hand on a kiosk: fullscreen; pull the network cable and put it back; kill the WebView2 page
  process in Task Manager; cut power during a sale and read the log after; fill the disk and confirm the page
  keeps working; leave it running 24 h and compare memory at start and end.

