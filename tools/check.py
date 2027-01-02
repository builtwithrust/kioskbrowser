"""Runs the real program on a real window against the made-up POS and reads what it logged.

  cargo build && python tools/check.py            (add `release` for the release build)

Needs `pip install websockets pillow`. Takes about two minutes (`second` runs only the
second screen's part, `agent` only which browser it says it is, `tray` only the tray menu, `main` all but the second screen). Opens windows, one of them fullscreen; keys and mouse are never touched.
`--shots <folder>` keeps pictures of the fullscreen ones. Works in a temporary folder; prints what is wrong, or "ok".
"""
import ctypes, gzip, json, os, pathlib, shutil, subprocess, sys, tempfile, time, tomllib, urllib.request, winreg
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXE = pathlib.Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target").resolve() / ("release" if "release" in sys.argv else "debug") / "kioskbrowser.exe"
PORT = 5611
DEBUG = 9388
wrong = []
newest = max(path.stat().st_mtime for path in ROOT.glob("crates/**/*.rs"))
if EXE.stat().st_mtime < newest:
    sys.exit(f"{EXE} is older than its source: build it first")


def expect(what, ok, detail=""):
    print(("ok     " if ok else "WRONG  ") + what + ("" if ok else f"  {detail}"))
    if not ok:
        wrong.append(what)


def start(home, *options, group=None, **env):
    """The program in that folder. Each folder is its own group here, or they would close each other, and a real one."""
    return subprocess.Popen([home / "kioskbrowser.exe", *options], env=os.environ | {"KIOSKBROWSER_INSTANCE": group or home.name} | env)


def export(home, *options):
    """What `kioskbrowser export` says and the entries it writes."""
    out = home / f"export-{len(list(home.glob('export-*')))}.har"
    done = subprocess.run([home / "kioskbrowser.exe", "export", *options, "--out", out], capture_output=True, text=True, encoding="utf-8")
    har = json.loads(out.read_text("utf-8"))["log"] if out.exists() else {"entries": []}
    return done.returncode, done.stdout + done.stderr, har


def exports(home):
    """While the kiosk is selling."""
    today = time.strftime("%Y-%m-%d")
    code, said, har = export(home, "--date", today, "--text-contains", "14.5")
    expect("export while selling: the sales by their change", code == 0 and har["entries"] and all("14.5" in received(e) + sent(e) + json.dumps(e.get("_webSocketMessages", "")) for e in har["entries"]), said)
    expect("export names the kiosk", har.get("_kiosk") not in (None, "", "unknown"), har.get("_kiosk"))
    code, said, har = export(home, "--date", today, "--failed-only")
    expect("export of failures", code == 0 and all(e.get("_error") or e["response"]["status"] >= 400 or e["_state"] != "done" for e in har["entries"]), said)
    code, said, har = export(home, "--date", "2020-01-01")
    expect("export of a closed day", code == 0 and len(har["entries"]) == 1 and len(har["_broken"]) == 1 and "cut short" in said, said)
    code, said, har = export(home, "--date", "2019-01-01")
    expect("export of a day without a log says so", code == 1 and "no network log for 2019-01-01" in said, said)


OLD = {"startedDateTime": "2020-01-01T10:00:00.000+08:00", "time": 1, "request": {"method": "GET", "url": "http://localhost/old"}, "response": {"status": 200}}


def run(options, seconds, before=lambda log: None, during=lambda home: None):
    """The program's own folder after showing the POS for a while: network entries by path, events, all files."""
    home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
    homes.append(home)
    shutil.copy(EXE, home / "kioskbrowser.exe")
    (home / "logs").mkdir()
    before(home / "logs")
    kiosk = start(home, "--windowed", "--url", f"http://localhost:{PORT}/?{options}")
    time.sleep(seconds)
    during(home)
    expect("still running", kiosk.poll() is None)
    subprocess.run(["taskkill", "/PID", str(kiosk.pid)], capture_output=True)  # closes the window, as a person would
    try:
        kiosk.wait(10)
    except subprocess.TimeoutExpired:
        kiosk.kill()
        expect("closes by itself", False)
    if startup_entry(home.name):
        tried_entries.append(startup_entry(home.name))
    files = {path.name: path for path in (home / "logs").iterdir()}
    today = time.strftime("%Y-%m-%d")
    raw = files[f"net-{today}.jsonl"].read_text("utf-8")
    events = files[f"events-{today}.log"].read_text("utf-8")
    expect("no secret on disk", "S3CRET" not in raw + events)
    calls = {}
    for entry in map(json.loads, raw.splitlines()):
        calls.setdefault(entry["request"]["url"].split("?")[0].split("/", 3)[3], []).append(entry)
    return calls, events, files


def sent(entry):
    return entry.get("request", {}).get("postData", {}).get("text", "")


def received(entry):
    return entry.get("response", {}).get("content", {}).get("text", "")


homes = []
DEBUGGED = {"WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS": f"--remote-debugging-port={DEBUG} --remote-allow-origins=*"}
tried_entries = []
user32, kernel32 = ctypes.WinDLL("user32"), ctypes.WinDLL("kernel32")
kernel32.OpenProcess.restype = ctypes.c_void_p
user32.FindWindowW.restype = user32.FindWindowExW.restype = user32.SendMessageW.restype = ctypes.c_void_p
RECT = ctypes.c_long * 4


def startup_entry(group=None):
    """What stands in the startup list: a test copy's own list, or the real one."""
    key = rf"Software\kioskbrowser-test\{group}\Run" if group else r"Software\Microsoft\Windows\CurrentVersion\Run"
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as list_:
            return winreg.QueryValueEx(list_, "Kiosk Browser")[0]
    except FileNotFoundError:
        return None


def forget_startup(group):
    for key in (rf"\{group}\Run", rf"\{group}\Approved", rf"\{group}", ""):  # the last only when it is empty
        try:
            winreg.DeleteKey(winreg.HKEY_CURRENT_USER, rf"Software\kioskbrowser-test{key}")
        except OSError:
            pass


