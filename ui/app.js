// Gleam Media Player — interface logic.
"use strict";

const T = window.__TAURI__;
const invoke = (cmd, args) => T.core.invoke(cmd, args);
const listen = (ev, fn) => T.event.listen(ev, fn);
const $ = (id) => document.getElementById(id);

const S = {
  tracks: [], byId: new Map(),
  view: "list", source: "music", tab: "library", query: "",
  status: { state: "stopped" }, lastTrack: null, queue: [],
  settings: null, viz: "bars", seeking: false,
  sel: new Set(), anchor: null,
};

// ------------------------------------------------------------ helpers
function fmt(sec) {
  if (!isFinite(sec) || sec < 0) sec = 0;
  const m = Math.floor(sec / 60), s = Math.floor(sec % 60);
  return `${m}:${s.toString().padStart(2, "0")}`;
}
function esc(s) {
  return String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}
// "Daft Punk feat. Pharrell Williams" belongs under Daft Punk
function primaryArtist(a) {
  const low = (a || "").toLowerCase();
  let cut = (a || "").length;
  for (const w of [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " (feat", " [feat", " (ft", " [ft"]) {
    const i = low.indexOf(w);
    if (i >= 0) cut = Math.min(cut, i);
  }
  return (a || "").slice(0, cut).trim().replace(/,$/, "").trim();
}
const artistOf = (t) => t.album_artist || primaryArtist(t.artist);
// what a song's credit adds to its album's artist: "feat. Pharrell Williams"
function featOf(t, groupArtist) {
  if (!t.artist || t.artist === groupArtist) return "";
  if (t.artist.toLowerCase().startsWith(groupArtist.toLowerCase())) return t.artist.slice(groupArtist.length).replace(/^[\s,]*[([]?/, "").replace(/[)\]]$/, "").trim();
  return t.artist;
}
function stars(n) {
  let h = "";
  for (let i = 1; i <= 5; i++) h += `<span class="star${i <= n ? " on" : ""}">★</span>`;
  return h;
}
async function pickFolders(multiple = true) {
  try {
    const r = await invoke("plugin:dialog|open", { options: { directory: true, multiple } });
    if (!r) return [];
    return Array.isArray(r) ? r : [r];
  } catch (e) {
    console.error(e);
    return [];
  }
}

// lazy artwork
const artCache = new Map();
async function artFor(id, size) {
  const k = id + ":" + size;
  if (artCache.has(k)) return artCache.get(k);
  const p = invoke("artwork", { id, size }).catch(() => null);
  artCache.set(k, p);
  return p;
}
const artObserver = new IntersectionObserver((entries) => {
  for (const e of entries) {
    if (!e.isIntersecting) continue;
    const el = e.target;
    artObserver.unobserve(el);
    artFor(+el.dataset.art, +(el.dataset.size || 160)).then((url) => {
      if (url) {
        const img = document.createElement("img");
        img.className = el.className.replace(" ph", "");
        img.src = url;
        img.alt = "";
        el.replaceWith(img);
      }
    });
  }
}, { rootMargin: "300px" });
function coverPh(id, size = 160) {
  return `<div class="cover ph" data-art="${id}" data-size="${size}">♪</div>`;
}
function observeCovers(root) {
  root.querySelectorAll("[data-art]").forEach((el) => artObserver.observe(el));
}

// ------------------------------------------------------------ library data
async function loadTracks() {
  S.tracks = await invoke("get_tracks");
  S.byId = new Map(S.tracks.map((t) => [t.id, t]));
  const sc = $("lib-scroll"), top = sc.scrollTop;
  render();
  // stay where the reader was: draw chunks until that spot exists again
  const el = $("lib-content");
  for (let i = 0; i < 400 && el._more && sc.scrollHeight < top + sc.clientHeight; i++) if (!el._more()) break;
  sc.scrollTop = top;
  renderHome();
  renderQueue();
  updateStatusBar();
}

function visibleTracks() {
  let list = S.tracks;
  const q = S.query.trim().toLowerCase();
  if (q) {
    list = list.filter((t) =>
      (t.title + " " + t.artist + " " + t.album + " " + t.album_artist + " " + t.genre).toLowerCase().includes(q));
  }
  if (S.source === "recent") list = [...list].sort((a, b) => b.added - a.added).slice(0, 200);
  else if (S.source === "top") list = list.filter((t) => t.rating >= 4).sort((a, b) => b.rating - a.rating);
  else if (S.source === "played") list = list.filter((t) => t.plays > 0).sort((a, b) => b.plays - a.plays).slice(0, 100);
  return list;
}

