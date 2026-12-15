// Gleam Media Player — playlists, smart playlists, Smart Reorder and the
// Mix editor (transitions with waveforms and beat grids).
"use strict";

const PL = { list: [], view: null, mix: null };
const DRAG_TYPE = "application/x-gleam-ids";

// ------------------------------------------------------------ sidebar
async function loadPlaylists() {
  PL.list = await invoke("playlists_list").catch(() => []);
  $("pl-list").innerHTML = PL.list.map((p) =>
    `<button class="src pl${p.kind === "smart" ? " smart" : ""}" data-src="pl:${p.id}" title="${esc(p.name)} · ${plural(p.count, "song")}">${esc(p.name)}</button>`).join("");
  $("pl-list").querySelectorAll(".src").forEach((b) => {
    b.onclick = () => showSource(b.dataset.src);
    b.oncontextmenu = (e) => { e.preventDefault(); playlistMenu(e.clientX, e.clientY, +b.dataset.src.slice(3)); };
    const pl = PL.list.find((p) => "pl:" + p.id === b.dataset.src);
    if (pl && pl.kind !== "smart") {
      b.ondragover = (e) => { if (e.dataTransfer.types.includes(DRAG_TYPE)) { e.preventDefault(); b.classList.add("drop"); } };
      b.ondragleave = () => b.classList.remove("drop");
      b.ondrop = async (e) => {
        e.preventDefault();
        b.classList.remove("drop");
        const ids = JSON.parse(e.dataTransfer.getData(DRAG_TYPE) || "[]");
        if (ids.length) {
          await invoke("playlist_add", { id: pl.id, ids, at: null });
          setStatus(`Added ${plural(ids.length, "song")} to ${pl.name}`);
        }
      };
    }
  });
  document.querySelectorAll(".src").forEach((b) => b.classList.toggle("on", S.tab === "library" && b.dataset.src === S.source));
}

function playlistMenu(x, y, id) {
  const p = PL.list.find((q) => q.id === id);
  const m = $("ctx");
  const items = [
    ["Play", () => invoke("playlist_play", { id, start: 0, mix: false })],
    ["Play as Mix", () => invoke("playlist_play", { id, start: 0, mix: true })],
    ["Edit Mix…", () => openMix(id)],
    ["Rename…", () => renamePlaylist(id)],
    p && p.kind === "smart" ? ["Edit Rules…", () => openPlaylistDialog(p)] : null,
    ["Delete Playlist…", () => deletePlaylist(id)],
  ].filter(Boolean);
  m.innerHTML = "";
  for (const [label, fn] of items) {
    const b = document.createElement("button");
    b.innerHTML = `<span>${esc(label)}</span><span class="k"></span>`;
    b.onclick = () => { hideMenu(); fn(); };
    m.appendChild(b);
  }
  m.hidden = false;
  m.style.left = x + "px";
  m.style.top = Math.min(y, innerHeight - m.offsetHeight - 6) + "px";
}

async function renamePlaylist(id) {
  const p = PL.list.find((q) => q.id === id);
  const name = await askText("Rename Playlist", p ? p.name : "");
  if (name) await invoke("playlist_rename", { id, name });
}

async function deletePlaylist(id) {
  const p = PL.list.find((q) => q.id === id);
  if (!(await ask(`Delete “${p ? p.name : "this playlist"}”?`, "The songs stay in your library.", "Delete"))) return;
  await invoke("playlist_delete", { id });
  if (S.source === "pl:" + id) showSource("music");
}

// a one-line text prompt using the confirm dialog
function askText(title, value) {
  return new Promise((res) => {
    $("cf-title").textContent = title;
    $("cf-text").innerHTML = `<input class="cf-input" id="cf-input" value="${esc(value)}">`;
    $("cf-yes").textContent = "OK";
    $("confirm").hidden = false;
    const inp = $("cf-input");
    inp.focus();
    inp.select();
    const done = (v) => { $("confirm").hidden = true; res(v); };
    $("cf-yes").onclick = () => done(inp.value.trim());
    $("cf-no").onclick = () => done(null);
    inp.onkeydown = (e) => { if (e.key === "Enter") done(inp.value.trim()); };
  });
}

// ------------------------------------------------------------ new / rules
const FIELDS = [["genre", "Genre", "text"], ["artist", "Artist", "text"], ["album", "Album", "text"], ["title", "Title", "text"], ["year", "Year", "num"],
  ["rating", "Rating (stars)", "num"], ["plays", "Plays", "num"], ["bpm", "BPM", "num"], ["key", "Key (Camelot)", "text"], ["energy", "Energy (0–100)", "num"],
  ["added_days", "Added (days ago)", "num"], ["played_days", "Last played (days ago)", "num"], ["length", "Length (minutes)", "num"], ["format", "Kind", "text"]];
const OPS = { text: [["contains", "contains"], ["is", "is"], ["is_not", "is not"], ["not_contains", "doesn't contain"]], num: [["is", "is"], ["gt", "is more than"], ["lt", "is less than"], ["between", "is between"], ["is_not", "is not"]] };