def window_of(pid):
    """The visible window of a process: its handle, its thread."""
    found = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_void_p)
    def look(handle, _):
        owner = ctypes.c_ulong()
        thread = user32.GetWindowThreadProcessId(ctypes.c_void_p(handle), ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(ctypes.c_void_p(handle)):
            found.append((ctypes.c_void_p(handle), thread))
        return True

    user32.EnumWindows(look, None)
    return found[0] if found else (None, 0)


def picture(name, box=None):
    if "--shots" in sys.argv:
        from PIL import ImageGrab
        ImageGrab.grab(box, all_screens=bool(box)).save(pathlib.Path(sys.argv[sys.argv.index("--shots") + 1]) / name)


def last_input():
    """When somebody last used the mouse or the keyboard, in the computer's own milliseconds."""
    info = (ctypes.c_uint * 2)(8, 0)
    user32.GetLastInputInfo(info)
    return info[1]


def popup_of(pid, seconds=2):
    owner, end = ctypes.c_ulong(), time.time() + seconds
    while time.time() < end:
        popup = ctypes.c_void_p()
        while popup := ctypes.c_void_p(user32.FindWindowExW(None, popup, "#32768", None)):
            user32.GetWindowThreadProcessId(popup, ctypes.byref(owner))
            if owner.value == pid and user32.IsWindowVisible(popup):
                return popup
        time.sleep(0.01)
    return None


menu_light = []  # how bright the last menu was, 0 to 255


def brightness(window):
    """The most common brightness in a window: its background."""
    from PIL import ImageGrab
    time.sleep(0.4)  # it fades in
    rect = RECT()
    user32.GetWindowRect(window, rect)
    counts = ImageGrab.grab(tuple(rect), all_screens=True).convert("L").histogram()
    return counts.index(max(counts))


def website_says(script):
    """Runs a script in the website, as `form_does` does in our own windows."""
    from websockets.sync.client import connect
    pages = json.load(urllib.request.urlopen(f"http://127.0.0.1:{DEBUG}/json"))
    page = next(page for page in pages if page["type"] == "page" and page["url"].startswith("http"))
    with connect(page["webSocketDebuggerUrl"], origin=None) as socket:
        socket.send(json.dumps({"id": 1, "method": "Runtime.evaluate", "params": {"expression": script, "returnByValue": True}}))
        return json.loads(socket.recv(5))["result"]["result"].get("value")


def tray_menu(pid, item, handle=None):
    """Opens the menu as a click on the icon would, and takes an item (0 is the first). The menu's texts."""
    handle = handle or window_of(pid)[0]
    for _ in range(3):
        before = last_input()
        user32.PostMessageW(handle, 0x8001, 1, 0x0205)
        popup = popup_of(pid)
        if popup or last_input() == before:
            break
        print("       (somebody used the mouse or keyboard, which closes the menu: once more)")
    if not popup:
        return "no menu, and nobody touched the computer"
    menu = ctypes.c_void_p(user32.SendMessageW(popup, 0x01E1, 0, 0))
    texts = []
    for at in range(user32.GetMenuItemCount(menu)):
        text = ctypes.create_unicode_buffer(100)
        user32.GetMenuStringW(menu, at, text, 100, 0x0400)
        texts.append(text.value)
    menu_light.clear()
    menu_light.append(brightness(popup))
    picture("tray.png")
    # Pick it by its letter: the pointer may lie on the menu, and the arrow keys would go on from there.
    letters = {0: "T", 1: "R", 2: "W", 3: "Q", 4: "S", 5: "A", "system": "HS", "light": "HL", "dark": "HD"}
    for letter in letters[item]:
        user32.PostMessageW(handle, 0x0102, ord(letter), 0)
        time.sleep(0.3 if len(letters[item]) > 1 else 0)
    time.sleep(0.2)
    return texts


def form_does(script):
    """Runs a script in the setup window, through the debugging port the check opens. None: no such window."""
    from websockets.sync.client import connect
    pages = json.load(urllib.request.urlopen(f"http://127.0.0.1:{DEBUG}/json"))
    pages = [page for page in pages if page["type"] == "page" and not page["url"].startswith("http")]
    for page in pages:
        with connect(page["webSocketDebuggerUrl"], origin=None) as socket:
            socket.send(json.dumps({"id": 1, "method": "Runtime.evaluate", "params": {"expression": script, "returnByValue": True}}))
            value = json.loads(socket.recv(5))["result"]["result"].get("value")
            if value is not None:
                return value
    return None


def type_in(url, log, logged=True, only=False):
    return f"at('logged').checked = {json.dumps(logged)}; at('only').checked = {json.dumps(only)}; at('url').value = {json.dumps(url)}; at('log').value = {json.dumps(str(log))}; document.querySelector('.main').click(); 'sent'"


def without_webview():
    """As on a Windows 10 without it: the browser is looked for in a folder that is empty."""
    print("-- no WebView2")
    home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
    homes.append(home)
    shutil.copy(EXE, home / "kioskbrowser.exe")
    kiosk = start(home, "--url", f"http://localhost:{PORT}/", WEBVIEW2_BROWSER_EXECUTABLE_FOLDER=str(home))
    time.sleep(2)
    window, _ = window_of(kiosk.pid)
    text = ctypes.create_unicode_buffer(400)
    user32.GetDlgItemTextW(window, 0xFFFF, text, 400)
    expect("says what is missing", "WebView2" in text.value, text.value)
    user32.PostMessageW(window, 0x0111, 7, 0)  # No: Yes would open a browser here
    try:
        expect("and ends", kiosk.wait(5) == 0)
    except subprocess.TimeoutExpired:
        kiosk.kill()
        expect("and ends", False)


CHOICES = {  # what the agent text, navigator.platform and the brands must have in them; None: no brands at all
    "kiosk_browser": ("KioskBrowser/", "Win32", "Kiosk Browser"),
    "edge": ("Edg/", "Win32", "Microsoft Edge"),
    "chrome": ("Safari/537.36", "Win32", "Google Chrome"),
    "firefox": ("Firefox/", "Win32", None),
    "safari_mac": ("Macintosh", "MacIntel", None),
    "chrome_android": ("Android", "Linux armv81", "Google Chrome"),
    "safari_iphone": ("iPhone", "iPhone", None),
    "custom": ("Till/2 (it's a test)", "Win32", None),
}


def identities():
    """All choices at once, each in a window of its own: what the server hears from pages, frames and workers."""
    print("-- identify as")
    kiosks = {}
    for choice in [*CHOICES, "own argument"]:
        home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
        homes.append(home)
        shutil.copy(EXE, home / "kioskbrowser.exe")
        browser = """extra_browser_args = '--user-agent="Mine/1"'""" if choice == "own argument" else f'identify_as = "{choice}"\ncustom_agent = "{CHOICES["custom"][0]}"'
        second = f'[second_screen]\nshow = "website"\nwebsite = "http://localhost:{PORT}/who?second"\n' if choice == "firefox" else ""
        (home / "kioskbrowser.toml").write_text(f'start_url = "http://localhost:{PORT}/who?{choice.split()[0]}"\n[window]\nfullscreen = false\n[browser]\n{browser}\n{second}')
        kiosks[choice] = home, start(home)
    hear = lambda: json.load(urllib.request.urlopen(f"http://localhost:{PORT}/heard"))
    parts = ("/who", "/who/read", "/who/frame", "/who/worker.js", "/who/from-worker")
    wanted = [f"{part}?{of}" for of in [*CHOICES, "own", "second"] for part in parts]
    end = time.time() + 25
    while not all(address in hear() for address in wanted) and time.time() < end:
        time.sleep(0.5)
    heard = hear()
    expect("everything was asked for", all(address in heard for address in wanted), [address for address in wanted if address not in heard])
    said = {}
    for choice, (home, kiosk) in kiosks.items():
        said[choice] = "".join(path.read_text("utf-8") for path in (home / "logs").glob("events-*.log"))
        subprocess.run(["taskkill", "/PID", str(kiosk.pid)], capture_output=True)
    for _, kiosk in kiosks.values():
        try:
            kiosk.wait(10)
        except subprocess.TimeoutExpired:
            kiosk.kill()
            expect("closes by itself", False)
    for of, choice in {**{choice: choice for choice in CHOICES}, "second": "firefox"}.items():
        text, platform, brand = CHOICES[choice]
        read = heard.get(f"/who/read?{of}", {})
        agents = {heard.get(f"{part}?{of}", {}).get("user-agent") for part in parts if part != "/who/read"} | {read.get("agent")}
        expect(f"{of}: one agent text everywhere", len(agents) == 1 and text in str(agents), agents)
        expect(f"{of}: the platform", read.get("platform") == platform, read)
        for part in ("/who", "/who/frame"):
            hints = heard.get(f"{part}?{of}", {}).get("sec-ch-ua")
            expect(f"{of}: {part} headers agree", (hints is None) if brand is None else brand in (hints or ""), hints)
        expect(f"{of}: scripts read the same", read.get("brands") == [] if brand is None else brand in read.get("brands", []), read)
        if choice != "kiosk_browser":
            expect(f"{of}: does not name us", "kiosk" not in json.dumps([agents.pop(), read.get("brands"), heard.get(f"/who?{of}", {}).get("sec-ch-ua")]).lower())
        expect(f"{of}: in the events log", f"identifies as={choice} agent=" in said[choice] and "only the agent text" not in said[choice], said[choice])
    expect("an agent in the browser's arguments stays", heard.get("/who?own", {}).get("user-agent") == "Mine/1" and "what extra_browser_args says" in said["own argument"], heard.get("/who?own"))


def newest_wins():
    """Copies in three folders, one after the other. The second hangs when the third comes."""
    print("-- started again while running")
    kiosks = []
    for _ in range(3):
        home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
        homes.append(home)
        shutil.copy(EXE, home / "kioskbrowser.exe")
        if len(kiosks) == 2:
            handle = ctypes.c_void_p(kernel32.OpenProcess(0x0800, False, kiosks[1].pid))
            ctypes.WinDLL("ntdll").NtSuspendProcess(handle)
        kiosks.append(start(home, "--windowed", "--url", f"http://localhost:{PORT}/", group="kioskbrowser-check-newest"))
        time.sleep(2.5)
        if len(kiosks) == 2:
            expect("the first one closed", kiosks[0].poll() == 0, kiosks[0].poll())
            events = "".join(path.read_text("utf-8") for path in (homes[-2] / "logs").glob("events-*.log"))
            expect("and finished its log", "making place" in events and events.rstrip().endswith("stop"), events)
            expect("the second one runs", kiosks[1].poll() is None)
    end = time.time() + 12
    while kiosks[1].poll() is None and time.time() < end:
        time.sleep(0.2)
    expect("one that hangs is ended", kiosks[1].poll() is not None)
    time.sleep(2)
    expect("the third one runs", kiosks[2].poll() is None and window_of(kiosks[2].pid)[0])
    code = subprocess.run([homes[-1] / "kioskbrowser.exe", "close"], env=os.environ | {"KIOSKBROWSER_INSTANCE": "kioskbrowser-check-newest"}, timeout=20).returncode
    events = "".join(path.read_text("utf-8") for path in (homes[-1] / "logs").glob("events-*.log"))
    expect("closed for an installer, its log finished", code == 0 and kiosks[2].poll() == 0 and events.rstrip().endswith("stop"), (code, kiosks[2].poll(), events))
    for kiosk in kiosks:
        if kiosk.poll() is None:
            kiosk.kill()


def first_time():
    """No settings file: asks, saves, starts. Then changed from the tray menu."""
    print("-- setup window")
    home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
    homes.append(home)
    shutil.copy(EXE, home / "kioskbrowser.exe")
    toml, logs = home / "kioskbrowser.toml", home / "my logs"
    kiosk = start(home, **DEBUGGED)
    running = lambda: [pid for pid, line in processes(home).items() if "msedgewebview2" not in line]
    events = lambda: "".join(path.read_text("utf-8") for path in logs.glob("events-*.log"))

    def until(true, seconds=12):
        end = time.time() + seconds
        while not true() and time.time() < end:
            time.sleep(0.2)
        return bool(true())

    try:
        time.sleep(2.5)
        rect = RECT()
        user32.GetWindowRect(window_of(kiosk.pid)[0], rect)
        expect("does not cover the screen", 0 < rect[2] - rect[0] < user32.GetSystemMetrics(0) * 0.7, list(rect))
        picture("setup.png")
        expect("starts with Windows before any settings file", str(home / "kioskbrowser.exe").lower() in (startup_entry(home.name) or "").lower() and not toml.exists(), startup_entry(home.name))
        form_does(type_in("my shop", logs))
        time.sleep(0.5)
        why = form_does("at('why').textContent")
        fits = "typeof at == 'function' && at('form').lastElementChild.getBoundingClientRect().bottom <= innerHeight && at('main').getBoundingClientRect().bottom <= at('why').getBoundingClientRect().top + 1 && document.documentElement.scrollHeight <= innerHeight ? 'fits' : 'too long'"
        form_does("at('identify').value = 'custom'; choose(); at('agent').value = 'Till/2'; 1")
        expect("the first page fits, with a text of one's own", form_does(fits) == "fits")
        picture("identify.png")
        form_does("at('logged').click(); 1")
        expect("and with the log off", form_does(fits) == "fits")
        expect("a wrong address is told", "spaces" in (why or "") and not toml.exists(), why)
        form_does(type_in(f"http://localhost:{PORT}/?auto", logs, only=True))
        expect("starts with what was typed", until(lambda: "navigation finished" in events()), events())
        expect("logs where it was told to", until(lambda: list(logs.glob("net-*"))) and not (home / "logs").exists())
        expect("says what was chosen to be", "identifies as=custom agent=\"Till/2\"" in events(), events())
        text = toml.read_text("utf-8")
        expect("the defaults are in the new file", "\nstartup = true\n" in text and "\nfullscreen = true\n" in text and "\nenabled = true\n" in text, text)
        pid = running()[0]
        user32.GetWindowRect(window_of(pid)[0], rect)
        expect("fills the screen now", rect[2] - rect[0] == user32.GetSystemMetrics(0), list(rect))
        logged = lambda: [json.loads(line) for path in logs.glob("net-*.jsonl") for line in path.read_text("utf-8").splitlines() if line.endswith("}")]
        expect("only calls: the sale is there", until(lambda: any("14.5" in received(entry) for entry in logged())))
        others = {entry["_resourceType"] for entry in logged() if entry["request"].get("method", "GET") == "GET"} - {"xhr", "fetch", "eventsource", "websocket"}
        expect("only calls: nothing else, and the log says so", not others and "network log limited" in events(), others)
        toml.write_text(toml.read_text("utf-8") + "# mine\n", "utf-8")
        tray_menu(pid, 2)
        expect("opens from the tray with what is set", until(lambda: form_does("typeof at == 'function' && at('url').value + ' ' + at('log').value")) and form_does("typeof at == 'function' && at('url').value + ' ' + at('log').value") == f"http://localhost:{PORT}/?auto {logs}")
        picture("change.png")
        expect("the switch is as it was saved", form_does("at('only').checked + ''") == "true" and "only_xhr = true" in toml.read_text("utf-8"))
        form_does("open('tab2'); at('show').value = 'photos'; choose(); at('seconds').value = '7'; at('transition').value = 'slide_left'; 1")
        time.sleep(0.4)
        picture("second.png")
        fits = form_does("typeof at == 'function' && document.documentElement.scrollHeight <= innerHeight && at('form').lastElementChild.getBoundingClientRect().bottom <= innerHeight && at('extend').getBoundingClientRect().bottom <= at('why').getBoundingClientRect().top + 1 ? 'fits' : 'too long'")
        expect("the second screen's page fits", fits == "fits", fits)
        form_does("at('show').value = 'off'; choose(); open('tab1'); 1")
        expect("the browser it says it is as it was saved", form_does("typeof at == 'function' && at('identify').value + at('agent').value") == "customTill/2")
        form_does("at('identify').value = 'firefox'; choose(); 1")
        form_does("at('logged').click(); 1")
        time.sleep(0.4)
        picture("off.png")
        form_does(type_in(f"http://localhost:{PORT}/receipt?stay", logs, False))
        expect("starts again with the change", until(lambda: "url=http://localhost:5611/receipt?stay" in events() and running() not in ([], [pid])), events())
        expect("another browser after the restart", "identifies as=firefox" in events() and 'identify_as = "firefox"' in toml.read_text("utf-8"), events())
        expect("logging turned off there", "network log off" in events() and "enabled = false" in toml.read_text("utf-8"), toml.read_text("utf-8"))
        text = toml.read_text("utf-8")
        expect("the second screen as chosen", all(part in text for part in ('show = "off"', "interval_seconds = 7", 'transition = "slide_left"', 'photos = "photos"')), text)
        expect("the rest of the file stays", "# mine" in toml.read_text("utf-8"), toml.read_text("utf-8"))
        time.sleep(1)
        tray_menu(running()[0], 3)
        expect("quits", until(lambda: not running()))
    finally:
        for pid in running():
            subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True)


