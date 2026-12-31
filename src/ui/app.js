// The app's own interface. The program tells it what there is (`live`, one JSON a line) and it tells
// the program what to do (`do/...`). It keeps nothing itself.
"use strict";

const $ = id => document.getElementById(id);
const make = (tag, props = {}, ...inside) => {
  const { data, ...rest } = props;
  const el = Object.assign(document.createElement(tag), rest);
  for (const [k, v] of Object.entries(data || {})) el.setAttribute(k, v);
  el.append(...inside);
  return el;
};
// (only when it changes: a click is lost on a button whose text is put anew under it)
const write = (el, text) => { if (el.textContent !== text) el.textContent = text };
const svg = (tag, props) => {
  const el = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(props)) el.setAttribute(k, v);
  return el;
};
/** What is in `el`, made again only if it says something else: a click is lost on what is replaced
    before the button is let go, and the program tells how it is doing twice a second. */
const refill = (el, what, inside) => {
  const now = JSON.stringify(what);
  if (el.dataset.what === now) return false;
  el.dataset.what = now;
  el.replaceChildren(...inside());
  return true;
};
const sleep = ms => new Promise(done => setTimeout(done, ms));
const number = (v, digits = 0) => v.toLocaleString("es", { minimumFractionDigits: digits, maximumFractionDigits: digits });
const decibels = v => v <= -60 ? "Silencio" : `${v > 0 ? "+" : v < 0 ? "−" : ""}${number(Math.abs(v))} dB`;

let state = null;
let front = 0;            // the pedal whose editor is in sight
let wanted = 0;           // the one to be, as soon as it is there
let leaving = false;

async function send(what, body = {}) {
  let answer;
  try {
    const reply = await fetch("do/" + what, { method: "POST", body: JSON.stringify(body) });
    answer = await reply.json();
  } catch (e) {
    answer = { error: "JS UltraRig no contesta. Ciérralo y ábrelo otra vez." };
  }
  if (!answer.error) { for (const old of [...$("notes").children]) if (old.dataset.what === what) old.remove() }
  else if (!leaving) note("error", answer.error, what);
  return answer;
}

/* ---- notes and questions ---- */

/** (`what`: the order that went wrong. When it goes well, this is no longer true. `then`: a button
    more, and what it does.) */
function note(kind, text, what = "", then = null) {
  for (const old of $("notes").children) if (old.dataset.text === text) old.remove();
  const close = make("button", { className: "quiet", textContent: "Cerrar" });
  const box = make("div", { className: kind }, make("p", { textContent: text }), close);
  box.dataset.text = text;
  box.dataset.what = what;
  close.onclick = () => box.remove();
  if (then) close.before(make("button", { textContent: then[0], onclick: () => { box.remove(); then[1]() } }));
  $("notes").append(box);
  while ($("notes").children.length > 4) $("notes").firstChild.remove();
  if (kind === "info" && !then) setTimeout(() => box.remove(), 9000); // (one that asks or warns stays)
}

/** What was chosen: the button's value, the text if there is one to write, or the one of `among`.
    Null: nothing. */
function ask(title, text, yes, { value = null, no = "Cancelar", among = null } = {}) {
  const dialog = $("ask"), field = dialog.querySelector("input"), row = dialog.querySelector(".row");
  const list = dialog.querySelector("select");
  list.hidden = !among;
  list.setAttribute("aria-label", title);
  list.replaceChildren(...(among || []).map(v => make("option", { value: v, textContent: v })));
  dialog.querySelector("h2").textContent = title;
  dialog.querySelector("p").textContent = text;
  dialog.querySelector("p").hidden = !text;
  field.hidden = value === null;
  field.value = value || "";
  row.replaceChildren(
    make("button", { value: "", type: "button", textContent: no, onclick: () => dialog.close("") }),
    make("button", { value: "yes", className: "main", textContent: yes }),
  );
  dialog.returnValue = "";
  dialog.showModal();
  if (value !== null) field.select();
  return new Promise(done => dialog.addEventListener("close", () => {
    const said = dialog.returnValue === "yes";
    if (among) done(said && list.value || null);
    else done(value === null ? said : said && field.value.trim() || null);
  }, { once: true }));
}

/* ---- the two faders ---- */

class Fader {
  constructor(el, field) {
    this.el = el;
    this.field = field;
    this.low = +el.dataset.low;
    this.high = +el.dataset.high;
    this.home = +el.dataset.home;
    this.value = this.home;
    this.shown = -60;
    this.fill = make("i");
    this.grip = make("div", { className: "grip" });
    this.out = make("output");
    const mark = make("div", { className: "home" });
    mark.style.left = this.place(0) + "%";
    this.way = make("div", { className: "way" }, mark, this.grip, make("div", { className: "level" }, this.fill));
    el.append(make("span", { textContent: el.dataset.name }), this.way, this.out);
    const attributes = { role: "slider", tabindex: 0, "aria-label": el.dataset.name, "aria-valuemin": this.low, "aria-valuemax": this.high };
    for (const [k, v] of Object.entries(attributes)) el.setAttribute(k, v);
    el.title = `${el.dataset.name}: arrastra, o usa la rueda. Doble clic para volver a ${decibels(this.home)}.`;
    this.way.onpointerdown = e => {
      this.way.setPointerCapture(e.pointerId);
      this.drag(e);
      this.way.onpointermove = e => this.drag(e);
    };
    this.way.onpointerup = this.way.onpointercancel = () => { this.way.onpointermove = null };
    el.ondblclick = () => this.change(this.home);
    el.onwheel = e => { e.preventDefault(); this.change(this.value - Math.sign(e.deltaY)) };
    el.onkeydown = e => {
      const step = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1, PageUp: 6, PageDown: -6 }[e.key];
      const to = e.key === "Home" ? this.low : e.key === "End" ? this.high : step ? this.value + step : null;
      if (to !== null) { e.preventDefault(); this.change(to) }
    };
    this.set(this.home);
  }
  place(v) { return 100 * (v - this.low) / (this.high - this.low) }
  drag(e) {
    const box = this.way.getBoundingClientRect();
    this.change(this.low + (this.high - this.low) * (e.clientX - box.left) / box.width);
    this.touched = performance.now();
  }
  change(v) {
    v = Math.round(Math.min(this.high, Math.max(this.low, v)));
    if (v === this.value) return;
    this.set(v);
    this.touched = performance.now();
    // (one at a time, and always the last one)
    if (this.sending) { this.again = true; return }
    const go = async () => {
      this.sending = true;
      do {
        this.again = false;
        await send("sound", { [this.field]: this.value });
      } while (this.again);
      this.sending = false;
    };
    go();
  }
  set(v) {
    this.value = v;
    this.grip.style.left = this.place(v) + "%";
    this.out.textContent = decibels(v);
    this.el.setAttribute("aria-valuenow", v);
    this.el.setAttribute("aria-valuetext", decibels(v));
  }
  /** From the program, unless a hand is on it. */
  follow(v) { if (!this.sending && performance.now() - (this.touched || -1e4) > 700) this.set(v) }
  /** dBFS: it jumps up and falls slowly, so a peak is seen. */
  level(db, seconds) {
    this.shown = Math.max(db, this.shown - 45 * seconds, -60);
    this.fill.style.transform = `scaleX(${(this.shown + 60) / 60})`;
    this.el.classList.toggle("hot", this.shown > -0.5);
    this.el.classList.toggle("warm", this.shown <= -0.5 && this.shown > -6);
  }
}
const gain = new Fader($("gain"), "gain");
const volume = new Fader($("volume"), "volume");