function groupAlbums(list) {
  const groups = [];
  const index = new Map();
  for (const t of list) {
    const k = artistOf(t) + "\u0001" + t.album;
    let g = index.get(k);
    if (!g) {
      g = { key: k, artist: artistOf(t), album: t.album, year: t.year, genre: t.genre, tracks: [] };
      index.set(k, g);
      groups.push(g);
    }
    g.tracks.push(t);
    if (t.year > g.year) g.year = t.year;
  }
  // one album in track order, wherever its songs came from
  for (const g of groups) if (g.tracks.length > 1) g.tracks.sort((a, b) => (a.disc || 1) - (b.disc || 1) || (a.track || 0) - (b.track || 0) || a.title.localeCompare(b.title));
  return groups;
}

// ------------------------------------------------------------ rendering
const SOURCE_NAMES = { music: "All Music", recent: "Recently Added", top: "Top Rated", played: "Most Played", dupes: "Duplicates", review: "Needs Review" };

// Big libraries: draw a chunk, then the next one when the reader scrolls
// near the end. Drawing 20,000 rows at once freezes the window.
function renderChunked(el, items, htmlOf, perChunk, after) {
  if (el._chunkObs) el._chunkObs.disconnect();
  el.innerHTML = "";
  let i = 0;
  const sentinel = document.createElement("div");
  sentinel.className = "chunk-sentinel";
  const more = () => {
    if (i >= items.length) return false;
    const box = document.createElement("div");
    box.innerHTML = items.slice(i, i + perChunk).map(htmlOf).join("");
    i += perChunk;
    el.insertBefore(box, sentinel);
    after(box);
    if (i >= items.length) { obs.disconnect(); sentinel.remove(); }
    return i < items.length;
  };
  el._more = more;
  const obs = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting)) more(); }, { rootMargin: "1200px" });
  el._chunkObs = obs;
  el.appendChild(sentinel);
  more();
  if (i < items.length) obs.observe(sentinel);
}

function render() {
  const list = visibleTracks();
  const el = $("lib-content");
  $("crumb").innerHTML = `Library <b>›</b> Music <b>›</b> <strong>${esc(SOURCE_NAMES[S.source] || "All Music")}</strong>`;
  S.visible = list;
  updateStatusBar();
  if (S.source.startsWith("pl:")) return renderPlaylist(el);
  if (S.source.startsWith("sound:")) return renderSoundSearch(el);
  if (S.source === "moodmap") return renderMoodMap(el);
  if (S.source === "videos") return renderVideos(el);
  if (S.source === "rewind") return renderRewind(el);
  if (S.source === "mixtape") return renderMixtape(el);
  if (S.source === "radio") return renderRadio(el);
  if (S.source === "dupes") return renderDupes(el);
  if (S.source === "review") return renderReview(el);

  if (!S.tracks.length) {
    const organize = (S.settings || {}).mode !== "watch";
    el.innerHTML = organize
      ? `<div class="empty-state"><div class="es-title">Add your music</div>
      <p>Drag songs or folders onto this window, or click Add Music. Gleam copies them into your Gleam Media folder and sorts them by artist and album.</p>
      <button class="obtn" id="es-add">Add Music…</button></div>`
      : `<div class="empty-state"><div class="es-title">Add your music</div>
      <p>Gleam watches your music folders and shows everything here. Choose the folders where your music lives.</p>
      <button class="obtn" id="es-add">Choose Music Folders…</button></div>`;
    $("es-add").onclick = organize ? () => S.addMusic() : openSettings;
    return;
  }
  if (!list.length) {
    el.innerHTML = `<div class="empty-state"><div class="es-title">Nothing here yet</div><p>No songs match.</p></div>`;
    return;
  }

  const afterChunk = (box) => {
    observeCovers(box);
    bindRows(box);
    box.querySelectorAll(".group-info[data-ids]").forEach((gi) => {
      const ids = () => gi.dataset.ids.split(",").map(Number);
      gi.oncontextmenu = (e) => { e.preventDefault(); selectIds(ids()); showMenu(e.clientX, e.clientY, ids()); };
      gi.onclick = () => selectIds(ids());
    });
    markPlaying();
  };
  if (S.view === "gaze" && S.tracks.length) {
    renderGaze(el, list);
  } else if (S.view === "grid") {
    const groups = groupAlbums(list);
    renderChunked(el, groups.map((g, i) => [g, i]), ([g, i]) => `
      <div class="tile" data-g="${i}" title="${esc(g.album)}">${coverPh(g.tracks[0].id, 300)}
        <div class="tt">${esc(g.album)}</div><div class="ta">${esc(g.artist)}</div></div>`, 60, (box) => {
      box.className = "album-grid";
      box.querySelectorAll(".tile").forEach((tile) => {
        const ids = () => groups[+tile.dataset.g].tracks.map((t) => t.id);
        tile.ondblclick = () => playIds(ids(), 0);
        tile.oncontextmenu = (e) => { e.preventDefault(); S.sel = new Set(ids()); showMenu(e.clientX, e.clientY, ids()); };
      });
      observeCovers(box);
    });
  } else if (S.source === "music" && !S.query) {
    // One block per album; a very long album is split so no block is huge.
    const blocks = [];
    let lastArtist = null;
    for (const g of groupAlbums(list)) {
      for (let k = 0; k < g.tracks.length; k += 300) {
        blocks.push({ g, tracks: g.tracks.slice(k, k + 300), first: k === 0, head: k === 0 && g.artist !== lastArtist });
      }
      lastArtist = g.artist;
    }
    renderChunked(el, blocks, (b) => {
      const head = b.head ? `<div class="group-h">${esc(b.g.artist)}</div>` : "";
      const info = b.first
        ? `${coverPh(b.tracks[0].id)}<div><b>${esc(b.g.album)}</b><br>${esc(b.g.artist)}<br><span class="muted">${esc(b.g.genre)}${b.g.year ? "<br>" + b.g.year : ""}</span></div>`
        : "";
      return `<div class="group">${head}<div class="group-b"><div class="group-info" data-ids="${b.g.tracks.map((t) => t.id).join(",")}">${info}</div>${trackTable(b.tracks, false, 0, b.g.artist)}</div></div>`;
    }, 30, afterChunk);
  } else {
    const slices = [];
    for (let k = 0; k < list.length; k += 300) slices.push(list.slice(k, k + 300));
    renderChunked(el, slices.map((sl, n) => [sl, n * 300]), ([sl, off]) => trackTable(sl, true, off), 1, afterChunk);
  }
}

