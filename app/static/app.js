const $ = s => document.querySelector(s);
// Every value that comes from a chart, a file or the server goes through esc()
// before it lands in innerHTML, so an imported title can't carry markup.
const esc = v => String(v).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
let current = null, playing = false;
// Which collection, and which key. Both change what is fetched and what is loaded,
// so every request carries them.
const state = { collection: "starter", key: "", style: "", seed: 1, harmony: "", subs: "", tuning: "6-string", drill: "",
                instrument: "guitar" };
try { if (localStorage.getItem("jl-instrument") === "keyboard") state.instrument = "keyboard"; } catch {}
const qs = () => `collection=${state.collection}&key=${encodeURIComponent(state.key)}` +
  (state.style ? `&style=${encodeURIComponent(state.style)}&seed=${state.seed}` : "") +
  (state.subs ? `&subs=${encodeURIComponent(state.subs)}`
   : state.harmony && state.harmony !== "custom" ? `&harmony=${state.harmony}&hseed=${state.seed}` : "");

async function api(path, opts) {
  const r = await fetch(path, opts);
  if (!r.ok) { const e = await r.json().catch(() => ({})); throw new Error(e.detail || r.statusText); }
  return r.json();
}

// The server and player outlive this tab, so closing it has to say "stop" or the band plays on.
addEventListener("pagehide", () => navigator.sendBeacon("/api/transport/stop"));

async function listTunes(q = "") {
  // Ask for everything: the list is a few thousand short rows, and capping it hid most of the Library.
  const { tunes, keys, total } = await api(
    "/api/tunes?collection=" + state.collection + "&limit=5000&q=" + encodeURIComponent(q));
  if (!q) $("#search").placeholder = `Search ${total.toLocaleString()} tunes…`;
  if (keys && $("#key").options.length === 1)
    for (const k of keys) $("#key").add(new Option(k, k));
  $("#tunes").innerHTML = tunes.map(t => `
    <div class="tune${t.title === current ? " on" : ""}" data-t="${esc(t.title)}">
      <b>${esc(t.title)}</b>
      <span>${esc(t.composer)} · ${esc(t.key)} · ${esc(t.bars)} bars · ${esc(t.chords)} chords ${t.ready ? '<span class="ready">●</span>' : ""}${t.source === "imported" ? '<span class="tag">imported</span>' : ""}</span>
    </div>`).join("") || '<div class="pad" style="color:var(--dim)">Nothing matches.</div>';
  document.querySelectorAll(".tune").forEach(el =>
    el.onclick = () => choose(el.dataset.t));
}

let per = 4;
function drawChart(c) {
  per = c.beats_per_bar;
  const bars = [];
  for (const ch of c.chords) {
    const i = Math.floor(ch.beat / per);
    (bars[i] ||= []).push(ch);
  }
  let key = c.key;
  const startsHere = {};
  for (const sec of c.sections || []) startsHere[Math.floor(sec.start / per)] = sec.label;
  $("#chart").innerHTML = Array.from({ length: c.bars }, (_, i) => {
    const inBar = bars[i] || [];
    const changed = inBar.some(ch => ch.key && ch.key !== key);
    if (changed) key = inBar.find(ch => ch.key).key;
    const sec = startsHere[i];
    return `<div class="bar${inBar.length > 1 ? " two" : ""}${changed ? " keychange" : ""}${sec ? " sec-start" : ""}" data-bar="${i}">
      ${sec ? `<span class="sec">${esc(sec)}</span>` : ""}
      <span class="n" ${changed ? `data-key="${esc(key)}:"` : ""}>${i + 1}</span>
      ${inBar.map(ch => `<div class="chord">
          <div class="sym">${esc(ch.symbol)}</div>
          <div class="scale">${esc(ch.scale)}</div>
          <div class="fn">${esc(ch.function)}</div>
        </div>`).join("")}
    </div>`;
  }).join("");
}