let plEditing = null;
async function openPlaylistDialog(existing, ids) {
  plEditing = existing || null;
  PL.pendingIds = ids || null;
  $("pl-dlg").hidden = false;
  $("pl-dlg-title").textContent = existing ? "Edit Smart Playlist" : "New Playlist";
  $("pl-ok").textContent = existing ? "Save" : "Create";
  $("pl-name").value = existing ? existing.name : "";
  $("pl-smart").checked = !!(existing && existing.kind === "smart");
  $("pl-smart").disabled = !!existing;
  $("pl-rules").hidden = !$("pl-smart").checked;
  const tpls = await invoke("playlist_templates").catch(() => []);
  PL.templates = tpls;
  $("pl-tpl").innerHTML = `<option value="">Blank</option>` + tpls.map((t, i) => `<option value="${i}">${esc(t[0])}</option>`).join("");
  fillRules(existing && existing.rules ? existing.rules : { match: "all", rules: [{ field: "genre", op: "contains", value: "" }], limit: 0, order: "" });
  $("pl-name").focus();
}

function fillRules(r) {
  $("pl-match").value = r.match || "all";
  $("pl-limit").value = r.limit || 0;
  $("pl-order").value = r.order || "";
  $("pl-rule-rows").innerHTML = "";
  (r.rules.length ? r.rules : [{ field: "genre", op: "contains", value: "" }]).forEach(addRuleRow);
}

function addRuleRow(rule) {
  const row = document.createElement("div");
  row.className = "rule-row";
  row.innerHTML = `<select class="rf">${FIELDS.map(([k, n]) => `<option value="${k}">${n}</option>`).join("")}</select><select class="ro"></select><input class="rv" placeholder="value"><button class="sbtn" title="Remove rule">−</button>`;
  const fs = row.querySelector(".rf"), os = row.querySelector(".ro");
  const fillOps = () => {
    const kind = FIELDS.find((f) => f[0] === fs.value)[2];
    os.innerHTML = OPS[kind].map(([k, n]) => `<option value="${k}">${n}</option>`).join("");
  };
  fs.value = rule.field || "genre";
  fillOps();
  os.value = rule.op || os.options[0].value;
  row.querySelector(".rv").value = rule.value || "";
  fs.onchange = fillOps;
  row.querySelector("button").onclick = () => row.remove();
  $("pl-rule-rows").appendChild(row);
}

function readRules() {
  return {
    match: $("pl-match").value,
    rules: [...$("pl-rule-rows").querySelectorAll(".rule-row")].map((r) => ({ field: r.querySelector(".rf").value, op: r.querySelector(".ro").value, value: r.querySelector(".rv").value.trim() })).filter((r) => r.value !== ""),
    limit: +$("pl-limit").value || 0,
    order: $("pl-order").value,
  };
}

function wirePlaylistDialog() {
  $("pl-new").onclick = () => openPlaylistDialog();
  $("pl-smart").onchange = (e) => ($("pl-rules").hidden = !e.target.checked);
  $("pl-tpl").onchange = (e) => {
    const t = PL.templates[+e.target.value];
    if (!t) return;
    fillRules(t[1]);
    if (!$("pl-name").value) $("pl-name").value = t[0];
  };
  $("pl-rule-add").onclick = () => addRuleRow({});
  $("pl-cancel").onclick = () => ($("pl-dlg").hidden = true);
  $("pl-ok").onclick = async () => {
    const name = $("pl-name").value.trim() || "Untitled Playlist";
    const smart = $("pl-smart").checked ? readRules() : null;
    try {
      if (plEditing) {
        await invoke("playlist_rename", { id: plEditing.id, name });
        if (smart) await invoke("playlist_set_rules", { id: plEditing.id, rules: smart });
      } else {
        const id = await invoke("playlist_create", { name, smart, ids: PL.pendingIds });
        $("pl-dlg").hidden = true;
        await loadPlaylists();
        showSource("pl:" + id);
        return;
      }
    } catch (e) { setStatus(String(e)); }
    $("pl-dlg").hidden = true;
  };
  // add to playlist picker
  $("pl-pick-cancel").onclick = () => ($("pl-pick").hidden = true);
  $("pl-pick-new").onclick = () => { $("pl-pick").hidden = true; openPlaylistDialog(null, PL.picking); };
}

function addToPlaylist(ids) {
  PL.picking = ids;
  const own = PL.list.filter((p) => p.kind !== "smart");
  $("pl-pick-list").innerHTML = own.length ? own.map((p) => `<button data-id="${p.id}">${esc(p.name)} <span class="muted small">${plural(p.count, "song")}</span></button>`).join("") : `<p class="muted">No playlists yet.</p>`;
  $("pl-pick-list").querySelectorAll("button").forEach((b) => (b.onclick = async () => {
    $("pl-pick").hidden = true;
    await invoke("playlist_add", { id: +b.dataset.id, ids, at: null });
    setStatus(`Added ${plural(ids.length, "song")} to ${PL.list.find((p) => p.id === +b.dataset.id)?.name}`);
  }));
  $("pl-pick").hidden = false;
}