SECOND = "Kiosk Browser, second screen"


def second_window(pid):
    window, owner = ctypes.c_void_p(), ctypes.c_ulong()
    while window := ctypes.c_void_p(user32.FindWindowExW(None, window, None, SECOND)):
        user32.GetWindowThreadProcessId(window, ctypes.byref(owner))
        if owner.value == pid:
            return window
    return None


def second_screen():
    """Photos, then a web page, on the second monitor; in a small window when this computer has none."""
    from PIL import Image, ImageGrab
    print("-- second screen")
    port = PORT + 2
    home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
    homes.append(home)
    shutil.copy(EXE, home / "kioskbrowser.exe")
    photos = home / "photos"
    photos.mkdir()
    colors = {"1 red & ä.png": (255, 0, 0), "2 green.jpg": (0, 255, 0), "10 blue.png": (0, 0, 255)}
    for name, color in colors.items():
        Image.new("RGB", (640, 360), color).save(photos / name)
    (photos / "3 broken.jpg").write_text("no photo")
    toml = f'start_url = "http://localhost:{PORT}/?auto"\n[second_screen]\nshow = "%s"\ninterval_seconds = 1\ntransition = "%s"\nwebsite = "http://localhost:{port}/receipt?stay"\n[browser]\nretry_seconds = 1\n'
    events = lambda: "".join(path.read_text("utf-8") for path in (home / "logs").glob("events-*.log"))
    rect = RECT()

    def middle(kiosk):
        user32.GetWindowRect(second_window(kiosk.pid), rect)
        x, y = (rect[0] + rect[2]) // 2, (rect[1] + rect[3]) // 2
        return ImageGrab.grab((x, y, x + 1, y + 1), all_screens=True).getpixel((0, 0))[:3]

    def seen(kiosk, seconds):
        """The colors that stood still in the middle, in their order."""
        found, end, last = [], time.time() + seconds, None
        while time.time() < end:
            color = middle(kiosk)
            for name, wanted in colors.items():
                if max(abs(a - b) for a, b in zip(color, wanted)) < 12 and name != last:
                    found.append(name)
                    last = name
            time.sleep(0.03)
        return found

    def until(true, seconds=12):
        end = time.time() + seconds
        while not true() and time.time() < end:
            time.sleep(0.1)
        return bool(true())

    def leave(kiosk):
        thread = user32.GetWindowThreadProcessId(second_window(kiosk.pid) or window_of(kiosk.pid)[0], None)
        user32.PostThreadMessageW(thread, 0x0312, 1, 0)
        try:
            return kiosk.wait(8) == 0
        except subprocess.TimeoutExpired:
            kiosk.kill()
            return False

    order = list(colors)
    for transition in ("none", "fade", "zoom_in", "zoom_out", "slide_left", "slide_right"):
        first = transition == "none"
        (home / "kioskbrowser.toml").write_text(toml % ("photos", transition))
        before = events().count("second screen shown")
        kiosk = start(home)
        expect(f"{transition}: there", until(lambda: events().count("second screen shown") > before and second_window(kiosk.pid)), events())
        window = second_window(kiosk.pid)
        until(lambda: middle(kiosk) == (255, 0, 0), 5)
        shown = seen(kiosk, 6 if first else 4.5)
        if not first:
            until(lambda: middle(kiosk) not in colors.values(), 2)
            user32.GetWindowRect(window, rect)
            picture(f"second-{transition}.png", tuple(rect))
        expect(f"{transition}: one after the other", len(shown) >= 3 and all(order[(order.index(a) + 1) % 3] == b for a, b in zip(shown, shown[1:])), shown)
        if first:
            style = user32.GetWindowLongW(window, -16)
            user32.GetForegroundWindow.restype = ctypes.c_void_p
            active = user32.GetForegroundWindow()
            expect("takes no clicks and not the keyboard", bool(style & 0x08000000) and active != window.value)
            user32.GetWindowRect(window, rect)
            two = user32.GetSystemMetrics(80) > 1
            print("       (on a real second monitor)" if two else "       (this computer has one monitor: in a small window)")
            if two:
                main, monitor = RECT(), (ctypes.c_long * 10)(40)
                user32.MonitorFromWindow.restype = ctypes.c_void_p
                user32.GetMonitorInfoW(ctypes.c_void_p(user32.MonitorFromWindow(window, 2)), monitor)
                user32.GetWindowRect(window_with_tray(kiosk.pid), main)
                expect("fills the second monitor", list(rect) == list(monitor)[1:5] and list(rect) != list(main), (list(rect), list(monitor)))
                clip = RECT()

                def kept():
                    user32.GetClipCursor(clip)
                    return list(clip) == list(main)

                if user32.GetForegroundWindow() == window_with_tray(kiosk.pid).value:
                    expect("the mouse stays with the website", until(kept, 4), list(clip))
                    user32.PostThreadMessageW(user32.GetWindowThreadProcessId(window, None), 0x0312, 2, 0)  # F11
                    expect("and is free in a window", until(lambda: not kept(), 4), list(clip))
                    user32.PostThreadMessageW(user32.GetWindowThreadProcessId(window, None), 0x0312, 2, 0)
                else:
                    print("       (another window is in front: the mouse is not checked)")
            expect("a photo that is none is named", events().count('can\'t be shown name="3 broken.jpg"') == 1, events())
            Image.new("RGB", (640, 360), (255, 255, 0)).save(photos / "4 yellow.png")
            colors["4 yellow.png"] = (255, 255, 0)
            expect("a new photo comes by itself", until(lambda: middle(kiosk) == (255, 255, 0), 25), events())
            user32.PostMessageW(window_with_tray(kiosk.pid), 0x007E, 32, 0)  # what a change of monitors makes
            time.sleep(1.5)
            expect("stays through a change of monitors", second_window(kiosk.pid) is not None and events().count("second screen shown") == 1)
            for pid, line in processes(home).items():
                if "--type=renderer" in line:
                    subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True)
            expect("back after a crash, both", until(lambda: events().count("second screen shown") == 2 and events().count("navigation finished") >= 2, 20), events())
            (photos / "4 yellow.png").unlink()
            del colors["4 yellow.png"]
        expect(f"{transition}: closes", leave(kiosk))
    (home / "kioskbrowser.toml").write_text(toml % ("website", "fade"))
    kiosk = start(home)
    expect("web page: not there yet is noted", until(lambda: "second screen page can't be loaded" in events()), events())

    def corner():
        # In real pixels: with another scale on each monitor a corner in this script's own is outside the picture.
        user32.SetThreadDpiAwarenessContext.argtypes = [ctypes.c_void_p]
        user32.SetThreadDpiAwarenessContext.restype = ctypes.c_void_p
        before = user32.SetThreadDpiAwarenessContext(-4)
        user32.GetWindowRect(second_window(kiosk.pid), rect)
        user32.SetThreadDpiAwarenessContext(before)
        x, y = rect[0] + 10, rect[1] + 10
        return ImageGrab.grab((x, y, x + 1, y + 1), all_screens=True).getpixel((0, 0))[:3]

    expect("web page: says why, not blank", until(lambda: corner() == (22, 33, 63), 5), corner())
    pos = start_pos(port)
    try:
        expect("web page: comes by itself", until(lambda: "second screen page loaded" in events()), events())
        time.sleep(0.5)
        expect("web page: shown", middle(kiosk) == (255, 255, 255), middle(kiosk))
        subprocess.run(["taskkill", "/PID", str(kiosk.pid)], capture_output=True)
        expect("web page: a tool can close it", until(lambda: kiosk.poll() == 0, 8))
    finally:
        pos.kill()
        if kiosk.poll() is None:
            kiosk.kill()
    logged = "".join(path.read_text("utf-8") for path in (home / "logs").glob("net-*.jsonl"))
    expect("only the website is in the network log", "14.5" in logged and "photos.example" not in logged and f":{port}/" not in logged)


