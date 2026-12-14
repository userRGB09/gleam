// Gleam Media Player — Get Info, online lookups, duplicates, Encore DJ prep.
"use strict";

const IS_MAC = navigator.platform.toUpperCase().includes("MAC");
const MOD = IS_MAC ? "⌘" : "Ctrl+";
const FOLDER_APP = IS_MAC ? "Finder" : navigator.platform.toUpperCase().includes("WIN") ? "Explorer" : "Folder";
const CREDITS = "Info from MusicBrainz · Artwork from Cover Art Archive · Sound ID by AcoustID · Lyrics from LRCLIB";
const plural = (n, one, many) => `${n.toLocaleString()} ${n === 1 ? one : many || one + "s"}`;

// ------------------------------------------------------------ menu
function showMenu(x, y, ids, opts = {}) {
  const m = $("ctx");
  const one = ids.length === 1;
  const items = [
    ["Get Info", `${MOD}I`, () => openInfo(ids)],
    ["Look Up Song Info…", "", () => openInfo(ids, "lookup")],
    ["Analyze for Encore DJ", "", () => startDj(ids)],
    null,
    ["Play", "", () => playIds(ids, 0)],
    one ? ["Start Song Radio", "", () => startRadio(ids[0])] : null,
    ["Add to Playlist…", "", () => addToPlaylist(ids)],
    ["New Playlist from Selection…", "", () => openPlaylistDialog(null, ids)],
    opts.playlist && !(PL.view && PL.view.smart) ? [one ? "Remove from Playlist" : `Remove ${ids.length} Songs from Playlist`, "", () => removeFromPlaylist(opts.playlist, ids)] : null,
    one ? [`Show in ${FOLDER_APP}`, "", () => invoke("reveal", { id: ids[0] })] : null,
    [one ? "Convert…" : `Convert ${ids.length} Songs…`, "", () => openConvert(ids)],
    null,
    [one ? "Move to Trash…" : `Move ${ids.length} Songs to Trash…`, "", () => trashAsk(ids)],
  ];
  m.innerHTML = "";
  let lastSep = true;
  for (const it of items) {
    if (!it) {
      if (!lastSep) m.appendChild(document.createElement("hr"));
      lastSep = true;
      continue;
    }
    const b = document.createElement("button");
    b.setAttribute("role", "menuitem");
    b.innerHTML = `<span>${esc(it[0])}</span><span class="k">${it[1]}</span>`;
    b.onclick = () => { hideMenu(); it[2](); };
    m.appendChild(b);
    lastSep = false;
  }
  m.hidden = false;
  const r = m.getBoundingClientRect();
  m.style.left = Math.min(x, innerWidth - r.width - 6) + "px";
  m.style.top = Math.min(y, innerHeight - r.height - 6) + "px";
  m.querySelector("button")?.focus();
}
function hideMenu() { $("ctx").hidden = true; }

// ------------------------------------------------------------ confirm
function ask(title, text, yes = "OK") {
  return new Promise((res) => {
    $("cf-title").textContent = title;
    $("cf-text").textContent = text;
    $("cf-yes").textContent = yes;
    $("confirm").hidden = false;
    const done = (v) => { $("confirm").hidden = true; res(v); };
    $("cf-yes").onclick = () => done(true);
    $("cf-no").onclick = () => done(false);
  });
}

async function trashAsk(ids) {
  const what = ids.length === 1 ? `“${S.byId.get(ids[0])?.title}”` : plural(ids.length, "song");
  if (!(await ask(`Move ${what} to the Trash?`, "The files go to the Trash, so you can still get them back from there.", "Move to Trash"))) return;
  const r = await invoke("trash_tracks", { ids });
  setStatus(r.failed.length ? `Moved ${r.trashed} to the Trash. Couldn't move: ${r.failed.join(", ")}` : `Moved ${plural(r.trashed, "song")} to the Trash`);
  S.sel.clear();
}

function setStatus(text) { $("status-left").textContent = text; }

// ------------------------------------------------------------ Get Info
const I = { ids: [], tab: "summary", detail: null, prop: null, release: null, busy: false, opts: { info: true, artwork: true, lyrics: true } };