function trackTable(tracks, flat, offset = 0, groupArtist = "") {
  const dj = `<th class="c-bpm">BPM</th><th class="c-key">Key</th>`;
  const head = flat
    ? `<tr><th class="c-n">#</th><th>Title</th><th>Artist</th><th>Album</th><th class="c-len">Length</th>${dj}<th class="c-rate">Rating</th><th class="c-plays">Plays</th></tr>`
    : `<tr><th class="c-n">#</th><th>Title</th><th class="c-len">Length</th>${dj}<th class="c-rate">Rating</th><th class="c-plays">Plays</th></tr>`;
  const djc = (t) => `<td class="c-bpm">${t.bpm ? Math.round(t.bpm) : ""}</td><td class="c-key">${esc(t.key)}</td>`;
  const sel = (t) => (S.sel.has(t.id) ? ` class="sel"` : "");
  const rows = tracks.map((t, i) => flat
    ? `<tr data-id="${t.id}"${sel(t)} draggable="true"><td>${offset + i + 1}</td><td>${esc(t.title)}</td><td>${esc(t.artist)}</td><td>${esc(t.album)}</td><td>${fmt(t.duration)}</td>${djc(t)}<td>${stars(t.rating)}</td><td>${t.plays || ""}</td></tr>`
    : `<tr data-id="${t.id}"${sel(t)} draggable="true"><td>${t.track || ""}</td><td>${esc(t.title)}${(() => { const f = featOf(t, groupArtist); return f ? ` <span class="feat">${esc(f)}</span>` : ""; })()}</td><td>${fmt(t.duration)}</td>${djc(t)}<td>${stars(t.rating)}</td><td>${t.plays || ""}</td></tr>`).join("");
  return `<table class="t"><thead>${head}</thead><tbody>${rows}</tbody></table>`;
}

function selectIds(ids) {
  S.sel = new Set(ids);
  S.anchor = ids[0] ?? null;
  paintSelection();
}
function paintSelection() {
  document.querySelectorAll("#lib-content tr[data-id]").forEach((r) => r.classList.toggle("sel", S.sel.has(+r.dataset.id)));
  updateStatusBar();
}
function clickRow(e, id) {
  const order = S.visible.map((t) => t.id);
  if (e.shiftKey && S.anchor != null) {
    const a = order.indexOf(S.anchor), b = order.indexOf(id);
    if (a >= 0 && b >= 0) S.sel = new Set(order.slice(Math.min(a, b), Math.max(a, b) + 1));
  } else if (e.metaKey || e.ctrlKey) {
    S.sel.has(id) ? S.sel.delete(id) : S.sel.add(id);
    S.anchor = id;
  } else {
    S.sel = new Set([id]);
    S.anchor = id;
  }
  paintSelection();
}

function bindRows(root) {
  root.querySelectorAll("tr[data-id]").forEach((tr) => {
    tr.onclick = (e) => clickRow(e, +tr.dataset.id);
    tr.oncontextmenu = (e) => {
      e.preventDefault();
      const id = +tr.dataset.id;
      if (!S.sel.has(id)) { S.sel = new Set([id]); S.anchor = id; paintSelection(); }
      showMenu(e.clientX, e.clientY, [...S.sel]);
    };
    tr.ondblclick = () => {
      const ids = S.visible.map((t) => t.id);
      playIds(ids, ids.indexOf(+tr.dataset.id));
    };
    tr.ondragstart = (e) => {
      const id = +tr.dataset.id;
      const ids = S.sel.has(id) ? [...S.sel] : [id];
      e.dataTransfer.setData("application/x-gleam-ids", JSON.stringify(ids));
      e.dataTransfer.effectAllowed = "copy";
    };
  });
}