def window_with_tray(pid):
    """The kiosk's own window, not the second screen."""
    window, owner = ctypes.c_void_p(), ctypes.c_ulong()
    while window := ctypes.c_void_p(user32.FindWindowExW(None, window, None, "Kiosk Browser")):
        user32.GetWindowThreadProcessId(window, ctypes.byref(owner))
        if owner.value == pid and user32.IsWindowVisible(window):
            return window
    return None


def fullscreen(settings, seconds, name, color):
    """Starts it as a kiosk would, and leaves with the exit hotkey."""
    home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
    homes.append(home)
    shutil.copy(EXE, home / "kioskbrowser.exe")
    (home / "kioskbrowser.toml").write_text(settings)
    kiosk = start(home)
    time.sleep(seconds)
    handle, thread = window_of(kiosk.pid)
    rect = RECT()
    user32.GetWindowRect(handle, rect)
    screen = [0, 0, user32.GetSystemMetrics(0), user32.GetSystemMetrics(1)]
    expect("covers the screen", list(rect) == screen, f"{list(rect)} of {screen}")
    expect("stays on top", bool(user32.GetWindowLongW(handle, -20) & 8))
    context = user32.GetDC(None)
    pixel = ctypes.WinDLL("gdi32").GetPixel(ctypes.c_void_p(context), screen[2] // 2, screen[3] - 40)
    user32.ReleaseDC(None, ctypes.c_void_p(context))
    expect("background as the page means it", pixel == color, hex(pixel))
    picture(name)
    user32.PostMessageW(handle, 0x0112, 0xF060, 0)  # what Alt+F4 makes
    time.sleep(0.7)
    expect("Alt+F4 does nothing", kiosk.poll() is None)
    user32.PostThreadMessageW(thread, 0x0312, 1, 0)  # what the exit hotkey makes
    try:
        expect("the exit hotkey closes it", kiosk.wait(8) == 0)
    except subprocess.TimeoutExpired:
        kiosk.kill()
        expect("the exit hotkey closes it", False)
    return next((home / "logs").glob("events-*.log")).read_text("utf-8")


def start_pos(port):
    return subprocess.Popen([sys.executable, ROOT / "tools" / "fakepos.py", str(port)], stdout=subprocess.DEVNULL)


def processes(home):
    """What runs from this folder: {process id: command line}."""
    script = "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe' or Name='kioskbrowser.exe'\" | Select ProcessId,CommandLine | ConvertTo-Json"
    found = json.loads(subprocess.run(["pwsh", "-NoProfile", "-c", script], capture_output=True, text=True).stdout or "[]")
    return {p["ProcessId"]: p["CommandLine"] for p in (found if isinstance(found, list) else [found]) if home.name in (p["CommandLine"] or "")}


def trouble():
    """Everything that can go wrong with the browser and the network, one after the other."""
    port = PORT + 1
    home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
    homes.append(home)
    shutil.copy(EXE, home / "kioskbrowser.exe")
    (home / "kioskbrowser.toml").write_text(
        f'start_url = "http://localhost:{port}/?auto"\n[window]\nfullscreen = false\nexit_hotkey = ""\n[browser]\nretry_seconds = 1\n'
    )
    results = []

    def kill(kind):
        for pid, line in processes(home).items():
            if "msedgewebview2" in line and ("--type=renderer" in line if kind == "page" else "--type=" not in line):
                subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True)

    def sales():
        text = "".join(path.read_text("utf-8") for path in (home / "logs").glob("net-*.jsonl"))
        return sum('14.5' in json.loads(line)["response"]["content"].get("text", "") for line in text.splitlines() if line.endswith("}"))

    def events():
        return "".join(path.read_text("utf-8") for path in (home / "logs").glob("events-*.log"))

    def until(what, true, seconds=12):
        end = time.time() + seconds
        while not true() and time.time() < end:
            time.sleep(0.2)
        results.append((what, true()))

    pos = start_pos(port)
    start(home, "--config", home / "kioskbrowser.toml")
    try:
        until("first sale", lambda: sales() > 0)
        pos.kill()
        pos.wait()
        before = sales()
        kill("page")
        until("page crash noticed", lambda: "page crashed" in events())
        until("site down noticed", lambda: "can't be loaded" in events())
        pos = start_pos(port)
        until("online again by itself", lambda: "online again" in events())
        until("sales logged after a page crash", lambda: sales() > before)
        before = sales()
        kill("browser")
        until("browser crash noticed", lambda: "browser crashed" in events())
        until("sales logged after a browser crash", lambda: sales() > before)
        first = [pid for pid, line in processes(home).items() if "msedgewebview2" not in line]
        kill("page")
        until("third crash builds anew", lambda: "Rebuild" in events().split("browser crashed")[-1].split("page crashed")[-1])
        before = sales()
        until("sales logged after that", lambda: sales() > before)
        kill("page")
        until("fourth crash starts the program again", lambda: events().count(" start version=") == 2)
        before = sales()
        until("sales logged by the new one", lambda: sales() > before)
        second = [pid for pid, line in processes(home).items() if "msedgewebview2" not in line]
        results.append(("one program, a new one", len(second) == 1 and first != second))
    finally:
        for pid, line in processes(home).items():
            if "msedgewebview2" not in line:
                subprocess.run(["taskkill", "/PID", str(pid)], capture_output=True)
        pos.kill()
    return results, events()