async function openInfo(ids, tab) {
  if (!ids.length) return;
  I.ids = ids;
  I.prop = null;
  I.release = null;
  I.detail = null;
  I.multi = ids.length > 1;
  I.tab = tab || (I.multi ? "info" : "summary");
  $("info").hidden = false;
  const t = S.byId.get(ids[0]);
  const album = albumOf(ids);
  $("info-title").textContent = I.multi ? (album.album || "Several songs") : t.title;
  $("info-sub").textContent = I.multi ? `${album.artist ? album.artist + " · " : ""}${plural(ids.length, "song")}` : `${t.artist} · ${fmt(t.duration)}${t.format ? " · " + t.format : ""}${t.bitrate ? " " + t.bitrate + " kbps" : ""}`;
  $("info-art").innerHTML = `<div class="ph">♪</div>`;
  artFor(ids[0], 120).then((u) => { if (u && I.ids === ids) $("info-art").innerHTML = `<img src="${u}" alt="">`; });
  if (!I.multi) {
    I.detail = await invoke("track_info", { id: ids[0] }).catch(() => null);
  }
  drawInfo();
  if (I.tab === "lookup") runLookup();
}

function albumOf(ids) {
  const ts = ids.map((id) => S.byId.get(id)).filter(Boolean);
  const same = (f) => (ts.every((t) => f(t) === f(ts[0])) ? f(ts[0]) : "");
  return { album: same((t) => t.album), artist: same((t) => artistOf(t)), genre: same((t) => t.genre), year: same((t) => t.year) };
}

function drawInfo() {
  const tabs = I.multi
    ? [["info", "Info"], ["lookup", "Look Up"]]
    : [["summary", "Summary"], ["info", "Info"], ["lookup", "Look Up"], ["lyrics", "Lyrics"], ["artwork", "Artwork"], ["dj", "DJ"]];
  $("info-tabs").innerHTML = tabs.map(([k, n]) => `<button role="tab" data-t="${k}" class="${I.tab === k ? "on" : ""}">${n}</button>`).join("");
  $("info-tabs").querySelectorAll("button").forEach((b) => (b.onclick = () => {
    I.tab = b.dataset.t;
    drawInfo();
    if (I.tab === "lookup" && !I.prop && !I.busy) runLookup();
  }));
  const body = $("info-body");
  $("info-credits").textContent = I.tab === "lookup" ? CREDITS : "";
  $("info-ok").textContent = I.tab === "lookup" ? "Apply Changes" : "OK";
  $("info-ok").disabled = I.tab === "lookup" && (!I.prop || !I.prop.release || I.busy);
  ({ summary: drawSummary, info: drawEdit, lookup: drawLookup, lyrics: drawLyrics, artwork: drawArtwork, dj: drawDj }[I.tab])(body);
}

function drawSummary(body) {
  const d = I.detail;
  if (!d) { body.innerHTML = `<div class="busy">Couldn't read this song.</div>`; return; }
  const t = d.track;
  const size = t.size > 1048576 ? `${(t.size / 1048576).toFixed(1)} MB` : `${Math.round(t.size / 1024)} KB`;
  const added = t.added ? new Date(t.added * 1000).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" }) : "";
  body.innerHTML = `<div class="summary">
    <div class="big-art">${d.art ? `<img src="${d.art}" alt="">` : `<div class="ph">♪</div>`}</div>
    <dl class="kv">
      <dt>Kind</dt><dd>${esc(t.format || "Audio file")}${t.bitrate ? ` · ${t.bitrate} kbps` : ""}</dd>
      <dt>Length</dt><dd>${fmt(t.duration)}</dd>
      <dt>Size</dt><dd>${size}</dd>
      <dt>Plays</dt><dd>${t.plays || "None yet"}</dd>
      <dt>Added</dt><dd>${added}</dd>
      <dt>MusicBrainz</dt><dd>${t.mb_recording ? "Matched" : "Not looked up yet"}</dd>
      <dt>Lyrics</dt><dd>${d.lyrics ? (d.timed_lyrics ? "Timed (works with Sing on Encore)" : "Words only") : "None"}</dd>
      <dt>File</dt><dd>${esc(d.file)}</dd>
      <dt>Where</dt><dd>${esc(d.folder)}</dd>
    </dl></div>`;
}

