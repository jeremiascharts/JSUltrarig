"""Build the portable app for Windows: a folder ready to be opened, and its ZIP.

There is nothing of UltraRig's in them: the app downloads it from its author the first time it is
opened, or takes the official package from a file.

WIN_TARGET chooses the toolchain: x86_64-pc-windows-gnullvm (llvm-mingw, the default) or
x86_64-pc-windows-gnu (MinGW-w64, not tried).
"""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from zipfile import ZipFile, ZIP_DEFLATED

NAME = "JS UltraRig"
# Microsoft's, as it is in the package Microsoft.Web.WebView2 1.0.4443.33
LOADER = "dd047a017443d2464760e48a135908e95a87d4b2a08e12e2b60ce54d94596044"

root = Path(__file__).resolve().parent
target = os.environ.get("WIN_TARGET", "x86_64-pc-windows-gnullvm")
env = dict(os.environ)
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
out = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "target"
out.mkdir(exist_ok=True, parents=True)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def said(*command):
    return subprocess.check_output(command, cwd=root, text=True).strip()


subprocess.run(["cargo", "build", "--release", "--locked", "--target", target], cwd=root, check=True, env=env)
meta = json.loads(
    said("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target)
)
exe = Path(meta["target_directory"]) / target / "release" / "js-ultrarig-virtual.exe"
version = next(p["version"] for p in meta["packages"] if p["name"] == "js-ultrarig-virtual")

files = {
    f"{NAME}.exe": exe.read_bytes(),
    "WebView2Loader.dll": (root / "vendor/webview2/WebView2Loader.dll").read_bytes(),
    # (for the oldest Notepad too)
    "LEEME.txt": "\ufeff".encode() + (root / "LEEME.txt").read_bytes().replace(b"\n", b"\r\n"),
}
if str(Path.home()).encode() in files[f"{NAME}.exe"]:
    raise RuntimeError("The program names a folder of this computer")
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
if linker := shutil.which("x86_64-w64-mingw32-clang"):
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
for name, data in files.items():
    path = folder / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)

archive = out / f"{NAME.replace(' ', '-')}-{version}-windows.zip"
with ZipFile(archive, "w", compression=ZIP_DEFLATED, compresslevel=9) as z:
    for name, data in files.items():
        z.writestr(f"{NAME}/{name}", data)
with ZipFile(archive) as z:
    if z.testzip() or any(z.read(f"{NAME}/{n}") != d for n, d in files.items()):
        raise RuntimeError(f"{archive}: verification failed")
print(folder)
print(archive, digest(archive.read_bytes()))
