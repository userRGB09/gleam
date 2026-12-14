// Gleam Media Player — discovering and watching: search by sound, song
// radio, the Mood Map, Albumgaze, Gleam Rewind, music videos (a 2007-style
// watch page, Video DJ), canvas loops, lyric cards, quality badges.
"use strict";

const DISC = { map: null, path: [], radio: false, videos: [], gaze: { focus: 0, groups: [], raf: 0, target: 0 }, learned: null };

// ------------------------------------------------------------ learning sounds
async function ensureSounds(onDone) {
  const [have, total] = await invoke("sound_learn");
  DISC.learned = [have, total];
  if (have >= total && onDone) onDone();
  return have >= total;
}

// ------------------------------------------------------------ quality badge
function quality(t) {
  if (!t) return null;
  const f = (t.format || "").toUpperCase();
  const lossless = ["FLAC", "ALAC", "WAV", "AIFF", "AIF"].some((x) => f.includes(x));
  if (lossless) return t.bitrate > 1800 ? ["hires", "Hi-Res Lossless"] : ["lossless", "Lossless"];
  if (t.bitrate >= 256) return ["hq", `High Quality · ${t.bitrate} kbps`];
  if (t.bitrate && t.bitrate < 160) return ["low", `Low Bitrate · ${t.bitrate} kbps`];
  return t.bitrate ? ["std", `${f || "Audio"} · ${t.bitrate} kbps`] : null;
}
function badgeHtml(t) {
  const q = quality(t);
  return q ? `<span class="qbadge q-${q[0]}" title="${q[0] === "low" ? "A low-bitrate copy: a better copy would sound clearer." : ""}">${esc(q[1])}</span>` : "";
}

// ------------------------------------------------------------ search by sound
async function renderSoundSearch(el) {
  const text = S.source.slice(6);
  $("crumb").innerHTML = `Library <b>›</b> Search by Sound <b>›</b> <strong>“${esc(text)}”</strong>`;
  const ready = await ensureSounds();
  const hits = await invoke("sound_search", { text });
  const list = hits.map((h) => ({ h, t: S.byId.get(h.id) })).filter((x) => x.t);
  S.visible = list.map((x) => x.t);
  el.innerHTML = `<div class="pl-head"><div><h1>Sounds like “${esc(text)}”</h1><div class="muted">${list.length ? plural(list.length, "song") : "No matches yet"}${ready ? "" : ` · still learning how your songs sound (${DISC.learned[0]} of ${DISC.learned[1]})`}</div></div><span class="grow"></span>
    <div class="pl-actions"><button class="obtn" id="ss-play">Play as Mix</button></div></div>
    <table class="t"><thead><tr><th class="c-n">#</th><th>Title</th><th>Artist</th><th>Why</th><th class="c-len">Length</th></tr></thead><tbody>
    ${list.map(({ h, t }, i) => `<tr data-id="${t.id}"><td>${i + 1}</td><td>${esc(t.title)}</td><td>${esc(t.artist)}</td><td class="muted">${esc(h.why || t.genre || "")}</td><td>${fmt(t.duration)}</td></tr>`).join("")}</tbody></table>
    <p class="muted small" style="padding:0 16px">Try words like chill, dark, rainy, night, happy, summer, synth, acoustic, heavy bass, lo-fi, fast or slow. Gleam measures each song's energy, brightness, mood and bass on this computer.</p>`;
  $("ss-play").onclick = () => invoke("play_mixed", { ids: list.slice(0, 30).map((x) => x.t.id), append: false });
  el.querySelectorAll("tr[data-id]").forEach((tr) => {
    tr.ondblclick = () => playIds(S.visible.map((t) => t.id), S.visible.findIndex((t) => t.id === +tr.dataset.id));
    tr.oncontextmenu = (e) => { e.preventDefault(); selectIds([+tr.dataset.id]); showMenu(e.clientX, e.clientY, [+tr.dataset.id]); };
  });
}

// ------------------------------------------------------------ song radio
async function startRadio(id) {
  try {
    await invoke("song_radio", { id, more: false });
    DISC.radio = true;
    const t = S.byId.get(id);
    setStatus(`${t ? t.title : "Song"} Radio: songs that sound like it, mixed`);
  } catch (e) { setStatus(String(e)); }
}
function radioTick() {
  if (!DISC.radio || !S.status || S.status.track_id == null) return;
  if (DJ.state && DJ.state.active) { DISC.radio = false; return; }
  if (S.status.queue_len - S.status.index <= 2 && !DISC.radioBusy) {
    DISC.radioBusy = true;
    invoke("song_radio", { id: S.status.track_id, more: true }).catch(() => {}).finally(() => setTimeout(() => (DISC.radioBusy = false), 5000));
  }
}