function editFields(vals, multi) {
  const f = (k, label, v, extra = "") => `<label class="field"><span>${label}</span><input data-k="${k}" value="${esc(v ?? "")}" ${extra}></label>`;
  if (multi) {
    return `<p class="muted" style="margin-top:0">Changes here apply to all ${plural(I.ids.length, "song")}. Leave a field empty to keep each song's own.</p>
      ${f("album", "Album", vals.album)}${f("album_artist", "Album Artist", vals.album_artist)}
      <div class="field-row">${f("genre", "Genre", vals.genre)}${f("year", "Year", vals.year || "", 'inputmode="numeric"')}</div>`;
  }
  return `${f("title", "Name", vals.title)}${f("artist", "Artist", vals.artist)}
    <div class="field-row">${f("album", "Album", vals.album)}${f("album_artist", "Album Artist", vals.album_artist)}</div>
    <div class="field-row">${f("genre", "Genre", vals.genre)}${f("year", "Year", vals.year || "", 'inputmode="numeric"')}</div>
    <div class="field-row">${f("track", "Track", vals.track || "", 'inputmode="numeric"')}${f("track_total", "of", vals.track_total || "", 'inputmode="numeric"')}
    ${f("disc", "Disc", vals.disc || "", 'inputmode="numeric"')}${f("disc_total", "of", vals.disc_total || "", 'inputmode="numeric"')}</div>`;
}

function drawEdit(body) {
  if (I.multi) {
    const a = albumOf(I.ids);
    body.innerHTML = `<div style="max-width:560px">${editFields({ album: a.album, album_artist: a.artist, genre: a.genre, year: a.year }, true)}</div>`;
  } else {
    const t = I.detail?.track || S.byId.get(I.ids[0]);
    body.innerHTML = `<div style="max-width:620px">${editFields(t, false)}</div>`;
  }
}

function readFields(root) {
  const out = {};
  root.querySelectorAll("input[data-k]").forEach((i) => (out[i.dataset.k] = i.value.trim()));
  return out;
}

const NUM = ["year", "track", "track_total", "disc", "disc_total"];
function toTags(v, base) {
  const t = { title: "", artist: "", album: "", album_artist: "", genre: "", year: 0, track: 0, track_total: 0, disc: 0, disc_total: 0, ...base };
  for (const [k, val] of Object.entries(v)) t[k] = NUM.includes(k) ? parseInt(val, 10) || 0 : val;
  return t;
}

async function saveEdit() {
  const v = readFields($("info-body"));
  if (I.multi) {
    for (const id of I.ids) await invoke("save_track_info", { id, tags: toTags(v) });
  } else {
    await invoke("save_track_info", { id: I.ids[0], tags: toTags(v) });
  }
  setStatus("Saved");
}

// ---------- Look Up
async function runLookup(releaseId) {
  I.busy = true;
  I.prop = releaseId ? I.prop : null;
  drawInfo();
  try {
    const prop = await invoke("lookup_songs", { ids: I.ids, releaseId: releaseId || null });
    if (releaseId && I.prop) prop.candidates = I.prop.candidates; // keep the list
    I.prop = prop;
    I.release = prop.release ? prop.release.id : null;
    I.opts.artwork = !!prop.cover;
  } catch (e) {
    I.prop = { candidates: [], rows: [], message: String(e) };
  }
  I.busy = false;
  if (!$("info").hidden && I.tab === "lookup") drawInfo();
}

function was(cur, now) {
  if (String(cur ?? "") === String(now ?? "") || !now) return "";
  return `<span class="was">was: ${cur ? esc(cur) : "(blank)"}</span>`;
}

