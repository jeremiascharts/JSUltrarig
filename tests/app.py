#!/usr/bin/env python3
"""The whole program, used as its page uses it, with UltraRig's official packages, as they come. On macOS
or Linux, where it has no window: the guitar is a WAV and nobody hears the end.

    python3 tests/app.py PROGRAM FOLDER [NAME...]

FOLDER has the packages of the version to install (the .tar.gz for Linux and the .apk) and, if there
is one, a folder `antes` with those of an older one (its .apk, and its .bin and .json or .tar.gz) and
`antes.banco`, a bank of it. Nothing is downloaded: the program finds in a folder what it asks the
internet for. NAME: only the tests with that in their name."""
import hashlib, http.client, json, math, os, shutil, signal, socket, subprocess, sys, tarfile, tempfile, threading, time, traceback
import urllib.error, urllib.parse, urllib.request, wave
from pathlib import Path

PROGRAM, FOLDER = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
OLD = FOLDER / "antes"
TESTS = []
# what reading says when the other end hangs up
CUT = (OSError, ValueError, AttributeError, http.client.HTTPException)
ROOT = Path(tempfile.mkdtemp(prefix="js-ultrarig-"))


def test(f):
    TESTS.append(f)
    return f


def packages(folder):
    return sorted(p for p in folder.iterdir() if p.name.endswith((".tar.gz", ".apk", ".bin", ".json")))


def page(folder):
    return next(p for p in packages(folder) if p.name.endswith(".apk"))


def firmware(folder):
    """Its package for Linux. (If there is only what is inside, one with that.)"""
    path = ROOT / f"{folder.name}.tar.gz"
    whole = [p for p in packages(folder) if p.name.endswith(".tar.gz")]
    if not whole and not path.exists():
        with tarfile.open(path, "w:gz", compresslevel=1) as t:
            for p in packages(folder):
                if p.suffix in (".bin", ".json"):
                    t.add(p, "UltraRig/" + p.name)
    return whole[0] if whole else path


def guitar():
    path = ROOT / "guitarra.wav"
    with wave.open(str(path), "wb") as w:
        w.setnchannels(2), w.setsampwidth(2), w.setframerate(48000)
        tone = (int(9000 * math.sin(i * 0.02) * math.exp(-(i % 24000) / 9000)) for i in range(96000))
        w.writeframes(b"".join(v.to_bytes(2, "little", signed=True) * 2 for v in tone))
    return path


class App:
    """The program with a folder of its own, and the page that looks at it."""

    def __init__(self, name):
        self.folder, self.web = ROOT / name / "app", ROOT / name / "web"
        self.web.mkdir(parents=True), self.folder.mkdir()
        self.data = self.folder / "datos"
        self.process = None

    def publish(self, tag="alpha15", spoil=None, program=FOLDER, editor=FOLDER):
        """What the author's page has. `spoil`: a file that isn't what it says. `program`, `editor`: whose
        folder each comes from, so one version can pass for another."""
        assets = []
        for name, p in (f"UltraRig-{tag}-v2-linux-x64.tar.gz", firmware(program)), (f"UltraRig-{tag}-android.apk", page(editor)):
            data = p.read_bytes()
            (self.web / name).unlink(missing_ok=True)
            shutil.copy(p, self.web / name)
            sha = hashlib.sha256(data + (b"x" if spoil == p.suffix else b"")).hexdigest()
            assets.append({"name": name, "size": len(data), "digest": "sha256:" + sha,
                           "browser_download_url": f"https://github.com/x/{name}"})
        release = {"tag_name": tag, "draft": False, "prerelease": False, "assets": assets}
        (self.web / "releases").write_text(json.dumps([release]))

    def open(self):
        env = {**os.environ, "JSUR_WEB": str(self.web), "GUITARRA": str(ROOT / "guitarra.wav")}
        self.process = subprocess.Popen([PROGRAM, self.folder], env=env, stdout=subprocess.PIPE, text=True)
        self.url = self.process.stdout.readline().strip()
        assert self.url.startswith("http://127.0.0.1:"), self.url
        self.state, self.notes, self.now, self.asked = None, [], [], []
        self.stream = self.ask("live")
        threading.Thread(target=self._live, args=(self.stream,), daemon=True).start()
        self.until(lambda s: True)
        return self

    def _live(self, stream):
        try:
            for line in stream:
                said = json.loads(line)
                self.state = said.get("state", self.state)
                if "note" in said:
                    self.notes.append(said["note"]["text"])
                if "now" in said:
                    self.now = said["now"]
                if "ask" in said:
                    self.asked.append(said["ask"])
        except CUT:
            pass

    def ask(self, path, body=None, base=None):
        request = urllib.request.Request((base or self.url) + path, data=body, method="GET" if body is None else "POST")
        return urllib.request.urlopen(request, timeout=30)

    def do(self, what, **body):
        return json.load(self.ask("do/" + what, json.dumps(body).encode()))

    def good(self, what, **body):
        answer = self.do(what, **body)
        assert answer.get("ok") is True, (what, body, answer)
        time.sleep(0.1)  # (what changes comes by the other way, a moment later)
        return answer

    def bad(self, what, words, **body):
        answer = self.do(what, **body)
        assert words in answer.get("error", ""), (what, body, answer)

    def send(self, path, data, **query):
        query = urllib.parse.urlencode(query, quote_via=urllib.parse.quote)
        answer = json.load(self.ask(path + "?" + query, data))
        time.sleep(0.1)
        return answer

    def written(self, bank):
        """What a pedal has just saved gets to its file: a second and a half of its own clock, which is
        slower than ours if this computer is busy."""
        file = self.data / bank
        was, end = file.stat().st_mtime_ns, time.time() + 8
        while file.stat().st_mtime_ns == was and time.time() < end:
            time.sleep(0.01)

    def until(self, what, most=30, why=""):
        end = time.time() + most
        while time.time() < end:
            if self.state is not None and what(self.state):
                return self.state
            time.sleep(0.01)
        raise AssertionError(f"no llega {why}: {json.dumps(self.state, ensure_ascii=False)[:1500]} {self.notes}")

    def on(self, n=None):
        """All of its pedals are."""
        ready = lambda s: s["phase"] == "ready" and not s["ultrarig"]["job"]
        return self.until(lambda s: ready(s) and all(p["state"] == "on" for p in s["pedals"])
                          and n in (None, len(s["pedals"])), why=f"{n} encendidas")

    def install(self, web=True):
        self.good("install", **{"from": "web" if web else "files"})
        self.until(lambda s: not s["ultrarig"]["job"] or s["ultrarig"]["job"]["asks"], 60, "la instalación")
        if self.state["ultrarig"]["job"]:
            self.good("install/go")
        return self.until(lambda s: not s["ultrarig"]["job"])

    def upload(self, *paths):
        for n, p in enumerate(paths):
            assert self.send("upload", p.read_bytes(), n=n, name=p.name)["ok"]
        return self.install(web=False)

    def order(self, pedal, *orders):
        """What a pedal's console answers, as its editor hears it."""
        base = self.state["pedals"][pedal]["url"].split("?")[0]
        stream, said = self.ask("serial", base=base), []

        def listen():
            try:
                while part := stream.read1(65536):
                    said.append(part)
            except CUT:
                pass

        listener = threading.Thread(target=listen, daemon=True)
        listener.start()
        # (zeros say nothing: its page leaves them out too)
        answer = lambda: b"".join(said).replace(b"\0", b"").decode(errors="replace")
        for o in orders:
            word = o.split()[0]
            last = word + " end" if word.endswith("LIST") else word
            before = len(answer())
            self.ask("serial?user=" + stream.headers["x-user"], o.encode() + b"\n", base=base).close()
            end = time.time() + 5
            while last not in answer()[before:]:
                assert time.time() < end, (o, answer())
                time.sleep(0.01)
            # (a long one comes in several pieces)
            had = None
            while had != (had := answer()) or not had.endswith("\n"):
                assert time.time() < end, (o, had)
                time.sleep(0.1)
        self._hang_up(stream)
        listener.join()
        return answer()

    def times(self, pedal):
        """How many times it has been switched on, as its editor is told."""
        return int(self.ask("pedal?than=0", base=self.state["pedals"][pedal]["url"].split("?")[0]).read())

    @staticmethod
    def _hang_up(stream):
        """(closing it would wait for whoever is reading it)"""
        try:
            stream.fp.raw._sock.shutdown(socket.SHUT_RDWR)
        except (OSError, AttributeError):
            pass

    def banks(self, version="alpha15"):
        return sorted(p.stem for p in (self.data / version / "bancos").glob("*.banco"))

    def close(self, most=4):
        began = time.time()
        self.good("close", sure=True)
        self.process.wait(most)
        assert self.process.returncode == 0, self.process.returncode
        return time.time() - began

    def kill(self):
        self.process.send_signal(signal.SIGKILL)
        self.process.wait()

    def gone(self):
        if self.process and self.process.poll() is None:
            self.kill()