/* ---- the pedals: a tab and an editor each ---- */

/** Asks the page of an editor something (`editor.html`). Null: it has no answer, or not in time. */
function tell(id, what, ms = 0) {
  const frame = frames.get(id);
  if (!frame?.dataset.there) return null;
  return new Promise(done => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = e => done(e.data);
    if (ms) setTimeout(() => done(null), ms);
    frame.contentWindow.postMessage(what, new URL(frame.dataset.url).origin, [port2]);
  });
}

/** Whatever has been changed in an editor and not saved: its own page asks what to do with it.
    False: the person stays. (It is asked something quick first, to know that somebody is there. When
    the computer wakes up, or while the page loads, even that takes a moment.) */
async function saved(id) {
  const [busy, has] = await Promise.all(["busy?", "unsaved?"].map(what => tell(id, what, 8000)));
  if (busy) {
    note("info", "El editor está enviando algo a la pedalera. Espera a que termine.");
    return false;
  }
  if (!has) return true;
  closeMenu();
  show(id);
  if (has !== "unknown") return await tell(id, "leave?") !== false;
  // (a version of the page that has its own way to know: only the person can say)
  return !$("ask").open && await ask("¿Has guardado tus cambios?", "El editor de esta versión de UltraRig no dice si queda algo sin guardar. Lo que falte por guardar se pierde.", "Seguir");
}

/** The same, before a pedal is changed on purpose; and its editor lets go of it. */
async function leave(...ids) {
  for (const id of ids) if (!await saved(id)) return false;
  await Promise.all(ids.map(id => tell(id, "release", 6000)));
  return true;
}
const all = () => state.pedals.map(p => p.id);

/** An order that changes what some pedals are. If it is refused, their editors go on. */
async function change(ids, what, body) {
  if (!await leave(...ids)) return;
  const answer = await send(what, body);
  if (answer.error) for (const id of ids) tell(id, "resume");
  return answer;
}

const RING = "M8 1.6 A6.4 6.4 0 0 1 13.5 11.2 M12.5 12.5 A6.4 6.4 0 0 1 3.5 12.5 M2.5 11.2 A6.4 6.4 0 0 1 7 1.7";
const frames = new Map();

/* An editor that is on its way is covered until it says that it can be used, or it takes so long
   that whatever it says itself is better than nothing. */
const LONG = 10000;
const coming = new Map();   // the pedals whose editor is on its way, and since when there is no more to wait
const usable = new Set();   // those whose editor can be used

function come(id) {
  clearTimeout(coming.get(id));
  coming.set(id, setTimeout(() => { coming.delete(id); renderCover() }, LONG));
}
addEventListener("message", e => {
  const id = [...frames].find(([, frame]) => frame.contentWindow === e.source)?.[0];
  if (id && e.data?.pressed) return closeMenu();
  if (id && e.data?.full) return goOn(id, e.data.front);
  if (!id || typeof e.data?.usable !== "boolean") return;
  if (!e.data.usable) usable.delete(id);
  else {
    usable.add(id);
    if (state.pedals.some(p => p.id === id && p.state === "on")) { clearTimeout(coming.get(id)); coming.delete(id) }
  }
  renderCover();
});

/** UltraRig takes no more blocks in this one: its chain can go on in the next. */
function goOn(id, front) {
  const pedals = state.pedals, next = pedals[pedals.findIndex(p => p.id === id) + 1];
  const here = "UltraRig no admite más bloques aquí." + (front ? " Aún cabe uno al principio de la cadena." : "");
  if (state.mode === "parallel" && pedals.length > 1 || !next && pedals.length >= state.most) return void (front && note("info", here));
  note("info", here + " La cadena puede seguir en otra pedalera, en mono y con unos 5 ms más de retardo.", "",
    next ? ["Ir a la siguiente", () => frames.has(next.id) && show(next.id)] : ["Seguir en otra", async () => {
      if (state.pedals.at(-1)?.id !== id) return; // (the note stays, and there may be another one behind by now)
      if (state.mode === "parallel") await send("mode", { mode: "series" });
      const answer = await send("pedal/continue", { id });
      if (answer.id) wanted = answer.id;
    }]);
}