async function choose(title) {
  if (title !== current && state.harmony === "custom") { state.subs = ""; state.harmony = ""; $("#harmony").value = ""; showVary(); }
  $("#chart").innerHTML = '<div id="empty">Loading…</div>';
  try {
    const c = await api(`/api/chart/${encodeURIComponent(title)}?${qs()}`);
    current = title;
    chartKey = c.key;
    drawChart(c);
    document.querySelectorAll("#chart .bar").forEach(barEl => barEl.onclick = e => {
      // Clicking checks your answer and puts the chord you clicked on the neck:
      // with two chords in a bar, each has its own scale. Clicking the chord
      // already on the neck clears the bar, and the neck goes back to where
      // the tune starts. A click between chords counts as the first.
      const i = +barEl.dataset.bar;
      const here = c.chords.filter(ch => Math.floor(ch.beat / per) === i);
      const k = Math.max(0, [...barEl.querySelectorAll(".chord")].indexOf(e.target.closest(".chord")));
      const pick = here[k] || here[0];
      if (barEl.classList.contains("revealed") && barEl.dataset.shown === String(k)
          && (!pick || shownChord === pick.symbol)) {
        barEl.classList.remove("revealed");
        delete barEl.dataset.shown;
        barEl.querySelectorAll(".chord").forEach(el => el.classList.remove("picked"));
        if (c.chords.length) showNeck(c.chords[0]);
        return;
      }
      barEl.classList.add("revealed");
      barEl.dataset.shown = k;
      document.querySelectorAll("#chart .chord.picked").forEach(el => el.classList.remove("picked"));
      barEl.querySelectorAll(".chord")[k]?.classList.add("picked");
      if (pick) showNeck(pick);
    });
    applyDrill();
    shownChord = null;
    if (c.chords.length) showNeck(c.chords[0]);
    const moved = c.key !== c.written_in ? ` <span id="written">(written in ${esc(c.written_in)})</span>` : "";
    const d = c.difference;
    const other = "the other collection";
    const diff = d ? ` · <span id="diff" title="chords that differ between the two collections">${
      d.changed === 0 ? `identical to ${other}`
      : `${d.changed}/${d.of} chords differ from ${other}`}</span>` : "";
    $("#meta").innerHTML = `${esc(c.composer)} · key ${esc(c.key)}${moved} · ${esc(c.meter || c.beats_per_bar + "/4")} · ${esc(c.bars)} bars${diff}`;
    drawForm(c);
    await loadStyles(c.beats_per_bar || 4);
    const loaded = await api(`/api/load/${encodeURIComponent(title)}?${qs()}`, { method: "POST" });
    const tempo = loaded.tempo || c.tempo;
    $("#tempo").value = tempo; $("#bpm").textContent = tempo;
    muted = [];                      // a load resets the mixer, so the page's view of it resets too
    ["play", "stopb", "tempo", "export", "exportmidi", "exporttab"].forEach(id => $("#" + id).disabled = false);
    drawParts();
    listTunes($("#search").value);
  } catch (e) {
    $("#chart").innerHTML = `<div id="empty">${esc(e.message)}</div>`;
  }
}

// Sections become loop buttons: the point of reading a rehearsal letter off a
// chart is usually to go and play that bit over and over.
let form = null;
function drawForm(c) {
  form = c;
  const parts = (c.sections || []).map((sec, i) => sec.derived
    ? `<button class="loop derived" data-i="${i}" title="Loop bars ${esc(sec.label)}">${esc(sec.label)}</button>`
    : `<button class="loop" data-i="${i}" title="Loop section ${esc(sec.label)}, from bar ${esc(sec.bar)}">${esc(sec.label)}<sub>${esc(sec.bar)}</sub></button>`);
  $("#form").innerHTML = parts.length
    ? `<button class="loop on" data-i="-1">Whole form</button>` + parts.join("")
    : "";
  document.querySelectorAll(".loop").forEach(b => b.onclick = async () => {
    const i = +b.dataset.i;
    const [from, to] = i < 0 ? [0, c.total_beats] : [c.sections[i].start, c.sections[i].end];
    await api(`/api/transport/loop?value=${from}&to=${to}`, { method: "POST" });
    // Jump there as well. Setting the loop alone would keep playing to the end
    // of wherever you already were before dropping into the section, which is
    // not what clicking "the bridge" means.
    await api(`/api/transport/seek?value=${from}`, { method: "POST" });
    document.querySelectorAll(".loop").forEach(x => x.classList.toggle("on", x === b));
  });
}

// A strip per part: what is playing it, how loud, and whether it is in. The
// drums take drum kits and the other two take instruments, so the picker is
// filtered by the device kind the part actually is.
// The parts come from the project: the built-in comping has three, a style can
// have up to eight (piano, guitar, strings, bass, drums, ...). Names look like
// "Piano (Grand Piano)"; the bit before the bracket is the label.
const ROLE_LEVEL = { piano: 0.8, guitar: 0.6, strings: 0.5, bass: 0.85, drums: 0.7 };
const PREFER = { piano: ["Keys"], bass: ["Bass"], guitar: ["Guitar"], strings: ["Strings", "Synth"] };
let muted = [], levels = [], partNames = [];
let patches = null;

function roleOf(name) {
  const n = name.toLowerCase();
  if (n.includes("drum")) return "drums";
  if (n.includes("bass")) return "bass";
  if (n.includes("string")) return "strings";
  if (n.includes("guitar")) return "guitar";
  return "piano";
}

// Which instruments a part may be offered, and in what order. A drum kit goes
// on the drum part only; chord stabs and kits do not belong in a melodic part.
function optionsFor(role, kind) {
  const all = patches[kind] || [];
  if (role === "drums") return kind === "MultiSampler" ? all.filter(p => p.category === "Drum Kits") : all;
  const melodic = all.filter(p => p.category !== "Drum Kits" && p.category !== "Chord Stabs");
  const first = PREFER[role] || [];
  const cats = [...new Set(melodic.map(p => p.category))];
  cats.sort((x, y) => (first.indexOf(x) < 0 ? 99 : first.indexOf(x)) - (first.indexOf(y) < 0 ? 99 : first.indexOf(y)) || x.localeCompare(y));
  return cats.map(c => [c || "Other", melodic.filter(p => p.category === c)]);
}