// ------------------------------------------------------------ Mood Map
async function renderMoodMap(el) {
  $("crumb").innerHTML = `Library <b>›</b> <strong>Mood Map</strong>`;
  el.innerHTML = `<div class="pl-head"><div><h1>Mood Map</h1><div class="muted" id="mm-sub">Every song, placed by how it feels. Draw a path and Encore DJ plays along it.</div></div><span class="grow"></span>
    <div class="pl-actions"><button class="sbtn" id="mm-clear">Clear Path</button><button class="obtn" id="mm-play" disabled>Play the Path</button></div></div>
    <div class="mm-wrap"><canvas id="mm" aria-label="Mood map"></canvas>
      <span class="mm-ax mm-top">Happy · Bright</span><span class="mm-ax mm-bot">Dark · Moody</span><span class="mm-ax mm-l">Calm</span><span class="mm-ax mm-r">Energetic</span>
      <div class="mm-tip" id="mm-tip" hidden></div></div>`;
  await ensureSounds();
  DISC.map = await invoke("sound_map");
  if (DISC.learned && DISC.learned[0] < DISC.learned[1]) $("mm-sub").textContent = `Learning how your songs sound: ${DISC.learned[0]} of ${DISC.learned[1]}. The map fills in as it goes.`;
  DISC.path = [];
  drawMood();
  const c = $("mm");
  const pt = (e) => { const r = c.getBoundingClientRect(); return [(e.clientX - r.left) / r.width, 1 - (e.clientY - r.top) / r.height]; };
  let drawing = false;
  c.onpointerdown = (e) => { drawing = true; DISC.path = [pt(e)]; c.setPointerCapture(e.pointerId); drawMood(); };
  c.onpointermove = (e) => {
    const p = pt(e);
    if (drawing) { const l = DISC.path[DISC.path.length - 1]; if (Math.hypot(p[0] - l[0], p[1] - l[1]) > 0.01) DISC.path.push(p); drawMood(); return; }
    const near = nearestSong(p, 0.03);
    const tip = $("mm-tip");
    if (near) { const t = S.byId.get(near[0]); tip.hidden = false; tip.textContent = t ? `${t.title} — ${t.artist}` : ""; tip.style.left = e.offsetX + 12 + "px"; tip.style.top = e.offsetY + 12 + "px"; } else tip.hidden = true;
  };
  c.onpointerup = () => { drawing = false; drawMood(); $("mm-play").disabled = pathSongs().length < 2; };
  c.ondblclick = (e) => { const n = nearestSong(pt(e), 0.03); if (n) playIds([n[0]], 0); };
  $("mm-clear").onclick = () => { DISC.path = []; drawMood(); $("mm-play").disabled = true; };
  $("mm-play").onclick = () => {
    const ids = pathSongs();
    invoke("play_mixed", { ids, append: false }).then(() => setStatus(`Playing ${plural(ids.length, "song")} along your path`));
  };
}
function nearestSong(p, maxd) {
  let best = null, bd = maxd;
  for (const s of DISC.map || []) { const d = Math.hypot(s[1] - p[0], s[2] - p[1]); if (d < bd) { bd = d; best = s; } }
  return best;
}
function pathSongs() {
  // walk the path, picking the nearest song not yet used every few steps
  const used = new Set(), out = [];
  const P = DISC.path;
  if (P.length < 2) return out;
  let len = 0;
  for (let i = 1; i < P.length; i++) len += Math.hypot(P[i][0] - P[i - 1][0], P[i][1] - P[i - 1][1]);
  const n = Math.max(4, Math.min(24, Math.round(len * 20)));
  for (let k = 0; k < n; k++) {
    const want = (k / (n - 1)) * len;
    let acc = 0, p = P[0];
    for (let i = 1; i < P.length; i++) {
      const d = Math.hypot(P[i][0] - P[i - 1][0], P[i][1] - P[i - 1][1]);
      if (acc + d >= want) { const f = (want - acc) / (d || 1); p = [P[i - 1][0] + (P[i][0] - P[i - 1][0]) * f, P[i - 1][1] + (P[i][1] - P[i - 1][1]) * f]; break; }
      acc += d; p = P[i];
    }
    let best = null, bd = Infinity;
    for (const s of DISC.map) { if (used.has(s[0])) continue; const d = Math.hypot(s[1] - p[0], s[2] - p[1]); if (d < bd) { bd = d; best = s; } }
    if (best && bd < 0.2) { used.add(best[0]); out.push(best[0]); }
  }
  return out;
}
function drawMood() {
  const c = $("mm");
  if (!c) return;
  const dpr = devicePixelRatio || 1, w = c.clientWidth, h = c.clientHeight;
  c.width = w * dpr; c.height = h * dpr;
  const x = c.getContext("2d");
  x.scale(dpr, dpr);
  // a soft field of colour: calm-dark blue, energetic-happy orange
  const g1 = x.createLinearGradient(0, h, w, 0);
  g1.addColorStop(0, "#1c2a5a"); g1.addColorStop(0.5, "#5a2d6e"); g1.addColorStop(1, "#ff9a3c");
  x.fillStyle = g1; x.fillRect(0, 0, w, h);
  x.fillStyle = "rgba(0,0,0,.25)"; x.fillRect(0, 0, w, h);
  x.strokeStyle = "rgba(255,255,255,.12)"; x.beginPath(); x.moveTo(w / 2, 0); x.lineTo(w / 2, h); x.moveTo(0, h / 2); x.lineTo(w, h / 2); x.stroke();
  const used = new Set(pathSongs());
  const playing = S.status && S.status.track_id;
  for (const [id, e, m] of DISC.map || []) {
    const px = e * w, py = (1 - m) * h;
    const on = used.has(id), now = id === playing;
    x.beginPath();
    x.arc(px, py, now ? 7 : on ? 5 : 3, 0, 7);
    x.fillStyle = now ? "#fff" : on ? "#ffd23f" : "rgba(255,255,255,.55)";
    if (now || on) { x.shadowColor = now ? "#fff" : "#ffd23f"; x.shadowBlur = 12; }
    x.fill();
    x.shadowBlur = 0;
  }
  if (DISC.path.length > 1) {
    x.strokeStyle = "rgba(255,210,63,.9)"; x.lineWidth = 3; x.lineCap = "round"; x.lineJoin = "round";
    x.beginPath();
    DISC.path.forEach(([px, py], i) => (i ? x.lineTo(px * w, (1 - py) * h) : x.moveTo(px * w, (1 - py) * h)));
    x.stroke();
  }
}