def title_bar(handle):
    """The bar the program draws: what Windows is told about it, and its buttons, pressed with messages only."""
    user32.SendMessageW.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_size_t, ctypes.c_ssize_t]
    rect, client, corner = RECT(), RECT(), (ctypes.c_long * 2)()
    user32.GetDpiForWindow.argtypes = [ctypes.c_void_p]
    size = lambda length: length * user32.GetDpiForWindow(handle) // 96

    def place(from_right, y):
        user32.GetClientRect(handle, client)
        corner[:] = [client[2] - size(from_right), size(y)]
        user32.ClientToScreen(handle, corner)
        return (corner[1] & 0xFFFF) << 16 | corner[0] & 0xFFFF

    def is_at(from_right, y):
        return user32.SendMessageW(handle, 0x0084, 0, place(from_right, y)) or 0

    def press(button, from_right):
        for message in (0x00A1, 0x00A2):
            user32.PostMessageW(handle, message, button, place(from_right, 20))
        time.sleep(0.8)

    found = [is_at(*at) for at in ((20, 20), (66, 20), (112, 20), (158, 20), (300, 20))]
    expect("close, maximize, minimize, About and a bar to drag", found == [20, 9, 8, 21, 2], found)
    page = ctypes.c_void_p(user32.FindWindowExW(handle, None, "WRY_WEBVIEW", None))

    def page_below(bar):
        user32.GetClientRect(handle, client)
        corner[:] = [0, 0]
        user32.ClientToScreen(handle, corner)
        user32.GetWindowRect(page, rect)
        return list(rect) == [corner[0], corner[1] + bar, corner[0] + client[2], corner[1] + client[3]]

    expect("the page is right below it", page_below(size(40)), (list(rect), list(client)))
    press(9, 66)
    expect("maximizes", bool(user32.IsZoomed(handle)) and page_below(size(40)), (list(rect), list(client)))
    picture("maximized.png")
    press(9, 66)
    expect("and back", not user32.IsZoomed(handle) and page_below(size(40)), (list(rect), list(client)))
    press(21, 158)
    about = ctypes.c_void_p(user32.FindWindowW(None, "About Kiosk Browser"))
    expect("About in the bar opens About", bool(about))
    user32.PostMessageW(about, 0x0010, 0, 0)
    time.sleep(0.5)
    expect("and it closes again", not user32.IsWindow(about))
    thread = user32.GetWindowThreadProcessId(handle, None)
    user32.PostThreadMessageW(thread, 0x0312, 2, 0)  # what F11 makes
    time.sleep(0.8)
    expect("no bar in fullscreen", page_below(0), (list(rect), list(client)))
    user32.PostThreadMessageW(thread, 0x0312, 2, 0)
    time.sleep(0.8)
    expect("there again in a window", page_below(size(40)), (list(rect), list(client)))
    press(20, 20)
    expect("its X hides the window", not user32.IsWindowVisible(handle))
    user32.PostMessageW(handle, 0x8001, 1, 0x0202)
    time.sleep(0.7)
    expect("and the icon brings it back", bool(user32.IsWindowVisible(handle)))