function show(id) {
  const other = front !== id;
  front = id;
  for (const [k, frame] of frames) {
    frame.classList.toggle("front", k === id);
    tell(k, k === id ? "show" : "hide"); // (out of sight it neither asks nor draws)
  }
  for (const tab of $("pedals").children) tab.setAttribute("aria-selected", +tab.dataset.id === id);
  if (other) frames.get(id)?.focus(); // (or its keys don't work)
  renderCover();
  if (other) {
    // (once the bar is as it is going to be)
    requestAnimationFrame(() => $("pedals").querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest", inline: "nearest" }));
    renderSlots();
  }
}

function renderCover() {
  const p = state.pedals.find(p => p.id === front);
  $("cover").hidden = !p || p.state === "on" && (usable.has(p.id) || !coming.has(p.id));
  if (!p) return;
  $("cover").classList.toggle("failed", p.state === "failed");
  $("cover-title").textContent = p.state === "failed" ? "La pedalera no se ha encendido" : `Cargando «${p.bank}»`;
  $("cover-text").textContent = p.text;
  $("again").hidden = p.state !== "failed";
}
$("again").onclick = () => {
  const p = state.pedals.find(p => p.id === front);
  if (p) send("bank/open", { pedal: p.id, bank: p.bank });
};

function renderPedals() {
  const pedals = state.pedals, tabs = $("pedals");
  for (const [id, frame] of frames) if (!pedals.some(p => p.id === id)) {
    frame.remove();
    frames.delete(id);
    usable.delete(id);
  }
  for (const tab of [...tabs.children]) if (!pedals.some(p => p.id === +tab.dataset.id)) tab.remove();
  pedals.forEach((p, i) => {
    if (!frames.has(p.id)) {
      const frame = make("iframe", { src: p.url, title: `Editor de la pedalera ${i + 1}`, allow: "clipboard-write; fullscreen; screen-wake-lock" });
      frame.dataset.url = p.url;
      frame.onload = () => {
        frame.dataset.there = "yes";
        tell(p.id, p.id === front ? "show" : "hide");
      };
      frames.set(p.id, frame);
      $("stage").append(frame);
      const ring = svg("svg", { class: "ring", viewBox: "0 0 16 16" });
      ring.append(svg("path", { d: RING }));
      const more = svg("svg", { class: "more", viewBox: "0 0 9 9" });
      more.append(svg("path", { d: "M1 3 L4.5 6.5 L8 3" }));
      const tab = make("button", {}, ring, make("span"), more);
      tab.dataset.id = p.id;
      tab.onclick = () => { if (front === p.id) openMenu(p.id, tab); else { closeMenu(); show(p.id) } };
      tab.oncontextmenu = e => { e.preventDefault(); show(p.id); openMenu(p.id, tab) };
      tabs.append(tab);
    }
    // (another version of UltraRig: another page, with no way back to the one before it)
    const frame = frames.get(p.id);
    if (frame.dataset.url !== p.url) {
      delete frame.dataset.there;
      usable.delete(p.id);
      frame.contentWindow.location.replace(frame.dataset.url = p.url);
    }
    if (frame.dataset.state !== p.state) { frame.dataset.state = p.state; come(p.id) }
    const tab = [...tabs.children].find(t => +t.dataset.id === p.id);
    if (tabs.children[i] !== tab) tabs.insertBefore(tab, tabs.children[i]);
    tab.className = "tab " + p.state;
    // (where a chain goes on, what tells it apart is that: the bank is in its tip)
    write(tab.querySelector("span"), p.chain && i && state.mode === "series" ? "↳ " + (/\((sigue[^)]*)\)$/.exec(p.bank)?.[1] ?? "sigue") : p.bank);
    tab.title = p.text || `Pedalera ${i + 1}, banco «${p.bank}». Otro clic: sus bancos.`;
  });
  if (frames.has(wanted)) { show(wanted); wanted = 0 }
  else if (!frames.has(front) && pedals.length) show(pedals[0].id);
  renderCover();
  for (const tab of tabs.children) tab.setAttribute("aria-selected", +tab.dataset.id === front);
  frames.get(front)?.classList.add("front");
  $("route").hidden = pedals.length < 2;
  $("bar").classList.toggle("many", pedals.length > 1);
  for (const b of $("route").children) b.setAttribute("aria-checked", b.dataset.mode === state.mode);
  $("add").disabled = pedals.length >= state.most;
}
for (const b of $("route").children) b.onclick = () => send("mode", { mode: b.dataset.mode });
$("add").onclick = async () => {
  const answer = await send("pedal/add");
  if (answer.id) wanted = answer.id;
};

/* ---- a pedal's menu: its bank, and its place in the sum ---- */

let menuOf = 0;

/** The keyboard goes back to the editor: T for the tuner, space for the tempo. */
const toEditor = () => frames.get(front)?.focus();

function letGo(panel) {
  const held = [panel, $("bar")].some(el => el.contains(document.activeElement));
  panel.hidden = true;
  if (held) toEditor();
}

// (the same after a click in the bar that opens nothing: space would press it again. Whoever got
// there with Tab stays there)
$("bar").addEventListener("click", e => {
  if (e.detail && !menuOf && $("sheet").hidden && $("slots-panel").hidden && $("presets-panel").hidden && !$("ask").open) toEditor();
});

function closeMenu() { menuOf = 0; letGo($("menu")) }

function openMenu(id, tab) {
  if (menuOf === id) return closeMenu();
  menuOf = id;
  $("menu").style.left = Math.max(0, Math.min(tab.getBoundingClientRect().left, innerWidth - 310)) + "px";
  renderMenu();
  $("menu").hidden = false;
  focusMenu();
}
const focusMenu = () => ($("menu").querySelector("[aria-checked=true]:enabled") || $("menu").querySelector("button:enabled"))?.focus();

function renderMenu() {
  const pedal = state.pedals.find(p => p.id === menuOf);
  if (!pedal) return closeMenu();
  refill($("menu"), [pedal, state.banks, state.mode, state.pedals.map(p => [p.id, p.bank])], () => menuItems(pedal));
}

function menuItems(pedal) {
  const item = (text, run, off = false) => make("button", {
    textContent: text, disabled: off, data: { role: "menuitem" }, onclick: () => { closeMenu(); run() },
  });
  const banks = state.banks.map(b => {
    const other = state.pedals.findIndex(p => p.bank === b && p.id !== pedal.id);
    const button = make("button", { disabled: other >= 0, data: { role: "menuitemradio", "aria-checked": b === pedal.bank } },
      make("i", { className: "mark" }), make("span", { className: "name", textContent: b }));
    if (other >= 0) button.append(make("span", { className: "small", textContent: `en la pedalera ${other + 1}` }));
    button.onclick = () => {
      closeMenu();
      if (b !== pedal.bank || pedal.state === "failed") change([pedal.id], "bank/open", { pedal: pedal.id, bank: b });
    };
    return button;
  });
  const named = async (title, text, yes, value, what) => {
    const name = await ask(title, text, yes, { value });
    if (!name) return;
    if (what === "bank/rename") send(what, { pedal: pedal.id, name });
    else change([pedal.id], what, { pedal: pedal.id, name });
  };
  const inside = [
    ...banks, make("hr"),
    item("Banco nuevo", () => newBank(pedal.id)),
    item("Duplicar este banco", () => named("Duplicar el banco", "", "Duplicar", freeName(pedal.bank), "bank/copy")),
    item("Cambiarle el nombre", () => named("Cambiar el nombre", "", "Cambiar", pedal.bank, "bank/rename")),
    item("Importar un banco", () => pick(".flash,.banco", false, async files => {
      if (files.length && await leave(pedal.id) && !await upload(files, "bank/import?pedal=" + pedal.id)) tell(pedal.id, "resume");
    })),
    item("Mover a la papelera", async () => {
      const sure = await ask(`¿Quitar el banco «${pedal.bank}»?`, state.daw ? "Sus presets dejan de estar en este proyecto. Los de la app siguen como estaban, y si tiene un banco con ese nombre, vuelve al abrir el proyecto."
        : "Sus presets dejan de estar en la app. El archivo queda en la carpeta «papelera» de los datos, y «Importar un banco» lo recupera.", "Mover a la papelera");
      if (sure) change([pedal.id], "bank/trash", { pedal: pedal.id });
    }, state.banks.length < 2),
  ];
  if (!state.daw) inside.push(item("Abrir la carpeta de bancos", () => send("folder")));
  else inside.push(make("hr"), item("Traer un banco de la app", () => bring(pedal.id)),
    item("Guardar este banco en la app", () => give(pedal.id)));
  if (state.pedals.length > 1 || pedal.level) {
    const slider = (name, field, low, high, say, step = 1) => {
      const out = make("output", { textContent: say(pedal[field]) });
      const range = make("input", { type: "range", min: low, max: high, step, value: pedal[field] });
      range.oninput = () => { out.textContent = say(+range.value); send("pedal/set", { id: pedal.id, [field]: +range.value }) };
      return make("label", {}, name, range, out);
    };
    inside.push(make("hr"), slider("Nivel", "level", -40, 12, v => v <= -40 ? "Silencio" : decibels(v)));
    if (state.mode === "parallel" && state.pedals.length > 1) inside.push(
      slider("Posición", "pan", -100, 100, v => v ? `${Math.abs(v)} ${v < 0 ? "izq." : "der."}` : "Centro"),
      slider("Retraso", "late", 0, 1440, v => `${(v / 48).toFixed(1).replace(".", ",")} ms`, 16));
    if (state.pedals.length > 1) inside.push(
      item("Quitar esta pedalera", () => change([pedal.id], "pedal/remove", { id: pedal.id })));
  }
  return inside;
}