// ------------------------------------------------------------ Albumgaze
// Albums float on a tilted halo that turns toward you; the one in front
// grows, lights the room with its colours, and opens with a click.
function renderGaze(el, list) {
  const groups = groupAlbums(list);
  const G = DISC.gaze;
  G.groups = groups;
  G.focus = Math.min(G.focus, Math.max(0, groups.length - 1));
  G.target = G.focus;
  el.innerHTML = `<div class="gaze" id="gaze" tabindex="0" aria-label="Albumgaze: use the arrow keys to turn"><div class="gaze-glow" id="gaze-glow"></div><div class="gaze-ring" id="gaze-ring"></div>
    <div class="gaze-info" id="gaze-info"></div><input type="range" class="gaze-scrub" id="gaze-scrub" min="0" max="${Math.max(0, groups.length - 1)}" value="${G.focus}" aria-label="Scroll albums"></div>`;
  const ring = $("gaze-ring");
  // a pool of cover elements, reused as the halo turns
  const POOL = 23;
  ring.innerHTML = Array.from({ length: POOL }, (_, k) => `<div class="gz" data-k="${k}"><div class="gz-c"></div></div>`).join("");
  const cells = [...ring.children];
  const covers = new Map();
  const step = 0.36;
  const frame = () => {
    G.raf = 0;
    const diff = G.target - G.focus;
    G.focus += Math.abs(diff) < 0.002 ? diff : diff * 0.16;
    const W = ring.clientWidth, H = ring.clientHeight, R = Math.min(W * 0.46, 620);
    const base = Math.round(G.focus);
    cells.forEach((cell, k) => {
      const i = base + k - (POOL >> 1);
      const g = groups[i];
      if (!g) { cell.style.display = "none"; return; }
      const th = (i - G.focus) * step;
      if (Math.abs(th) > Math.PI * 0.62) { cell.style.display = "none"; return; }
      cell.style.display = "";
      const z = Math.cos(th), x = Math.sin(th) * R, y = -(1 - z) * H * 0.18;
      const s = 0.42 + 0.58 * ((z + 1) / 2) ** 2;
      const front = Math.abs(i - G.focus) < 0.5;
      cell.style.transform = `translate(${W / 2 + x}px, ${H * 0.46 + y}px) translate(-50%, -50%) scale(${s * (front ? 1.12 : 1)}) rotateY(${-th * 22}deg)`;
      cell.style.zIndex = Math.round(z * 100);
      cell.style.opacity = (0.25 + 0.75 * ((z + 1) / 2)).toFixed(3);
      cell.style.filter = front ? "none" : `blur(${((1 - z) * 2.2).toFixed(1)}px) saturate(${0.7 + 0.3 * z})`;
      cell.classList.toggle("front", front);
      if (cell.dataset.i !== String(i)) {
        cell.dataset.i = i;
        const c = cell.firstElementChild;
        c.style.backgroundImage = "";
        c.textContent = "♪";
        const id = g.tracks[0].id;
        (covers.get(id) || (covers.set(id, artFor(id, 300)), covers.get(id))).then((u) => { if (u && cell.dataset.i === String(i)) { c.style.backgroundImage = `url("${u}")`; c.textContent = ""; } });
      }
    });
    if (Math.abs(G.target - G.focus) > 0.001) G.raf = requestAnimationFrame(frame);
    else showGazeInfo();
  };
  const go = (t) => { G.target = Math.max(0, Math.min(groups.length - 1, t)); $("gaze-scrub").value = Math.round(G.target); if (!G.raf) G.raf = requestAnimationFrame(frame); };
  G.go = go;
  ring.onclick = (e) => {
    const cell = e.target.closest(".gz");
    if (!cell) return;
    const i = +cell.dataset.i;
    if (i === Math.round(G.focus)) openGazeAlbum(groups[i]); else go(i);
  };
  $("gaze").onwheel = (e) => { e.preventDefault(); go(G.target + Math.sign(e.deltaY || e.deltaX) * (Math.abs(e.deltaY) > 60 ? 2 : 1)); };
  $("gaze").onkeydown = (e) => {
    if (e.key === "ArrowRight") go(Math.round(G.target) + 1);
    else if (e.key === "ArrowLeft") go(Math.round(G.target) - 1);
    else if (e.key === "Enter") openGazeAlbum(groups[Math.round(G.focus)]);
    else return;
    e.preventDefault();
  };
  $("gaze-scrub").oninput = (e) => go(+e.target.value);
  let dragX = null;
  ring.onpointerdown = (e) => { dragX = [e.clientX, G.target]; };
  ring.onpointermove = (e) => { if (dragX && Math.abs(e.clientX - dragX[0]) > 6) go(dragX[1] - (e.clientX - dragX[0]) / 90); };
  ring.onpointerup = () => { if (dragX) { const moved = Math.abs(G.target - dragX[1]) > 0.1; dragX = null; if (moved) go(Math.round(G.target)); } };
  requestAnimationFrame(frame);
  $("gaze").focus();
}
async function showGazeInfo() {
  const G = DISC.gaze, g = G.groups[Math.round(G.focus)];
  if (!g || !$("gaze-info")) return;
  $("gaze-info").innerHTML = `<b>${esc(g.album)}</b><span>${esc(g.artist)}${g.tracks[0].year ? " · " + g.tracks[0].year : ""} · ${plural(g.tracks.length, "song")}</span>`;
  const u = await artFor(g.tracks[0].id, 300);
  const c = u ? await coverColor(u) : null;
  if ($("gaze-glow")) $("gaze-glow").style.background = c ? `radial-gradient(60% 55% at 50% 45%, hsla(${c.hue}, ${Math.max(50, c.sat)}%, 50%, .55), transparent 70%)` : "none";
}
function openGazeAlbum(g) {
  if (!g) return;
  const old = $("gaze-open");
  if (old) old.remove();
  $("gaze").insertAdjacentHTML("beforeend", `<div class="gaze-open" id="gaze-open"><div class="go-head"><b>${esc(g.album)}</b><span>${esc(g.artist)}</span><button class="sbtn" id="go-play">Play</button><button class="sbtn" id="go-close" aria-label="Close">✕</button></div>
    <ol>${g.tracks.map((t) => `<li data-id="${t.id}"><span>${esc(t.title)}</span><span class="muted">${fmt(t.duration)}</span></li>`).join("")}</ol></div>`);
  const ids = g.tracks.map((t) => t.id);
  $("go-play").onclick = () => playIds(ids, 0);
  $("go-close").onclick = () => $("gaze-open").remove();
  $("gaze-open").querySelectorAll("li").forEach((li) => (li.ondblclick = () => playIds(ids, ids.indexOf(+li.dataset.id))));
}

