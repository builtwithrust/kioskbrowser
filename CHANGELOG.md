# Changelog

The section of a version becomes the text of its release.

## [0.0.4] - 2027-01-03

- About is in the title bar of the window too, left of minimize.
- Theme in the tray menu: Same as Windows, Light or Dark. It sets the colors of the menus, and tells websites that have a light
  and a dark design which one to show. It works at once and is saved.

## [0.0.3] - 2026-12-30

- Websites are told that this is Kiosk Browser, and which version. The name stands behind the usual text, so websites that
  look for Edge or Chrome still work.
- "Identify as" in the setup window chooses another browser: Edge, Chrome, Firefox, Safari on Mac, Chrome on Android,
  Safari on iPhone, or a text of your own. Only the name changes, not how pages are drawn. The events log says what
  was chosen.

## [0.0.2] - 2026-12-30

- A new logo, and new colors to go with it in the program's own windows and messages.
- The title bar is the program's own, with the logo and flat buttons. About is a window in the same style, and
  its mail address and GitHub link can be clicked.
- When its web page can't be loaded, the second monitor says so and why, such as a certificate that is not valid. It
  stayed blank before.
- Runs on Windows 10 too, and says where to get WebView2 when a computer does not have it. Tested on Windows 11 only.
- The guide and the setup window describe what the program is for: debugging a website, on any kind of kiosk.

## [0.0.1] - 2026-12-29

The first version.

- Shows one website, such as a point of sale, fullscreen on a Windows 11 kiosk, starts with Windows and comes back by
  itself after a crash or a lost connection.
- Keeps a daily record of what the website sends and receives, in HAR form. Passwords, sign-in data and card numbers are
  hidden; amounts, items and order numbers stay readable. `kioskbrowser export` finds a sale by its number or time.
- A second monitor can show photos from a folder, with a chosen time and transition, or a web page.
- A setup window and a tray menu for the settings.
- A setup.exe, an .msi for IT, and a portable zip.