class Daw(App):
    """The program as a DAW's plugin begins it: for a project, with what that one kept."""

    def __init__(self, app, home):
        self.home, self.process, self.data = home, None, app.data

    def open(self, kept=b""):
        env = {**os.environ, "HOME": str(self.home)}
        self.process = subprocess.Popen([PROGRAM, "--plugin"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.process.stdin.write(len(kept).to_bytes(4, "little") + kept), self.process.stdin.flush()
        self.url = self.process.stdout.readline().decode().strip()
        assert self.url.startswith("http://127.0.0.1:"), self.url
        self.state, self.notes, self.now, self.asked = None, [], [], []
        self.stream = self.ask("live")
        threading.Thread(target=self._live, args=(self.stream,), daemon=True).start()
        self.until(lambda s: s["daw"])
        return self

    def close(self):
        self.process.stdin.close()
        self.process.wait(8)


PRESET = ["FXA P 99 57", "PSAVE 0 PRIMERO"]


@test
def it_is_installed_once_and_then_it_opens_playing(a):
    a.publish()
    a.open()
    assert a.state["phase"] == "install" and a.state["ultrarig"]["installed"] == []
    a.install()
    s = a.on(1)
    assert s["first"] and [v["name"] for v in s["ultrarig"]["installed"]] == ["alpha15"], s
    assert s["pedals"][0]["bank"] == "Principal" and s["banks"] == ["Principal"]
    a.until(lambda s: s["sound"]["state"] == "on")
    a.until(lambda s: a.now and a.now[0] > -40 and a.now[1] > -60, why="el sonido")
    assert 3.9 < a.state["sound"]["delay"]["pedal"] < 4.1, a.state["sound"]
    page = a.ask("index.html", base=a.state["pedals"][0]["url"].split("?")[0]).read()
    assert page == (a.data / "alpha15/ultrarig/editor/index.html").read_bytes() and len(page) > 1 << 20
    for paper in "LICENSE.md", "NOTICE.md", "THIRD_PARTY_LICENSES.md":
        assert (a.data / "alpha15/ultrarig" / paper).stat().st_size > 1000
    assert not (a.data / ".entrada").exists()
    a.good("sound", gain=3, volume=-20, first=False)
    a.bad("sound", "no sirve", volume=40)
    a.close()
    began = time.time()
    a.open()
    assert a.state["phase"] == "ready"
    s = a.on(1)
    assert time.time() - began < 6
    assert (s["sound"]["gain"], s["sound"]["volume"], s["first"]) == (3, -20, False)


@test
def an_installation_that_fails_says_why_and_leaves_nothing(a):
    a.open()

    def fails(words, web=True):
        s = a.install(web) if web is True else a.upload(*web)
        assert words in s["ultrarig"]["error"] and s["phase"] == "install", (words, s["ultrarig"])
        left = [p.name for p in a.data.iterdir() if p.is_dir()]
        assert left == [], left

    fails("github.com")                             # nobody answers
    (a.web / "releases").write_text("[]")
    fails("No se ha encontrado UltraRig")
    a.publish(spoil=".apk")
    fails("incompleto")
    made = ROOT / "raros"
    made.mkdir(exist_ok=True)
    (made / "UltraRig-alpha15-v2-win.zip").write_bytes(b"<!doctype html><p>404")
    fails("página web", [made / "UltraRig-alpha15-v2-win.zip"])
    whole, editor = firmware(FOLDER), page(FOLDER)
    (made / whole.name).write_bytes(whole.read_bytes()[:5_000_000])
    fails("dañado", [made / whole.name])
    fails("falta su editor", [whole])
    fails("falta su firmware", [editor])
    a.bad("install/que", "no sabe")
    # stopped by whoever asked for it: nothing to say
    a.publish()
    a.good("install", **{"from": "web"})
    a.good("install/stop")
    s = a.until(lambda s: not s["ultrarig"]["job"])
    assert s["ultrarig"]["error"] == "" or s["phase"] == "ready", s["ultrarig"]
    # and in the end it goes in; and what the program before this one left can't be read
    (a.folder.parent / "JS-UltraRig.flash").write_bytes(b"roto")
    a.upload(whole, editor)
    a.on(1)
    assert any("JS-UltraRig.flash está dañado" in n for n in a.notes), a.notes


@test
def an_update_takes_the_banks_along_and_the_old_one_keeps_its_own(a):
    if not OLD.exists():
        return print("   (sin una versión anterior con que probar)")
    a.publish()
    a.open()
    a.upload(*packages(OLD))
    s = a.on(1)
    old = s["ultrarig"]["installed"][0]["name"]
    assert old != "alpha15"
    bank = FOLDER / "antes.banco"
    assert a.send("bank/import", bank.read_bytes(), pedal=s["pedals"][0]["id"], name="Mi directo.banco")["ok"]
    a.good("pedal/add")
    a.on(2)
    lists = lambda pedal: [l for l in a.order(pedal, "PLIST", "CLIST", "ILIST").splitlines() if l[:4] in ("PRE ", "CAP ", "IRS ")]
    had = lists(0)
    assert len(had) > 3, had
    a.good("check")
    news = a.until(lambda s: s["ultrarig"]["news"])["ultrarig"]["news"]
    assert news == {"name": "alpha15", "label": "alpha 15", "again": False}
    # it waits for the page before it touches anything
    a.good("install", **{"from": "web"})
    a.until(lambda s: s["ultrarig"]["job"] and s["ultrarig"]["job"]["asks"], 60)
    assert all(p["state"] == "on" for p in a.state["pedals"])
    a.bad("version", "Espera", name=old)
    a.good("bank/new", pedal=a.state["pedals"][1]["id"], name="De última hora")
    a.until(lambda s: all(p["state"] == "on" for p in s["pedals"]))
    a.good("install/go")
    s = a.on(2)
    assert [p["bank"] for p in s["pedals"]] == ["Mi directo", "De última hora"], s["pedals"]
    assert all(p["url"].endswith("?v=alpha15") for p in s["pedals"])
    assert a.banks() == a.banks(old) == ["De última hora", "Mi directo", "Principal"]
    assert lists(0) == had
    assert any("con tus bancos" in n for n in a.notes), a.notes
    assert 9.2 < s["sound"]["delay"]["pedal"] < 9.4, s["sound"]["delay"]     # twice 4 ms, and a block
    # what is saved now is of the new one alone
    theirs, its = ((a.data / v / "bancos/Mi directo.banco") for v in (old, "alpha15"))
    before, end = [f.read_bytes() for f in (theirs, its)], time.time() + 10
    a.order(0, "PSAVE 20 NUEVO")
    while its.read_bytes() == before[1]:
        assert time.time() < end, "it isn't saved"
        time.sleep(0.05)
    assert theirs.read_bytes() == before[0]
    a.good("version", name=old)
    s = a.on(2)
    assert lists(0) == had, (lists(0), had)
    a.bad("version", "", name="alpha99")
    a.on(2)
    a.good("version", name="alpha15")
    a.on(2)
    assert any("NUEVO" in l for l in lists(0))
    # its author changes the files of the same version
    a.publish(spoil=".apk")
    a.good("check")
    a.until(lambda s: s["ultrarig"]["news"] and s["ultrarig"]["news"]["again"])
    a.publish()
    a.install()
    a.on(2)
    assert any("NUEVO" in l for l in lists(0)) and "Mi directo" in a.banks()


@test
def others_with_its_name_or_a_new_one_take_the_banks_along(a):
    """(the files of the old one, that are for sure others, published as if they weren't)"""
    if not OLD.exists():
        return print("   (sin una versión anterior con que probar)")
    a.publish()
    a.open()
    a.install()
    url = a.on(1)["pedals"][0]["url"]
    names = lambda: [l for l in a.order(0, "PLIST").splitlines() if l.startswith("PRE ")]
    a.order(0, *PRESET)
    a.written("alpha15/bancos/Principal.banco")
    # somebody left a bank in the folder, with a name that the app itself doesn't give
    bank = "Una guitarra para cada noche de la gira de invierno"
    shutil.copy(a.data / "alpha15/bancos/Principal.banco", a.data / f"alpha15/bancos/{bank}.banco")
    assert a.good("check")["news"] is False and url.endswith("?v=alpha15"), url
    # its author changes only one of its two files
    a.publish(editor=OLD)
    assert a.good("check")["news"] is True and a.state["ultrarig"]["news"]["again"]
    a.install()
    s = a.on(1)
    assert "se ha instalado otra vez, con tus bancos" in a.notes[-1] and "PRIMERO" in names()[0], a.notes
    assert a.banks() == ["Principal", bank] and s["pedals"][0]["url"] == url + "&n=1", s["pedals"]
    assert a.good("check")["news"] is False and not (a.data / "papelera").exists()
    # one that is called something else inside, whose program ends before the other's
    a.publish("alpha16", program=OLD, editor=OLD)
    a.install()
    s = a.on(1)
    assert [(v["name"], v["current"]) for v in s["ultrarig"]["installed"]] == [("alpha16", True), ("alpha15", False)]
    assert a.banks("alpha16") == ["Principal", bank] and "PRIMERO" in names()[0] and "con tus bancos" in a.notes[-1], a.notes
    assert a.good("check")["news"] is False


@test
def a_version_that_was_there_keeps_its_own_banks(a):
    if not OLD.exists():
        return print("   (sin una versión anterior con que probar)")
    a.publish()
    # what the program before this one left beside it comes along the first time
    memory = (FOLDER / "antes.banco").read_bytes()[-(0xff000 - 0xa4000):]
    (a.folder / "JS-UltraRig.flash").write_bytes(b"JSUR141\x01" + hashlib.sha256(memory).digest() + memory)
    a.open()
    a.install()
    a.on(1)
    names = lambda: [l for l in a.order(0, "PLIST").splitlines() if l.startswith("PRE ")]
    had = names()
    assert len(had) > 1, had
    a.order(0, "PSAVE 20 QUINCE")
    # an older one doesn't understand them
    a.upload(*packages(OLD))
    a.on(1)
    assert names() == [] and any("es anterior" in n for n in a.notes), (names(), a.notes)
    a.order(0, "FXA P 99 57", "PSAVE 0 CATORCE")
    # one again, with the other one in use
    a.install()
    a.on(1)
    now = names()
    assert [n for n in now if "QUINCE" not in n] == had and len(now) == len(had) + 1 and any("los bancos que tenía" in n for n in a.notes), (now, a.notes)
    a.upload(*packages(OLD))
    old = next(v["name"] for v in a.on(1)["ultrarig"]["installed"] if v["current"])
    assert ["CATORCE" in n for n in names()] == [True], names()
    # and one that is damaged
    a.close()
    next((a.data / old / "ultrarig").glob("*.json")).write_text("{")
    a.open()
    assert a.state["phase"] == "install" and a.state["ultrarig"]["error"], a.state["ultrarig"]
    a.upload(*packages(OLD))
    a.on(1)
    assert ["CATORCE" in n for n in names()] == [True], names()
    assert not (a.data / "papelera").exists()


@test
def as_many_pedals_as_it_says_in_any_order(a):
    a.publish()
    a.open()
    a.install()
    most = min(a.on(1)["most"], 4)
    for n in range(2, most + 1):
        a.good("pedal/add")
        a.on(n)
    if most == a.state["most"]:
        a.bad("pedal/add", "Este equipo puede con")
    ids = [p["id"] for p in a.state["pedals"]]
    assert [p["bank"] for p in a.state["pedals"]] == ["Principal", "Banco 2", "Banco 3", "Banco 4"][:most]
    assert len({p["url"] for p in a.state["pedals"]}) == most
    for n in range(most):
        assert "healthy=1" in a.order(n, "INFO")
    a.until(lambda s: a.now and a.now[1] > -60, why="el sonido")
    a.good("mode", mode="parallel")
    s = a.until(lambda s: s["mode"] == "parallel")
    assert 3.9 < s["sound"]["delay"]["pedal"] < 5.5, s["sound"]["delay"]
    a.good("pedal/set", id=ids[1], level=-6, pan=-100)
    a.good("pedal/remove", id=ids[0])
    s = a.on(most - 1)
    a.bad("pedal/set", "ya no está", id=ids[0], level=0)
    a.bad("bank/open", "ya no está", pedal=ids[1], bank="Nada")
    a.close()
    s = a.open().on(most - 1)
    assert s["mode"] == "parallel" and (s["pedals"][0]["level"], s["pedals"][0]["pan"]) == (-6, -100)
    assert [p["bank"] for p in s["pedals"]] == ["Banco 2", "Banco 3", "Banco 4"][:most - 1]
    a.good("pedal/set", id=s["pedals"][0]["id"], level=-40)
    for p in s["pedals"][1:]:
        a.good("pedal/remove", id=p["id"])
    a.bad("pedal/remove", "Tiene que quedar", id=s["pedals"][0]["id"])
    a.until(lambda s: s["pedals"][0]["level"] == 0, why="que se oiga la única que queda")


@test
def banks_come_go_and_keep_what_is_theirs(a):
    a.publish()
    a.open()
    a.install()
    id = a.on(1)["pedals"][0]["id"]
    names = lambda: [l for l in a.order(0, "PLIST").splitlines() if l.startswith("PRE ")]
    assert names() == []
    a.order(0, *PRESET)
    a.good("bank/copy", pedal=id, name="Copia")          # (what it has just saved is in it)
    a.on(1)
    assert len(names()) == 1 and a.state["pedals"][0]["bank"] == "Copia"
    a.good("bank/new", pedal=id, name="Otro")
    a.on(1)
    assert names() == []
    for no, words in ("Otro", "Ya hay"), ("otro", "Ya hay"), ("a/b", "signos"), ("nul", "Windows"), ("", "nombre"):
        a.bad("bank/new", words, pedal=id, name=no)
    a.on(1)
    a.order(0, "FXA P 99 24", "PSAVE 3 DE OTRO")
    a.good("bank/rename", pedal=id, name="Directo")
    a.order(0, "PSAVE 4 DESPUÉS".encode("ascii", "ignore").decode())      # (it goes to the file with its new name)
    a.good("bank/open", pedal=id, bank="Principal")
    a.on(1)
    assert ["PRIMERO" in n for n in names()] == [True]
    a.good("bank/open", pedal=id, bank="Directo")
    a.on(1)
    assert len(names()) == 2, names()
    a.good("pedal/add")
    s = a.on(2)
    a.bad("bank/open", "está en la pedalera 1", pedal=s["pedals"][1]["id"], bank="Directo")
    a.good("bank/trash", pedal=id)
    s = a.on(2)
    assert "Directo" not in s["banks"] and s["pedals"][0]["bank"] != "Directo"
    away = list((a.data / "papelera").glob("Directo (alpha15)*.banco"))
    assert len(away) == 1
    # it comes back from there
    answer = a.send("bank/import", away[0].read_bytes(), pedal=id, name="Directo (alpha15).banco")
    assert answer.get("ok"), answer
    a.on(2)
    assert len(names()) == 2 and a.state["pedals"][0]["bank"] == "Directo (alpha15)"
    assert "no es un banco" in a.send("bank/import", b"hola", pedal=id, name="hola.banco")["error"]
    # one that is on its way, and back to the one that never stopped: its editor is told
    was = a.times(0)
    a.good("bank/open", pedal=id, bank="Principal")
    a.good("bank/open", pedal=id, bank="Directo (alpha15)")
    a.on(2)
    assert a.times(0) == was + 1 and len(names()) == 2
    # from one to another and back while they are being switched on
    for bank in "Principal", "Copia", "Otro", "Principal", "Copia":
        a.do("bank/open", pedal=id, bank=bank)           # (the second one has "Copia")
    time.sleep(0.1)
    a.on(2)
    has = a.state["pedals"][0]["bank"], names()
    assert has[0] == "Principal" and len(has[1]) == 1, has


@test
def what_was_saved_is_there_after_the_computer_goes_out(a):
    a.publish()
    a.open()
    a.install()
    a.on(1)
    a.order(0, *PRESET)
    a.written("alpha15/bancos/Principal.banco")
    a.kill()
    for name in "alpha16.a-medias", ".entrada":
        (a.data / name).mkdir()
    a.open().on(1)
    assert "PRIMERO" in a.order(0, "PLIST")
    assert not (a.data / "alpha16.a-medias").exists() and not (a.data / ".entrada").exists()
    # settings that make no sense, and a bank that is damaged
    a.close()
    (a.data / "ajustes.json").write_text('{"volume": "x", "pedals": 7, "sound": [')
    bank = a.data / "alpha15/bancos/Principal.banco"
    data = bytearray(bank.read_bytes())
    data[1000] ^= 1
    bank.write_bytes(data)
    a.open().on(1)
    a.until(lambda s: a.notes)
    assert "estaba dañado" in a.notes[0], a.notes
    had = a.order(0, "PLIST")
    assert "PRE " in had, had
    # and the next time it is a bank like any other, though nothing was saved in between
    a.close()
    a.open().on(1)
    assert a.banks() == ["Principal"] and a.order(0, "PLIST") == had, (a.banks(), a.notes)
    # one whose file has gone is not begun again
    a.good("bank/new", pedal=a.state["pedals"][0]["id"], name="Otro")
    a.on(1)
    bank.rename(a.folder / "guardado")
    was = a.times(0)
    a.good("bank/open", pedal=a.state["pedals"][0]["id"], bank="Principal")
    a.until(lambda s: "No se encuentra el archivo" in a.notes[-1])
    assert a.on(1)["pedals"][0]["bank"] == "Otro" and not bank.exists()
    # (its editor had let go of it, and it is told to take it again)
    assert a.times(0) == was + 1


# a NAM capture that gives back what it is given
CAPTURE = json.dumps({"version": "0.5.4", "architecture": "Linear", "sample_rate": 48000,
                      "config": {"receptive_field": 1, "bias": False}, "weights": [1.0]}).encode()


@test
def every_bank_s_presets_are_listed_by_name_and_any_of_them_is_a_click_away(a):
    a.publish()
    a.open()
    a.install()
    id = a.on(1)["pedals"][0]["id"]
    bank = a.state["pedals"][0]["bank"]
    a.order(0, "PSAVE 0 Uno", "PSAVE 5 Dos", "LVL")    # (with no editor, nothing else asks where it is)
    def banks():
        end = time.time() + 30
        while True:
            said = a.do("presets")
            if said["banks"] and all(b["presets"] is not None for b in said["banks"]) and not said["reading"]:
                return {b["bank"]: b["presets"] for b in said["banks"]}
            assert time.time() < end, said
            time.sleep(0.1)
    def there(bank, preset):
        at = lambda s: (s["pedals"][0]["state"], s["pedals"][0]["bank"], s["pedals"][0]["at"][0])
        a.until(lambda s: at(s) == ("on", bank, preset), why=(bank, preset))
    a.written(f"alpha15/bancos/{bank}.banco")
    a.until(lambda s: s["pedals"][0]["at"][0] == 5)
    assert banks() == {bank: [[0, "Uno"], [5, "Dos"]]}
    # of the bank it has, without switching it on again
    was = a.times(0)
    a.good("preset/open", pedal=id, bank=bank, preset=0)
    there(bank, 0)
    a.good("preset/open", pedal=id, bank=bank, preset=5)
    there(bank, 5)
    assert a.times(0) == was
    # of another one; and back, to the first, though the second was the last there
    a.good("bank/new", pedal=id, name="Otro")
    a.on(1)
    assert banks()["Otro"] == []
    a.good("preset/open", pedal=id, bank=bank, preset=0)
    there(bank, 0)
    a.bad("preset/open", "No hay ese preset", pedal=id, bank=bank, preset=32)
    a.bad("preset/open", "ya no está", pedal=id, bank="Nada", preset=0)


@test
def the_captures_and_their_gate_change_with_the_preset_and_the_scene(a):
    a.publish()
    a.open()
    a.install()
    id = a.on(1)["pedals"][0]["id"]
    a.order(0, "LVL")                                  # (in no preset: what is added there is in all)
    a.until(lambda s: s["pedals"][0]["at"][0] == -1)
    for name in "Plexi", "Limpio":
        assert a.send("nam/load", CAPTURE, pedal=id, name=name + ".nam")["ok"]
    a.until(lambda s: s["captures"] == ["Limpio.nam", "Plexi.nam"])
    plexi, limpio = (n["id"] for n in a.state["pedals"][0]["nam"])
    assert a.state["pedals"][0]["follow"] is True      # (from the first one, each preset has its own)
    def files(*names):
        a.until(lambda s: [n["name"] for n in s["pedals"][0]["nam"]] == list(names), why=names)
    a.order(0, "PSAVE 1 DOS", "PSAVE 0 UNO", "SNAPSAVE 0", "SNAPSAVE 1", "SNAP 0")
    a.good("nam/follow", pedal=id, on=True)
    # (which of the two plays, what the gate does, and where it is: there is no editor to ask, so the program does)
    def there(at, plays, gate=False):
        does = lambda p: ([n["on"] for n in p["nam"]], p["gate"]["on"])
        a.until(lambda s: s["pedals"][0]["at"] == at and does(s["pedals"][0]) == (plays, gate), why=f"{at} {plays} {gate}")
    def go(order, at, plays, gate=False):
        a.order(0, order)
        there(at, plays, gate)
    there([0, 0], [True, True])
    a.good("nam/set", pedal=id, slot=plexi, on=False)
    go("PLOAD 1", [1, -1], [True, True])
    a.good("nam/set", pedal=id, slot=limpio, on=False)
    go("PLOAD 0", [0, 0], [False, True])
    go("SNAP 1", [0, 1], [False, True])                # (a scene with nothing of its own: as the first)
    a.good("nam/set", pedal=id, slot=plexi, on=True)
    a.good("nam/gate", pedal=id, on=True, db=-50)
    go("SNAP 0", [0, 0], [False, True])
    go("SNAP 1", [0, 1], [True, True], True)
    go("PLOAD 1", [1, -1], [True, False])
    # one that isn't there leaves the slot as it is; one that is, takes its place with its settings
    a.bad("nam/file", "No se encuentra", pedal=id, slot=limpio, file="Nada.nam")
    a.bad("nam/file", "ya no está", pedal=id, slot=limpio, file="../ajustes.json")
    a.good("nam/file", pedal=id, slot=limpio, file="Plexi.nam")
    a.until(lambda s: [n["file"] for n in s["pedals"][0]["nam"]] == ["Plexi.nam"] * 2)
    assert a.send("nam/load", CAPTURE, pedal=id, name="Otra.nam", slot=limpio)["ok"]
    a.until(lambda s: [n["name"] for n in s["pedals"][0]["nam"]] == ["Plexi", "Otra"])
    there([1, -1], [True, False])
    # one more plays where it is added, and nowhere else
    assert a.send("nam/load", CAPTURE, pedal=id, name="Tercera.nam")["ok"]
    there([1, -1], [True, False, True])
    files("Plexi", "Otra", "Tercera")
    go("PLOAD 0", [0, 0], [False, True, False])
    files("Plexi", "Limpio", "Tercera")                 # (the other files were of the preset they were chosen in)
    # the memory goes with the bank: renamed, taken to the bin, brought back from it, and after closing
    a.good("bank/rename", pedal=id, name="Directo")
    go("SNAP 1", [0, 1], [True, True, False], True)
    a.good("bank/copy", pedal=id, name="Copia")
    a.on(1)
    a.order(0, "PLOAD 0", "SNAP 1")
    there([0, 1], [True, True, False], True)
    a.good("bank/trash", pedal=id)
    a.on(1)
    away = next((a.data / "papelera").glob("Copia*.banco"))
    assert a.send("bank/import", away.read_bytes(), pedal=id, name=away.name)["ok"]
    a.on(1)
    a.order(0, "PLOAD 0", "SNAP 1")
    there([0, 1], [True, True, False], True)
    a.close()
    a.open().on(1)
    there([0, 1], [True, True, False], True)
    # no longer following: in all of them, what there was before the box was ticked
    id = a.state["pedals"][0]["id"]
    a.good("nam/follow", pedal=id, on=False)
    there([0, 1], [True, True, False])
    a.order(0, "PLOAD 1", "LVL")                       # (only an editor asks now)
    there([1, -1], [True, True, False])
    # and ticked again, each one has its own again, and the others what they had
    a.good("nam/follow", pedal=id, on=True)
    there([1, -1], [True, False, True])
    go("PLOAD 0", [0, 0], [False, True, False])
    a.order(0, "PSAVE 2 TRES")                         # (one that was never touched)
    go("PLOAD 2", [2, 0], [True, True, False])
    # one that was added in a preset goes on playing, in all of them, when it is unticked while it plays
    go("PLOAD 1", [1, -1], [True, False, True])
    a.good("nam/follow", pedal=id, on=False)
    there([1, -1], [True, True, True])


@test
def banks_go_between_the_app_and_a_daw_s_project_with_their_captures(a):
    # (where a plugin looks for the app: the home of who runs it)
    home = a.folder.parent / "casa"
    a.folder = home / "Library/Application Support/JS UltraRig"
    a.folder.mkdir(parents=True)
    a.data = a.folder / "datos"
    a.publish()
    a.open()
    a.install()
    id = a.on(1)["pedals"][0]["id"]
    a.order(0, "LVL")                                  # (in no preset: what is added there is in all)
    a.until(lambda s: s["pedals"][0]["at"][0] == -1)
    # several at once: a slot for the first, and the others to the list
    assert a.send("nam/load", CAPTURE, pedal=id, name="Plexi.nam")["ok"]
    assert a.send("nam/load", CAPTURE, pedal=id, name="Limpio.nam", list=1)["ok"]
    a.until(lambda s: s["captures"] == ["Limpio.nam", "Plexi.nam"] and [n["name"] for n in s["pedals"][0]["nam"]] == ["Plexi"])
    names = lambda app: " ".join(l for l in app.order(0, "PLIST").splitlines() if l.startswith("PRE "))
    does = lambda s: [(n["name"], n["on"], n["out"]) for n in s["pedals"][0]["nam"]]
    def at_preset(app, preset, plays):
        app.order(0, f"PLOAD {preset}")
        app.until(lambda s: s["pedals"][0]["at"][0] == preset and does(s) == plays, why=f"{preset}: {plays}")
    a.order(0, "PSAVE 1 DOS", "PSAVE 0 UNO")
    at_preset(a, 0, [("Plexi", True, 0)])
    a.good("nam/set", pedal=id, slot=a.state["pedals"][0]["nam"][0]["id"], out=-3)
    # (and one more bank, with no preset saved: what it plays then)
    for order, bank in [("bank/new", "Sin presets"), ("bank/open", "Principal")]:
        a.good(order, pedal=id, **{"name" if order == "bank/new" else "bank": bank})
        a.until(lambda s: (s["pedals"][0]["bank"], s["pedals"][0]["state"]) == (bank, "on"))
    a.close()

    # a project: the app's banks, and one of them made its own with another capture
    daw = Daw(a, home).open()
    id = daw.on(1)["pedals"][0]["id"]
    had = ["Principal", "Sin presets"]
    assert daw.state["banks"] == had and daw.do("bank/app")["banks"] == had
    daw.order(0, "PSAVE 2 EN EL PROYECTO")
    at_preset(daw, 2, [("Plexi", True, 0)])
    slot = daw.state["pedals"][0]["nam"][0]["id"]
    daw.good("nam/file", pedal=id, slot=slot, file="Limpio.nam")
    daw.good("nam/set", pedal=id, slot=slot, out=4)
    assert daw.do("bank/give", pedal=id)["name"] == "Principal 2"
    kept = daw.ask("project").read()
    daw.close()
    assert a.banks() == ["Principal", "Principal 2", "Sin presets"] and (a.data / "alpha15/bancos/Principal 2.banco.capturas").is_file()

    # in the app: it is there, and as it was in the project; the one it had, untouched
    a.open()
    id = a.on(1)["pedals"][0]["id"]
    a.good("bank/open", pedal=id, bank="Principal 2")
    a.on(1)
    assert "EN EL PROYECTO" in names(a)
    at_preset(a, 2, [("Limpio", True, 4)])
    at_preset(a, 0, [("Plexi", True, -3)])
    assert not (a.data / "alpha15/bancos/Principal 2.banco.capturas").exists()
    a.good("bank/open", pedal=id, bank="Principal")
    a.on(1)
    assert "EN EL PROYECTO" not in names(a)
    # what changes there goes to the project when it is asked for
    a.order(0, "PSAVE 3 DE LA APP")
    at_preset(a, 3, [("Plexi", True, 0)])
    a.good("nam/set", pedal=id, slot=a.state["pedals"][0]["nam"][0]["id"], on=False)
    a.close()

    daw = Daw(a, home).open(kept)
    id = daw.on(1)["pedals"][0]["id"]
    assert daw.state["banks"] == ["Principal", "Principal 2", "Sin presets"] and "DE LA APP" not in names(daw)
    daw.bad("bank/bring", "ya no está", pedal=id, bank="Nada")
    assert daw.do("bank/bring", pedal=id, bank="Principal")["name"] == "Principal 3"
    daw.until(lambda s: (s["pedals"][0]["bank"], s["pedals"][0]["state"]) == ("Principal 3", "on"))
    assert "DE LA APP" in names(daw)
    at_preset(daw, 3, [("Plexi", False, 0)])
    at_preset(daw, 0, [("Plexi", True, -3)])
    # one with no preset brings what it does then, whatever this one does with no preset
    daw.good("bank/new", pedal=id, name="Otro")
    daw.until(lambda s: (s["pedals"][0]["bank"], s["pedals"][0]["state"], s["pedals"][0]["at"][0]) == ("Otro", "on", -1))
    daw.good("nam/set", pedal=id, slot=daw.state["pedals"][0]["nam"][0]["id"], on=False)
    assert daw.do("bank/bring", pedal=id, bank="Sin presets")["name"] == "Sin presets 2"
    daw.until(lambda s: (s["pedals"][0]["bank"], s["pedals"][0]["state"], s["pedals"][0]["at"][0]) == ("Sin presets 2", "on", -1))
    daw.until(lambda s: [n[:2] for n in does(s)] == [("Plexi", True)], why="las del banco, sin preset")
    daw.close()


@test
def what_cannot_be_written_is_not_given_up(a):
    """(the disk is full, or something has the files: here, a folder where nothing can be put)"""
    a.publish()
    a.open()
    a.install()
    id = a.on(1)["pedals"][0]["id"]
    a.good("bank/new", pedal=id, name="Directo")
    a.on(1)
    banks = a.data / "alpha15/bancos"
    banks.chmod(0o555)
    try:
        a.order(0, *PRESET)
        # its pedal leaves it at once
        a.good("bank/open", pedal=id, bank="Principal")
        a.until(lambda s: any("No se pudo guardar" in n for n in a.notes))
        a.on(1)
    finally:
        banks.chmod(0o755)
    # and nobody has that bank until it is all there
    a.good("bank/open", pedal=id, bank="Directo")
    a.until(lambda s: a.notes[-1] == "Ya está guardado el banco «Directo».")
    a.until(lambda s: s["pedals"][0]["bank"] == "Directo" and s["pedals"][0]["state"] == "on")
    assert "PRIMERO" in a.order(0, "PLIST")
    # and one that stays in its pedal
    banks.chmod(0o555)
    try:
        a.order(0, "PSAVE 1 SEGUNDO")
        a.until(lambda s: "No se pudo guardar" in a.notes[-1])
    finally:
        banks.chmod(0o755)
    a.until(lambda s: a.notes[-1] == "Ya está guardado el banco «Directo».")
    # closed meanwhile, it ends all the same
    banks.chmod(0o555)
    try:
        a.order(0, "PSAVE 2 TERCERO")
        a.good("bank/open", pedal=id, bank="Principal")
        a.on(1)
        a.close(12)
    finally:
        banks.chmod(0o755)


@test
def it_ends_at_once_whatever_it_is_doing(a):
    a.publish()
    a.open()
    a.good("install", **{"from": "web"})
    took = [a.close()]
    a.open()
    if a.state["phase"] == "install":
        a.install()
    a.on(1)
    a.good("pedal/add")
    took.append(a.close())
    for wait in 0, 0.05, 0.1, 0.2, 0.3, 0.4:
        a.open()
        time.sleep(wait)
        took.append(a.close())
    assert max(took) < 3, took
    s = a.open().on()
    assert len(s["pedals"]) == 2


@test
def it_opens_even_if_something_has_its_ports(a):
    a.publish()
    held = []
    for port in range(48190, 48200):
        s = socket.socket()
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            s.bind(("127.0.0.1", port))
            s.listen()
        except OSError:
            pass  # (something has it already)
        held.append(s)
    try:
        a.open()
        assert urllib.parse.urlparse(a.url).port not in range(48190, 48200), a.url
        assert a.state["phase"] == "install"
    finally:
        for s in held:
            s.close()


@test
def a_multi_effects_of_ones_own_is_warned_of(a):
    a.publish()
    a.open()
    a.install()
    a.on(1)
    s = a.until(lambda s: s["sound"]["state"] == "on")["sound"]
    card = s["card"]
    assert s["unit"]["on"] is False and s["twice"] == "" and s["outs"] == [], s
    twice = lambda words: a.until(lambda s: words in s["sound"]["twice"], why=words)["sound"]
    a.good("sound", unit={"on": True})
    s = twice("no se le ha mandado nada")
    assert "dos sonidos" in s["twice"] and s["unit"]["on"], s
    # by where its guitar comes in, for that card
    a.good("sound", input=1)
    a.good("sound", card="")
    a.until(lambda s: s["sound"]["twice"] == "" and s["sound"]["unit"] is None)
    a.good("sound", card=card)
    assert twice("dos sonidos")["input"] == 1
    for name, value in ("channel", 17), ("take_program", 128), ("cc", -1), ("bank", 1):
        a.bad("sound", "no sirve", unit={name: value})
    # an output that isn't there, and it is still warned of
    a.good("sound", unit={"midi": "No existe", "take_program": 5})
    twice("con «No existe» por MIDI")
    a.good("sound", unit={"take_program": None})
    twice("no se le ha mandado nada")
    a.close()
    s = a.open().until(lambda s: s["sound"]["twice"])["sound"]
    assert (s["unit"]["on"], s["unit"]["midi"], s["input"]) == (True, "No existe", 1), s
    a.good("sound", unit={"on": False})
    a.until(lambda s: s["sound"]["twice"] == "" and s["sound"]["unit"]["on"] is False)


@test
def only_the_last_page_is_told_and_no_other_site_can_ask(a):
    a.publish()
    a.open()
    a.install()
    a.on(1)
    first = a.stream
    second = a.ask("live")
    assert json.loads(second.readline())["state"]["phase"] == "ready"
    end = time.time() + 3
    while not first.isclosed() and time.time() < end:
        time.sleep(0.02)
    assert first.isclosed(), "la página de antes sigue atendida"
    port = urllib.parse.urlparse(a.url).port
    for path, head in [("/", {}), ("/" + "0" * 32 + "/", {}), (urllib.parse.urlparse(a.url).path, {"Host": "malo.example"}),
                       (urllib.parse.urlparse(a.url).path + "live", {"Origin": "http://malo.example"})]:
        request = urllib.request.Request(f"http://127.0.0.1:{port}{path}", headers=head)
        try:
            urllib.request.urlopen(request, timeout=5)
            raise AssertionError(f"contesta a {path} {head}")
        except urllib.error.HTTPError as e:
            assert e.code in (403, 404), e.code


def run(f, results):
    a, began = App(f.__name__), time.time()
    try:
        f(a)
        results[f.__name__] = f"bien  {time.time() - began:5.1f} s"
    except Exception:
        log = a.data / "registro.txt"
        results[f.__name__] = "MAL\n" + traceback.format_exc() + (log.read_text()[-1500:] if log.exists() else "")
    finally:
        a.gone()


if __name__ == "__main__":
    guitar()
    chosen = [f for f in TESTS if len(sys.argv) < 4 or any(n in f.__name__ for n in sys.argv[3:])]
    results, waiting = {}, list(chosen)

    def worker():
        while waiting:
            run(waiting.pop(0), results)

    workers = [threading.Thread(target=worker) for _ in range(3)]
    [w.start() for w in workers], [w.join() for w in workers]
    for f in chosen:
        print(f.__name__.replace("_", " "), "…", results[f.__name__])
    shutil.rmtree(ROOT, ignore_errors=True)
    sys.exit(any(r.startswith("MAL") for r in results.values()))