function markPlaying() {
  const id = S.status.track_id;
  document.querySelectorAll("tr.playing").forEach((r) => r.classList.remove("playing"));
  if (id != null) document.querySelectorAll(`tr[data-id="${id}"]`).forEach((r) => r.classList.add("playing"));
  document.querySelectorAll("#queue li.playing").forEach((li) => li.classList.remove("playing"));
  if (id != null) document.querySelector(`#queue li[data-i="${S.status.index}"]`)?.classList.add("playing");
}

function renderHome() {
  const albums = groupAlbums([...S.tracks].sort((a, b) => b.added - a.added)).slice(0, 12);
  $("home-recent").innerHTML = albums.map((g) => `<div class="tile">${coverPh(g.tracks[0].id, 220)}
    <div class="tt">${esc(g.album)}</div><div class="ta">${esc(g.artist)}</div></div>`).join("");
  $("home-recent").querySelectorAll(".tile").forEach((tile, i) => {
    tile.ondblclick = () => playIds(albums[i].tracks.map((t) => t.id), 0);
  });
  observeCovers($("home-recent"));
  const top = [...S.tracks].filter((t) => t.plays > 0).sort((a, b) => b.plays - a.plays).slice(0, 8);
  $("home-top").innerHTML = top.length
    ? top.map((t) => `<li><span><b>${esc(t.title)}</b><br><span class="muted">${esc(t.artist)}</span></span></li>`).join("")
    : `<li class="muted" style="list-style:none">Play some music and your favorites show up here.</li>`;
  const nAlbums = groupAlbums(S.tracks).length;
  $("hero-title").textContent = S.tracks.length ? "Your Library" : "Welcome to Gleam";
  $("hero-sub").textContent = S.tracks.length
    ? `${S.tracks.length.toLocaleString()} songs across ${nAlbums.toLocaleString()} albums.`
    : "Choose your music folders to get started.";
}

async function renderQueue() {
  S.queue = await invoke("queue");
  let total = 0;
  for (const id of S.queue) { const t = S.byId.get(id); if (t) total += t.duration; }
  renderChunked($("queue"), S.queue.map((id, i) => [id, i]), ([id, i]) => {
    const t = S.byId.get(id);
    return t ? `<li data-i="${i}"><span>${esc(t.title)}<br><span class="qa">${esc(t.artist)}</span></span><span class="qa">${fmt(t.duration)}</span></li>` : "";
  }, 200, (box) => {
    box.querySelectorAll("li").forEach((li) => (li.ondblclick = () => playIds(S.queue, +li.dataset.i)));
    markPlaying();
  });
  $("queue-total").textContent = S.queue.length ? `${S.queue.length.toLocaleString()} song${S.queue.length === 1 ? "" : "s"} · ${fmtLong(total)}` : "Double-click a song to start playing.";
}

function fmtLong(sec) {
  return sec >= 86400 ? `${(sec / 86400).toFixed(1)} days` : sec >= 3600 ? `${(sec / 3600).toFixed(1)} hours` : fmt(sec);
}

// "1,892 songs, 5.6 days, 38.21 GB": the selection when there is one (like
// iTunes), otherwise what's showing
function updateStatusBar() {
  const sel = S.sel && S.sel.size > 1 ? [...S.sel].map((id) => S.byId.get(id)).filter(Boolean) : null;
  const list = sel || (S.visible && S.visible.length && S.source !== "music" ? S.visible : S.tracks);
  const secs = list.reduce((a, t) => a + t.duration, 0);
  const bytes = list.reduce((a, t) => a + (t.size || 0), 0);
  const days = secs / 86400;
  const len = days >= 1 ? `${days.toFixed(1)} days` : secs >= 3600 ? `${(secs / 3600).toFixed(1)} hours` : `${Math.round(secs / 60)} minutes`;
  const size = bytes >= 1e9 ? `${(bytes / 1e9).toFixed(2)} GB` : bytes >= 1e6 ? `${(bytes / 1e6).toFixed(1)} MB` : `${Math.round(bytes / 1e3)} KB`;
  $("status-mid").textContent = `${sel ? "Selected: " : ""}${list.length.toLocaleString()} ${list.length === 1 ? "song" : "songs"}, ${len}, ${size}`;
}

// ------------------------------------------------------------ playback
async function playIds(ids, start) {
  if (!ids.length) return;
  try {
    await invoke("play", { ids, start: Math.max(0, start) });
  } catch (e) {
    $("status-left").textContent = String(e);
  }
  setTimeout(renderQueue, 150);
}

