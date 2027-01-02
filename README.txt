KIOSK BROWSER
=============

Runs one website on the whole screen of a Windows computer and logs what the
website sends and receives. When something goes wrong, you can look up
what happened and open it in Edge or Chrome as a HAR file.

It works for any website that has to stay on a screen, such as a check-in
desk, an info point or a point of sale. A second monitor can show photos or
another web page.


WHAT YOU NEED
-------------

- Windows 10 or 11, 64-bit. It is tested on Windows 11.
- Microsoft's WebView2 Runtime. Windows 11 has it, and so do most Windows 10
  computers. If it is missing, the program says so and where to get it.
- A folder the program may write to, such as C:\KioskBrowser.
  Don't use "Program Files": the program can't write its logs there.


SETTING UP A KIOSK
------------------

1. Sign in to Windows with the account the kiosk will use.
2. Open KioskBrowser-...-setup.exe and follow it. It needs no administrator
   rights. If Windows shows "Windows protected your PC", choose "More info",
   then "Run anyway".
   Without an installer: make a folder such as C:\KioskBrowser, copy
   kioskbrowser.exe into it and open it there.
3. Kiosk Browser starts and asks for its settings.
4. Fill in the setup window:
     Website address     the page to show, like https://www.example.com
     Identify as         which browser websites are told this is. Leave it on
                         Kiosk Browser unless a website asks for another
                         one: see IDENTIFYING AS ANOTHER BROWSER
     Log folder          where the records go. As it is: "logs", beside the
                         program
     Log requests        leave this on, or there is nothing to look at when
                         something goes wrong
     Only XHR and fetch  off: everything the website loads is recorded.
     calls               On: smaller logs, without pages, scripts, styles,
                         pictures and fonts. The calls the website makes
                         and the forms it sends are still there
   The second screen has a page of its own there: see THE SECOND SCREEN.
5. Choose "Save and start". The website now fills the screen.

From now on the program starts by itself when this account signs in to
Windows. For a kiosk that must come back alone after a power cut, also set
Windows to sign in by itself and never to sleep.

Set up each kiosk this way. Don't copy the "data" folder from one kiosk to
another: it holds that kiosk's sign-in to the website.


CLOSING IT AND GETTING OUT OF FULLSCREEN
----------------------------------------

  Ctrl + Alt + Shift + Q   closes the program
  F11                      fullscreen on or off, until the next start

In fullscreen, Alt+F4 does nothing, so that visitors can't close it.

In a window, the X and the minimize button only hide the program. The
website keeps running, and the icon near the clock brings it back.


IDENTIFYING AS ANOTHER BROWSER
------------------------------

Every browser tells websites its name and version (the "user agent"). This
one says it is Kiosk Browser, together with the usual text of Edge. If a
website wants something else, choose it under "Identify as" in the setup
window: Edge, Chrome, Firefox, Safari on Mac, Chrome on Android or Safari on
iPhone. "Custom..." sends a text of your own.

- Only the name changes. Pages are still drawn the way Edge draws them, in
  the size of this screen, so this does not show how a page looks on a phone.
- A website that looks closely can still find out.
- The second screen says the same.
- The events log has the choice at every start ("identifies as").


THE SECOND SCREEN
-----------------

With a second monitor, the kiosk can show photos or another web page there
while the website stays on the main one. In a shop, for example, customers
can see a menu with prices or adverts.

1. Press Windows + P and choose "Extend". With "Duplicate" both monitors
   show the same, and there is no second screen to use.
2. Right-click the icon near the clock, choose "Website, Logs and Second
   Screen..." and open the "Second screen" page.
3. Choose what to show:
     Photos from a folder   one after the other, in the order File Explorer
                            shows them by name. Choose the folder, how many
                            seconds a photo stays, and the transition:
                            none, fade, zoom in, zoom out, slide left or
                            slide right
     A web page             type its address
4. Choose "Save and restart".

- Photos can be .jpg, .png, .webp, .gif, .bmp or .avif. Save them in the size
  of the monitor, usually 1920 x 1080: huge ones make a weak kiosk slow.
- Add, change or remove photos at any time. The screen follows within half a
  minute, without a restart.
- The second screen only displays. Touching or clicking it does nothing, and
  what is typed or scanned goes to the website on the main monitor.
- While the website is fullscreen, the mouse stays on its monitor. F11 lets
  it go.
- What the second screen loads is not in the logs.
- If the second monitor is off or unplugged, the website goes on as usual.
  The photos come back with the monitor.


THE ICON NEAR THE CLOCK
-----------------------

Fullscreen covers the icon: press F11 first. If you don't see the icon,
click the small arrow (^) beside the clock.

The icon is a K in four colors on dark blue. Click it to show the window.
Right-click it for the menu:

  Show                         only there while the window is hidden
  Toggle Fullscreen            on or off, also for the next starts
  Run on System Startup        a tick means it starts with Windows
  Theme                        light, dark or the same as Windows: for the
                               menus, and for websites that have both
  Website, Logs and Second Screen...
                               change the website, the log folder, what is
                               logged, or the second screen
  About                        the version and the author; also the (i) in
                               the title bar of the window
  Quit                         closes the program