// ------------------------------------------------------------ the view
function flowDot(prev, cur) {
  if (!prev || !cur) return "";
  const kd = keyDist(prev.key, cur.key);
  const tm = tempoOk(prev.bpm, cur.bpm);
  const cls = kd <= 1 && tm ? "flow-ok" : kd <= 2 || tm ? "flow-meh" : "flow-bad";
  const why = `${tm ? "Tempos blend" : "Tempos far apart"}, ${kd <= 1 ? "keys match" : kd === 2 ? "keys are a step apart" : "keys clash"}`;
  return `<span class="${cls}" title="${why}">●</span>`;
}

function camelotOf(k) {
  const m = /^(\d+)([AB])$/.exec(k || "");
  return m ? [+m[1], m[2]] : null;
}
function keyDist(a, b) {
  const x = camelotOf(a), y = camelotOf(b);
  if (!x || !y) return 5;
  const d = Math.min((x[0] - y[0] + 12) % 12, (y[0] - x[0] + 12) % 12);
  if (d === 0 && x[1] === y[1]) return 0;
  if ((d === 0 && x[1] !== y[1]) || (d === 1 && x[1] === y[1])) return 1;
  if (d === 2 && x[1] === y[1]) return 2;
  return 9;
}
function tempoOk(a, b) {
  if (!a || !b) return false;
  return [b, b * 2, b / 2].some((bb) => Math.abs(a / bb - 1) <= 0.08);
}

async function renderPlaylist(el) {
  const id = +S.source.slice(3);
  let v;
  try { v = await invoke("playlist_get", { id }); } catch (e) { el.innerHTML = `<div class="busy">${esc(String(e))}</div>`; return; }
  if (S.source !== "pl:" + id) return;
  PL.view = v;
  const tracks = v.items.map((it) => S.byId.get(it.track_id)).filter(Boolean);
  S.visible = tracks;
  const total = tracks.reduce((s, t) => s + t.duration, 0);
  $("crumb").innerHTML = `Library <b>›</b> Playlists <b>›</b> <strong>${esc(v.name)}</strong>`;
  el.innerHTML = `<div class="pl-head">
      <div><h1>${esc(v.name)}</h1><div class="muted">${v.smart ? "Smart playlist · " : ""}${plural(tracks.length, "song")} · ${fmtLong(total)}</div></div>
      <span class="grow"></span>
      <div class="pl-actions">
        <button class="obtn" id="pl-play">Play</button>
        <button class="sbtn dj-go-btn" id="pl-mixplay" title="Encore DJ mixes this playlist: on the beat, in key, phrase by phrase">Mix with Encore DJ</button>
        <button class="sbtn" id="pl-mixedit">Edit Mix…</button>
        <button class="sbtn" id="pl-reorder" title="Order the songs so tempo and key flow">Smart Reorder</button>
        <button class="sbtn" id="pl-burn">${JSON.parse(localStorage.getItem("gleam.burnLater") || "[]").includes(id) ? "Burn to Disc… ●" : "Burn to Disc…"}</button>
        ${v.smart ? `<button class="sbtn" id="pl-rules-btn">Edit Rules…</button>` : ""}
      </div></div>
    ${tracks.length ? `<table class="t pl-table"><thead><tr><th class="c-n">#</th><th class="c-flow"></th><th>Title</th><th>Artist</th><th>Album</th><th class="c-len">Length</th><th class="c-bpm">BPM</th><th class="c-key">Key</th><th class="c-plays">Plays</th></tr></thead><tbody>
      ${v.items.map((it, i) => {
        const t = S.byId.get(it.track_id);
        if (!t) return "";
        const a = it.analysis, pa = i > 0 ? v.items[i - 1].analysis : null;
        return `<tr data-id="${t.id}" data-pos="${i}" draggable="true"${S.sel.has(t.id) ? ' class="sel"' : ""}><td>${i + 1}</td><td class="c-flow">${i ? flowDot(pa, a) : ""}</td><td>${esc(t.title)}</td><td>${esc(t.artist)}</td><td>${esc(t.album)}</td><td>${fmt(t.duration)}</td><td class="c-bpm">${a ? Math.round(a.bpm) : ""}</td><td class="c-key">${a ? esc(a.key) : ""}</td><td>${t.plays || ""}</td></tr>`;
      }).join("")}</tbody></table>`
      : `<div class="empty-state"><div class="es-title">Empty playlist</div><p>${v.smart ? "No songs match these rules yet." : "Drag songs here from your library, or right-click songs and choose Add to Playlist."}</p></div>`}`;
  $("pl-play").onclick = () => invoke("playlist_play", { id, start: 0, mix: false }).catch((e) => setStatus(String(e)));
  $("pl-mixplay").onclick = () => openDjGo(id);
  $("pl-mixedit").onclick = () => openMix(id);
  $("pl-reorder").onclick = () => smartReorder(id);
  $("pl-burn").onclick = () => openBurn(v.items.map((it) => it.track_id), v.name, id);
  if ($("pl-rules-btn")) $("pl-rules-btn").onclick = () => openPlaylistDialog(PL.list.find((p) => p.id === id));
  el.querySelectorAll("tr[data-pos]").forEach((tr) => {
    const pos = +tr.dataset.pos, tid = +tr.dataset.id;
    tr.onclick = (e) => clickRow(e, tid);
    tr.ondblclick = () => invoke("playlist_play", { id, start: pos, mix: false });
    tr.oncontextmenu = (e) => {
      e.preventDefault();
      if (!S.sel.has(tid)) selectIds([tid]);
      showMenu(e.clientX, e.clientY, [...S.sel], { playlist: id });
    };
    tr.ondragstart = (e) => {
      const ids = S.sel.has(tid) ? [...S.sel] : [tid];
      e.dataTransfer.setData(DRAG_TYPE, JSON.stringify(ids));
      e.dataTransfer.setData("application/x-gleam-pos", JSON.stringify(v.items.map((it, i) => (ids.includes(it.track_id) ? i : -1)).filter((x) => x >= 0)));
      e.dataTransfer.effectAllowed = "copyMove";
    };
    if (!v.smart) {
      tr.ondragover = (e) => { e.preventDefault(); tr.classList.add("drag-over"); };
      tr.ondragleave = () => tr.classList.remove("drag-over");
      tr.ondrop = async (e) => {
        e.preventDefault();
        tr.classList.remove("drag-over");
        const poss = JSON.parse(e.dataTransfer.getData("application/x-gleam-pos") || "null");
        if (poss && poss.length) await invoke("playlist_move", { id, positions: poss, to: pos });
        else {
          const ids = JSON.parse(e.dataTransfer.getData(DRAG_TYPE) || "[]");
          if (ids.length) await invoke("playlist_add", { id, ids, at: pos });
        }
      };
    }
  });
  // dropping below the last song adds at the end
  if (!v.smart) {
    el.ondragover = (e) => { if (e.dataTransfer.types.includes(DRAG_TYPE)) e.preventDefault(); };
    el.ondrop = async (e) => {
      if (e.target.closest("tr")) return;
      e.preventDefault();
      const poss = JSON.parse(e.dataTransfer.getData("application/x-gleam-pos") || "null");
      if (poss && poss.length) await invoke("playlist_move", { id, positions: poss, to: v.items.length });
      else {
        const ids = JSON.parse(e.dataTransfer.getData(DRAG_TYPE) || "[]");
        if (ids.length) await invoke("playlist_add", { id, ids, at: null });
      }
    };
  }
}