// ------------------------------------------------------------ Rewind
async function renderRewind(el) {
  const year = new Date().getFullYear();
  $("crumb").innerHTML = `Library <b>›</b> <strong>Gleam Rewind ${year}</strong>`;
  el.innerHTML = `<div class="busy">Rewinding your year…</div>`;
  await ensureSounds();
  const r = await invoke("rewind", { year });
  const T = (id) => S.byId.get(id);
  const top = r.top_songs.map(([id, n]) => [T(id), n]).filter((x) => x[0]);
  const peak = r.months.indexOf(Math.max(...r.months));
  const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
  const s = r.sound;
  const vibe = s.energy > 0.6 ? (s.major > 0.5 ? "bright and full of energy" : "intense and moody") : s.major > 0.5 ? "warm and easygoing" : "late-night and dreamy";
  const cards = [
    `<div class="rw-card rw-1"><div class="rw-k">Gleam Rewind</div><div class="rw-big">${year}</div><p>Your year in music, made on this computer from what you played.</p></div>`,
    `<div class="rw-card rw-2"><div class="rw-k">You listened for</div><div class="rw-big">${r.minutes.toLocaleString()}</div><p>minutes${r.plays ? `, across ${r.plays.toLocaleString()} plays of ${r.songs.toLocaleString()} songs` : ""}.</p></div>`,
    top[0] ? `<div class="rw-card rw-3"><div class="rw-k">Your song of the year</div><div class="rw-art" data-art="${top[0][0].id}"></div><div class="rw-mid">${esc(top[0][0].title)}</div><p>${esc(top[0][0].artist)} · ${top[0][1]} plays</p><button class="obtn" data-play="${top[0][0].id}">Play It</button></div>` : "",
    top.length > 1 ? `<div class="rw-card rw-4"><div class="rw-k">Your top songs</div><ol class="rw-list">${top.slice(0, 5).map(([t, n]) => `<li><b>${esc(t.title)}</b> <span>${esc(t.artist)} · ${n}</span></li>`).join("")}</ol><button class="sbtn" id="rw-mix">Play My Top 10 as a Mix</button></div>` : "",
    r.top_artists.length ? `<div class="rw-card rw-5"><div class="rw-k">Your top artists</div><ol class="rw-list">${r.top_artists.map(([a, n]) => `<li><b>${esc(a)}</b> <span>${n} plays</span></li>`).join("")}</ol></div>` : "",
    r.top_genres.length ? `<div class="rw-card rw-6"><div class="rw-k">Your sound was</div><div class="rw-mid">${vibe}</div><p>Mostly ${r.top_genres.slice(0, 3).map(([g]) => esc(g)).join(", ")}.</p></div>` : "",
    r.basis === "log" && r.plays ? `<div class="rw-card rw-7"><div class="rw-k">Your biggest month</div><div class="rw-mid">${MONTHS[peak]}</div><div class="rw-bars">${r.months.map((m) => `<i style="height:${(m / Math.max(1, ...r.months)) * 100}%"></i>`).join("")}</div></div>` : "",
    r.comeback && T(r.comeback) ? `<div class="rw-card rw-8"><div class="rw-k">Comeback of the year</div><div class="rw-mid">${esc(T(r.comeback).title)}</div><p>${esc(T(r.comeback).artist)}: an old favourite you came back to.</p></div>` : "",
    `<div class="rw-card rw-9"><div class="rw-k">${r.new_finds ? "New in your library" : "Thanks for listening"}</div><div class="rw-big">${r.new_finds || "♥"}</div><p>${r.new_finds ? "songs you added and played this year." : "Here's to more music."}</p></div>`,
  ].filter(Boolean);
  el.innerHTML = `<div class="rewind">${cards.join("")}${r.basis === "totals" ? `<p class="muted small rw-note">Gleam started keeping a play history in this version, so this Rewind uses your all-time play counts. Next year's will be all about next year.</p>` : ""}</div>`;
  el.querySelectorAll("[data-art]").forEach(async (d) => { const u = await artFor(+d.dataset.art, 300); if (u) d.style.backgroundImage = `url("${u}")`; });
  el.querySelectorAll("[data-play]").forEach((b) => (b.onclick = () => playIds([+b.dataset.play], 0)));
  if ($("rw-mix")) $("rw-mix").onclick = () => invoke("play_mixed", { ids: top.map((x) => x[0].id), append: false });
  // cards rise into view as you scroll
  const io = new IntersectionObserver((es) => es.forEach((e) => e.isIntersecting && e.target.classList.add("in")), { threshold: 0.2 });
  el.querySelectorAll(".rw-card").forEach((c) => io.observe(c));
}