THE LOGS
--------

There is one record per day in the log folder:

  net-2026-12-28.jsonl       today: every request, one per line
  net-2026-12-27.har.gz      earlier days, compressed
  events-2026-12-28.log      starts, stops, errors, connection problems

- Passwords, sign-in data and card numbers are hidden. The rest can be
  read, such as names, orders and amounts, so treat the logs as confidential.
- The program never deletes a log. Something else has to clean up old ones,
  or the disk fills up. Leave today's files alone.
- If the disk is nearly full, logging pauses and the website goes on. The
  events log says so.


LOOKING INTO A PROBLEM
----------------------

Open the program's folder in File Explorer, type cmd in the address bar and
press Enter. The website keeps running meanwhile.

By something that was in it, such as an order number:

  kioskbrowser export --date 2026-12-28 --text-contains ORD-10482 --out found.har

By time (the kiosk's own clock):

  kioskbrowser export --from "2026-12-28 14:00" --to "2026-12-28 14:30" --out found.har

Only what failed that day:

  kioskbrowser export --date 2026-12-28 --failed-only --out failed.har

To read the file, open Microsoft Edge, press F12, open the Network tab and
choose "Import HAR file". Click a request to see what was sent and what came
back.

On another computer: copy the exe and the log folder there and add
--log "D:\copy\logs". All options:

  kioskbrowser export --help


OTHER SETTINGS
--------------

The settings are in kioskbrowser.toml, beside the program. Most kiosks need
no change there. To change something, close the program, open the file in
Notepad, save it and start the program again. Some useful ones:

  kiosk_name = "Lobby 2"       at the top: the name in the logs. Without
                               it, the Windows computer name is used

  [window]
  monitor = 1                  0 is the main screen, 1 the next one
  exit_hotkey = ""             turns Ctrl+Alt+Shift+Q off
  fullscreen_hotkey = ""       turns F11 off, for a kiosk where visitors
                               can reach a keyboard

  [second_screen]
  interval_seconds = 15        how long a photo stays

  [browser]
  daily_reload_at = "03:00"    loads the website anew every night

Lines like [window] may stand in the file only once: add to the one that is
there. With exit_hotkey and fullscreen_hotkey both off, fullscreen can only
be left with Ctrl+Alt+Del and Task Manager.


UPDATING AND REMOVING
---------------------

Installed with the setup.exe or the .msi: open the newer one, of the same
kind as before. It closes the program, keeps its folder, settings and logs,
and starts it again. To remove it, use "Installed apps" in the Windows
settings. Settings and logs stay in the folder: delete it yourself if you
don't need them.

With only the exe: close the program, replace kioskbrowser.exe with the new
one and open it. Settings and logs stay.
To remove: untick "Run on System Startup" in the menu, choose Quit, then
delete the folder. Save the logs first if you still need them.


MANY KIOSKS AT ONCE (FOR IT)
----------------------------

Both installers can run without questions. Run them as the account the kiosk
uses, not as SYSTEM or an administrator: they install for that account only.

  KioskBrowser-x.y.z-setup.exe /VERYSILENT /DIR="C:\KioskBrowser"
  msiexec /i KioskBrowser-x.y.z.msi /qn INSTALLDIR="C:\KioskBrowser"

Without a folder they use KioskBrowser in the account's AppData\Local folder,
or the folder of the version before. Add /START=0 (setup.exe) or START=0
(.msi) if it should not start at the end. Use one kind on a kiosk, not both.

To set a kiosk up beforehand, put a finished kioskbrowser.toml into the
folder. The program then starts without the setup window.


IF SOMETHING IS WRONG
---------------------

"Reconnecting..." on the screen
  The website can't be reached. The program keeps trying and goes on by
  itself. Check the network, or whether the website is down.

"This kiosk is not set up yet" on the screen
  There is a mistake in kioskbrowser.toml. The message says where. Close the
  program with Ctrl + Alt + Shift + Q, correct the file and start it again.

It closed when it was opened a second time
  Only one runs at a time. The newest start takes over, also from another
  folder.

It does not start with Windows
  Right-click the icon near the clock and see whether "Run on System
  Startup" is ticked. It counts for the Windows account that is signed in.

There are no net- files in the log folder
  Logging is off. Right-click the icon near the clock, choose "Website,
  Logs and Second Screen..." and turn on "Log requests".

Nothing on the second monitor, or the same as on the main one
  Press Windows + P and choose "Extend". The events file says "second screen
  not shown" when Windows has no second monitor.

The second monitor says "This page can't be shown right now"
  The reason is below it. "certificate" means the browser does not trust
  the website: use the exact name the certificate was made for, not a number
  like 192.0.2.10, and have an expired certificate renewed.

Anything else: look at the end of today's events file in the log folder, and
send that file along when you ask for help.


AUTHOR
------

Author: builtwithrust@gmail.com
GitHub: https://github.com/builtwithrust/kioskbrowser

Never put a log file on GitHub: it holds what people did on your website,
and everybody can read it there.