async function pollStatus() {
  if (S.polling) return;
  S.polling = true;
  try {
    const st = await invoke("status");
    S.status = st;
    S.clock = { pos: st.position, at: performance.now(), playing: st.state === "playing", speed: (st.sing && st.sing.speed) || 1 };
    const t = st.track_id != null ? S.byId.get(st.track_id) : null;
    // SVG elements have no .hidden property, so set the attribute itself
    $("ico-play").toggleAttribute("hidden", st.state === "playing");
    $("ico-pause").toggleAttribute("hidden", st.state !== "playing");
    $("btn-play").setAttribute("aria-label", st.state === "playing" ? "Pause" : "Play");
    if (t) {
      $("lcd-title").textContent = t.title;
      $("lcd-sub").textContent = `${t.artist} — ${t.album}`;
      $("lcd-pos").textContent = fmt(st.position);
      $("lcd-left").textContent = "-" + fmt(Math.max(0, (st.duration || t.duration) - st.position));
      if (!S.seeking) $("seek").value = st.duration ? Math.round((st.position / st.duration) * 1000) : 0;
    }
    if (st.error) $("status-left").textContent = st.error;
    mixTick(st);
    if (st.track_id !== S.lastTrack) {
      S.lastTrack = st.track_id;
      onTrackChanged(t);
    }
  } catch (e) { /* the next poll tries again */ }
  S.polling = false;
}

async function onTrackChanged(t) {
  markPlaying();
  liveTrackChanged(t);
  musicTrackChanged(t);
  discoverTrackChanged(t);
  onlineTrackChanged(t);
  if (!t) return;
  loadLyrics(t);
  updateFsInfo(t);
  $("np-title").textContent = t.title;
  $("np-artist").textContent = t.artist;
  $("np-meta").textContent = [t.album, t.year || "", t.genre].filter(Boolean).join(" · ");
  renderStars(t);
  const big = await artFor(t.id, 600);
  const small = await artFor(t.id, 300);
  $("np-art").hidden = !big;
  $("np-art-empty").hidden = !!big;
  if (big) {
    $("np-art").src = big;
    $("np-reflect").style.backgroundImage = `url(${big})`;
  } else {
    $("np-reflect").style.backgroundImage = "";
  }
  $("side-art").hidden = !small;
  $("side-art-empty").hidden = !!small;
  $("side-art-empty").textContent = "♪";
  if (small) $("side-art").src = small;
}

function renderStars(t) {
  const box = $("np-stars");
  box.innerHTML = "";
  for (let i = 1; i <= 5; i++) {
    const b = document.createElement("button");
    b.textContent = "★";
    b.className = i <= t.rating ? "on" : "";
    b.setAttribute("aria-label", `${i} star${i > 1 ? "s" : ""}`);
    b.onclick = async () => {
      const n = t.rating === i ? 0 : i;
      await invoke("set_rating", { id: t.id, stars: n });
      t.rating = n;
      renderStars(t);
      render();
    };
    box.appendChild(b);
  }
}

// ------------------------------------------------------------ visualizers
const viz = { canvas: null, ctx: null, prev: [], peaks: [], level: 0, angle: 0, last: 0 };

function vizLoop(ts) {
  requestAnimationFrame(vizLoop);
  const fs = !$("fs").hidden;
  if (S.tab !== "nowplaying" && !fs) return;
  tickLyrics();
  if (ts - viz.last < (fs ? 16 : 33)) return; // 60 fps full screen, 30 otherwise
  viz.last = ts;
  const playing = S.status.state === "playing";
  const fetch = playing && !viz.busy ? (viz.busy = true, invoke("viz", { bands: 64 })) : Promise.resolve(null);
  fetch.then((f) => {
    viz.busy = false;
    if (f) f.beat = detectBeat(f.level, ts);
    if (framed(S.viz)) return feedPlugin(f, ts);
    const c = fs ? $("fs-canvas") : viz.canvas;
    const w = c.clientWidth, h = c.clientHeight;
    if (!w || !h) return;
    const dpr = window.devicePixelRatio || 1;
    if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
      c.width = Math.round(w * dpr);
      c.height = Math.round(h * dpr);
    }
    drawViz(c.getContext("2d"), f, w, h, dpr);
  }).catch(() => { viz.busy = false; });
}

// a simple beat flag for visualizers: loudness well above its recent average
function detectBeat(level, ts) {
  viz.avg = (viz.avg ?? level) * 0.95 + level * 0.05;
  if (level > viz.avg * 1.3 && level > 0.06 && ts - (viz.lastBeat || 0) > 260) {
    viz.lastBeat = ts;
    return true;
  }
  return false;
}

function vizColors() {
  const cs = getComputedStyle(document.documentElement);
  return { o: cs.getPropertyValue("--orange").trim(), hi: cs.getPropertyValue("--orange-hi").trim() };
}