function drawLookup(body) {
  if (I.busy && !I.prop) {
    body.innerHTML = `<div class="busy"><div class="spin"></div>Looking this up on MusicBrainz…</div>`;
    return;
  }
  const p = I.prop;
  if (!p) { body.innerHTML = ""; return; }
  if (!p.release) {
    body.innerHTML = `<div class="busy" style="flex-direction:column">
      <b>No match found.</b><span>${esc(p.message || "MusicBrainz doesn't seem to know these songs.")}</span>
      <span class="small">Tip: fill in the album and artist on the Info tab, then look up again.</span></div>`;
    return;
  }
  const rel = p.release;
  const rows = p.rows;
  const viaSound = p.candidates.find((c) => c.id === rel.id)?.via === "acoustid";
  // left: fields
  let left;
  if (!I.multi) {
    const r = rows[0], cur = r.current, nw = r.new;
    if (nw) {
      const fld = (k, label, a, b) => `<label class="field${String(a ?? "") !== String(b ?? "") && b ? " changed" : ""}"><span>${label}</span><input data-k="${k}" value="${esc(b || a || "")}">${was(a, b)}</label>`;
      left = `<h3>Song info</h3>${fld("title", "Name", cur.title, nw.title)}${fld("artist", "Artist", cur.artist, nw.artist)}
        ${fld("album", "Album", cur.album, nw.album)}${fld("year", "Year", cur.year || "", nw.year || "")}
        ${fld("genre", "Genre", cur.genre, nw.genre)}
        <label class="field${cur.track !== nw.track ? " changed" : ""}"><span>Track</span><input disabled value="${nw.track} of ${nw.track_total}">${was(cur.track || "", nw.track)}</label>`;
    } else {
      left = `<h3>Song info</h3><p class="muted">This song isn't on the selected album. Pick another match.</p>`;
    }
  } else {
    const fld = (k, label, a, b) => `<label class="field${String(a ?? "") !== String(b ?? "") && b ? " changed" : ""}"><span>${label}</span><input data-k="${k}" value="${esc(b || a || "")}">${was(a, b)}</label>`;
    const a = albumOf(I.ids);
    left = `<h3>Album info</h3>${fld("album", "Album", a.album, rel.title)}${fld("album_artist", "Album Artist", a.artist, rel.artist)}
      ${fld("year", "Year", a.year || "", rel.year || "")}${fld("genre", "Genre", a.genre, rel.genre)}`;
  }
  // middle: matches
  const list = p.candidates.slice(0, 6).map((c) => {
    const meta = [c.artist, c.date ? c.date.slice(0, 4) : "", c.format, c.track_count ? plural(c.track_count, "song") : "", c.country].filter(Boolean).join(" · ");
    return `<label class="match${c.id === rel.id ? " on" : ""}"><input type="radio" name="rel" value="${c.id}" ${c.id === rel.id ? "checked" : ""}>
      <span><b>${esc(c.title)}</b><span class="muted">${esc(meta)}</span></span><span class="pct${c.score >= 85 ? " hi" : ""}">${c.score}%</span></label>`;
  }).join("");
  const matched = rows.filter((r) => r.new).length;
  const badge = viaSound ? `<span class="pill">Identified by sound</span>` : p.confident ? `<span class="pill">Good match</span>` : `<span class="pill warn">Check this match</span>`;
  let mid = `<h3>Matches</h3>${badge}<div class="matches">${list}</div>`;
  if (p.message) mid += `<p class="muted small">${esc(p.message)}</p>`;
  if (I.multi) {
    mid += `<table class="rows-table"><thead><tr><th style="width:44px">#</th><th>Now</th><th>After</th></tr></thead><tbody>${rows.map((r) => r.new
      ? `<tr><td>${r.new.disc > 1 || (r.new.disc_total || 0) > 1 ? r.new.disc + "-" : ""}${r.new.track}</td><td class="old">${esc(r.current.title)}</td><td class="${r.new.title !== r.current.title ? "new" : ""}">${esc(r.new.title)}</td></tr>`
      : `<tr><td>–</td><td class="old">${esc(r.current.title)}</td><td class="nomatch">No match, left as is</td></tr>`).join("")}</tbody></table>
      <p class="muted small">${matched} of ${plural(rows.length, "song")} matched.</p>`;
  }
  // right: artwork & lyrics
  const right = `<h3>Artwork</h3><div class="cover-pick">${p.cover ? `<img src="${p.cover}" alt="Front cover">` : `<div class="none">No cover for this album on Cover Art Archive</div>`}</div>
    <div class="opts" style="margin-top:12px">
      <label><input type="checkbox" id="opt-info" ${I.opts.info ? "checked" : ""}> Update song info</label>
      <label><input type="checkbox" id="opt-art" ${I.opts.artwork && p.cover ? "checked" : ""} ${p.cover ? "" : "disabled"}> Use this cover (saved so Encore shows it)</label>
      <label><input type="checkbox" id="opt-lyr" ${I.opts.lyrics ? "checked" : ""}> Find lyrics on LRCLIB</label>
    </div>
    <p class="muted small">Timed lyrics are saved as .lrc files next to the songs, so Sing works on Encore.</p>`;
  body.innerHTML = `<div class="cols"><div>${left}</div><div>${mid}</div><div>${right}</div></div>`;
  body.querySelectorAll("input[name=rel]").forEach((r) => (r.onchange = () => runLookup(r.value)));
  $("opt-info").onchange = (e) => (I.opts.info = e.target.checked);
  $("opt-art").onchange = (e) => (I.opts.artwork = e.target.checked);
  $("opt-lyr").onchange = (e) => (I.opts.lyrics = e.target.checked);
  if (I.busy) body.insertAdjacentHTML("afterbegin", `<div class="busy" style="padding:4px 0"><div class="spin"></div>Loading that album…</div>`);
}