async function drawParts() {
  if (!patches) patches = await api("/api/patches");
  let live = [];
  try { live = (await api("/api/parts")).parts || []; } catch { /* no player yet */ }
  partNames = live.map(p => p.name);
  if (muted.length !== partNames.length) {
    muted = partNames.map(() => false);
    levels = partNames.map(n => ROLE_LEVEL[roleOf(n)] ?? 0.7);
  }

  $("#parts").innerHTML = partNames.map((full, i) => {
    const role = roleOf(full), label = full.split(" (")[0];
    const sel = p => `<option value="${esc(p.path)}"${live[i] && live[i].patch === p.name ? " selected" : ""}>${esc(p.name)}</option>`;
    const opts = optionsFor(role, live[i].kind);
    const options = Array.isArray(opts[0]) && typeof opts[0][0] === "string"
      ? opts.map(([cat, list]) => `<optgroup label="${esc(cat)}">${list.map(sel).join("")}</optgroup>`).join("")
      : opts.map(sel).join("");
    return `<span class="strip">
      <button class="part${muted[i] ? " muted" : ""}" data-i="${i}" title="Mute ${esc(label)}">${esc(label)}</button>
      <select class="inst" data-i="${i}" title="Instrument for ${esc(label)}">${options}</select>
      <input class="lvl" type="range" min="0" max="1" step="0.01" value="${levels[i]}" data-i="${i}" title="${esc(label)} volume">
    </span>`;
  }).join("");

  document.querySelectorAll(".part").forEach(b => b.onclick = async () => {
    const i = +b.dataset.i; muted[i] = !muted[i];
    await api(`/api/part/${i}/mute?on=${muted[i]}`, { method: "POST" });
    b.classList.toggle("muted", muted[i]);
  });
  document.querySelectorAll(".inst").forEach(sel => sel.onchange = async e => {
    const i = +e.target.dataset.i;
    try {
      await api(`/api/part/${i}/patch?path=${encodeURIComponent(e.target.value)}`, { method: "POST" });
    } catch (err) { alert(err.message); }
  });
  document.querySelectorAll(".lvl").forEach(r => r.oninput = async e => {
    const i = +e.target.dataset.i;
    levels[i] = +e.target.value;
    await api(`/api/part/${i}/level?value=${levels[i]}`, { method: "POST" });
  });
}

$("#play").onclick = async () => {
  await api("/api/transport/play", { method: "POST" });
  playing = true; $("#play").classList.add("on");
};
$("#stopb").onclick = async () => {
  await api("/api/transport/stop", { method: "POST" });
  playing = false; $("#play").classList.remove("on");
};
// Second click returns to the top, the way a transport usually behaves. The
// two clicks of a double-click also fire onclick, which is harmless: stopping
// something already stopped does nothing.
$("#stopb").ondblclick = async () => {
  await api("/api/transport/seek?value=0", { method: "POST" });
  $("#stopb").classList.add("on");
  setTimeout(() => $("#stopb").classList.remove("on"), 250);
};
$("#countin").onclick = async e => {
  const on = !e.target.classList.contains("on");
  await api(`/api/transport/countin?value=${on ? 1 : 0}`, { method: "POST" });
  e.target.classList.toggle("on", on);
};
$("#export").onclick = async e => {
  const b = e.target, n = Math.max(1, Math.min(20, Math.round(+$("#choruses").value) || 1));
  $("#choruses").value = n;
  b.disabled = true; b.textContent = "Exporting…";
  try {
    const r = await api(`/api/export/${encodeURIComponent(current)}?${qs()}&choruses=${n}` +
                        `&ending=${$("#ending").checked}`, { method: "POST" });
    alert(`Saved ${Math.round(r.seconds)} seconds of audio to\n${r.wav}`);
  } catch (err) { alert(err.message); }
  b.disabled = false; b.textContent = "Export audio";
};
$("#exporttab").onclick = async e => {
  const b = e.target, n = Math.max(1, Math.min(20, Math.round(+$("#choruses").value) || 1));
  $("#choruses").value = n;
  b.disabled = true; b.textContent = "Exporting…";
  try {
    const r = await api(`/api/export-tab/${encodeURIComponent(current)}?${qs()}&choruses=${n}` +
                        `&ending=${$("#ending").checked}`, { method: "POST" });
    const thin = r.thinned ? `\n\n${r.thinned} piano voicing${r.thinned > 1 ? "s were" : " was"} thinned to fit a guitar.` : "";
    alert(`Saved ${r.bars} bars as guitar tab to\n${r.tab}${thin}`);
  } catch (err) { alert(err.message); }
  b.disabled = false; b.textContent = "Export tab";
};
$("#exportmidi").onclick = async e => {
  const b = e.target, n = Math.max(1, Math.min(20, Math.round(+$("#choruses").value) || 1));
  $("#choruses").value = n;
  b.disabled = true; b.textContent = "Exporting…";
  try {
    const r = await api(`/api/export-midi/${encodeURIComponent(current)}?${qs()}&choruses=${n}` +
                        `&ending=${$("#ending").checked}`, { method: "POST" });
    alert(`Saved ${r.parts.map(p => p.name).join(", ")} as MIDI:\n\n${r.notation}\n(lined up for MuseScore or TuxGuitar)\n\n${r.midi}\n(as played)`);
  } catch (err) { alert(err.message); }
  b.disabled = false; b.textContent = "Export MIDI";
};
$("#tempo").oninput = e => $("#bpm").textContent = e.target.value;
$("#tempo").onchange = e =>
  api("/api/transport/tempo?value=" + e.target.value, { method: "POST" });