function drawViz(ctx, frame, w, h, dpr) {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const n = 48;
  // 64 bands come in; the built-in looks use 48 of them (up to ~11 kHz)
  const target = frame ? frame.bands.slice(0, n) : new Array(n).fill(0);
  for (let i = 0; i < n; i++) {
    const p = viz.prev[i] || 0;
    const v = target[i] || 0;
    viz.prev[i] = v > p ? p + (v - p) * 0.6 : p * 0.85; // fast attack, slow fall
    viz.peaks[i] = Math.max((viz.peaks[i] || 0) - 0.012, viz.prev[i]);
  }
  viz.level = frame ? viz.level * 0.7 + frame.level * 0.3 : viz.level * 0.9;
  const { o, hi } = vizColors();

  if (S.viz === "wave") {
    const wave = frame ? frame.wave : [];
    ctx.lineWidth = 2.5;
    ctx.strokeStyle = o;
    ctx.shadowColor = hi;
    ctx.shadowBlur = 12;
    ctx.beginPath();
    for (let i = 0; i < wave.length; i++) {
      const x = (i / (wave.length - 1)) * w;
      const y = h / 2 + (wave[i] || 0) * h * 0.42;
      i ? ctx.lineTo(x, y) : ctx.moveTo(x, y);
    }
    ctx.stroke();
    ctx.shadowBlur = 0;
    return;
  }

  if (S.viz === "sunrays") {
    const cx = w / 2, cy = h * 0.98;
    viz.angle += 0.002 + viz.level * 0.01;
    const R = Math.min(w * 0.55, h * 1.6);
    for (let i = 0; i < n; i++) {
      const a = Math.PI + (i + 0.5) / n * Math.PI + Math.sin(viz.angle + i) * 0.01;
      const len = R * (0.25 + viz.prev[i] * 0.85);
      const g = ctx.createLinearGradient(cx, cy, cx + Math.cos(a) * len, cy + Math.sin(a) * len);
      g.addColorStop(0, hi);
      g.addColorStop(1, "rgba(247,147,30,0)");
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.lineTo(cx + Math.cos(a - 0.025) * len, cy + Math.sin(a - 0.025) * len);
      ctx.lineTo(cx + Math.cos(a + 0.025) * len, cy + Math.sin(a + 0.025) * len);
      ctx.closePath();
      ctx.fill();
    }
    const sr = 30 + viz.level * 60;
    const sg = ctx.createRadialGradient(cx, cy, 0, cx, cy, sr * 2.2);
    sg.addColorStop(0, "rgba(255,230,190,.95)");
    sg.addColorStop(0.4, hi);
    sg.addColorStop(1, "rgba(247,147,30,0)");
    ctx.fillStyle = sg;
    ctx.beginPath();
    ctx.arc(cx, cy, sr * 2.2, 0, Math.PI * 2);
    ctx.fill();
    return;
  }

  // bars (default), with a soft reflection
  const gap = 3;
  const bw = (w - gap * (n - 1)) / n;
  const base = h * 0.78;
  for (let i = 0; i < n; i++) {
    const x = i * (bw + gap);
    const bh = Math.max(2, viz.prev[i] * base * 0.95);
    const g = ctx.createLinearGradient(0, base - bh, 0, base);
    g.addColorStop(0, hi);
    g.addColorStop(1, o);
    ctx.fillStyle = g;
    ctx.fillRect(x, base - bh, bw, bh);
    ctx.fillStyle = o;
    ctx.fillRect(x, base - viz.peaks[i] * base * 0.95 - 4, bw, 2);
    ctx.globalAlpha = 0.18;
    ctx.fillRect(x, base + 2, bw, Math.min(bh * 0.35, h - base - 2));
    ctx.globalAlpha = 1;
  }
}

// ------------------------------------------------------------ navigation
function showTab(tab) {
  S.tab = tab;
  document.querySelectorAll(".tab").forEach((b) => b.classList.toggle("on", b.dataset.tab === tab));
  for (const v of ["home", "library", "nowplaying", "sync", "social", "store"]) $("v-" + v).hidden = v !== tab;
  if (tab === "social") renderSocial();
  if (tab === "store") renderStore();
  document.querySelectorAll(".src").forEach((b) => {
    const s = b.dataset.src;
    b.classList.toggle("on", (tab === "library" && s === S.source) || (tab !== "library" && s === tab));
  });
}

function showSource(src) {
  if (src === "home" || src === "sync") { showTab(src); if (src === "sync") renderSync(); return; }
  S.source = src;
  showTab("library");
  render();
}