def everything():
    print("-- a bit of everything, and sales that leave for the receipt at once")
    old_day = lambda log: (log / "net-2020-01-01.jsonl").write_text(json.dumps(OLD) + '\n{"cut of')
    with ThreadPoolExecutor() as pool:
        everything = pool.submit(run, "auto&ws&sse&frame&sw&bad&big", 8, old_day, exports)
        leaving = pool.submit(run, "auto&nav", 9)
        troubled = pool.submit(trouble)
    calls, events, files = everything.result()
    print(events)
    sale = calls.get("api/checkout", [{}])[0]
    expect("the sale as sent", '"total":185.5,"tendered":200' in sent(sale), sale)
    expect("the change as answered", '"change": 14.5' in received(sale), sale)
    expect("sign-in readable but hidden", '"access_token":"[redacted]"' in received(calls["api/login"][0]), calls["api/login"])
    big = calls.get("api/echo", [{}])[0]
    expect("a long text both ways, cut", len(sent(big)) == len(received(big)) == 256 * 1024 and "_truncated" in big, big.get("_bodyMissing"))
    expect("redirect", [e["response"]["status"] for e in calls.get("old-prices", [])] == [302])
    expect("server error with its text", "printer on fire" in received(calls.get("api/broken", [{}])[0]))
    expect("failure with its reason", calls.get("x", [{}])[0].get("_error") == "net::ERR_NAME_NOT_RESOLVED")
    expect("hanging request marked at the end", [e["_state"] for e in calls.get("api/hang", [])] == ["incomplete"])
    expect("the page's own error", "page error made-up page error" in events)
    told = [m["data"] for e in calls.get("live", []) for m in e.get("_webSocketMessages", [])]
    expect("messages over a websocket", told and all('"change": 14.5' in m or '"change":14.5' in m for m in told), told)
    told = [received(e) for e in calls.get("stream", []) if e["_state"] == "message"]
    expect("messages in an event stream", told and all('"change": 14.5' in m or '"change":14.5' in m for m in told), told)
    expect("start and stop", " start version=" in events and events.rstrip().endswith("stop"))
    old = json.loads(gzip.open(files["net-2020-01-01.har.gz"]).read())["log"] if "net-2020-01-01.har.gz" in files else {}
    expect("the old day is a HAR", old.get("entries") == [OLD] and old.get("_broken") == ['{"cut of'], sorted(files))
    expect("the old day's own file is gone", "net-2020-01-01.jsonl" not in files)

    calls, events, files = leaving.result()
    # The last one may be cut off by closing the window.
    sales = calls.get("api/checkout", [])[:-1]
    lost = [sale for sale in sales if '"change": 14.5' not in received(sale)]
    expect(f"every answer is there ({len(sales)} sales)", len(sales) > 10 and not lost, f"{len(lost)} lost: {[e.get('_bodyMissing') for e in lost[:3]]}")

    print("-- crashes and a site that is down")
    results, events = troubled.result()
    for what, ok in results:
        expect(what, ok)
    if not all(ok for _, ok in results):
        print(events)

    print("-- as a kiosk, with a page that tries to get out")
    events = fullscreen(f'start_url = "http://localhost:{PORT}/?escape&token=S3CRET-start&next=https%3A%2F%2Fa.b%2F%3Ftoken%3DS3CRET-nested"\n[browser]\nallowed_hosts = ["pay.test"]', 5, "fullscreen.png", 0xFFFFFF)
    print(events)
    expect("location refused", "permission refused kind=Location" in events)
    expect("download refused", "download refused" in events)
    expect("mail program refused", "navigation refused url=mailto" in events)
    expect("another site refused", "navigation refused url=http://[redacted]@127.0.0.1" in events)
    expect("pop-up opened in place", "pop-up opened in place" in events)
    expect("no secret in the events", "S3CRET" not in events)

    print("-- wrong settings")
    events = fullscreen('start_url = "https://pos.example.com"\n[window]\nfulscreen = true\n', 3, "settings.png", 0x3F2116)
    expect("named in the log", "settings not usable" in events and "fulscreen" in events, events)

    print("-- network log turned off")
    home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
    homes.append(home)
    shutil.copy(EXE, home / "kioskbrowser.exe")
    (home / "kioskbrowser.toml").write_text(f'start_url = "http://localhost:{PORT}/?auto&bad"\n[window]\nfullscreen = false\n[log]\nenabled = false\n')
    kiosk = start(home)
    time.sleep(4)
    subprocess.run(["taskkill", "/PID", str(kiosk.pid)], capture_output=True)
    kiosk.wait(10)
    expect("no network log", not list((home / "logs").glob("net-*")), list((home / "logs").iterdir()))
    events = "".join(path.read_text("utf-8") for path in (home / "logs").glob("events-*.log"))
    expect("said so, and the page works", all(part in events for part in ("network log off", "navigation finished", "made-up page error")), events)

    tray()
    identities()
    first_time()
    without_webview()
    newest_wins()


