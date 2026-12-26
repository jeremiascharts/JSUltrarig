"""Materialize the pinned MIT crates plus the local Tank-G overlay used by the desktop host."""

import subprocess, tempfile, hashlib, pathlib, tarfile, urllib.request, io

ROOT = pathlib.Path(__file__).resolve().parent
REV = "80943d68cb508865701e057a755be468e51d8837"


def prepare():
    manifest = (ROOT / "vendor/SHA256SUMS").read_text().splitlines()
    files = {path: sha for sha, path in (line.split("  ", 1) for line in manifest)}

    patch_files = {path: sha for sha, path in (
        line.split("  ", 1) for line in (ROOT / "vendor/TANK-SHA256SUMS").read_text().splitlines()
    )}

    def digest(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    def apply_overlay():
        if all(digest(ROOT / name) == sha for name, sha in patch_files.items()):
            return
        # Apply in isolation, validate all outputs before replacing any upstream file.
        with tempfile.TemporaryDirectory() as tmp:
            for name in patch_files:
                if digest(ROOT / name) != files[name]:
                    raise RuntimeError(f"Estado mixto o conflicto local en {name}")
                dest = pathlib.Path(tmp) / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes((ROOT / name).read_bytes())
            subprocess.run(["git","apply",str(ROOT / "tank.patch")],cwd=tmp,check=True)
            for name, sha in patch_files.items():
                if digest(pathlib.Path(tmp) / name) != sha:
                    raise RuntimeError(f"Parche inválido en {name}")
            for name in patch_files:
                (ROOT / name).write_bytes((pathlib.Path(tmp) / name).read_bytes())

    def matches(path):
        f = ROOT / path
        return f.is_file() and digest(f) in (files[path], patch_files.get(path))

    if all(map(matches, files)):
        return apply_overlay()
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
    apply_overlay()


if __name__ == "__main__":
    prepare()