async function applyLookup() {
  const p = I.prop;
  if (!p || !p.release) return;
  // edits typed into the fields win over what MusicBrainz said
  const v = readFields($("info-body"));
  const rows = p.rows.map((r) => {
    if (!r.new) return r;
    const n = { ...r.new };
    for (const [k, val] of Object.entries(v)) n[k] = NUM.includes(k) ? parseInt(val, 10) || 0 : val;
    return { ...r, new: n };
  });
  I.busy = true;
  $("info-ok").disabled = true;
  $("info-body").insertAdjacentHTML("afterbegin", `<div class="busy" style="padding:4px 0"><div class="spin"></div>Saving${I.opts.lyrics ? " and finding lyrics" : ""}…</div>`);
  try {
    const r = await invoke("apply_lookup", { releaseId: p.release.id, rows, opts: I.opts });
    const bits = [`Updated ${plural(r.updated, "song")}`];
    if (r.covers) bits.push("added the cover");
    if (r.lyrics) bits.push(`found lyrics for ${r.lyrics}`);
    setStatus(bits.join(", ") + (r.errors.length ? `. Couldn't change: ${r.errors.join("; ")}` : ""));
    artCache.clear();
    closeInfo();
  } catch (e) {
    setStatus(String(e));
  }
  I.busy = false;
}

// ---------- other tabs
function drawLyrics(body) {
  const d = I.detail;
  const text = (d?.lyrics || "")
    .replace(/^\[(ar|al|ti|by|length|offset):.*\]\n?/gm, "")
    .replace(/\[\d+:\d+(\.\d+)?\]\s?/g, "");
  body.innerHTML = text
    ? `<h3>${d.timed_lyrics ? "Timed lyrics" : "Lyrics"}</h3><div class="lyrics-box">${esc(text)}</div>
       ${d.timed_lyrics ? `<p class="muted small">These are timed, so Sing on Encore can follow along.</p>` : ""}`
    : `<div class="busy" style="flex-direction:column"><b>No lyrics yet.</b><span>Look Up finds lyrics on LRCLIB.</span>
       <button class="sbtn" id="ly-go">Look Up Lyrics…</button></div>`;
  const go = $("ly-go");
  if (go) go.onclick = () => { I.tab = "lookup"; drawInfo(); runLookup(); };
}

function drawArtwork(body) {
  const d = I.detail;
  body.innerHTML = `<div class="summary"><div class="big-art">${d?.art ? `<img src="${d.art}" alt="">` : `<div class="ph">♪</div>`}</div>
    <div><h3>Album cover</h3><p class="muted">${d?.art ? "Gleam and Encore show this cover." : "This song has no cover yet."}</p>
    <button class="sbtn" id="art-go">Find Cover Online…</button></div></div>`;
  $("art-go").onclick = () => { I.tab = "lookup"; drawInfo(); runLookup(); };
}