async function smartReorder(id) {
  setStatus("Smart Reorder: checking tempos and keys…");
  try {
    await invoke("playlist_smart_reorder", { id });
    setStatus("Reordered so tempo and key flow from song to song");
  } catch (e) { setStatus(String(e)); }
}

async function removeFromPlaylist(id, trackIds) {
  const v = PL.view;
  if (!v || v.id !== id) return;
  const positions = v.items.map((it, i) => (trackIds.includes(it.track_id) ? i : -1)).filter((i) => i >= 0);
  await invoke("playlist_remove", { id, positions });
}

// ------------------------------------------------------------ Mix editor
async function openMix(id) {
  $("mix").hidden = false;
  PL.mix = { id, pos: 1, view: null, waves: {}, grids: {} };
  await refreshMix();
}

async function refreshMix() {
  const m = PL.mix;
  if (!m) return;
  m.view = await invoke("playlist_get", { id: m.id });
  const v = m.view;
  $("mix-title").textContent = `Mix: ${v.name}`;
  $("mix-sub").textContent = `${plural(v.items.length, "song")}${v.smart ? " · smart playlists use automatic transitions" : ""}`;
  if (m.pos >= v.items.length) m.pos = Math.max(1, v.items.length - 1);
  const song = (it) => {
    const t = S.byId.get(it.track_id);
    const a = it.analysis;
    return `<div class="mix-song"><b>${esc(t ? t.title : "?")}</b><span class="muted small">${esc(t ? t.artist : "")}</span>
      <div class="chips">${a ? `<span class="chip">${a.bpm.toFixed(1)} BPM</span><span class="chip key">${esc(a.key)}</span><span class="chip">E ${a.energy}</span>` : `<span class="chip">not analyzed</span>`}</div></div>`;
  };
  $("mix-pairs").innerHTML = v.items.map((it, i) => {
    if (i === 0) return song(it);
    const p = it.plan || {};
    const tr = p.transition ? p.transition.preset : "";
    const prev = v.items[i - 1].analysis, a = it.analysis;
    const col = !prev || !a ? "#aaa" : keyDist(prev.key, a.key) <= 1 && tempoOk(prev.bpm, a.bpm) ? "#2e8b3a" : tempoOk(prev.bpm, a.bpm) || keyDist(prev.key, a.key) <= 2 ? "#c98a00" : "#b3261e";
    const bars = prev && p.fade ? Math.round(p.fade / (240 / prev.bpm)) : 0;
    return `<div class="mix-gap${i === m.pos ? " on" : ""}" data-pos="${i}"><span class="dot" style="background:${col}"></span>${esc(it.mix && it.mix.custom ? "Custom" : tr || "Fade")}${bars ? ` · ${bars} bars` : p.fade ? ` · ${p.fade.toFixed(0)} s` : ""}</div>${song(it)}`;
  }).join("");
  $("mix-pairs").querySelectorAll(".mix-gap").forEach((g) => (g.onclick = () => { m.pos = +g.dataset.pos; refreshMix(); }));
  drawMixEditor();
}