/** (In a DAW) One of the app's banks comes into the project, with its captures, to this pedal. */
async function bring(id) {
  const { banks, error } = await send("bank/app");
  if (error) return;
  const bank = await ask("Traer un banco de la app", "Llega con sus capturas NAM, como un banco más: los del proyecto no se tocan.", "Traer", { among: banks });
  if (!bank) return;
  const answer = await change([id], "bank/bring", { pedal: id, bank });
  if (answer?.name) note("info", `Traído de la app como «${answer.name}».`);
}

/** And the other way round. (What isn't saved in the editor doesn't go: it is asked first.) */
async function give(id) {
  if (!await saved(id)) return;
  const answer = await send("bank/give", { pedal: id });
  if (answer.name) note("info", `Guardado en la app, con sus capturas, como «${answer.name}».`);
}

async function newBank(id) {
  const name = await ask("Banco nuevo", "Un banco son 32 presets más, con sus propias capturas y cajas.", "Crear", { value: freeName("Banco") });
  if (name) change([id], "bank/new", { pedal: id, name });
}

function freeName(base) {
  const root = base.replace(/ \d+$/, "");
  for (let n = 2; ; n++) if (!state.banks.includes(`${root} ${n}`)) return `${root} ${n}`;
}

/* ---- the settings ---- */

// (`swap`: the other panel is taking its place, and the focus stays where it is)
function openSheet(open, swap = false) {
  if (open) { openSlots(false, true); openPresets(false, true); $("sheet").hidden = false }
  else if (swap) $("sheet").hidden = true;
  else letGo($("sheet"));
  $("settings").setAttribute("aria-expanded", open);
  if (!open && state?.first) send("sound", { first: false });
}
$("settings").onclick = $("health").onclick = () => openSheet($("sheet").hidden);
$("sheet-close").onclick = () => openSheet(false);

/* ---- the presets of all the banks ---- */

let banksListed = [], reading = false, listedAs = "", next = 0;

const plain = text => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const presetName = n => `${Math.floor(n / 4) + 1}${"ABCD"[n % 4]}`;

/** They are asked for while the panel is in sight: what is saved in the editor shows up by itself. */
async function readPresets() {
  clearTimeout(next);
  const answer = await send("presets");
  if ($("presets-panel").hidden) return;
  if (!answer.error) [banksListed, reading] = [answer.banks, answer.reading];
  renderPresets();
  next = setTimeout(readPresets, reading ? 500 : 2000);
}

function renderPresets() {
  const find = plain($("presets-find").value.trim()), pedal = state.pedals.find(p => p.id === front);
  // (only when something is different: it isn't taken from under the one who is on it)
  const as = JSON.stringify([banksListed, reading, find, pedal?.bank, pedal?.at[0]]);
  if (as === listedAs) return;
  listedAs = as;
  const had = document.activeElement?.dataset.key;
  $("presets").replaceChildren(...banksListed.flatMap(({ bank, presets }) => {
    const all = plain(bank).includes(find);
    const found = (presets || []).filter(([n, name]) => all || plain(`${presetName(n)} ${name}`).includes(find));
    if (find && !all && !found.length) return [];
    const rows = found.map(([n, name]) => {
      const here = bank === pedal?.bank && n === pedal?.at[0];
      const row = make("button", { onclick: () => goPreset(bank, n) },
        make("span", { className: "small", textContent: presetName(n) }), make("span", { className: "name", textContent: name }));
      row.dataset.key = `${bank}/${n}`;
      if (here) row.setAttribute("aria-current", "true");
      return row;
    });
    const none = presets === false ? "No se pudo leer." : presets === null ? "Leyendo…" : presets.length ? "" : "Sin presets guardados.";
    return [make("h3", { textContent: bank }), ...rows, ...none ? [make("p", { className: "small", textContent: none })] : []];
  }));
  $("presets-state").textContent = !find || $("presets").childElementCount ? "" : reading ? "Leyendo los bancos…" : "Ningún preset se llama así.";
  if (had) $("presets").querySelector(`[data-key="${CSS.escape(had)}"]`)?.focus();
}

/** To a preset of any bank, on the pedal in sight. */
async function goPreset(bank, preset) {
  // (a bank that another pedal has is played there)
  const has = state.pedals.find(p => p.bank === bank);
  if (has && has.id !== front) show(has.id);
  const id = has?.id ?? front, pedal = state.pedals.find(p => p.id === id);
  // (the one that is playing: nothing to load, nor to ask)
  if (!pedal || pedal.state === "on" && pedal.bank === bank && pedal.at[0] === preset) return;
  const body = { pedal: id, bank, preset };
  if (pedal.bank !== bank || pedal.state === "failed") return change([id], "preset/open", body);
  // (of the bank it has: its editor goes on, and only what hasn't been saved is asked about)
  if (await saved(id)) send("preset/open", body);
}

function openPresets(open, swap = false) {
  if (open) {
    if (!$("sheet").hidden) openSheet(false, true);
    openSlots(false, true);
    if (menuOf) closeMenu();
    $("presets-panel").hidden = false;
    listedAs = "";
    renderPresets();
    readPresets();
  }
  else {
    clearTimeout(next);
    if (swap) $("presets-panel").hidden = true;
    else if (!$("presets-panel").hidden) letGo($("presets-panel"));
  }
  $("presets-open").setAttribute("aria-expanded", open);
}
$("presets-open").onclick = () => {
  openPresets($("presets-panel").hidden);
  if (!$("presets-panel").hidden) $("presets-find").focus();
};
$("presets-close").onclick = () => openPresets(false);
$("presets-find").oninput = renderPresets;
$("presets-more").onclick = () => newBank(front);

/* ---- the NAM captures at a pedal's input ---- */