// The Library's collections. One collection needs no switch, so it stays hidden.
async function loadCollections() {
  let data;
  try { data = await api("/api/collections"); } catch { return; }
  state.collection = data.default;
  const box = $("#collections");
  if (data.collections.length < 2) { box.hidden = true; return; }
  box.innerHTML = data.collections.map(n =>
    `<button class="ed${n === state.collection ? " on" : ""}" data-ed="${esc(n)}">${esc(n[0].toUpperCase() + n.slice(1))}</button>`).join("");
  box.hidden = false;
  box.querySelectorAll(".ed").forEach(b => b.onclick = () => {
    state.collection = b.dataset.ed;
    box.querySelectorAll(".ed").forEach(x => x.classList.toggle("on", x === b));
    listTunes($("#search").value);
    if (current) choose(current);
  });
}
$("#key").onchange = e => { state.key = e.target.value; if (current) choose(current); };

// ---- substitutions -------------------------------------------------------
let subOptions = [];
const STRENGTH = { 1: "light", 2: "medium", 3: "heavy" };
async function loadSubs() {
  if (!current) return;
  const strength = +$("#subspreset").value;
  const data = await api(`/api/harmony/${encodeURIComponent(current)}?collection=${state.collection}&key=${encodeURIComponent(state.key)}&strength=${strength}&seed=${state.seed}`);
  subOptions = data.options;
  const taken = new Set(state.subs ? state.subs.split(",") : []);
  $("#subslist").innerHTML = data.options.map(o => `
    <label class="subrow" title="${esc(o.text)}">
      <input type="checkbox" value="${esc(o.id)}" ${(taken.size ? taken.has(o.id) : o.picked) ? "checked" : ""}>
      <b>bar ${esc(o.bar)}</b> <span>${esc(o.name)}</span> <em>${esc(o.was.join(" "))} &rarr; ${esc(o.now.join(" "))}</em>
      <i class="str${o.strength}">${STRENGTH[o.strength]}</i>
      <span class="aud"><button type="button" class="ab" data-id="${esc(o.id)}" data-sub="0" title="Hear these bars as written">A</button><button
        type="button" class="ab" data-id="${esc(o.id)}" data-sub="1" title="Hear them with this substitution">B</button></span></label>`).join("");
  document.querySelectorAll(".ab").forEach(b => b.onclick = e => {
    e.preventDefault(); e.stopPropagation();
    audition(b.dataset.id, b.dataset.sub === "1", b);
  });
  $("#subscount").textContent = `${data.count} offered`;
}
// Hear one substitution against the tune as written: load the tune with only that change (or
// none), loop the bars it touches with a bar either side, and play. The page's own choices of
// style and key are kept; any preset or selection is set aside so the comparison is clean.
let auditioned = false;
async function audition(id, withSub, button) {
  const o = subOptions.find(x => x.id === id);
  if (!o || !current) return;
  auditioned = true;
  document.querySelectorAll(".ab.on").forEach(x => x.classList.remove("on"));
  button.classList.add("on");
  const q = `collection=${state.collection}&key=${encodeURIComponent(state.key)}`
    + (state.style ? `&style=${encodeURIComponent(state.style)}&seed=${state.seed}` : "")
    + (withSub ? `&subs=${encodeURIComponent(id)}` : "");
  try {
    await api(`/api/load/${encodeURIComponent(current)}?${q}`, { method: "POST" });
    const from = Math.max(0, (Math.floor(o.beat / per) - 1) * per);
    const to = Math.min(form.total_beats, (Math.ceil(o.end / per) + 1) * per);
    await api("/api/transport/countin?value=0", { method: "POST" });
    await api(`/api/transport/tempo?value=${$("#tempo").value}`, { method: "POST" });
    await api(`/api/transport/loop?value=${from}&to=${to}`, { method: "POST" });
    await api(`/api/transport/seek?value=${from}`, { method: "POST" });
    await api("/api/transport/play", { method: "POST" });
    playing = true; $("#play").classList.add("on");
  } catch (e) { $("#subscount").textContent = e.message; }
}
// Leaving the dialog puts the real tune back, since the player is holding an audition. Called
// from the buttons directly and, as a backup, from the dialog's own close and cancel events
// (Esc), because browsers differ on when those fire. Safe to call twice.
async function endAudition(reload = true) {
  if (!auditioned) return;
  auditioned = false;
  try {
    await api("/api/transport/stop", { method: "POST" });
    await api(`/api/transport/countin?value=${$("#countin").classList.contains("on") ? 1 : 0}`, { method: "POST" });
  } catch { /* the reload below sets everything straight anyway */ }
  playing = false; $("#play").classList.remove("on");
  if (reload && current) choose(current);
}
["close", "cancel"].forEach(ev => $("#subsbox").addEventListener(ev, () => endAudition(true)));
$("#subsbtn").onclick = async () => { if (!current) return; await loadSubs(); $("#subsbox").showModal(); };
$("#subspreset").onchange = () => { state.subs = ""; loadSubs(); };
$("#subsclose").onclick = () => { $("#subsbox").close(); endAudition(true); };
$("#subsclear").onclick = () => document.querySelectorAll("#subslist input").forEach(i => i.checked = false);
$("#subsapply").onclick = async () => {
  const ids = [...document.querySelectorAll("#subslist input:checked")].map(i => i.value);
  $("#subsbox").close();
  await endAudition(false);               // stop the audition; the load below replaces it
  state.subs = ids.join(","); state.seed = 1;
  state.harmony = ids.length ? "custom" : "";
  $("#harmony").value = state.harmony; showVary();
  if (current) choose(current);
};

