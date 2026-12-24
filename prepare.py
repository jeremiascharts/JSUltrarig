"""Materialize the three unmodified MIT crates used by the desktop host."""

import hashlib, pathlib, tarfile, urllib.request, io

ROOT = pathlib.Path(__file__).resolve().parent
REV = "80943d68cb508865701e057a755be468e51d8837"


def prepare():
    manifest = (ROOT / "vendor/SHA256SUMS").read_text().splitlines()
    files = {path: sha for sha, path in (line.split("  ", 1) for line in manifest)}

    def matches(path):
        f = ROOT / path
        return f.is_file() and hashlib.sha256(f.read_bytes()).hexdigest() == files[path]

    if all(map(matches, files)):
        return
    url = f"https://codeload.github.com/joakimeriksson/fm1-emu/tar.gz/{REV}"
    with urllib.request.urlopen(url, timeout=90) as response:
        data = response.read(30000000)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for path, expected in files.items():
            if matches(path):
                continue
            dest = ROOT / path
            if dest.exists():
                raise RuntimeError(f"Conflicto local en {dest}")
            rel = path.replace("vendor/", "crates/", 1)
            b = archive.extractfile(f"fm1-emu-{REV}/{rel}").read()
            if hashlib.sha256(b).hexdigest() != expected:
                raise RuntimeError(path)
            dest.parent.mkdir(exist_ok=True, parents=True)
            dest.write_bytes(b)


if __name__ == "__main__":
    prepare()