// ------------------------------------------------------------ settings
let draft = null;
async function openSettings() {
  draft = JSON.parse(JSON.stringify(S.settings || (await invoke("get_settings"))));
  fillSettings();
  $("settings").hidden = false;
}
function fillSettings() {
  $("set-folders").innerHTML = draft.folders.map((f, i) =>
    `<li><span title="${esc(f)}">${esc(f)}</span><button class="sbtn" data-rm="${i}">Remove</button></li>`).join("")
    || `<li><span class="muted">No folders yet</span></li>`;
  $("set-folders").querySelectorAll("[data-rm]").forEach((b) => (b.onclick = () => {
    draft.folders.splice(+b.dataset.rm, 1);
    fillSettings();
  }));
  document.querySelectorAll('input[name=mode]').forEach((r) => {
    r.checked = r.value === draft.mode;
    r.onchange = () => {
      draft.mode = r.value;
      // The Gleam Media folder is the whole library in organize mode.
      if (draft.mode === "organize") draft.folders = [draft.organize_folder];
      fillSettings();
    };
  });
  $("watch-box").hidden = draft.mode !== "watch";
  $("org-row").style.opacity = draft.mode === "organize" ? 1 : 0.45;
  document.querySelectorAll('input[name=skin]').forEach((r) => (r.checked = r.value === draft.skin));
  $("set-org-folder").textContent = draft.organize_folder;
  $("set-acoustid").value = draft.acoustid_user_key || "";
  $("set-discogs").value = draft.discogs_token || "";
  $("set-genius").value = draft.genius_token || "";
  $("set-findvid").checked = draft.find_videos !== false;
  $("set-xf").value = draft.crossfade || 0;
  $("set-xf-v").textContent = draft.crossfade ? `${draft.crossfade} s` : "Off";
  $("set-xf").oninput = (e) => { draft.crossfade = +e.target.value; $("set-xf-v").textContent = draft.crossfade ? `${draft.crossfade} s` : "Off"; };
  $("set-savelyr").checked = draft.save_lyrics !== false;
  $("set-savelyr").onchange = (e) => (draft.save_lyrics = e.target.checked);
  fillDjSettings();
}
function applySkin(skin) {
  document.documentElement.dataset.skin = skin === "sunmetal" ? "sunmetal" : "classic";
}

// ------------------------------------------------------------ wiring
function wire() {
  $("btn-play").onclick = () => invoke("transport", { action: "toggle" });
  $("btn-next").onclick = () => invoke("transport", { action: "next" });
  $("btn-prev").onclick = () => invoke("transport", { action: "prev" });
  $("volume").oninput = (e) => invoke("set_volume", { volume: e.target.value / 100 });
  $("seek").onpointerdown = () => (S.seeking = true);
  $("seek").onchange = (e) => {
    const d = S.status.duration || 0;
    invoke("seek", { secs: (e.target.value / 1000) * d });
    setTimeout(() => (S.seeking = false), 300);
  };
  const setView = (v) => { S.view = v; ["list", "grid", "gaze"].forEach((k) => $("view-" + k).classList.toggle("on", k === v)); if (!["music"].includes(S.source) && v !== "list") S.source = "music"; showTab("library"); render(); };
  $("view-list").onclick = () => setView("list");
  $("view-grid").onclick = () => setView("grid");
  $("view-gaze").onclick = () => setView("gaze");
  $("sound-q").onclick = () => {
    const q = $("search").value.trim();
    if (!q) { $("search").placeholder = "Describe a sound: chill, rainy night synth…"; $("search").focus(); $("sound-q").setAttribute("aria-pressed", "true"); return; }
    showSource("sound:" + q);
  };
  $("search").addEventListener("keydown", (e) => { if (e.key === "Enter" && $("sound-q").getAttribute("aria-pressed") === "true" && $("search").value.trim()) showSource("sound:" + $("search").value.trim()); });
  let qt;
  $("search").oninput = (e) => {
    clearTimeout(qt);
    qt = setTimeout(() => { S.query = e.target.value; if (S.tab !== "library") showTab("library"); render(); }, 180);
  };
  document.querySelectorAll(".tab").forEach((b) => (b.onclick = () => { showTab(b.dataset.tab); if (b.dataset.tab === "sync") renderSync(); }));
  document.querySelectorAll(".src").forEach((b) => (b.onclick = () => showSource(b.dataset.src)));
  document.querySelectorAll("[data-goto]").forEach((b) => (b.onclick = () => showSource(b.dataset.goto)));

  const addMusic = async () => {
    const paths = await pickFolders(true);
    if (paths.length) {
      await invoke("add_music", { paths });
    }
  };
  S.addMusic = addMusic;
  $("btn-add").onclick = addMusic;
  $("ql-add").onclick = addMusic;
  $("btn-rescan").onclick = () => invoke("rescan");
  $("ql-settings").onclick = openSettings;
  $("btn-settings").onclick = openSettings;
  const shuffle = () => {
    const ids = S.tracks.map((t) => t.id);
    for (let i = ids.length - 1; i > 0; i--) { const j = Math.floor(Math.random() * (i + 1)); [ids[i], ids[j]] = [ids[j], ids[i]]; }
    playIds(ids, 0);
  };
  $("hero-play").onclick = shuffle;
  $("ql-shuffle").onclick = shuffle;

  $("set-add-folder").onclick = async () => {
    for (const p of await pickFolders(true)) if (!draft.folders.includes(p)) draft.folders.push(p);
    fillSettings();
  };
  $("set-org-change").onclick = async () => {
    const [p] = await pickFolders(false);
    if (p) {
      draft.organize_folder = p;
      if (draft.mode === "organize") draft.folders = [p];
      fillSettings();
    }
  };
  document.querySelectorAll('input[name=skin]').forEach((r) => (r.onchange = () => { draft.skin = r.value; draft.theme = null; applyTheme(null); applySkin(r.value); }));
  $("set-cancel").onclick = () => { $("settings").hidden = true; applySkin(S.settings.skin); if (S.settings.theme) applyTheme(S.settings.theme); };
  $("set-save").onclick = async () => {
    draft.acoustid_user_key = $("set-acoustid").value.trim();
    draft.discogs_token = $("set-discogs").value.trim();
    draft.genius_token = $("set-genius").value.trim();
    draft.find_videos = $("set-findvid").checked;
    await invoke("save_settings", { settings: draft });
    S.settings = draft;
    $("settings").hidden = true;
  };

  document.addEventListener("keydown", (e) => {
    if (e.target.tagName === "INPUT" || e.target.tagName === "TEXTAREA") return;
    if (!$("fs").hidden && e.key === "Escape") { exitFullScreen(); return; }
    if (e.key === "Escape") { hideMenu(); }
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "i" && S.sel.size) { e.preventDefault(); openInfo([...S.sel]); return; }
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "a" && S.tab === "library") { e.preventDefault(); selectIds(S.visible.map((t) => t.id)); return; }
    if (!$("info").hidden || !$("settings").hidden) return;
    if (e.code === "Space") { e.preventDefault(); invoke("transport", { action: "toggle" }); }
    else if (e.code === "ArrowRight" && (e.metaKey || e.ctrlKey)) invoke("transport", { action: "next" });
    else if (e.code === "ArrowLeft" && (e.metaKey || e.ctrlKey)) invoke("transport", { action: "prev" });
  });
}