// ---- import --------------------------------------------------------------
$("#import").onclick = () => { impPdf = null; $("#impresult").innerHTML = ""; $("#insresult").innerHTML = ""; impTab(false); $("#impbox").showModal(); };
$("#impcancel").onclick = () => $("#impbox").close();
document.querySelector(".insclose").onclick = () => $("#impbox").close();
const impTab = inst => {
  $("#inspane").style.display = inst ? "" : "none"; $("#chartpane").style.display = inst ? "none" : "";
  $("#tabinst").classList.toggle("on", inst); $("#tabcharts").classList.toggle("on", !inst);
};
$("#tabcharts").onclick = () => impTab(false);
$("#tabinst").onclick = () => impTab(true);
$("#insgo").onclick = async () => {
  const out = $("#insresult"); out.textContent = "Building…";
  try {
    const r = await api("/api/import/instrument", { method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ folder: $("#insfolder").value, name: $("#insname").value }) });
    patches = null;                                   // the part pickers re-read the list
    const left = r.left_out.map(l => `<div class="bad">left out: ${esc(l)}</div>`).join("");
    out.innerHTML = `<div><span class="ready">&#10003;</span> <b>${esc(r.name)}</b> · ${esc(r.zones)} zones` +
      `${r.files > r.zones ? ` (thinned from ${esc(r.files)} files)` : ""}</div><div style="color:var(--dim)">pitch ${esc(r.pitch)}</div>${left}`;
  } catch (e) { out.innerHTML = `<span class="bad">${esc(e.message)}</span>`; }
};
let impPdf = null;           // a PDF chosen in the dialog: {name, data (base64)}
$("#imptext").oninput = () => { impPdf = null; $("#imptext").placeholder = "irealb://..."; };
$("#impfile").onchange = e => {
  const f = e.target.files[0]; if (!f) return;
  const r = new FileReader();
  if (/\.(pdf|xml|musicxml|mxl|mid|midi|gp[345])$/i.test(f.name)) {
    r.onload = () => { impPdf = { name: f.name, data: String(r.result).split(",")[1] }; $("#imptext").value = ""; $("#imptext").placeholder = "File chosen: " + f.name; };
    r.readAsDataURL(f);
  } else { impPdf = null; r.onload = () => { $("#imptext").value = r.result; }; r.readAsText(f); }
};
$("#impgo").onclick = async () => {
  const out = $("#impresult"); out.textContent = "Reading…";
  try {
    const text = $("#imptext").value;
    const grid = impPdf || (!/irealb/i.test(text) && text.includes("|"));      // a chord grid, not an iReal link
    const isPdf = !impPdf || /\.pdf$/i.test(impPdf.name);
    const res = await api(!grid ? "/api/import" : isPdf ? "/api/import/pdf" : "/api/import/score", { method: "POST", headers: { "Content-Type": "application/json" },
                          body: JSON.stringify(impPdf ? impPdf : { text }) });
    const lines = res.imported.map(t => {
      const note = t.problems.length ? ` <span class="bad">- ${t.problems.length} to check: ${esc(t.problems[0])}</span>` : "";
      return `<div><span class="good">&#10003;</span> ${esc(t.title)} · key ${esc(t.key)} · ${esc(t.bars)} bars${t.analysed ? "" : " (not analysed)"}${note}</div>`;
    });
    (res.failed || []).forEach(f => lines.push(`<div class="bad">&#10007; ${esc(typeof f === "string" ? f : JSON.stringify(f))}</div>`));
    out.innerHTML = `<div style="margin-bottom:6px"><b>${res.imported.length} imported</b></div>` + lines.slice(0, 60).join("") +
                    (lines.length > 60 ? `<div style="color:var(--dim)">…and ${lines.length - 60} more</div>` : "");
    if (res.imported.length) { $("#search").value = res.imported[0].title; listTunes(res.imported[0].title); }
  } catch (e) { out.innerHTML = `<span class="bad">${esc(e.message)}</span>`; }
};

