"""Makes what a release needs, in dist/: the zip, the setup.exe and the .msi, their checksums, and the release text from
CHANGELOG.md.

  cargo build --release && python tools/package.py            (`zip`: only the zip)

The installers need Inno Setup 6 and WiX 3.14, which GitHub's Windows machine has. Elsewhere: ISCC=<path of ISCC.exe> and
WIX=<folder that holds candle.exe, or its parent>.
"""
import hashlib, os, pathlib, re, shutil, subprocess, sys, tempfile, tomllib, zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXE = pathlib.Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target").resolve() / "release" / "kioskbrowser.exe"


def release_text(changelog, version):
    """The dated section of that version. A version without one is not ready to go out."""
    found = re.search(rf"^## \[{re.escape(version)}\] - \d{{4}}-\d\d-\d\d\n(.*?)(?=^## \[|\Z)", changelog, re.M | re.S)
    text = found and found[1].strip()
    if not text:
        raise SystemExit(f"CHANGELOG.md has no dated section for {version}: ## [{version}] - YYYY-MM-DD")
    return text


def run(*command):
    done = subprocess.run([str(part) for part in command], capture_output=True, text=True, errors="replace")
    if done.returncode:
        raise SystemExit(f"{command[0]} failed:\n{done.stdout}{done.stderr}")


def tool(name, *places):
    found = next((place for place in places if place.is_file()), None) or shutil.which(name)
    if not found:
        raise SystemExit(f"{name} not found: see the top of tools/package.py")
    return found


def collect(folder):
    """What every way of installing brings along."""
    shutil.copy(EXE, folder / "kioskbrowser.exe")
    for source, name in (("README.txt", "README.txt"), ("LICENSE", "LICENSE.txt")):
        # Whatever git made of the line ends: Notepad gets Windows ones.
        lines = (ROOT / source).read_text("utf-8").splitlines()
        (folder / name).write_bytes(("\r\n".join(lines) + "\r\n").encode())


def make_zip(version, files, out):
    made = out / f"KioskBrowser-{version}-win-x64.zip"
    with zipfile.ZipFile(made, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zipped:
        for file in sorted(files.iterdir()):
            zipped.write(file, f"KioskBrowser/{file.name}")
    return made


def make_setup(version, files, out):
    programs = pathlib.Path(os.environ.get("ProgramFiles(x86)", "C:/Program Files (x86)"))
    iscc = tool("ISCC.exe", pathlib.Path(os.environ.get("ISCC", "ISCC.exe")), programs / "Inno Setup 6" / "ISCC.exe")
    run(iscc, "/Q", f"/DVersion={version}", f"/DFiles={files}", f"/DOut={out}", ROOT / "installer" / "kioskbrowser.iss")
    return out / f"KioskBrowser-{version}-setup.exe"


def make_msi(version, files, out):
    wix = pathlib.Path(os.environ.get("WIX", "."))
    candle, light = (tool(name, wix / "bin" / name, wix / name) for name in ("candle.exe", "light.exe"))
    made = out / f"KioskBrowser-{version}.msi"
    with tempfile.TemporaryDirectory() as work:
        parts = pathlib.Path(work) / "kioskbrowser.wixobj"
        source = ROOT / "installer" / "kioskbrowser.wxs"
        run(candle, "-nologo", "-arch", "x64", f"-dVersion={version}", f"-dFiles={files}", "-out", parts, source)
        # ICE91: files in a folder of one account, which is what is meant here.
        run(light, "-nologo", "-sice:ICE91", "-spdb", "-b", source.parent, "-out", made, parts)
    return made


def make(version, out, kinds=(make_setup, make_msi, make_zip)):
    with tempfile.TemporaryDirectory() as folder:
        files = pathlib.Path(folder)
        collect(files)
        return [kind(version, files, out) for kind in kinds]


def main():
    version = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise SystemExit(f"not a version to release: {version}")
    text = release_text((ROOT / "CHANGELOG.md").read_text("utf-8"), version)
    if b"vcruntime" in EXE.read_bytes().lower():
        raise SystemExit("the exe needs vcruntime140.dll, which a fresh Windows 11 does not have: see .cargo/config.toml")
    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    made = make(version, dist, (make_zip,)) if "zip" in sys.argv else make(version, dist)
    digests = {file.name: hashlib.sha256(file.read_bytes()).hexdigest() for file in made}
    sums = "".join(f"{digest}  {name}\n" for name, digest in digests.items())
    (dist / "SHA256SUMS.txt").write_text(sums, "utf-8", newline="\n")
    which = """### Which file

- **setup.exe**: for most kiosks. Asks for the folder and starts the program.
- **.msi**: for IT, to install on many kiosks without questions.
- **.zip**: portable. Unzip it and open `kioskbrowser.exe`.

Settings and logs stay when you update. Use the same kind of file for an update as before.
"""
    (dist / "release.md").write_text(f"{text}\n\n{which}\nSHA-256:\n\n```\n{sums}```\n", "utf-8", newline="\n")
    (dist / "version.txt").write_text(version, "utf-8")
    (dist / "files.txt").write_text("".join(f"{name}\n" for name in [*digests, "SHA256SUMS.txt"]), "utf-8", newline="\n")
    print(sums, end="")


if __name__ == "__main__":
    main()
