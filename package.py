"""Build the portable app: a folder ready to be opened, and its ZIP.

    python3 package.py [FOLDER]         for Windows
    python3 package.py mac [FOLDER]     for a Mac, on a Mac: both processors in one app

There is nothing of UltraRig's in them: the app downloads it from its author the first time it is
opened, or takes the official package from a file.

WIN_TARGET chooses the toolchain: x86_64-pc-windows-gnullvm (llvm-mingw, the default) or
x86_64-pc-windows-gnu (MinGW-w64, not tried).
"""

import hashlib
import json
import os
from pathlib import Path
import plistlib
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

NAME = "JS UltraRig"
# Microsoft's, as it is in the package Microsoft.Web.WebView2 1.0.4443.33
LOADER = "dd047a017443d2464760e48a135908e95a87d4b2a08e12e2b60ce54d94596044"
OLDEST = "10.13"

root = Path(__file__).resolve().parent
args = sys.argv[1:]
MAC = args[:1] == ["mac"]
if MAC:
    args = args[1:]
    targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
else:
    targets = [os.environ.get("WIN_TARGET", "x86_64-pc-windows-gnullvm")]
target = targets[0]
env = dict(os.environ)
# (the oldest system with a browser that shows UltraRig's page: Chrome 116. On Apple silicon, 11)
env.setdefault("MACOSX_DEPLOYMENT_TARGET", OLDEST)
# (panic messages name source files: not with this machine's folders)
cargo_home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
flags = [f"--remap-path-prefix={root}=.", f"--remap-path-prefix={cargo_home}=cargo"]
if target.endswith("gnullvm"):
    # (or the program would need libunwind.dll beside it)
    flags.append("-Ctarget-feature=+crt-static")
    env.setdefault("CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER", "x86_64-w64-mingw32-clang")
    env.setdefault("CC_x86_64_pc_windows_gnullvm", "x86_64-w64-mingw32-clang")
    env.setdefault("AR_x86_64_pc_windows_gnullvm", "llvm-ar")
env.setdefault("CARGO_ENCODED_RUSTFLAGS", "\x1f".join(flags))
out = Path(args[0]) if args else root / "target"
if MAC:
    out /= "mac"
out.mkdir(exist_ok=True, parents=True)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def said(*command):
    return subprocess.check_output(command, cwd=root, text=True).strip()


for t in targets:
    subprocess.run(["cargo", "build", "--release", "--locked", "--target", t], cwd=root, check=True, env=env)
