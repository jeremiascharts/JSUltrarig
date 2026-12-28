"""Materialize the emulator the desktop host builds on: three MIT crates of fm1-emu at a fixed
revision, each file checked, then the Tank-G changes of vendor/tank.patch, checked again."""

import hashlib, io, os, pathlib, re, tarfile, urllib.request

ROOT = pathlib.Path(__file__).resolve().parent
REV = "80943d68cb508865701e057a755be468e51d8837"


def sums(name):
    lines = (ROOT / "vendor" / name).read_text().splitlines()
    return {path: sha for sha, path in (line.split("  ", 1) for line in lines)}


def digest(data):
    return hashlib.sha256(data).hexdigest()


def hunks(patch):
    """The files of a unified diff: {path: [(first old line, [(sign, line)])]}."""
    files, lines, i = {}, patch.splitlines(keepends=True), 0
    while i < len(lines):
        if not lines[i].startswith("--- "):
            raise RuntimeError(f"tank.patch, línea {i + 1}: se esperaba un archivo")
        path = lines[i + 1].removeprefix("+++ ").rstrip("\n")
        found, i = files.setdefault(path, []), i + 2
        while i < len(lines) and lines[i].startswith("@@ "):
            at = re.match(r"@@ -(\d+)(?:,(\d+))? \+\d+(?:,(\d+))? @@", lines[i])
            old, new = (int(at[k]) if at[k] else 1 for k in (2, 3))
            body, i = [], i + 1
            while old > 0 or new > 0:
                sign = lines[i][0]
                old -= sign in " -"
                new -= sign in " +"
                body.append((sign, lines[i][1:]))
                i += 1
            found.append((int(at[1]), body))
    return files


def patched(text, changes, path):
    """`text` with its hunks applied where they say, and nowhere else."""
    source, out, at = text.splitlines(keepends=True), [], 0
    for first, body in changes:
        out += source[at : first - 1]
        at = first - 1
        for sign, line in body:
            if sign in " -":
                if at >= len(source) or source[at] != line:
                    raise RuntimeError(f"tank.patch no encaja en {path}:{at + 1}")
                at += 1
            if sign in " +":
                out.append(line)
    return "".join(out + source[at:])


def download(paths):
    url = f"https://codeload.github.com/joakimeriksson/fm1-emu/tar.gz/{REV}"
    with urllib.request.urlopen(url, timeout=90) as response:
        data = response.read(30000000)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for path in paths:
            rel = path.replace("vendor/", "crates/", 1)
            yield path, archive.extractfile(f"fm1-emu-{REV}/{rel}").read()


def write(path, data):
    dest = ROOT / path
    dest.parent.mkdir(exist_ok=True, parents=True)
    part = dest.with_name(dest.name + ".part")
    part.write_bytes(data)
    os.replace(part, dest)


def prepare():
    original = sums("SHA256SUMS")
    final = original | sums("TANK-SHA256SUMS")
    patch = (ROOT / "vendor/tank.patch").read_bytes().decode()
    changes = hunks(patch)
    if set(changes) != set(sums("TANK-SHA256SUMS")) or not set(changes) <= set(original):
        raise RuntimeError("tank.patch y TANK-SHA256SUMS no tratan de los mismos archivos")

    todo, missing = {}, []
    for path in final:
        f = ROOT / path
        if not f.exists():
            missing.append(path)
            continue
        data = f.read_bytes()
        if digest(data) == final[path]:
            continue
        if digest(data) != original[path]:
            raise RuntimeError(f"Conflicto local en {f}")
        todo[path] = data
    if missing:
        for path, data in download(missing):
            if digest(data) != original[path]:
                raise RuntimeError(f"La descarga no coincide: {path}")
            todo[path] = data
    # (every file is ready and checked before the first is written)
    for path in todo:
        if path in changes:
            todo[path] = patched(todo[path].decode(), changes[path], path).encode()
        if digest(todo[path]) != final[path]:
            raise RuntimeError(f"El resultado no coincide: {path}")
    for path, data in todo.items():
        write(path, data)


if __name__ == "__main__":
    prepare()