// ---- style picker --------------------------------------------------------
// Only offered when the server has styles. The list follows the tune's meter, so
// a waltz is only offered waltz styles. Until a style is picked by hand, each
// tune opens on the default style where its meter has it, and on the built-in otherwise.
const DEFAULT_STYLE = "modern_comp";
let stylePicked = false;
async function loadStyles(beatsPerBar) {
  let data;
  try { data = await api("/api/styles?meter=" + beatsPerBar); } catch { return; }
  $("#stylelabel").style.display = data.available ? "" : "none";
  if (!data.available) { state.style = ""; return; }
  const sel = $("#style");
  sel.innerHTML = '<option value="">Jazz Lab (built-in)</option>' + data.groups.map(g =>
    `<optgroup label="${esc(g.label)}">${g.styles.map(s =>
      `<option value="${esc(s.name)}" title="${esc(s.name)}: ${esc(s.description)}">${esc(s.label)} (${esc(s.tempo)} bpm)</option>`).join("")}</optgroup>`).join("");
  if (!stylePicked && state.style !== DEFAULT_STYLE) { state.style = DEFAULT_STYLE; state.seed = 1; }
  if (![...sel.options].some(o => o.value === state.style)) { state.style = ""; state.seed = 1; }
  sel.value = state.style;
  showVary();
}
function showVary() {
  const preset = ["light", "medium", "heavy"].includes(state.harmony);
  $("#vary").style.display = state.style || preset ? "" : "none";
  $("#endlabel").style.display = state.style ? "" : "none";
}
$("#style").onchange = e => {
  state.style = e.target.value; state.seed = 1; stylePicked = true;
  showVary();
  if (current) choose(current);
};
$("#harmony").onchange = e => {
  state.harmony = e.target.value; state.subs = ""; state.seed = 1;
  showVary();
  if (current) choose(current);
};
$("#vary").onclick = () => { state.seed += 1; if (current) choose(current); };

// The player outlives a page load, so read its real count-in setting rather
// than assuming the button's starting state matches it.
(async () => {
  try {
    const st = await api("/api/status");
    if (typeof st.countin === "number") $("#countin").classList.toggle("on", st.countin > 0);
  } catch { /* no player yet; the button's default stands */ }
})();

// ---- fretboard -----------------------------------------------------------
//
// Chord tones are drawn solid and everything else in the scale hollow: what
// lands on a strong beat versus the colour between. Degrees are labelled
// because knowing a note is the b13 is the point, not that it is an Ab.
const neckCache = new Map();
let shownChord = null;

async function neckFor(ch) {
  const key = `${state.instrument}|${ch.symbol}|${state.tuning}`;
  if (!neckCache.has(key)) {
    const q = new URLSearchParams({
      root: ch.root || "", quality: ch.quality || "", scale: ch.scale || "",
    });
    if (state.instrument === "guitar") q.set("tuning", state.tuning);
    const path = state.instrument === "guitar" ? "/api/neck?" : "/api/keys?";
    neckCache.set(key, await api(path + q));
  }
  return neckCache.get(key);
}

