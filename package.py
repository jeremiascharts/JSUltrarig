"""Build a Windows ZIP from a locked release and its third-party notices."""

import hashlib
import json
from pathlib import Path
import subprocess
import sys
from zipfile import ZipFile, ZIP_DEFLATED

root = Path(__file__).resolve().parent
target = "x86_64-pc-windows-gnu"
out = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "target"
out.mkdir(exist_ok=True, parents=True)
subprocess.run(
    ["cargo", "build", "--release", "--locked", "--target", target],
    cwd=root,
    check=True,
)
meta = json.loads(
    subprocess.check_output(
        [
            "cargo",
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            target,
        ],
        cwd=root,
    )
)
exe = Path(meta["target_directory"]) / target / "release" / "js-ultrarig-virtual.exe"
version = next(
    p["version"] for p in meta["packages"] if p["name"] == "js-ultrarig-virtual"
)
archive = out / f"JS-UltraRig-Virtual-{version}-win64.zip"
entries = {
    "JS-UltraRig-Virtual.exe": exe,
    "README.md": root / "README.md",
    "RESULTADOS.txt": root / "RESULTADOS.txt",
    "licenses/fm1-emu/LICENSE": root / "vendor/LICENSE",
}
for package in meta["packages"]:
    if package["source"] is None:
        continue
    location = Path(package["manifest_path"]).parent
    notices = [
        p
        for p in location.iterdir()
        if p.is_file() and p.name.lower().startswith(("license", "notice", "copying"))
    ]
    if not notices:
        raise RuntimeError(f"Missing notice for {location.name}")
    for notice in sorted(notices):
        entries[f"licenses/{location.name}/{notice.name}"] = notice
with ZipFile(
    archive, "w", compression=ZIP_DEFLATED, compresslevel=9, strict_timestamps=False
) as z:
    for name, path in entries.items():
        z.write(path, name)
    z.writestr(
        "SHA256SUMS.txt",
        "".join(
            f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {name}\n"
            for name, path in entries.items()
        ),
    )
with ZipFile(archive) as z:
    if z.testzip() or z.read("JS-UltraRig-Virtual.exe") != exe.read_bytes():
        raise RuntimeError("Archive verification failed")
print(archive, hashlib.sha256(archive.read_bytes()).hexdigest())