function drawDj(body) {
  const a = I.detail?.analysis;
  if (!a) {
    body.innerHTML = `<div class="busy" style="flex-direction:column"><b>Not analyzed yet.</b>
      <span>Gleam listens to the song once to find its tempo, key and mix points for Encore DJ.</span>
      <button class="sbtn" id="dj-go">Analyze Now</button></div>`;
    $("dj-go").onclick = async () => {
      body.innerHTML = `<div class="busy"><div class="spin"></div>Listening…</div>`;
      await startDj(I.ids);
      const wait = setInterval(async () => {
        if (S.djRunning) return;
        clearInterval(wait);
        I.detail = await invoke("track_info", { id: I.ids[0] });
        if (I.tab === "dj") drawInfo();
      }, 500);
    };
    return;
  }
  const ms = (v) => fmt(v / 1000);
  body.innerHTML = `<div class="dj-stats">
      <div class="dj-stat"><div class="v">${a.bpm.toFixed(1)}</div><div class="l">BPM</div></div>
      <div class="dj-stat"><div class="v">${esc(a.key)}</div><div class="l">Key · ${esc(I.detail.key_name)}</div></div>
      <div class="dj-stat"><div class="v">${a.energy}</div><div class="l">Energy (0–100)</div><div class="meter" style="margin-top:6px"><i style="width:${a.energy}%"></i></div></div>
    </div>
    <dl class="kv" style="margin-top:16px">
      <dt>First downbeat</dt><dd>${(a.downbeat / 1000).toFixed(2)} s</dd>
      <dt>Intro ends</dt><dd>${ms(a.intro)}</dd>
      <dt>Mix out from</dt><dd>${ms(a.outro)}</dd>
    </dl>
    <p class="muted small">Keys use the Camelot wheel: songs with the same number, or one step away, mix smoothly.</p>`;
}

function closeInfo() {
  $("info").hidden = true;
  I.busy = false;
}

// ------------------------------------------------------------ fix missing
async function fixMissing() {
  if (S.fixRunning) { invoke("fix_missing_stop"); return; }
  const ok = await ask("Fix missing info?",
    "Gleam looks up every album that's missing its cover, year or genre. Sure matches are saved right away; anything Gleam isn't sure about waits in Needs Review for you. MusicBrainz allows one lookup per second, so a big library takes a while. You can keep listening.", "Start");
  if (!ok) return;
  try {
    const n = await invoke("fix_missing_start");
    if (!n) setStatus("Every album already has its info");
  } catch (e) { setStatus(String(e)); }
}

async function refreshReview() {
  S.review = await invoke("fix_review");
  $("src-review").hidden = !S.review.length;
  $("review-count").textContent = S.review.length || "";
  if (S.source === "review") render();
}

function renderReview(el) {
  const list = S.review || [];
  el.innerHTML = `<div class="pane-intro"><p>Gleam wasn't sure about these albums. Look each one up and pick the right edition.</p></div>` +
    (list.length ? list.map((r, i) => `<div class="review-item"><div><b>${esc(r.album)}</b> <span class="muted">${esc(r.artist)} · ${plural(r.ids.length, "song")}</span><div class="muted">${esc(r.message)}</div></div>
      <button class="sbtn" data-i="${i}">Look Up…</button></div>`).join("")
      : `<div class="empty-state"><div class="es-title">All done</div><p>Nothing needs checking.</p></div>`);
  el.querySelectorAll("button[data-i]").forEach((b) => (b.onclick = () => openInfo(list[+b.dataset.i].ids, "lookup")));
}