function drawNeck(n, ch) {
  const W = 960, L = 46, R = 18, T = 16, rows = n.strings;
  const span = (W - L - R) / n.frets, gap = (190 - T - 22) / (rows - 1);
  const y = i => T + (rows - 1 - i) * gap;          // low string at the bottom
  const x = f => L + (f - 0.5) * span;              // fretted notes sit in the gap
  let out = "";
  for (let f = 0; f <= n.frets; f++)
    out += `<line x1="${L + f * span}" y1="${T - 6}" x2="${L + f * span}" y2="${y(0) + 6}"
            stroke="${f === 0 ? "#cfd3da" : "#2b3039"}" stroke-width="${f === 0 ? 4 : 1.5}"/>`;
  for (let i = 0; i < rows; i++)
    out += `<line x1="${L}" y1="${y(i)}" x2="${W - R}" y2="${y(i)}" stroke="#39404b" stroke-width="1"/>`;
  for (const f of [3, 5, 7, 9, 15, 17, 19, 21])
    if (f <= n.frets) out += `<circle cx="${x(f)}" cy="${y(0) + 14}" r="3" fill="#39404b"/>`;
  if (n.frets >= 12) out += `<circle cx="${x(12) - 5}" cy="${y(0) + 14}" r="3" fill="#39404b"/>
                             <circle cx="${x(12) + 5}" cy="${y(0) + 14}" r="3" fill="#39404b"/>`;
  for (const d of n.dots) {
    const cx = d.fret === 0 ? L - 16 : x(d.fret), cy = y(d.string);
    const fill = d.root ? "var(--warm)" : d.chord_tone ? "var(--accent)" : "none";
    const stroke = d.root ? "var(--warm)" : "var(--accent)";
    out += `<circle cx="${cx}" cy="${cy}" r="10" fill="${fill}" stroke="${stroke}"
              stroke-width="${d.chord_tone ? 0 : 1.4}" opacity="${d.chord_tone ? 1 : 0.55}"/>
            <text x="${cx}" y="${cy + 3.6}" text-anchor="middle" font-size="9.5"
              fill="${d.chord_tone ? "#0f1115" : "var(--accent)"}"
              opacity="${d.chord_tone ? 1 : 0.85}">${d.degree || ""}</text>`;
  }
  $("#necksvg").innerHTML = out;
  neckHeader(n, ch);
}

function neckHeader(n, ch) {
  neckLabel(ch);
  $("#neckscale").textContent = n.scale
    ? `${n.scale}  ·  ${n.degrees.join(" ")}`
    : `${ch.scale} — not in the scale table, chord tones only`;
}

// The same chord-scale on a keyboard, marked exactly as the neck is: solid for
// chord tones, hollow for the colour between, the root in the warm colour, and
// the degree written on the key. Black keys are drawn over the white ones.
function drawKeys(k, ch) {
  const W = 960, L = 18, R = 18, T = 14, H = 150;
  const isBlack = m => [1, 3, 6, 8, 10].includes(m % 12);
  const whites = [];
  for (let m = k.low; m <= k.high; m++) if (!isBlack(m)) whites.push(m);
  const kw = (W - L - R) / whites.length;
  const left = new Map();
  whites.forEach((m, i) => left.set(m, L + i * kw));
  const bw = kw * 0.62;
  const marks = new Map(k.keys.map(d => [d.midi, d]));
  const dot = (m, cx, cy) => {
    const d = marks.get(m);
    if (!d) return "";
    const fill = d.root ? "var(--warm)" : d.chord_tone ? "var(--accent)" : "#14161a";
    const stroke = d.root ? "var(--warm)" : "var(--accent)";
    return `<circle cx="${cx}" cy="${cy}" r="10" fill="${fill}" stroke="${stroke}"
              stroke-width="${d.chord_tone ? 0 : 1.6}"/>
            <text x="${cx}" y="${cy + 3.6}" text-anchor="middle" font-size="9.5" font-weight="600"
              fill="${d.chord_tone ? "#0f1115" : "var(--accent)"}">${d.degree || ""}</text>`;
  };
  let out = "", over = "";
  for (const m of whites) {
    const x = left.get(m);
    out += `<rect x="${x}" y="${T}" width="${kw - 1.5}" height="${H}" rx="3" fill="#cfd3da"/>`;
    if (m % 12 === 0)
      out += `<text x="${x + kw / 2}" y="${T + H + 16}" text-anchor="middle" font-size="10"
                fill="#5a626f">C${Math.floor(m / 12) - 1}</text>`;
    over += dot(m, x + kw / 2 - 0.75, T + H - 18);
  }
  for (let m = k.low; m <= k.high; m++) {
    if (!isBlack(m)) continue;
    const x = left.get(m - 1) + kw - bw / 2 - 0.75;
    out += `<rect x="${x}" y="${T}" width="${bw}" height="${H * 0.62}" rx="2" fill="#1b1e24"
              stroke="#0a0b0e"/>`;
    over += dot(m, x + bw / 2, T + H * 0.62 - 15);
  }
  $("#necksvg").innerHTML = out + over;
  neckHeader(k, ch);
}

let lastChord = null, chartKey = "";