function openSlots(open, swap = false) {
  if (open) {
    if (!$("sheet").hidden) openSheet(false, true);
    openPresets(false, true);
    if (menuOf) closeMenu();
    $("slots-panel").hidden = false;
    renderSlots();
  }
  else if (swap) $("slots-panel").hidden = true;
  else if (!$("slots-panel").hidden) letGo($("slots-panel"));
  $("nam").setAttribute("aria-expanded", open);
}
$("nam").onclick = e => {
  openSlots($("slots-panel").hidden);
  if (!e.detail && !$("slots-panel").hidden) $("slots-close").focus(); // (by its key: into it)
};
$("slots-close").onclick = () => openSlots(false);
// (the pedals that don't fit in the bar: a mouse's wheel moves along them)
$("pedals").addEventListener("wheel", e => { if (!e.deltaX) $("pedals").scrollLeft += e.deltaY }, { passive: true });
/** Captures for the pedal in sight. One: one more slot, or it takes the place of `into`'s. Several at once
    aren't a chain: the first gets a slot if there is none, and the others go to the list, to be chosen from. */
async function addSlots(files, into = 0) {
  const to = "nam/load?pedal=" + front + (into ? "&slot=" + into : "");
  let empty = !state.pedals.find(p => p.id === front)?.nam.length, listed = 0;
  // (one that isn't a capture doesn't take the others with it)
  for (const f of files) {
    const list = files.length > 1 && !empty;
    if (f.size > 16 << 20) note("error", `${f.name} es demasiado grande para ser una captura.`);
    else if (await upload([f], to + (list ? "&list=1" : ""))) [empty, listed] = [false, listed + list];
  }
  if (listed) note("info", listed === 1 ? "1 captura quedó en la lista, sin ranura: elígela en la que quieras."
    : `${listed} capturas quedaron en la lista, sin ranura: elígelas en la que quieras.`);
}
$("slot-add").onclick = () => pick(".nam", true, addSlots);

function slot(pedal, s, first, k) {
  const its = (what, more = {}) => send("nam/" + what, { pedal: pedal.id, slot: s.id, ...more });
  // (the captures there are, and its own even if it has gone)
  const all = state.captures.includes(s.file) ? state.captures : [s.file, ...state.captures];
  const named = f => f.replace(/\.nam$/, "") + (state.captures.includes(f) ? "" : " (no está)");
  const choice = make("select", { data: { "aria-label": `Captura de la ranura ${k + 1}`, "data-what": "file" } },
    ...all.map(f => make("option", { value: f, textContent: named(f) })));
  choice.value = s.file;
  const use = async file => { if ((await its("file", { file })).error) choice.value = s.file };
  choice.onchange = () => use(choice.value);
  // (one after another, to hear them)
  const step = (text, by, what, label) => {
    const button = make("button", { textContent: text, title: label, disabled: all.length < 2, data: { "data-what": what, "aria-label": `${label}: ${s.name}` } });
    button.onclick = () => {
      const at = all.indexOf(s.file);
      use(all.at((at + by) % all.length));
    };
    return button;
  };
  const other = make("button", { className: "quiet", textContent: "Otro archivo…", onclick: () => pick(".nam", false, files => addSlots(files, s.id)), data: { "data-what": "other", "aria-label": `Otro archivo en lugar de ${s.name}` } });
  const fader = (name, field) => {
    const out = make("output");
    const range = make("input", { type: "range", name: field, min: -20, max: 20, step: 1, data: { "aria-label": `${name} de ${s.name}`, "data-what": field } });
    range.oninput = () => {
      out.textContent = decibels(+range.value);
      range.setAttribute("aria-valuetext", out.textContent);
      its("set", { [field]: +range.value });
    };
    return make("label", {}, name, range, out);
  };
  const on = make("button", { onclick: () => its("set", { on: on.getAttribute("aria-checked") !== "true" }), data: { role: "switch", "data-what": "on", "aria-label": `Usar ${s.name}` } });
  const up = make("button", { className: "quiet", textContent: "Antes", disabled: first, onclick: () => its("up"), data: { "data-what": "up", "aria-label": `Antes: ${s.name}` } });
  up.title = "Que la guitarra pase antes por esta";
  const quit = make("button", { className: "quiet", textContent: "Quitar", data: { "data-what": "remove", "aria-label": `Quitar ${s.name}` } });
  quit.onclick = async () => {
    // (the slot goes from every preset, with whatever each had in it: it is asked if there is something to lose)
    if (!(state.pedals.find(p => p.id === pedal.id)?.follow || s.varies) || await ask(`¿Quitar la ranura de «${s.name}»?`, "Sale de todos los presets, con la captura y los niveles que tuviera en cada uno. Los archivos .nam se quedan.", "Quitar")) its("remove");
  };
  return make("li", { data: { "data-id": s.id } }, make("div", { className: "head" }, choice, on),
    make("div", { className: "row try" }, step("‹", -1, "prev", "Captura anterior"), step("›", 1, "next", "Captura siguiente"), other),
    fader("Entrada", "in"), fader("Salida", "out"),
    ...s.error ? [make("p", { className: "small wrong", textContent: s.error })] : [],
    make("div", { className: "row" }, up, quit));
}

function renderSlots() {
  const pedal = state.pedals.find(p => p.id === front), slots = pedal?.nam || [];
  write($("nam"), slots.length ? `NAM ${slots.length}` : "NAM");
  // (the list is made anew when it changes: the focus goes back to where it was)
  const held = document.activeElement?.closest("#slots li"), what = document.activeElement?.dataset.what;
  refill($("slots"), [front, slots.map(s => [s.id, s.file, s.error]), state.captures], () => slots.map((s, i) => slot(pedal, s, !i, i)));
  // (what changes under a hand is set, without making it again. When the pedal has moved, what a hand is on too)
  const where = JSON.stringify([front, pedal?.bank, pedal?.at, pedal?.follow]);
  const moved = $("slots").dataset.where !== where;
  $("slots").dataset.where = where;
  const sets = (range, v, say) => {
    if (document.activeElement === range && !moved) return;
    range.value = v;
    range.nextElementSibling.textContent = say(v);
    range.setAttribute("aria-valuetext", say(v));
  };
  for (const li of $("slots").children) {
    const s = slots.find(s => s.id === +li.dataset.id);
    const on = li.querySelector(".head [role=switch]");
    on.setAttribute("aria-checked", s.on);
    write(on, s.on ? "Activa" : "Apagada");
    for (const range of li.querySelectorAll("input")) sets(range, s[range.name], decibels);
  }
  $("follow-block").hidden = $("gate").hidden = !slots.length;
  if (slots.length) {
    $("follow").checked = pedal.follow;
    $("follow-note").hidden = !pedal.follow;
    write($("follow-text"), followed(pedal));
    $("gate-on").setAttribute("aria-checked", pedal.gate.on);
    write($("gate-on"), pedal.gate.on ? "Activa" : "Apagada");
    sets($("gate-db"), pedal.gate.db, threshold);
  }
  if (held && !held.isConnected) {
    const again = $("slots").querySelector(`[data-id="${held.dataset.id}"]`);
    (again?.querySelector(`[data-what="${what}"]:not(:disabled)`) || again?.querySelector("button") || $("slot-add")).focus();
  }
  $("slots-load").textContent = state.sound.state === "on" ? `Procesador: ${number(100 * state.sound.load)} %. Cuántas caben lo pone él.` : "";
}