// ------------------------------------------------------------ duplicates
async function renderDupes(el) {
  el.innerHTML = `<div class="busy"><div class="spin"></div>Looking for songs that are in your library more than once…</div>`;
  let groups;
  try { groups = await invoke("find_duplicates"); } catch (e) { el.innerHTML = `<div class="busy">${esc(String(e))}</div>`; return; }
  if (S.source !== "dupes") return;
  S.dupes = groups;
  const keep = new Map(groups.map((g, i) => [i, g.keep]));
  const extra = () => groups.reduce((n, g, i) => n + g.tracks.filter((t) => t.id !== keep.get(i)).length, 0);
  const draw = () => {
    if (!groups.length) {
      el.innerHTML = `<div class="empty-state"><div class="es-title">No duplicates</div><p>Every song is in your library once.</p></div>`;
      return;
    }
    const n = extra();
    el.innerHTML = `<div class="pane-intro"><p>${plural(groups.length, "song")} ${groups.length === 1 ? "is" : "are"} in your library more than once. Gleam picked the best copy of each to keep: lossless first, then the highest quality, then the one with a cover.</p>
      <button class="obtn" id="dupe-go">Move ${plural(n, "Extra Copy", "Extra Copies")} to Trash</button></div>` +
      groups.map((g, i) => `<div class="dupe"><div class="dupe-h"><b>${esc(g.tracks[0].title)}</b><span>${esc(g.tracks[0].artist)} · ${esc(g.reason)}</span></div>
        ${g.tracks.map((t) => `<div class="dupe-row${t.id === keep.get(i) ? " keep" : ""}">
          <label><input type="radio" name="g${i}" value="${t.id}" ${t.id === keep.get(i) ? "checked" : ""}> Keep</label>
          <div><div>${esc(t.album)} <span class="muted">· ${fmt(t.duration)}${t.plays ? ` · ${plural(t.plays, "play")}` : ""}</span></div><div class="path" title="${esc(t.path)}">&lrm;${esc(t.path)}&lrm;</div></div>
          <div class="q">${esc(t.quality)}${t.has_art ? "" : ` <span class="muted">· no cover</span>`}</div>
          <div class="muted">${(t.size / 1048576).toFixed(1)} MB</div></div>`).join("")}</div>`).join("");
    el.querySelectorAll("input[type=radio]").forEach((r) => (r.onchange = () => { keep.set(+r.name.slice(1), +r.value); draw(); }));
    $("dupe-go").onclick = async () => {
      const ids = groups.flatMap((g, i) => g.tracks.filter((t) => t.id !== keep.get(i)).map((t) => t.id));
      if (!(await ask(`Move ${plural(ids.length, "extra copy", "extra copies")} to the Trash?`, "Gleam keeps the copy marked Keep in each group. The others go to the Trash, so you can still get them back.", "Move to Trash"))) return;
      const r = await invoke("trash_tracks", { ids });
      setStatus(r.failed.length ? `Moved ${r.trashed}. Couldn't move: ${r.failed.join(", ")}` : `Moved ${plural(r.trashed, "copy", "copies")} to the Trash`);
      renderDupes(el);
    };
  };
  draw();
}

// ------------------------------------------------------------ Encore DJ / Sync
async function startDj(ids) {
  try {
    const n = await invoke("dj_analyze", { ids: ids || null });
    S.djRunning = n > 0;
    if (!n) setStatus(ids && ids.length === 1 ? "Already analyzed" : "Everything is already analyzed");
  } catch (e) { setStatus(String(e)); }
  renderSync();
}

async function renderSync() {
  const total = S.tracks.length;
  const done = S.tracks.filter((t) => t.bpm > 0).length;
  if (!S.djRunning) {
    $("dj-bar").style.width = total ? `${(done / total) * 100}%` : "0";
    $("dj-count").textContent = total ? `${plural(done, "song")} of ${total.toLocaleString()} ready for Encore DJ` : "Add music to analyze it.";
    $("dj-current").textContent = "";
    $("dj-analyze").textContent = done < total ? (done ? "Analyze the Rest" : "Analyze Library") : "All Analyzed";
    $("dj-analyze").disabled = done >= total;
  } else {
    $("dj-analyze").textContent = "Stop";
    $("dj-analyze").disabled = false;
  }
  $("dev-refresh").disabled = true;
  $("dev-refresh").textContent = "Checking…";
  const devs = await invoke("encore_devices").catch(() => []);
  $("dev-refresh").disabled = false;
  $("dev-refresh").textContent = "Check Again";
  S.device = devs[0] || null;
  $("enc-row").hidden = !S.device;
  if (S.device) {
    $("dev-name").textContent = S.device.name;
    $("dev-sub").textContent = "Encore is connected.";
    $("dev-stats").innerHTML = `<span>Software: Encore</span><span>Location: ${esc(S.device.root)}</span>`;
  } else {
    $("dev-name").textContent = "No Encore connected";
    $("dev-sub").textContent = "Connect your iPod running Encore. It shows up here once your computer mounts it. If it's mounted but not found, use Choose iPod.";
    $("dev-stats").innerHTML = "";
  }
  drawSyncCard();
}