meta = json.loads(
    said("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target)
)
programs = [
    Path(meta["target_directory"]) / t / "release" / f"js-ultrarig-virtual{'' if MAC else '.exe'}" for t in targets
]
version = next(p["version"] for p in meta["packages"] if p["name"] == "js-ultrarig-virtual")
if any(str(Path.home()).encode() in p.read_bytes() for p in programs):
    raise RuntimeError("The program names a folder of this computer")


def bundle():
    """The app as a Mac wants it. Its signature is nobody's: without one Apple silicon runs nothing."""
    ico = (root / "src/app.ico").read_bytes()
    size, at = struct.unpack_from("<II", ico, 6 + 16 * (struct.unpack_from("<H", ico, 4)[0] - 1) + 8)
    picture = ico[at : at + size]  # (the last one: a PNG of 256)
    with tempfile.TemporaryDirectory() as folder:
        app = Path(folder) / f"{NAME}.app"
        inside = app / "Contents"
        for name in ("MacOS", "Resources"):
            (inside / name).mkdir(parents=True)
        subprocess.run(["lipo", "-create", *programs, "-output", inside / "MacOS" / NAME], check=True)
        (inside / "Resources/app.icns").write_bytes(
            b"icns" + struct.pack(">I4sI", size + 16, b"ic08", size + 8) + picture
        )
        about = {
            "CFBundleIdentifier": "io.github.jeremiascharts.jsultrarig",
            "CFBundleName": NAME,
            "CFBundleExecutable": NAME,
            "CFBundleIconFile": "app",
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "CFBundleDevelopmentRegion": "es",
            "CFBundleLocalizations": ["es"],
            "LSApplicationCategoryType": "public.app-category.music",
            "LSMinimumSystemVersion": OLDEST,
            "NSHighResolutionCapable": True,
            "NSAppTransportSecurity": {"NSAllowsLocalNetworking": True},
            "NSMicrophoneUsageDescription": "Para oír tu guitarra por la entrada de la tarjeta de sonido.",
        }
        (inside / "Info.plist").write_bytes(plistlib.dumps(about))
        subprocess.run(["codesign", "--force", "--sign", "-", app], check=True)
        subprocess.run(["codesign", "--verify", "--strict", app], check=True)
        return {str(p.relative_to(folder)): p.read_bytes() for p in sorted(app.rglob("*")) if p.is_file()}


if MAC:
    files = bundle()
    files["LEEME.txt"] = "\ufeff".encode() + (root / "LEEME-MAC.txt").read_bytes()
else:
    files = {
        f"{NAME}.exe": programs[0].read_bytes(),
        "WebView2Loader.dll": (root / "vendor/webview2/WebView2Loader.dll").read_bytes(),
        # (for the oldest Notepad too)
        "LEEME.txt": "\ufeff".encode() + (root / "LEEME.txt").read_bytes().replace(b"\n", b"\r\n"),
    }
    if digest(files["WebView2Loader.dll"]) != LOADER:
        raise RuntimeError("WebView2Loader.dll isn't Microsoft's")


def notice(folder, *paths):
    """The papers of something that is in the program."""
    for path in paths:
        if not path.is_file():
            raise RuntimeError(f"Missing notice: {path}")
        files[f"licencias/{folder}/{path.name}"] = path.read_bytes()


notice(NAME, root / "LICENSE.md")
notice("fm1-emu", root / "vendor/LICENSE")
if not MAC:
    notice("WebView2", *(root / "vendor/webview2" / n for n in ("LICENSE.txt", "NOTICE.txt")))
for package in meta["packages"]:
    if package["source"] is None:
        continue
    location = Path(package["manifest_path"]).parent
    found = sorted(
        p for p in location.iterdir() if p.is_file() and p.name.lower().startswith(("license", "notice", "copying"))
    )
    if not found:
        raise RuntimeError(f"Missing notice for {location.name}")
    notice(location.name, *found)
notice("rust", Path(said("rustc", "--print", "sysroot")) / "share/doc/rust/COPYRIGHT-library.html")
if not MAC and (linker := shutil.which("x86_64-w64-mingw32-clang")):
    toolchain = Path(linker).resolve().parent.parent
    runtime = toolchain / "x86_64-w64-mingw32/share/mingw32/COPYING.MinGW-w64-runtime.txt"
    notice("mingw-w64", *(p for p in (toolchain / "LICENSE.TXT", runtime) if p.is_file()))

files["licencias/SHA256SUMS.txt"] = "".join(f"{digest(d)}  {n}\n" for n, d in files.items()).encode()

folder = out / NAME
if folder.exists():
    # (what somebody has made with it, if it was opened there, isn't this program's to delete)
    if (folder / "datos").exists():
        raise RuntimeError(f"{folder} has been used: move it somewhere else")
    shutil.rmtree(folder)
mode = {name: 0o755 if "/MacOS/" in name else 0o644 for name in files}
for name, data in files.items():
    path = folder / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    path.chmod(mode[name])

archive = out / f"{NAME.replace(' ', '-')}-{version}-{'mac' if MAC else 'windows'}.zip"
with ZipFile(archive, "w", compresslevel=9) as z:
    for name, data in files.items():
        info = ZipInfo(f"{NAME}/{name}", time.localtime()[:6])
        info.compress_type = ZIP_DEFLATED
        info.external_attr = (0o100000 | mode[name]) << 16
        z.writestr(info, data)
with ZipFile(archive) as z:
    if z.testzip() or any(z.read(f"{NAME}/{n}") != d for n, d in files.items()):
        raise RuntimeError(f"{archive}: verification failed")
print(folder)
print(archive, digest(archive.read_bytes()))