/** Where what is changed in the captures goes. */
function followed({ follow, at: [preset, scene] }) {
  if (!follow) return "Ahora son iguales en todos los presets.";
  if (preset < 0) return "Sin preset: lo que cambies no toca los presets que ya tienen lo suyo.";
  const name = `Preset ${presetName(preset)}`;
  if (scene < 0) return `${name}: lo que cambies es de este preset.`;
  return `${name}, escena ${scene + 1}: ` + (scene ? "lo que cambies es sólo de esta escena."
    : "lo que cambies vale para todo el preset, menos las escenas que hayas cambiado.");
}
// (not `decibels`: this low it is a level, not silence)
const threshold = v => `−${number(-v)} dB`;
$("follow").onchange = e => send("nam/follow", { pedal: front, on: e.target.checked });
$("gate-on").onclick = e => send("nam/gate", { pedal: front, on: e.target.getAttribute("aria-checked") !== "true" });
$("gate-db").oninput = e => {
  e.target.nextElementSibling.textContent = threshold(+e.target.value);
  e.target.setAttribute("aria-valuetext", threshold(+e.target.value));
  send("nam/gate", { pedal: front, db: +e.target.value });
};

/** A list's options (it may be open), and which one it is. */
function fill(select, options, value) {
  refill(select, options, () => options.map(([v, text]) => make("option", { value: v, textContent: text })));
  if (document.activeElement !== select || select.dataset.value !== String(value)) select.value = value;
  select.dataset.value = value;
}

/** A list of MIDI ports, with the one that was chosen although it isn't there now. */
const ports = (select, there, chosen) => fill(select,
  [["", "Ninguno"], ...[...new Set([...there, ...(chosen ? [chosen] : [])])].map(m => [m, there.includes(m) ? m : `${m} (desconectado)`])], chosen);

/** The card as a multi-effects of one's own (`unit`: null where it can't be one). */
function renderUnit(unit, outs) {
  $("multi-is").hidden = !unit;
  $("multi-midi").hidden = !unit?.on;
  if (!unit) return;
  $("multi-on").checked = unit.on;
  const [port, channel] = $("multi-midi").querySelectorAll("select");
  ports(port, outs, unit.midi);
  fill(channel, Array.from({ length: 16 }, (_, i) => [i + 1, i + 1]), unit.channel);
  for (const box of $("multi-midi").querySelectorAll("input")) if (document.activeElement !== box) box.value = unit[box.name] ?? "";
}

function renderSheet() {
  const s = state.sound, u = state.ultrarig;
  fill($("card"), [...s.cards.map(c => [c, c === s.pedal ? `${c} (tu pedalera)` : c]), ["", "Ninguna (sólo para editar)"]], s.card);
  fill($("input"), s.inputs.map((name, i) => [i, name]), s.input);
  fill($("output"), s.outputs.map((name, i) => [2 * i, name]), s.output);
  fill($("buffer"), [[0, "El que diga la tarjeta"], ...[32, 64, 128, 256, 512, 1024].map(n => [n, `${n} muestras (${number(n / 48, 1)} ms)`])], s.buffer);
  ports($("midi"), s.midis, s.midi);
  renderUnit(s.unit, s.outs);
  for (const id of ["input", "output", "buffer"]) $(id).disabled = !s.card || id === "input" && s.card === s.pedal;
  $("sound-error").textContent = s.text;
  $("sound-error").hidden = !s.text;
  if (state.daw) $("in-daw").before($("of-pedal"), $("twice"));
  $("of-pedal").textContent = s.of_pedal;
  $("of-pedal").hidden = !s.of_pedal;
  $("twice").textContent = s.twice;
  $("twice").hidden = !s.twice;
  $("retry").hidden = s.state !== "error" && s.cards.length > 0;
  write($("retry"), s.cards.length ? "Volver a intentar" : "Volver a buscar tarjetas");
  $("card-panel").hidden = s.state !== "on";
  $("first-words").hidden = !state.first;

  const rows = s.state === "on" ? [
    ["Retardo total", `${number(s.delay.total, 1)} ms`],
    [state.pedals.length > 1 ? "De las pedaleras" : "De la pedalera", `${number(s.delay.pedal, 1)} ms`, "El propio de UltraRig. Una captura en el preset añade entre 1 y 3 ms."],
    // (a DAW waits for each block while it is computed: the plugin adds nothing of its own)
    ...state.daw ? [] : [["De la tarjeta y el búfer", `${number(s.delay.card, 1)} ms`]],
    ["Uso del procesador", `${number(100 * s.load)} %`],
    ["Cortes de sonido", number(s.gaps)],
  ] : [];
  $("figures").replaceChildren(...rows.flatMap(([a, b, title = ""]) => [make("dt", { textContent: a, title }), make("dd", { textContent: b, title })]));
  $("figures").hidden = !rows.length;

  refill($("versions"), [u.installed, !!u.job], () => u.installed.map(v => {
    const row = make("div", {}, make("span", { textContent: `UltraRig ${v.label}` }));
    if (v.current) row.append(make("span", { className: "small", textContent: "En uso" }));
    else row.append(make("button", { textContent: "Volver a esta", disabled: !!u.job, onclick: async () => {
      const sure = await ask(`¿Volver a UltraRig ${v.label}?`, "Vuelven los bancos como los dejaste en esa versión. Los de ahora quedan guardados con la suya.", "Volver");
      if (sure) change(all(), "version", { name: v.name });
    } }));
    return row;
  }));
  const [words, button] = {
    none: ["UltraRig dentro de tu DAW, como un efecto más.", "Instalar el plugin"],
    old: ["El de tu DAW es de otra versión de la app.", "Actualizar el plugin"],
    same: ["Instalado. En tu DAW está entre los efectos, como «JS UltraRig». Si no sale, haz que vuelva a buscar los plugins.", ""],
  }[state.plugin] || ["", ""];
  for (const el of document.querySelectorAll(".of-plugin")) el.hidden = !words;
  $("plugin-text").textContent = words;
  write($("plugin"), button);
  $("plugin").hidden = !button;
  $("check-news").checked = u.check;
  $("look-news").disabled = $("update-file").disabled = !!u.job;
  $("about").textContent = `JS UltraRig ${state.app}.`;
}
$("plugin").onclick = async e => {
  e.target.disabled = true;            // (Windows asks for permission, and it may take a while)
  await send("plugin");
  e.target.disabled = false;
};
$("card").onchange = e => send("sound", { card: e.target.value });
$("input").onchange = e => send("sound", { input: +e.target.value });
$("output").onchange = e => send("sound", { output: +e.target.value });
$("buffer").onchange = e => send("sound", { buffer: +e.target.value });
$("midi").onchange = e => send("sound", { midi: e.target.value });
$("multi-on").onchange = e => send("sound", { unit: { on: e.target.checked } });
$("multi-midi").onchange = async e => {
  const { name, value, validity } = e.target;
  // (an empty box is nothing to send; what isn't a number is refused, and doesn't empty it)
  const said = name === "midi" ? value : validity.badInput ? -1 : value === "" ? null : +value;
  if ((await send("sound", { unit: { [name]: said } })).error) e.target.value = state.sound.unit?.[name] ?? "";
};
$("retry").onclick = () => send("retry");
$("card-panel").onclick = () => send("panel");
$("check-news").onchange = e => send("check", { on: e.target.checked });
$("look-news").onclick = async () => {
  const answer = await send("check", {});
  if (answer.ok && !answer.news) note("info", "Ya tienes la última versión de UltraRig.");
};

