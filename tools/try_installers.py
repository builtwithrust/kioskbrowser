"""Installs, updates and removes the setup.exe and the .msi, and looks at what is there each time.

  cargo build --release && python tools/try_installers.py [setup] [msi]

Changes the computer it runs on, for the signed-in account: made for GitHub's machine, which runs it before every release.
It stops when Kiosk Browser is installed or running here already. No window of the program is opened.
"""
import os, pathlib, shutil, subprocess, sys, tempfile, time, winreg

import package

RUN = r"Software\Microsoft\Windows\CurrentVersion\Run"
NAME = "Kiosk Browser"
MENU = pathlib.Path(os.environ["APPDATA"]) / "Microsoft/Windows/Start Menu/Programs/Kiosk Browser.lnk"
wrong = []


def expect(what, ok, detail=""):
    print(("ok     " if ok else "WRONG  ") + what + ("" if ok else f"  {detail}"), flush=True)
    if not ok:
        wrong.append(what)


def value(key, name):
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as opened:
            return winreg.QueryValueEx(opened, name)[0]
    except FileNotFoundError:
        return None


def startup(text):
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, RUN) as key:
        if text is None:
            winreg.DeleteValue(key, NAME)
        else:
            winreg.SetValueEx(key, NAME, 0, winreg.REG_SZ, text)


def listed():
    """The versions Windows shows under installed apps. The .msi stands in the computer's list, though it is one account's."""
    key, found = r"Software\Microsoft\Windows\CurrentVersion\Uninstall", []
    for root in (winreg.HKEY_CURRENT_USER, winreg.HKEY_LOCAL_MACHINE):
        try:
            apps = winreg.OpenKey(root, key, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY)
        except FileNotFoundError:  # a new account has no list yet
            continue
        with apps:
            for at in range(winreg.QueryInfoKey(apps)[0]):
                try:
                    with winreg.OpenKey(apps, winreg.EnumKey(apps, at)) as app:
                        if winreg.QueryValueEx(app, "DisplayName")[0].startswith(NAME):
                            found.append(winreg.QueryValueEx(app, "DisplayVersion")[0])
                except FileNotFoundError:
                    pass
    return found


def call(*command):
    return subprocess.run([str(part) for part in command], timeout=120).returncode


def run_setup(file, folder):
    return call(file, "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/START=0", *([f"/DIR={folder}"] if folder else []))


def remove_setup(_, folder):
    code = call(folder / "unins000.exe", "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART")
    # It removes itself a moment later, and a setup in between would mix with that.
    end = time.time() + 20
    while (folder / "unins000.exe").exists() and time.time() < end:
        time.sleep(0.2)
    return code


def msi(how, file, *more):
    log = file.with_suffix(".log")
    # As one text: msiexec wants NAME="a value", and shows a window when it gets "NAME=a value".
    line = f'msiexec {how} "{file}" /qn /norestart /l*v "{log}" {" ".join(more)}'
    try:
        code = subprocess.run(line, timeout=90).returncode
    except subprocess.TimeoutExpired:
        code = "no end"
    if code and log.exists():
        lines = log.read_text("utf-16", "replace").splitlines()
        at = next((at for at, line in enumerate(lines) if "Return value 3" in line), len(lines) - 1)
        print("\n".join(lines[max(0, at - 30) : at + 1]))
    return code


def run_msi(file, folder):
    return msi("/i", file, "START=0", *([f'INSTALLDIR="{folder}"'] if folder else []))


def remove_msi(file, _):
    return msi("/x", file)


def there(folder):
    return all((folder / name).is_file() for name in ("kioskbrowser.exe", "README.txt", "LICENSE.txt"))


def attempt(kind, make, install, remove, work):
    print(f"-- {kind}")
    folder = work / f"{kind} kiosk"
    (old,), (new,) = package.make("0.0.1", work, (make,)), package.make("0.0.2", work, (make,))
    expect("installs", install(old, folder) == 0 and there(folder), list(folder.glob("*")))
    expect("in the list of apps and the start menu", listed() == ["0.0.1"] and MENU.exists(), (listed(), MENU.exists()))
    own = {"kioskbrowser.toml": "# mine", "logs/net-2026-12-28.jsonl": "{}", "data/profile": "x"}
    for name, text in own.items():
        (folder / name).parent.mkdir(exist_ok=True)
        (folder / name).write_text(text)
    kept = lambda: all((folder / name).read_text() == text for name, text in own.items() if (folder / name).exists()) and all((folder / name).exists() for name in own)
    entry = f'"{folder / "kioskbrowser.exe"}"'
    startup(entry)
    # Without naming the folder again.
    expect("updates in the same folder", install(new, None) == 0 and there(folder) and listed() == ["0.0.2"], listed())
    expect("settings, logs and the startup entry stay", kept() and value(RUN, NAME) == entry, value(RUN, NAME))
    expect("uninstalls", remove(new, folder) == 0 and listed() == [] and not MENU.exists(), listed())
    expect("the program is gone", not (folder / "kioskbrowser.exe").exists() and not (folder / "README.txt").exists(), list(folder.glob("*")))
    expect("its startup entry too", value(RUN, NAME) is None, value(RUN, NAME))
    expect("settings and logs are still there", kept(), list(folder.rglob("*")))
    install(new, folder)
    startup('"C:\\another\\kioskbrowser.exe"')
    expect("installs again and is gone again", listed() == ["0.0.2"] and remove(new, folder) == 0 and listed() == [], listed())
    expect("another copy's startup entry stays", value(RUN, NAME) == '"C:\\another\\kioskbrowser.exe"', value(RUN, NAME))
    startup(None)


def main():
    if listed() or value(RUN, NAME) or b"kioskbrowser.exe" in subprocess.run(["tasklist"], capture_output=True).stdout:
        sys.exit("Kiosk Browser is in use on this computer: not tried")
    work = pathlib.Path(tempfile.mkdtemp(prefix="kioskbrowser-installers-"))
    kinds = {"setup": (package.make_setup, run_setup, remove_setup), "msi": (package.make_msi, run_msi, remove_msi)}
    try:
        for kind, how in kinds.items():
            if kind in sys.argv or not set(kinds) & set(sys.argv):
                attempt(kind, *how, work)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print("\n" + (f"{len(wrong)} wrong" if wrong else "all ok"))
    sys.exit(bool(wrong))


if __name__ == "__main__":
    main()