async function main() {
  window.onerror = (m, src, l) => invoke("js_log", { msg: `ERR ${m} @${l}` });
  window.onunhandledrejection = (e) => invoke("js_log", { msg: `REJ ${e.reason}` });
  wire();
  viz.canvas = $("viz");
  viz.ctx = viz.canvas.getContext("2d");
  S.settings = await invoke("get_settings");
  applySkin(S.settings.skin);
  $("volume").value = Math.round((S.settings.volume ?? 0.8) * 100);
  await initNowPlaying();
  initPlaylists();
  initEffects();
  initThemes();
  initMenus();
  initLive();
  initMusic();
  initDiscover();
  initEncore();
  initOnline();
  initDjMix();
  initVidPick();
  initRadio();
  $("btn-mini").onclick = () => invoke("show_mini", { show: true });
  showTab("library");

  listen("scan-progress", (e) => {
    $("status-mid").textContent = `Looking for music… ${e.payload.toLocaleString()} files checked`;
  });
  listen("library-changed", (e) => {
    const r = e.payload || {};
    const parts = [];
    if (r.added) parts.push(`${r.added} added`);
    if (r.removed) parts.push(`${r.removed} removed`);
    if (parts.length) $("status-left").textContent = parts.join(", ");
    loadTracks();
  });
  listen("track-changed", () => setTimeout(renderQueue, 50));
  listen("import-progress", (e) => {
    const [done, total] = e.payload;
    $("status-left").textContent = done < total
      ? `Copying to Gleam Media… ${done.toLocaleString()} of ${total.toLocaleString()}`
      : `Copied ${total.toLocaleString()} song${total === 1 ? "" : "s"}`;
  });
  // Drag songs or folders onto the window to add them, like iTunes.
  listen("tauri://drag-enter", () => document.body.classList.add("drop-glow"));
  listen("tauri://drag-leave", () => document.body.classList.remove("drop-glow"));
  listen("tauri://drag-drop", (e) => {
    document.body.classList.remove("drop-glow");
    const paths = (e.payload && e.payload.paths) || [];
    // an image dropped on Get Info's Artwork tab is the new cover
    const img = paths.find((p) => /\.(jpe?g|png|webp|gif|bmp)$/i.test(p));
    if (img && !$("info").hidden && I.tab === "artwork") {
      invoke("set_cover", { ids: I.ids, scope: I.artScope || "album", data: null, path: img })
        .then(async (r) => { setStatus(`Cover saved on ${plural(r.updated, "song")}`); artCache.clear(); I.extra = await invoke("track_extra", { ids: I.ids }).catch(() => I.extra); if (!I.multi) I.detail = await invoke("track_info", { id: I.ids[0] }).catch(() => I.detail); drawInfo(); loadTracks(); })
        .catch((err) => setStatus(String(err)));
      return;
    }
    const viz = paths.filter((p) => /\.(milk|frag|glsl|gleamviz|zip|pack)$/i.test(p));
    const music = paths.filter((p) => !viz.includes(p));
    if (viz.length) installVizPaths(viz);
    if (music.length) invoke("add_music", { paths: music });
  });

  wireFeatures();
  await loadTracks();
  setInterval(pollStatus, 250);
  requestAnimationFrame(vizLoop);
}

// after features.js has loaded too
window.addEventListener("DOMContentLoaded", main);