/* ---- installing and updating UltraRig ---- */

const PACKAGES = ".zip,.gz,.tgz,.apk,.bin,.json";

function pick(accept, multiple, then) {
  const file = $("file");
  file.accept = accept;
  file.multiple = multiple;
  file.value = "";
  file.onchange = () => then([...file.files]);
  file.click();
}

/** Hands files of this computer to the program: a bank for a pedal, or UltraRig's packages. True: it
    took them. */
async function upload(files, bank = null) {
  for (const [n, f] of files.entries()) {
    let answer;
    try {
      const to = bank ? bank + "&" : `upload?n=${n}&`;
      const reply = await fetch(to + "name=" + encodeURIComponent(f.name), { method: "POST", body: f });
      answer = await reply.json();
    } catch (e) {
      answer = { error: `No se pudo leer ${f.name}.` };
    }
    if (answer.error) { note("error", answer.error); return false }
  }
  if (!bank && files.length) send("install", { from: "files" });
  return true;
}

const install = files => files ? upload(files) : send("install", { from: "web" });

/** A new version is ready, and it takes the pedals as soon as nothing is left unsaved in them. Until
    then everything goes on as it was. */
async function handOver(again) {
  if (!state.ultrarig.job?.asks) { asked = false; return }
  if (asked && !again) return;
  asked = true;
  if (await leave(...all()) && (await send("install/go")).error) for (const id of all()) tell(id, "resume");
}
let asked = false;

const fromFile = () => pick(PACKAGES, true, files => files.length && install(files));
$("from-web").onclick = () => install();
$("from-file").onclick = $("update-file").onclick = fromFile;
$("install-stop").onclick = () => send("install/stop");
$("news").onclick = async () => {
  const { news, job } = state.ultrarig;
  if (job?.asks) return handOver(true);
  if (job || !news) return openSheet(true);
  const sure = await ask(`UltraRig ${news.label}`, news.again
    ? "Su autor ha cambiado los archivos de esta versión después de publicarla. Se instala otra vez, con tus bancos como están."
    : "Se instala y se prueba antes de usarla. Tus bancos pasan a la versión nueva, y puedes volver a la de ahora cuando quieras.", "Actualizar", { no: "Ahora no" });
  toEditor();
  if (sure) install();
};

// The pedal of the install screen.
const LIGHTS = [], SEGMENTS = [[], []];
{
  const at = (cx, cy, r, degrees) => [cx + r * Math.sin(degrees * Math.PI / 180), cy - r * Math.cos(degrees * Math.PI / 180)].map(v => v.toFixed(2)).join(" ");
  [64, 128, 192, 256, 320, 384].forEach((x, i) => {
    const turn = [-120, -40, 30, 75, -80, 10][i];
    $("unit-knobs").append(svg("circle", { class: "knob", cx: x, cy: 82, r: 21 }), svg("path", { class: "pointer", d: `M${at(x, 82, 9, turn)} L${at(x, 82, 16, turn)}` }));
  });
  [102, 254, 406, 558].forEach(x => {
    for (let k = 0; k < 3; k++) {
      const from = 120 * k + 9, to = 120 * k + 111;
      const light = svg("path", { class: "light", d: `M${at(x, 244, 50, from)} A50 50 0 0 1 ${at(x, 244, 50, to)}` });
      LIGHTS.push(light);
      $("unit-feet").append(light);
    }
    $("unit-feet").append(svg("circle", { class: "foot", cx: x, cy: 244, r: 35 }), svg("circle", { class: "cap", cx: x, cy: 244, r: 22 }));
  });
  const bar = (x, y, x2, y2) => {      // a segment, pointed at both ends
    const h = 4.6, flat = y === y2, [a, b] = flat ? [x + 2, x2 - 2] : [y + 2, y2 - 2];
    const points = [[a, 0], [a + h, -h], [b - h, -h], [b, 0], [b - h, h], [a + h, h]];
    return "M" + points.map(([p, q]) => flat ? `${p} ${y + q}` : `${x + q} ${p}`).join(" L") + " Z";
  };
  [482, 535].forEach((x, i) => {
    const [l, r, t, m, b] = [x, x + 33, 52, 82, 112];
    for (const [name, ...p] of [["a", l, t, r, t], ["b", r, t, r, m], ["c", r, m, r, b], ["d", l, b, r, b], ["e", l, m, l, b], ["f", l, t, l, m], ["g", l, m, r, m]]) {
      const seg = svg("path", { class: "seg", d: bar(...p) });
      seg.dataset.name = name;
      SEGMENTS[i].push(seg);
      $("unit-digits").append(seg);
    }
  });
}
const GLYPHS = { 0: "abcdef", 1: "bc", 2: "abdeg", 3: "abcdg", 4: "bcfg", 5: "acdfg", 6: "acdefg", 7: "abc", 8: "abcdefg", 9: "abcdfg", "-": "g" };
const display = text => SEGMENTS.forEach((digit, i) => digit.forEach(s => s.classList.toggle("lit", (GLYPHS[text[i]] || "").includes(s.dataset.name))));
const lights = (n, next) => LIGHTS.forEach((l, i) => { l.classList.toggle("lit", i < n); l.classList.toggle("next", next && i === n) });

let finishing = false;

/** All of its lights go round once, it shows its version, and the editor takes its place. */
async function finish() {
  finishing = true;
  $("install-ways").hidden = $("install-stop").hidden = true;
  $("install-title").textContent = "Lista para tocar";
  $("install-text").textContent = "";
  display((state.ultrarig.installed.find(v => v.current)?.label.match(/\d+/)?.[0] || "").padStart(2, " "));
  if (!matchMedia("(prefers-reduced-motion: reduce)").matches)
    for (let i = 0; i <= 24; i++) {
      LIGHTS.forEach((l, k) => { l.classList.remove("next"); l.classList.toggle("lit", (i - k + 24) % 12 < 4) });
      await sleep(45);
    }
  lights(12, false);
  await sleep(700);
  $("install").classList.add("over");
  await sleep(600);
  $("install").hidden = true;
  $("install").classList.remove("over");
  finishing = false;
  if (state.first) openSheet(true);
  $("coffee").showModal();             // once, to who has just installed it
}
$("coffee").querySelector("a").onclick = () => $("coffee").close();