// The scales that fit the chord on the neck, usual ones first. Picking one redraws the
// neck or keyboard with it; the chart's own scale stays the first choice.
async function loadAlts(ch) {
  const sel = $("#altscale");
  sel.innerHTML = '<option value="">the chart\'s scale</option>';
  if (!ch || !ch.root || ch.quality === undefined) return;
  try {
    const q = new URLSearchParams({ root: ch.root, quality: ch.quality, key: chartKey || "", limit: 14 });
    const { scales } = await api("/api/altscales?" + q);
    if (shownChord !== ch.symbol) return;
    sel.innerHTML = '<option value="">the chart\'s scale</option>' + scales.map(a =>
      `<option value="${esc(a.scale)}">${esc(a.scale)} · ${esc(a.kind)}${a.conventional >= 0.05 ? " · usual" : ""}${a.avoid_notes ? ` · ${a.avoid_notes} avoid` : ""}</option>`).join("");
  } catch { /* leave the chart's scale as the only choice */ }
}
$("#altscale").onchange = async e => {
  const ch = lastChord; if (!ch) return;
  const scale = e.target.value;
  if (!scale) { shownChord = null; return showNeck(ch); }
  const q = new URLSearchParams({ root: ch.root || "", quality: ch.quality || "", scale });
  if (state.instrument === "guitar") q.set("tuning", state.tuning);
  const n = await api((state.instrument === "guitar" ? "/api/neck?" : "/api/keys?") + q);
  (state.instrument === "guitar" ? drawNeck : drawKeys)(n, ch);
  $("#neckscale").textContent = `${scale}  ·  ${n.degrees.join(" ")}  (instead of the chart's ${ch.scale})`;
};
async function showNeck(ch) {
  if (!ch || ch.symbol === shownChord) return;
  shownChord = ch.symbol;
  lastChord = ch;
  try {
    const n = await neckFor(ch);
    // Playback may have moved on while that was fetched, or the view switched.
    if (shownChord !== ch.symbol) return;
    (state.instrument === "guitar" ? drawNeck : drawKeys)(n, ch);
    loadAlts(ch);
  } catch { /* leave the last one up */ }
}

function applyInstrument() {
  document.querySelectorAll(".im").forEach(b =>
    b.classList.toggle("on", b.dataset.i === state.instrument));
  $("#tuninglabel").style.display = state.instrument === "guitar" ? "" : "none";
  shownChord = null;
  showNeck(lastChord);
}
document.querySelectorAll(".im").forEach(b => b.onclick = () => {
  state.instrument = b.dataset.i;
  try { localStorage.setItem("jl-instrument", state.instrument); } catch {}
  applyInstrument();
});
applyInstrument();

// Drills hide part of the chart - the chords, or the analysis - leaving the
// rest to work them out from, and you click a bar to check. The data is
// already here, so it is a way of looking at the chart rather than a new one.
document.querySelectorAll(".dm").forEach(b => b.onclick = () => {
  state.drill = b.dataset.m;
  document.querySelectorAll(".dm").forEach(x => x.classList.toggle("on", x === b));
  applyDrill();
});

function applyDrill() {
  const chart = $("#chart");
  chart.classList.remove("hide-sym", "hide-fn");
  if (state.drill) chart.classList.add(state.drill);
  // Re-hide everything when the mode changes, otherwise you are drilling
  // answers you already turned over.
  document.querySelectorAll(".bar.revealed").forEach(el => el.classList.remove("revealed"));
  document.querySelectorAll("#chart .chord.picked").forEach(el => el.classList.remove("picked"));
  neckLabel();
}

// Do not put the answer in the neck header while it is hidden on the chart.
function neckLabel(ch) {
  if (ch) neckLabel.last = ch;
  const c = neckLabel.last;
  if (!c) return;
  $("#neckchord").textContent = state.drill === "hide-sym" ? (c.function || "?") : c.symbol;
}

$("#tuning").onchange = e => {
  state.tuning = e.target.value;
  shownChord = null;
  if (form && form.chords) showNeck(form.chords.find(c => c.symbol) || null);
};

// Follow the transport.
//
// The player is asked where it is a few times a second and the position is
// carried forward locally in between, so the bar highlight moves smoothly
// without a request per frame - and without hammering a player whose command
// loop is busy counting a bar in.
const clock = { beat: 0, tempo: 120, playing: false, at: performance.now() };

setInterval(async () => {
  try {
    const st = await api("/api/status");
    clock.beat = st.position;
    clock.tempo = st.tempo || 120;
    clock.playing = !!st.playing;
    clock.at = performance.now();
  } catch { clock.playing = false; }
}, 400);

let litBar = -1;
setInterval(() => {
  if (!form || !form.chords) return;
  if (!clock.playing) {
    if (litBar >= 0) {
      document.querySelectorAll(".bar.playing").forEach(el => el.classList.remove("playing"));
      litBar = -1;
    }
    return;
  }
  const beat = clock.beat + (performance.now() - clock.at) / 1000 * clock.tempo / 60;
  const bar = Math.floor(beat / per);
  const chord = form.chords.filter(c => c.beat <= beat + 1e-6).pop();
  if (chord) showNeck(chord);
  if (bar === litBar) return;
  litBar = bar;
  document.querySelectorAll(".bar.playing").forEach(el => el.classList.remove("playing"));
  const el = document.querySelector(`#chart .bar[data-bar="${bar}"]`);
  if (el) {
    el.classList.add("playing");
    // Only moves when the bar is off screen, so it does not fight you
    // scrolling ahead to read the changes.
    el.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }
}, 80);

let t; $("#search").oninput = e => { clearTimeout(t); t = setTimeout(() => listTunes(e.target.value), 180); };
loadCollections().then(() => listTunes());