const KNOBS = [["low", "Lows", -30, 6, 1, "dB"], ["mid", "Mids", -30, 6, 1, "dB"], ["high", "Highs", -30, 6, 1, "dB"], ["lp", "Low-pass", 100, 20000, 0, "Hz"], ["hp", "High-pass", 20, 5000, 0, "Hz"]];

async function drawMixEditor() {
  const m = PL.mix, v = m.view, box = $("mix-edit");
  if (v.items.length < 2) { box.innerHTML = `<p class="muted">Add at least two songs to mix between them.</p>`; return; }
  const A = v.items[m.pos - 1], B = v.items[m.pos];
  const ta = S.byId.get(A.track_id), tb = S.byId.get(B.track_id);
  const p = B.plan, aa = A.analysis, ab = B.analysis;
  const set = { preset: "Auto", bars: 0, out_at: null, in_at: null, custom: null, ...B.mix };
  m.set = set;
  const beatA = aa ? 60 / aa.bpm : 0.5, barA = beatA * 4;
  const ratio = p && p.bpm_in > 0 ? p.bpm_out / p.bpm_in : 1;
  const half = aa && ab && Math.abs(Math.log2(ab.bpm / aa.bpm)) > 0.5 ? (ab.bpm > aa.bpm ? " (in half time)" : " (in double time)") : "";
  const tempoNote = p && p.bpm_in > 0
    ? `Beatmatched only during the blend: ${tb.title} is nudged ${Math.abs((ratio - 1) * 100).toFixed(1)}% to ${aa.bpm.toFixed(1)} BPM${half}, then eases back to its own tempo.`
    : aa && ab ? `Tempos too far apart to beatmatch (${aa.bpm.toFixed(0)} and ${ab.bpm.toFixed(0)} BPM): a clean blend instead.` : "Analyze both songs to see beats and beatmatch them.";
  // the close readings: every beat, phrases, singing, cue points
  for (const tid of [A.track_id, B.track_id]) {
    if (!(tid in m.grids)) {
      m.grids[tid] = null;
      invoke("mix_grid", { id: tid }).then((g) => { m.grids[tid] = g; if (PL.mix === m) { m.waves = {}; refreshMix(); } }).catch(() => {});
    }
  }
  const ga = m.grids[A.track_id], gb = m.grids[B.track_id];
  const kd = aa && ab ? keyDist(aa.key, ab.key) : 5;
  const keyNote = aa && ab ? `Keys ${aa.key} → ${ab.key}: ${kd === 0 ? "same key" : kd === 1 ? "neighbours, they blend" : kd === 2 ? "an energy lift" : "they clash, keep the blend short"}.` : "";
  const barsNow = set.bars || (p ? Math.round(p.fade / barA) : 8);
  const presetNow = set.custom ? "Custom" : set.preset || "Auto";
  const legend = `<div class="mix-legend"><span><i class="lg-bar"></i>bars</span><span><i class="lg-phrase"></i>phrases</span><span><i class="lg-vox"></i>singing${ga && ga.vocals_from === "estimated" ? " (estimated)" : ""}</span><span><i class="lg-cue"></i>cue points</span><span class="muted">Drag to move; snaps to bars (hold Alt for beats)</span></div>`;
  const why = p && p.why ? p.why : "";
  box.innerHTML = `<h3>${esc(ta.title)} <span class="muted">→</span> ${esc(tb.title)}</h3>
    ${why ? `<div class="mix-why">${why.split(" · ").map((x, k) => k === 0 ? `<b>${esc(x)}</b>` : `<span>${esc(x)}</span>`).join("")}</div>` : `<div class="mix-note">${esc(tempoNote)} ${esc(keyNote)}</div>`}
    ${ga && gb ? "" : `<div class="mix-note">Reading both songs closely (beats, phrases, singing)…</div>`}
    <div class="lanes" id="lanes">
      <div class="lane" id="lane-a"><span class="tag">${esc(ta.title)} (out)</span><canvas></canvas></div>
      <div class="lane in" id="lane-b" title="Drag to choose where the new song comes in"><span class="tag">${esc(tb.title)} (in)</span><canvas></canvas></div>
      <div class="blend" id="blend" title="Drag to move the blend"></div>
    </div>${legend}
    <div class="mix-row"><span class="lbl">Length</span><div class="seg" id="mix-bars">${[2, 4, 8, 16].map((b) => `<button data-b="${b}" class="${barsNow === b ? "on" : ""}">${b} bars</button>`).join("")}</div>
      <button class="sbtn" id="mix-preview">▶ Preview</button><button class="sbtn" id="mix-reset">Reset</button></div>
    <div class="mix-row"><span class="lbl">Style</span><div class="seg" id="mix-presets">${["Auto", "Smooth", "Bass Swap", "Vocal Blend", "Drop Swap", "Cut", "Echo Out", "Filter", "Rise", "Fade", "Custom"].map((n) => `<button data-p="${n}" class="${presetNow === n ? "on" : ""}">${n}</button>`).join("")}</div></div>
    <div id="mix-custom"></div>`;
  // presets
  box.querySelectorAll("#mix-presets button").forEach((b) => (b.onclick = async () => {
    const n = b.dataset.p;
    if (n === "Custom") {
      const base = set.custom || (p && p.transition) || (await invoke("transition_preset", { name: "Smooth" }));
      saveMix({ ...set, custom: { ...base, preset: "Custom" } });
    } else saveMix({ ...set, preset: n, custom: null });
  }));
  box.querySelectorAll("#mix-bars button").forEach((b) => (b.onclick = () => saveMix({ ...set, bars: +b.dataset.b })));
  $("mix-preview").onclick = () => invoke("playlist_preview", { id: m.id, pos: m.pos, mix: set }).catch((e) => setStatus(String(e)));
  $("mix-reset").onclick = () => saveMix({ preset: "Auto", bars: 0, out_at: null, in_at: null, custom: null });
  if (set.custom) drawCustom(set);
  if (!p) return;
  // waveforms, in the outgoing song's time
  const t0 = Math.max(0, p.out_at - barA * 4), t1 = Math.min(ta.duration, p.out_at + p.fade + barA * 4);
  const bFrom = Math.max(0, p.in_at - (p.out_at - t0) * ratio), bTo = p.in_at + (t1 - p.out_at) * ratio;
  const key = `${A.track_id}:${t0.toFixed(1)}:${t1.toFixed(1)}|${B.track_id}:${bFrom.toFixed(1)}:${bTo.toFixed(1)}`;
  if (!m.waves[key]) {
    const [wa, wb] = await Promise.all([
      invoke("waveform", { id: A.track_id, from: t0, to: t1, points: 800 }),
      invoke("waveform", { id: B.track_id, from: bFrom, to: bTo, points: 800 }),
    ]).catch(() => [null, null]);
    m.waves[key] = { wa, wb };
  }
  const { wa, wb } = m.waves[key];
  const toX = (t, w) => ((t - t0) / (t1 - t0)) * w;
  const draw = (lane, wave, beats, offset, voxes, cues) => {
    const c = lane.querySelector("canvas");
    const w = lane.clientWidth, h = lane.clientHeight, dpr = devicePixelRatio || 1;
    c.width = w * dpr; c.height = h * dpr;
    const ctx = c.getContext("2d");
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, w, h);
    // singing, as a band along the top
    for (const [x0s, x1s] of voxes || []) {
      const xa = Math.max(0, toX(x0s, w)), xb = Math.min(w, toX(x1s, w));
      ctx.fillStyle = "rgba(186,120,255,.28)";
      ctx.fillRect(xa, 0, Math.max(1, xb - xa), h);
      ctx.fillStyle = "rgba(186,120,255,.9)";
      ctx.fillRect(xa, 0, Math.max(1, xb - xa), 3);
    }
    // beat grid: phrases brightest, bars bright, beats faint
    for (const [t, isBar, isPhrase] of beats) {
      const x = toX(t, w) + (offset || 0);
      if (x < 0 || x > w) continue;
      ctx.fillStyle = isPhrase ? "rgba(255,214,90,.8)" : isBar ? "rgba(255,255,255,.35)" : "rgba(255,255,255,.1)";
      ctx.fillRect(Math.round(x), 0, isPhrase ? 2 : 1, h);
    }
    // cue points
    ctx.font = "9px system-ui, sans-serif";
    for (const [t, kind] of cues || []) {
      const x = toX(t, w);
      ctx.fillStyle = kind === "drop" ? "#ff5a5a" : kind === "outro" || kind === "intro" || kind === "start" ? "#4fd18b" : "#ffd65a";
      ctx.beginPath(); ctx.moveTo(x, h); ctx.lineTo(x - 5, h - 8); ctx.lineTo(x + 5, h - 8); ctx.fill();
      ctx.fillText(kind, x + 6, h - 2);
    }
    if (!wave) return;
    const n = wave.peaks.length;
    for (let i = 0; i < n; i++) {
      const x = (i / n) * w + (offset || 0);
      const amp = wave.peaks[i] * (h / 2 - 4);
      const lo = wave.lows[i];
      ctx.fillStyle = `rgb(${255 - lo * 120 | 0},${150 + lo * 40 | 0},${40 + lo * 180 | 0})`;
      ctx.fillRect(x, h / 2 - amp, Math.max(1, w / n), amp * 2);
    }
  };
  const gridA = [], gridB = [];
  const mapB = (tb2) => p.out_at + (tb2 - p.in_at) / ratio;
  if (ga) {
    const barSet = new Set(ga.bars.map((x) => x.toFixed(3))), ph = new Set(ga.phrases.map((k) => ga.bars[k] && ga.bars[k].toFixed(3)));
    for (const t of ga.beats) if (t >= t0 && t <= t1) gridA.push([t, barSet.has(t.toFixed(3)), ph.has(t.toFixed(3))]);
  } else if (aa) for (let t = aa.downbeat / 1000, k = 0; t < t1; t += beatA, k++) if (t >= t0) gridA.push([t, k % 4 === 0]);
  if (gb) {
    const barSet = new Set(gb.bars.map((x) => x.toFixed(3))), ph = new Set(gb.phrases.map((k) => gb.bars[k] && gb.bars[k].toFixed(3)));
    for (const t of gb.beats) if (t >= bFrom && t <= bTo) gridB.push([mapB(t), barSet.has(t.toFixed(3)), ph.has(t.toFixed(3))]);
  } else if (ab) {
    const beatB = 60 / ab.bpm;
    for (let tb2 = ab.downbeat / 1000, k = 0; tb2 < bTo; tb2 += beatB, k++) if (tb2 >= bFrom) gridB.push([mapB(tb2), k % 4 === 0]);
  }
  // singing and cue points, in the outgoing song's time
  const vox = (g, map, from, to) => g ? g.bars.map((b, k) => [map(b), map(g.bars[k + 1] || b + 2), g.vocal[k]]).filter(([x, y, v]) => v >= 0.4 && y >= from && x <= to) : [];
  const voxA = vox(ga, (t) => t, t0, t1), voxB = vox(gb, mapB, t0, t1);
  const cuesA = ga ? ga.cue_out.map((c) => [c.at, c.kind]).filter(([t]) => t >= t0 && t <= t1) : [];
  const cuesB = gb ? gb.cue_in.map((c) => [mapB(c.at), c.kind]).filter(([t]) => t >= t0 && t <= t1) : [];
  const laneA = $("lane-a"), laneB = $("lane-b");
  draw(laneA, wa, gridA, 0, voxA, cuesA);
  draw(laneB, wb, gridB, 0, voxB, cuesB);
  const blend = $("blend");
  const placeBlend = (outAt) => {
    const w = laneA.clientWidth;
    blend.style.left = toX(outAt, w) + "px";
    blend.style.width = Math.max(4, toX(outAt + p.fade, w) - toX(outAt, w)) + "px";
    blend.dataset.label = `${barsNow} bars · ${presetNow === "Auto" && p.transition ? "Auto: " + p.transition.preset : presetNow}`;
  };
  placeBlend(p.out_at);
  // drag the blend: moves where the old song starts leaving (snaps to bars)
  blend.onpointerdown = (e) => {
    blend.setPointerCapture(e.pointerId);
    const x0 = e.clientX, w = laneA.clientWidth, start = p.out_at;
    let outAt = start;
    blend.onpointermove = (ev) => {
      const dt = ((ev.clientX - x0) / w) * (t1 - t0);
      outAt = start + dt;
      const snapList = ga ? (ev.altKey ? ga.beats : ga.bars) : null;
      if (snapList) outAt = snapList.reduce((b, x) => (Math.abs(x - outAt) < Math.abs(b - outAt) ? x : b), snapList[0]);
      else if (aa) outAt = aa.downbeat / 1000 + Math.round((outAt - aa.downbeat / 1000) / barA) * barA;
      outAt = Math.max(1, Math.min(ta.duration - p.fade - 0.5, outAt));
      placeBlend(outAt);
    };
    blend.onpointerup = () => {
      blend.onpointermove = null;
      if (Math.abs(outAt - start) > 0.01) saveMix({ ...set, out_at: outAt });
    };
  };
  // drag the incoming lane: where the new song comes in (snaps to its bars)
  laneB.onpointerdown = (e) => {
    laneB.setPointerCapture(e.pointerId);
    const x0 = e.clientX, w = laneB.clientWidth, start = p.in_at;
    let inAt = start;
    const c = laneB.querySelector("canvas");
    laneB.onpointermove = (ev) => {
      const dx = ev.clientX - x0;
      inAt = start - (dx / w) * (t1 - t0) * ratio;
      const snapB = gb ? (ev.altKey ? gb.beats : gb.bars) : null;
      if (snapB) inAt = snapB.reduce((b, x) => (Math.abs(x - inAt) < Math.abs(b - inAt) ? x : b), snapB[0]);
      else if (ab) {
        const barB = 240 / ab.bpm;
        inAt = ab.downbeat / 1000 + Math.round((inAt - ab.downbeat / 1000) / barB) * barB;
      }
      inAt = Math.max(0, Math.min(tb.duration * 0.6, inAt));
      c.style.transform = `translateX(${((start - inAt) / ratio / (t1 - t0)) * w}px)`;
    };
    laneB.onpointerup = () => {
      laneB.onpointermove = null;
      c.style.transform = "";
      if (Math.abs(inAt - start) > 0.01) saveMix({ ...set, in_at: inAt });
    };
  };
}