function renderInstall() {
  const u = state.ultrarig, job = u.job, empty = state.phase === "install";
  if (!empty) {
    if (!$("install").hidden && !finishing) finish();
    return;
  }
  $("install").hidden = false;
  $("install-ways").hidden = !!job;
  $("install-stop").hidden = !job;
  $("install-error").hidden = !u.error || !!job;
  $("install-error").textContent = u.error;
  $("install-title").textContent = job ? "Instalando UltraRig" : "Esta pedalera está vacía";
  $("install-text").textContent = job ? job.text
    : "Instálale UltraRig, una sola vez. Desde entonces la app se abre directamente en su editor, lista para tocar.";
  write($("from-web"), u.news ? `Descargar e instalar UltraRig ${u.news.label}` : "Descargar e instalar UltraRig");
  const part = job ? job.part : 0;
  display(job ? String(Math.min(99, Math.floor(100 * part))).padStart(2, " ") : "--");
  lights(Math.floor(12 * part), !!job);
}

function renderNews() {
  const { job, news } = state.ultrarig;
  $("news").hidden = state.phase === "install" || !(job || news);
  write($("news"), job?.asks ? "Terminar la actualización" : job ? `Instalando… ${number(100 * job.part)} %` : `${news?.label[0].toUpperCase()}${news?.label.slice(1)} ${news?.again ? "corregida" : "disponible"}`);
}

/* ---- what there is, whenever it changes ---- */

function renderHealth() {
  const s = state.sound, h = $("health");
  const [text, look] = s.state === "on" ? (s.load > 0.85 ? ["Al límite", "bad"] : [`${number(s.delay.total, 1)} ms`, ""])
    : s.state === "starting" ? ["Abriendo…", "busy"] : s.state === "error" ? ["Sin sonido", "bad"]
    : [state.daw ? "Parado" : "Sin tarjeta", "busy"];
  write(h, text);
  h.title = state.daw && s.text || "Retardo de la guitarra a los altavoces";
  h.className = look;
}

let deaf = false, twice = "";

function render() {
  // (both may be heard: it stays until it is closed, or until it is no longer so)
  if (twice !== state.sound.twice) {
    twice = state.sound.twice;
    for (const old of [...$("notes").children]) if (old.dataset.what === "twice") old.remove();
    if (twice) note("warn", twice, "twice");
  }
  if (deaf !== !!state.sound.deaf) { // (it stays until it is closed, with the way to where it is allowed)
    deaf = !deaf;
    for (const old of [...$("notes").children]) if (old.dataset.what === "privacy") old.remove();
    if (deaf) note("error", state.sound.text, "privacy", ["Abrir Ajustes", () => send("privacy")]);
  }
  document.documentElement.classList.toggle("daw", state.daw);
  $("bar").hidden = state.phase === "install";
  renderInstall();
  if (state.phase !== "install") {
    renderPedals();
    renderNews();
    renderHealth();
    renderSheet();
    renderSlots();
    if (!$("presets-panel").hidden) renderPresets();
    gain.follow(state.sound.gain);
    volume.follow(state.sound.volume);
    if (menuOf && !$("menu").contains(document.activeElement)) renderMenu();
    handOver(false);
  }
}

/* ---- closing: an editor may have something unsaved ---- */

async function close() {
  send("close", { wait: true });       // (or it would close by itself in a moment)
  if (closing) return;
  closing = true;
  if ($("ask").open) $("ask").close("");
  for (const id of all()) if (!await saved(id)) {
    closing = false;
    return send("close", { sure: false });
  }
  leaving = true;
  send("close", { sure: true });
}
let closing = false;

/* ---- the program's end of the line ---- */

function heard(what) {
  if (what.state) { state = what.state; render() }
  if (what.now && state) {
    const now = performance.now(), seconds = Math.min(0.2, (now - (heard.last || now)) / 1000);
    heard.last = now;
    gain.level(what.now[0], seconds);
    volume.level(what.now[1], seconds);
  }
  if (what.note) {
    // (it is written in the end: what said that it couldn't be is over. Another one that can't says so again)
    if (what.note.text.startsWith("Ya está guardado")) {
      for (const old of [...$("notes").children]) if (old.dataset.text.startsWith("No se pudo guardar")) old.remove();
    }
    note(what.note.kind, what.note.text);
  }
  if (what.ask === "close") close();
}

(async () => {
  for (let failed = 0; ; ) {
    try {
      const reply = await fetch("live", { cache: "no-store" });
      if (!reply.ok) throw 0;
      failed = 0;
      $("notes").querySelector("[data-lost]")?.remove();
      let rest = "";
      const reader = reply.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        const lines = (rest + value).split("\n");
        rest = lines.pop();
        for (const line of lines) if (line) heard(JSON.parse(line));
      }
    } catch (e) { /* it was closed, or it is not there: below */ }
    if (leaving) return;
    if (++failed === 6) {
      note("error", "JS UltraRig se ha cerrado. Ábrelo otra vez.");
      $("notes").lastChild.dataset.lost = "";
    }
    await sleep(failed < 6 ? 400 : 2000);
  }
})();

/* ---- the window ---- */

addEventListener("pointerdown", e => {
  if (menuOf && !e.target.closest("#menu, .tab")) closeMenu();
});
// (An editor's page takes the keyboard as it comes back, with nobody there. If it was a click, it
// says so.)
const taken = () => menuOf && document.activeElement?.tagName === "IFRAME";
addEventListener("blur", () => { if (taken()) setTimeout(() => { if (taken()) focusMenu() }, 150) });
addEventListener("keydown", e => {
  // (with a dialog open, Escape is for it alone: what is behind it stays)
  if (e.key === "Escape") { if (menuOf) closeMenu(); else if (!document.querySelector("dialog[open]")) { openSheet(false); openSlots(false); openPresets(false) } }
});
let over = 0;
addEventListener("dragover", e => {
  if (![...e.dataTransfer.types].includes("Files")) return;
  e.preventDefault();
  $("drop").hidden = false;
  clearTimeout(over);
  over = setTimeout(() => { $("drop").hidden = true }, 250);
});
addEventListener("drop", e => {
  e.preventDefault();
  $("drop").hidden = true;
  const files = [...e.dataTransfer.files], captures = files.filter(f => /\.nam$/i.test(f.name));
  if (captures.length && !front) note("error", "Instala primero UltraRig.");
  else if (captures.length) { openSlots(true); addSlots(captures) }
  else if (files.length) install(files);
});