// ------------------------------------------------------------ videos
async function renderVideos(el) {
  $("crumb").innerHTML = `Library <b>›</b> <strong>Videos</strong>`;
  DISC.videos = await invoke("videos").catch(() => []);
  const v = DISC.videos;
  el.innerHTML = `<div class="yt-page"><div class="yt-head"><h1>Videos</h1><span class="muted">${plural(v.length, "video")}</span><span class="grow"></span><button class="sbtn" id="vid-add">Add Videos…</button></div>
    ${v.length ? `<div class="yt-grid">${v.map((x, i) => `<div class="yt-tile" data-i="${i}"><div class="yt-thumb" data-art="${x.track_id ?? ""}"><span class="yt-dur" data-dur="${i}"></span><span class="yt-play">▶</span></div><b>${esc(x.title)}</b><span class="muted">${esc(x.artist || "")}</span><span class="muted small">${x.plays.toLocaleString()} views</span></div>`).join("")}</div>`
      : `<div class="empty-state"><div class="es-title">No videos yet</div><p>Add music videos (MP4, M4V, MOV, WebM). Name them "Artist - Title" and Gleam links each one to its song, so it plays in Now Playing and blends in Encore DJ. You can also link a YouTube video to any song from Now Playing.</p></div>`}</div>`;
  $("vid-add").onclick = async () => {
    const p = await invoke("plugin:dialog|open", { options: { multiple: true, filters: [{ name: "Videos", extensions: ["mp4", "m4v", "mov", "webm", "mkv"] }] } }).catch(() => null);
    if (!p) return;
    const n = await invoke("add_videos", { paths: Array.isArray(p) ? p : [p] }).catch((e) => (setStatus(String(e)), 0));
    if (n) { setStatus(`Added ${plural(n, "video")}`); renderVideos(el); }
  };
  el.querySelectorAll("[data-art]").forEach(async (d) => { if (d.dataset.art) { const u = await artFor(+d.dataset.art, 300); if (u) d.style.backgroundImage = `url("${u}")`; } });
  el.querySelectorAll(".yt-tile").forEach((tile) => (tile.onclick = () => watchVideo(+tile.dataset.i)));
}