function drawCustom(set) {
  const c = set.custom;
  const row = (side, k) => {
    const [field, label, min, max, step, unit] = KNOBS.find((x) => x[0] === k);
    // out: where the value ends up; in: where it starts
    const curve = c[side][field];
    const val = side === "out" ? curve.to : curve.from;
    const log = unit === "Hz";
    const toSlider = (x) => (log ? Math.round((Math.log(x) - Math.log(min)) / (Math.log(max) - Math.log(min)) * 1000) : x);
    return `<label class="knob"><span>${label}</span><input type="range" data-side="${side}" data-f="${field}" min="${log ? 0 : min}" max="${log ? 1000 : max}" step="${log ? 1 : step}" value="${toSlider(val)}"><b>${log ? Math.round(val) : val.toFixed(0)} ${unit}</b></label>`;
  };
  const vol = (side) => {
    const cv = c[side].vol;
    return `<label class="knob"><span>Moves over</span><input type="range" data-side="${side}" data-f="span" min="10" max="100" step="5" value="${Math.round((cv.end - cv.start) * 100)}"><b>${Math.round((cv.end - cv.start) * 100)}%</b></label>`;
  };
  $("mix-custom").innerHTML = `<div class="custom-grid">
    <fieldset><legend>Outgoing song (ends at)</legend>${vol("out")}${KNOBS.map((k) => row("out", k[0])).join("")}</fieldset>
    <fieldset><legend>Incoming song (starts at)</legend>${vol("in")}${KNOBS.map((k) => row("in", k[0])).join("")}</fieldset></div>
    <p class="mix-note">EQ and filters move across the whole blend; the outgoing song's settings are where it ends up, the incoming song's are where it starts. “Moves over” sets how much of the blend each song's volume takes to change.</p>`;
  let t = 0;
  $("mix-custom").querySelectorAll("input").forEach((inp) => (inp.oninput = () => {
    const side = inp.dataset.side, f = inp.dataset.f;
    const cc = JSON.parse(JSON.stringify(c));
    if (f === "span") {
      const span = +inp.value / 100;
      cc[side].vol = side === "out" ? { from: 1, to: 0, start: 1 - span, end: 1 } : { from: 0, to: 1, start: 0, end: span };
      inp.nextElementSibling.textContent = `${inp.value}%`;
    } else {
      const [, , min, max, , unit] = KNOBS.find((x) => x[0] === f);
      const val = unit === "Hz" ? Math.exp(Math.log(min) + (+inp.value / 1000) * (Math.log(max) - Math.log(min))) : +inp.value;
      const neutral = f === "lp" ? 20000 : f === "hp" ? 20 : 0;
      cc[side][f] = side === "out" ? { from: neutral, to: val, start: 0, end: 1 } : { from: val, to: neutral, start: 0, end: 1 };
      inp.nextElementSibling.textContent = `${unit === "Hz" ? Math.round(val) : val.toFixed(0)} ${unit}`;
    }
    set.custom = cc;
    Object.assign(c, cc);
    clearTimeout(t);
    t = setTimeout(() => saveMix({ ...set, custom: cc }, true), 300);
  }));
}

async function saveMix(set, quiet) {
  const m = PL.mix;
  if (m.view.smart) { setStatus("Smart playlists use automatic transitions. Copy the songs into a playlist of your own to edit them."); return; }
  await invoke("playlist_set_mix", { id: m.id, pos: m.pos, mix: set });
  if (!quiet) await refreshMix();
  else m.view = await invoke("playlist_get", { id: m.id });
}

function wireMix() {
  $("mix-close").onclick = () => { $("mix").hidden = true; PL.mix = null; };
  $("mix-play").onclick = async () => {
    const id = PL.mix.id;
    try { drawMixCard(await invoke("dj_mix_playlist", { id, order: "yours", first: null, talk: false })); } catch (e) { setStatus(String(e)); }
  };
  $("mix-reorder").onclick = async () => { await smartReorder(PL.mix.id); PL.mix.waves = {}; refreshMix(); };
}

// ------------------------------------------------------------ start
function initPlaylists() {
  wirePlaylistDialog();
  wireMix();
  loadPlaylists();
  listen("playlists-changed", async () => {
    await loadPlaylists();
    if (S.source.startsWith("pl:")) render();
  });
  listen("library-changed", () => loadPlaylists());
}