def tray():
    print("-- tray menu")
    home = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-check-"))
    homes.append(home)
    shutil.copy(EXE, home / "kioskbrowser.exe")
    (home / "kioskbrowser.toml").write_text(f'start_url = "http://localhost:{PORT}/"\n[window]\nfullscreen = false  # mine\n')
    kiosk = start(home, **DEBUGGED)
    time.sleep(2.5)
    settings = (home / "kioskbrowser.toml").read_text()
    for _ in range(2):  # there and back
        user32.PostThreadMessageW(window_of(kiosk.pid)[1], 0x0312, 2, 0)  # what F11 makes
        time.sleep(0.5)
        expect("F11 saves nothing", (home / "kioskbrowser.toml").read_text() == settings)
    handle, _ = window_of(kiosk.pid)
    rect = RECT()
    user32.GetWindowRect(handle, rect)
    context = user32.GetDC(None)
    pixel = ctypes.WinDLL("gdi32").GetPixel(ctypes.c_void_p(context), (rect[0] + rect[2]) // 2, rect[1] + 12)
    user32.ReleaseDC(None, ctypes.c_void_p(context))
    expect("the title bar in the program's color", pixel == 0x30180F, hex(pixel))
    picture("window.png", tuple(rect))
    title_bar(handle)
    texts = tray_menu(kiosk.pid, 0)
    expect("its items", texts == ["Toggle Fullscreen\tF11", "Run on System Startup", "T&heme", "Website, Logs and Second Screen…", "", "About", "Quit"], texts)
    time.sleep(1)
    rect = RECT()
    user32.GetWindowRect(window_of(kiosk.pid)[0], rect)
    expect("goes fullscreen", list(rect) == [0, 0, user32.GetSystemMetrics(0), user32.GetSystemMetrics(1)], list(rect))
    expect("saved in the settings", "fullscreen = true  # mine" in (home / "kioskbrowser.toml").read_text())
    # Now it fills the screen: About must come in front of it, once, and close again.
    handle, _ = window_of(kiosk.pid)
    tray_menu(kiosk.pid, 5, handle)
    time.sleep(1.5)
    about = ctypes.c_void_p(user32.FindWindowW(None, "About Kiosk Browser"))
    text = form_does("document.body.innerText") or ""
    version = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    expect("About tells version and author", text.split() == f"Kiosk Browser Version {version} Author: builtwithrust@gmail.com GitHub: https://github.com/builtwithrust/kioskbrowser".split(), text)
    links = form_does("[...document.links].map(link => link.href).join(' ')")  # not clicked: that would open programs here
    expect("its links", links == "mailto:builtwithrust@gmail.com https://github.com/builtwithrust/kioskbrowser", links)
    expect("in front of the kiosk", bool(about) and bool(user32.GetWindowLongW(about, -20) & 8))
    picture("about.png")
    tray_menu(kiosk.pid, 5, handle)
    time.sleep(0.5)
    expect("only one", not user32.FindWindowExW(None, about, None, "About Kiosk Browser"))
    user32.PostMessageW(about, 0x0010, 0, 0)
    time.sleep(0.5)
    expect("About closes, the kiosk stays", not user32.IsWindow(about) and kiosk.poll() is None)
    tray_menu(kiosk.pid, 0, handle)
    time.sleep(0.7)
    for way, command in (("the X", 0xF060), ("minimize", 0xF020)):
        user32.PostMessageW(handle, 0x0112, command, 0)  # what the button makes
        time.sleep(0.7)
        expect(way + " hides it and it runs on", kiosk.poll() is None and not user32.IsWindowVisible(handle))
        if way == "minimize":
            texts = tray_menu(kiosk.pid, 4, handle)
            expect("Show is in the menu then", texts[0] == "Show", texts)
        else:
            user32.PostMessageW(handle, 0x8001, 1, 0x0202)
        time.sleep(0.7)
        expect("the icon brings it back after " + way, user32.IsWindowVisible(handle) and not user32.IsIconic(handle))
    user32.PostMessageW(handle, 0x0112, 0xF060, 0)
    time.sleep(0.7)
    website_says("window.stays = 1")
    for theme, next_ in (("dark", "light"), ("light", "system"), ("system", None)):
        tray_menu(kiosk.pid, theme, handle)
        time.sleep(0.5)
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize") as key:
            windows_dark = not winreg.QueryValueEx(key, "AppsUseLightTheme")[0]
        dark = windows_dark if theme == "system" else theme == "dark"
        told = website_says("matchMedia('(prefers-color-scheme: dark)').matches + ' ' + window.stays")
        expect(f"theme {theme}: the website is told, without loading again", told == f"{str(dark).lower()} 1", told)
        expect(f"theme {theme}: saved", f'theme = "{theme}"' in (home / "kioskbrowser.toml").read_text(), (home / "kioskbrowser.toml").read_text())
        themed = tray_menu(kiosk.pid, next_ or "system", handle)
        expect(f"theme {theme}: the menu's color", isinstance(themed, list) and (menu_light[0] < 100) == dark, menu_light)
        time.sleep(0.3)
    tray_menu(kiosk.pid, 3, handle)
    try:
        expect("quits", kiosk.wait(8) == 0)
    except subprocess.TimeoutExpired:
        kiosk.kill()
        expect("quits", False)
    events = "".join(path.read_text("utf-8") for path in (home / "logs").glob("events-*.log"))
    expect("noted in the log", events.count("fullscreen switched fullscreen=true") == 3 and "quit from the tray menu" in events, events)


user32.SetProcessDPIAware()
user32.GetDC.restype = ctypes.c_void_p
REAL_ENTRY = startup_entry()
pos = start_pos(PORT)
try:
    if "agent" in sys.argv:
        identities()
    elif "tray" in sys.argv:
        tray()
    elif "second" not in sys.argv:
        everything()
    if not {"main", "agent", "tray"} & set(sys.argv):
        second_screen()
finally:
    pos.kill()
    time.sleep(1)
    for home in homes:
        shutil.rmtree(home, ignore_errors=True)
        forget_startup(home.name)
    forget_startup("kioskbrowser-check-newest")
expect("a try with --url stays out of the startup list", not tried_entries, tried_entries)
expect("the real startup list is as it was", startup_entry() == REAL_ENTRY)
print("\n" + (f"{len(wrong)} wrong" if wrong else "all ok"))
sys.exit(bool(wrong))