function videoSrc(path) {
  return window.__TAURI__.core.convertFileSrc(path);
}
// Streams the file; where the system's video player can't stream from the
// app (Linux), loads it into memory instead.
function setVideo(el, path) {
  el.src = videoSrc(path);
  el.onerror = async () => {
    el.onerror = null;
    try {
      const b = await (await fetch(videoSrc(path))).blob();
      const t = el.currentTime;
      el.src = URL.createObjectURL(b);
      el.currentTime = t;
      el.play().catch(() => {});
    } catch (e) { setStatus("This video can't be played here."); }
  };
}

// a watch page in the style of 2007-09 video sites: big player, glossy bar,
// title, stars, views, and "related videos" down the side
function watchVideo(i) {
  const v = DISC.videos[i];
  if (!v) return;
  const el = $("lib-content");
  const t = v.track_id != null ? S.byId.get(v.track_id) : null;
  invoke("transport", { action: "pause" });
  const related = DISC.videos.map((x, k) => [x, k]).filter(([x, k]) => k !== i).sort((a, b) => (b[0].artist === v.artist) - (a[0].artist === v.artist)).slice(0, 8);
  el.innerHTML = `<div class="yt-watch"><div class="yt-main"><h1 class="yt-title">${esc(v.title)}</h1>
    <div class="yt-player"><video id="yt-v" autoplay></video>
      <div class="yt-bar"><button id="yt-pp" aria-label="Play or pause">❚❚</button><div class="yt-prog" id="yt-prog"><i id="yt-fill"></i><i id="yt-buf"></i></div><span id="yt-time">0:00 / 0:00</span><button id="yt-vol" aria-label="Mute">🔊</button><button id="yt-fs" aria-label="Full screen">⛶</button></div></div>
    <div class="yt-meta"><div class="yt-stars" id="yt-stars">${[1, 2, 3, 4, 5].map((n) => `<span data-n="${n}" class="${t && t.rating >= n ? "on" : ""}">★</span>`).join("")}</div><span class="muted">${t ? `${t.plays} ratings` : ""}</span><span class="grow"></span><b class="yt-views">${(v.plays + 1).toLocaleString()} views</b></div>
    <div class="yt-desc"><b>${esc(v.artist || "Unknown artist")}</b>${t ? ` · from <i>${esc(t.album)}</i>${t.year ? ` (${t.year})` : ""}` : ""}<br><span class="muted small">Added to Gleam ${new Date(v.added * 1000).toLocaleDateString()}</span></div>
    <button class="sbtn" id="yt-back">‹ All Videos</button></div>
    <aside class="yt-side"><div class="yt-side-h">Related Videos</div>${related.map(([x, k]) => `<div class="yt-rel" data-i="${k}"><div class="yt-rthumb" data-art="${x.track_id ?? ""}"></div><div><b>${esc(x.title)}</b><span class="muted small">${esc(x.artist)}<br>${x.plays} views</span></div></div>`).join("") || `<p class="muted small">Add more videos to see them here.</p>`}</aside></div>`;
  const vid = $("yt-v");
  setVideo(vid, v.path);
  invoke("video_played", { path: v.path });
  const upd = () => {
    $("yt-fill").style.width = vid.duration ? `${(vid.currentTime / vid.duration) * 100}%` : "0";
    if (vid.buffered.length) $("yt-buf").style.width = `${(vid.buffered.end(vid.buffered.length - 1) / (vid.duration || 1)) * 100}%`;
    $("yt-time").textContent = `${fmt(vid.currentTime)} / ${fmt(vid.duration || 0)}`;
    $("yt-pp").textContent = vid.paused ? "▶" : "❚❚";
  };
  vid.ontimeupdate = upd; vid.onplay = upd; vid.onpause = upd;
  $("yt-pp").onclick = () => (vid.paused ? vid.play() : vid.pause());
  vid.onclick = () => (vid.paused ? vid.play() : vid.pause());
  $("yt-prog").onclick = (e) => { const r = e.currentTarget.getBoundingClientRect(); vid.currentTime = ((e.clientX - r.left) / r.width) * (vid.duration || 0); };
  $("yt-vol").onclick = () => { vid.muted = !vid.muted; $("yt-vol").textContent = vid.muted ? "🔇" : "🔊"; };
  $("yt-fs").onclick = () => vid.requestFullscreen && vid.requestFullscreen();
  $("yt-back").onclick = () => renderVideos(el);
  $("yt-stars").querySelectorAll("span").forEach((s) => (s.onclick = async () => { if (!t) return; await invoke("set_rating", { id: t.id, stars: +s.dataset.n }); t.rating = +s.dataset.n; $("yt-stars").querySelectorAll("span").forEach((x) => x.classList.toggle("on", +x.dataset.n <= t.rating)); }));
  el.querySelectorAll(".yt-rel").forEach((r) => (r.onclick = () => watchVideo(+r.dataset.i)));
  el.querySelectorAll("[data-art]").forEach(async (d) => { if (d.dataset.art) { const u = await artFor(+d.dataset.art, 300); if (u) d.style.backgroundImage = `url("${u}")`; } });
}