function wireFeatures() {
  // No browser menu ("Reload") on right-click: Gleam has its own menus.
  document.addEventListener("contextmenu", (e) => {
    if (!e.target.closest("input, textarea")) e.preventDefault();
  });
  document.addEventListener("click", (e) => { if (!$("ctx").contains(e.target)) hideMenu(); });
  window.addEventListener("blur", hideMenu);
  $("lib-scroll").addEventListener("scroll", hideMenu);
  $("info-cancel").onclick = closeInfo;
  $("info-ok").onclick = async () => {
    if (I.tab === "lookup") return applyLookup();
    if (I.tab === "info") await saveEdit();
    closeInfo();
  };
  $("btn-fix").onclick = fixMissing;
  $("dj-analyze").onclick = () => (S.djRunning ? invoke("dj_stop") : startDj(null));
  $("dev-refresh").onclick = renderSync;
  $("enc-prep").onclick = async () => {
    if (S.encRunning) { invoke("encore_stop"); return; }
    try {
      await invoke("encore_prepare", { root: S.device.root });
      S.encRunning = true;
      $("enc-prep").textContent = "Stop";
    } catch (e) { setStatus(String(e)); }
  };

  listen("fix-progress", (e) => {
    const p = e.payload;
    S.fixRunning = !p.finished;
    $("btn-fix").textContent = S.fixRunning ? "Stop Fixing" : "Fix Missing Info…";
    setStatus(p.finished
      ? `Fixed ${plural(p.fixed, "album")}${p.review ? `, ${p.review} to check in Needs Review` : ""}`
      : `Fixing song info… ${p.done + 1} of ${p.total}: ${p.current}`);
    if (p.finished || p.done % 5 === 0) refreshReview();
  });
  listen("dj-progress", (e) => {
    const p = e.payload;
    S.djRunning = !p.finished;
    const pct = p.total ? (p.done / p.total) * 100 : 100;
    $("dj-bar").style.width = `${pct}%`;
    $("dj-count").textContent = p.finished ? `Analyzed ${plural(p.done, "song")}` : `Analyzing ${p.done.toLocaleString()} of ${p.total.toLocaleString()}…`;
    $("dj-current").textContent = p.current || "";
    $("dj-analyze").textContent = S.djRunning ? "Stop" : "Analyze Library";
    if (p.total) setStatus(p.finished ? `Analyzed ${plural(p.done, "song")} for Encore DJ` : `Analyzing for Encore DJ… ${p.done.toLocaleString()} of ${p.total.toLocaleString()}`);
    if (p.finished) setTimeout(renderSync, 400);
  });
  listen("encore-progress", (e) => {
    const p = e.payload;
    $("enc-bar").style.width = p.total ? `${(p.done / p.total) * 100}%` : "0";
    $("enc-status").textContent = p.current ? `${p.done.toLocaleString()} of ${p.total.toLocaleString()}: ${p.current}` : "Writing…";
  });
  listen("encore-done", (e) => {
    S.encRunning = false;
    $("enc-prep").textContent = "Prepare Encore for DJ";
    const r = e.payload;
    if (!r.ok) { $("enc-status").textContent = r.error; return; }
    const x = r.report;
    $("enc-bar").style.width = "100%";
    $("enc-status").textContent = `Done: ${plural(x.songs, "song")} ready for Encore DJ (${x.analysed} analyzed now, ${x.from_library} from your library, ${x.from_cache} already done${x.failed ? `, ${x.failed} couldn't be read` : ""}).`;
  });
  refreshReview();
}