// ------------------------------------------------------------ Video DJ and canvas loops in Now Playing
const NPV = { mode: "art", vids: null, cur: null };
async function npVideoFor(id) {
  if (!NPV.vids) NPV.vids = await invoke("videos").catch(() => []);
  return NPV.vids.find((v) => v.track_id === id) || null;
}
async function npVisual() {
  const box = document.querySelector(".np-art");
  if (!box) return;
  box.classList.toggle("canvas-loop", NPV.mode === "canvas");
  const id = S.status && S.status.track_id;
  let v = document.getElementById("np-video");
  if (NPV.mode !== "video" || id == null) { if (v) v.remove(); return; }
  const vid = await npVideoFor(id);
  if (!vid) {
    if (v) v.remove();
    const yt = await invoke("song_youtube", { id }).catch(() => null);
    setStatus(yt ? "This song's video is on YouTube: click Watch on YouTube." : "No video for this song yet. Add one under Videos, or link a YouTube video.");
    return;
  }
  // Video DJ: the new song's video fades in over the old one as the music blends
  const next = document.createElement("video");
  next.id = "np-video";
  next.className = "np-video";
  next.muted = true;
  setVideo(next, vid.path);
  next.currentTime = S.status.position || 0;
  next.style.opacity = "0";
  box.appendChild(next);
  next.play().catch(() => {});
  requestAnimationFrame(() => (next.style.opacity = "1"));
  if (v) { v.id = ""; setTimeout(() => v.remove(), 4000); }
  NPV.cur = vid;
}
function npVideoSync() {
  const v = document.getElementById("np-video");
  if (!v || !S.status) return;
  const pos = S.clock ? S.clock.pos + ((performance.now() - S.clock.at) / 1000) * (S.clock.speed || 1) : S.status.position;
  if (S.status.state !== "playing") { if (!v.paused) v.pause(); return; }
  if (v.paused) v.play().catch(() => {});
  if (Math.abs(v.currentTime - pos) > 0.35) v.currentTime = pos;
  v.playbackRate = (S.clock && S.clock.speed) || 1;
}

// ------------------------------------------------------------ lyric cards
async function lyricCard(text) {
  const t = S.status && S.byId.get(S.status.track_id);
  if (!t) return;
  const W = 1080, H = 1350;
  const c = document.createElement("canvas");
  c.width = W; c.height = H;
  const x = c.getContext("2d");
  const art = await artFor(t.id, 600).catch(() => null);
  const col = art ? await coverColor(art) : null;
  const hue = col ? col.hue : 28;
  const g = x.createLinearGradient(0, 0, W, H);
  g.addColorStop(0, `hsl(${hue}, 70%, 52%)`); g.addColorStop(1, `hsl(${(hue + 40) % 360}, 65%, 22%)`);
  x.fillStyle = g; x.fillRect(0, 0, W, H);
  if (art) {
    const img = await new Promise((res) => { const i = new Image(); i.onload = () => res(i); i.onerror = () => res(null); i.src = art; });
    if (img) {
      x.save(); x.globalAlpha = 0.25; x.filter = "blur(40px)"; x.drawImage(img, -100, -100, W + 200, W + 200); x.restore();
      x.save(); x.shadowColor = "rgba(0,0,0,.4)"; x.shadowBlur = 40; x.drawImage(img, 90, 90, 150, 150); x.restore();
    }
  }
  x.fillStyle = "#fff"; x.font = "700 40px Inter, system-ui, sans-serif"; x.fillText(t.title, 270, 150);
  x.globalAlpha = 0.8; x.font = "500 32px Inter, system-ui, sans-serif"; x.fillText(t.artist, 270, 200); x.globalAlpha = 1;
  // the line itself, big, wrapped
  x.font = "800 76px Inter, system-ui, sans-serif";
  const words = text.split(/\s+/), lines = [];
  let ln = "";
  for (const w of words) { const tryl = ln ? ln + " " + w : w; if (x.measureText(tryl).width > W - 180 && ln) { lines.push(ln); ln = w; } else ln = tryl; }
  if (ln) lines.push(ln);
  const lh = 96, y0 = H / 2 - (lines.length * lh) / 2 + 60;
  lines.forEach((l, i) => x.fillText(l, 90, y0 + i * lh));
  x.globalAlpha = 0.7; x.font = "600 30px Inter, system-ui, sans-serif"; x.fillText("Gleam", 90, H - 90); x.globalAlpha = 1;
  const url = c.toDataURL("image/png");
  const path = await invoke("plugin:dialog|save", { options: { defaultPath: `${t.title} lyric card.png`, filters: [{ name: "PNG picture", extensions: ["png"] }] } }).catch(() => null);
  if (!path) return;
  await invoke("save_png", { path, data: url }).then(() => setStatus("Saved your lyric card")).catch((e) => setStatus(String(e)));
}

// ------------------------------------------------------------ start
function initDiscover() {
  setInterval(radioTick, 3000);
  setInterval(npVideoSync, 250);
  listen("sound-progress", (e) => {
    const p = e.payload;
    DISC.learned = [p.done, p.total];
    if (S.source === "moodmap" && p.done % 10 === 0) invoke("sound_map").then((m) => { DISC.map = m; drawMood(); if ($("mm-sub")) $("mm-sub").textContent = p.done < p.total ? `Learning how your songs sound: ${p.done} of ${p.total}.` : "Every song, placed by how it feels. Draw a path and Encore DJ plays along it."; });
  });
  // lyric lines: right-click for a card
  document.addEventListener("contextmenu", (e) => {
    const line = e.target.closest(".lyr-line, .fs-lyr-line");
    if (!line) return;
    e.preventDefault();
    const text = line.textContent.trim();
    if (text && text !== "♪") lyricCard(text);
  });
  $("np-visual").onchange = (e) => { NPV.mode = e.target.value; npVisual(); };
  $("np-yt").onclick = async () => {
    const id = S.status && S.status.track_id;
    if (id == null) return;
    const yt = await invoke("song_youtube", { id }).catch(() => null);
    if (yt) return invoke("open_youtube", { id: yt });
    const link = await askText("Link a YouTube video to this song", "");
    if (!link) return;
    try { const y = await invoke("set_song_youtube", { id, link }); if (y) invoke("open_youtube", { id: y }); } catch (e) { setStatus(String(e)); }
  };
}
function discoverTrackChanged(t) {
  if (DISC.map && S.source === "moodmap") drawMood();
  if ($("np-quality")) $("np-quality").innerHTML = badgeHtml(t);
  if (NPV.mode !== "art") npVisual();
}
