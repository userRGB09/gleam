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

// ------------------------------------------------------------ Mood Sphere
// 25 moods around a sphere; every song floats inside it, placed by how it
// sounds (bright/happy left to right, energy up, roughness toward you).
// Drag to turn it (it keeps spinning, then drifts), scroll to zoom, click a
// mood to light up its songs and make a playlist of them, click a song to
// play it.
const MS = { data: null, rx: -0.32, ry: 0.55, vx: 0, vy: 0, auto: 0.0022, zoom: 1, sel: -1, picked: [], count: 25, hover: null, hit: [], dots: [], raf: 0, aim: null, t0: performance.now() };

async function renderMoodMap(el) {
  $("crumb").innerHTML = `Library <b>›</b> <strong>Mood Sphere</strong>`;
  el.innerHTML = `<div class="pl-head"><div><h1>Mood Sphere</h1><div class="muted" id="mm-sub">Every song, placed by how it feels. Drag to turn it; click a mood to make a playlist of it.</div></div></div>
    <div class="ms-wrap"><div class="ms-stage"><canvas id="mm" aria-label="Mood sphere"></canvas><div class="mm-tip" id="mm-tip" hidden></div>
      <div class="ms-hint">Bright &amp; happy →<br>↑ More energy<br>Rougher sounds toward you</div></div>
      <aside class="ms-side"><div class="ms-chips" id="ms-chips"></div><div class="ms-pick" id="ms-pick"><p class="muted small">Pick a mood to see its songs.</p></div></aside></div>`;
  await ensureSounds();
  MS.data = await invoke("mood_sphere");
  if (DISC.learned && DISC.learned[0] < DISC.learned[1]) $("mm-sub").textContent = `Learning how your songs sound: ${DISC.learned[0]} of ${DISC.learned[1]}. The sphere fills in as it goes.`;
  drawChips();
  wireSphere();
  if (MS.sel >= 0) pickMood(MS.sel);
  if (!MS.raf) MS.raf = requestAnimationFrame(sphereLoop);
}

function drawChips() {
  if (!$("ms-chips") || !MS.data) return;
  const counts = new Array(25).fill(0);
  for (const d of MS.data.songs) counts[d.moods[0]]++;
  $("ms-chips").innerHTML = MS.data.labels.map((l, i) => `<button class="ms-chip${i === MS.sel ? " on" : ""}" data-m="${i}" style="--c:${l.color}"><i></i>${esc(l.name)}<span>${counts[i] || ""}</span></button>`).join("");
  $("ms-chips").querySelectorAll("button").forEach((b) => (b.onclick = () => pickMood(+b.dataset.m)));
}

async function pickMood(i) {
  MS.sel = i;
  const l = MS.data.labels[i];
  // turn the sphere so this mood faces you
  MS.aim = { ry: Math.atan2(-l.pos[0], l.pos[2]), rx: Math.atan2(l.pos[1], Math.hypot(l.pos[0], l.pos[2])) * 0.8 };
  MS.vy = 0;
  drawChips();
  MS.picked = await invoke("mood_songs", { mood: i, count: MS.count }).catch(() => []);
  const box = $("ms-pick");
  if (!box) return;
  box.innerHTML = `<h3 style="color:${l.color}">${esc(l.name)}</h3>
    <div class="muted small">${MS.picked.length ? plural(MS.picked.length, "song") + " that feel " + esc(l.name.toLowerCase()) : "No songs feel like this yet."}</div>
    <label class="ms-count"><span>Songs</span><input type="range" id="ms-n" min="5" max="100" step="5" value="${MS.count}"><b id="ms-n-v">${MS.count}</b></label>
    <div class="ms-acts"><button class="obtn" id="ms-play" ${MS.picked.length ? "" : "disabled"}>Play as a Mix</button><button class="sbtn" id="ms-save" ${MS.picked.length ? "" : "disabled"}>Save as Playlist</button></div>
    <ol class="ms-list">${MS.picked.map((id) => { const t = S.byId.get(id); return t ? `<li data-id="${id}"><b>${esc(t.title)}</b> <span class="muted">${esc(t.artist)}</span></li>` : ""; }).join("")}</ol>`;
  let tm = 0;
  $("ms-n").oninput = (e) => { MS.count = +e.target.value; $("ms-n-v").textContent = MS.count; clearTimeout(tm); tm = setTimeout(() => pickMood(i), 250); };
  $("ms-play").onclick = () => invoke("play_mixed", { ids: MS.picked, append: false }).then(() => setStatus(`Playing a ${l.name.toLowerCase()} mix: ${plural(MS.picked.length, "song")}`)).catch((e) => setStatus(String(e)));
  $("ms-save").onclick = async () => {
    const name = await askText("Name the playlist", `${l.name} Mix`);
    if (!name) return;
    try {
      await invoke("playlist_create", { name, smart: null, ids: MS.picked });
      await loadPlaylists();
      setStatus(`Made “${name}” with ${plural(MS.picked.length, "song")}.`);
    } catch (e) { setStatus(String(e)); }
  };
  box.querySelectorAll("li[data-id]").forEach((li) => (li.ondblclick = () => playIds([+li.dataset.id], 0)));
}

function wireSphere() {
  const c = $("mm");
  let down = null, moved = 0, last = null;
  c.onpointerdown = (e) => { down = [e.clientX, e.clientY]; last = [e.clientX, e.clientY, performance.now()]; moved = 0; MS.aim = null; c.setPointerCapture(e.pointerId); };
  c.onpointermove = (e) => {
    const r = c.getBoundingClientRect();
    MS.mouse = [e.clientX - r.left, e.clientY - r.top];
    if (!down) return;
    const dx = e.clientX - last[0], dy = e.clientY - last[1], dt = Math.max(1, performance.now() - last[2]);
    moved += Math.abs(dx) + Math.abs(dy);
    MS.ry += dx * 0.008; MS.rx = Math.max(-1.4, Math.min(1.4, MS.rx + dy * 0.008));
    MS.vy = (dx * 0.008) / dt * 16; MS.vx = (dy * 0.008) / dt * 16;
    last = [e.clientX, e.clientY, performance.now()];
  };
  c.onpointerup = (e) => {
    const click = down && moved < 5;
    down = null;
    if (!click) return;
    const r = c.getBoundingClientRect(), x = e.clientX - r.left, y = e.clientY - r.top;
    const lab = MS.hit.find((h) => x >= h.x0 && x <= h.x1 && y >= h.y0 && y <= h.y1);
    if (lab) return pickMood(lab.i);
    const dot = nearestDot(x, y, 9);
    if (dot) playIds([dot.id], 0);
  };
  c.onpointerleave = () => { MS.mouse = null; $("mm-tip").hidden = true; };
  c.onwheel = (e) => { e.preventDefault(); MS.zoom = Math.max(0.7, Math.min(1.9, MS.zoom * (e.deltaY > 0 ? 0.92 : 1.08))); };
}

function nearestDot(x, y, maxd) {
  let best = null, bd = maxd;
  for (const d of MS.dots) { const dd = Math.hypot(d.x - x, d.y - y); if (dd < bd && d.z > -0.6) { bd = dd; best = d; } }
  return best;
}

function sphereLoop() {
  MS.raf = 0;
  const c = $("mm");
  if (!c || S.source !== "moodmap") return;
  MS.raf = requestAnimationFrame(sphereLoop);
  // fluid motion: turn toward an aim, or coast and settle into a slow spin
  if (MS.aim) {
    let d = ((MS.aim.ry - MS.ry + Math.PI) % (2 * Math.PI) + 2 * Math.PI) % (2 * Math.PI) - Math.PI;
    MS.ry += d * 0.08; MS.rx += (MS.aim.rx - MS.rx) * 0.08;
    if (Math.abs(d) < 0.002 && Math.abs(MS.aim.rx - MS.rx) < 0.002) MS.aim = null;
  } else {
    MS.vy += (MS.auto - MS.vy) * 0.02; MS.vx *= 0.94;
    MS.ry += MS.vy; MS.rx = Math.max(-1.4, Math.min(1.4, MS.rx + MS.vx));
  }
  drawSphere();
}
function drawMood() { if (S.source === "moodmap") drawSphere(); }

function drawSphere() {
  const c = $("mm");
  if (!c || !MS.data) return;
  const dpr = devicePixelRatio || 1, w = c.clientWidth, h = c.clientHeight;
  if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) { c.width = Math.round(w * dpr); c.height = Math.round(h * dpr); }
  const x = c.getContext("2d");
  x.setTransform(dpr, 0, 0, dpr, 0, 0);
  const cx = w / 2, cy = h / 2;
  // sized so the labels (just outside the sphere) always fit
  const R = Math.min(w, h) * 0.3 * MS.zoom, D = 4;
  const sy = Math.sin(MS.ry), cyy = Math.cos(MS.ry), sx = Math.sin(MS.rx), cxx = Math.cos(MS.rx);
  const proj = (p) => {
    const x1 = p[0] * cyy + p[2] * sy, z1 = -p[0] * sy + p[2] * cyy;
    const y2 = p[1] * cxx - z1 * sx, z2 = p[1] * sx + z1 * cxx;
    const f = D / (D - z2);
    return { x: cx + x1 * R * f, y: cy - y2 * R * f, z: z2, f };
  };
  const bg = x.createRadialGradient(cx, cy, R * 0.2, cx, cy, Math.max(w, h) * 0.7);
  bg.addColorStop(0, "#1d1840"); bg.addColorStop(1, "#07060f");
  x.fillStyle = bg; x.fillRect(0, 0, w, h);
  // the shell: a glow, then latitude and longitude lines
  const glow = x.createRadialGradient(cx, cy, R * 0.6, cx, cy, R * 1.15);
  glow.addColorStop(0, "rgba(120,110,255,0.06)"); glow.addColorStop(1, "rgba(120,110,255,0)");
  x.fillStyle = glow; x.beginPath(); x.arc(cx, cy, R * 1.2, 0, 7); x.fill();
  const ring = (pts) => {
    for (let k = 0; k < pts.length - 1; k++) {
      const a = proj(pts[k]), b = proj(pts[k + 1]);
      x.strokeStyle = `rgba(170,170,255,${(0.05 + 0.13 * ((a.z + 1) / 2)).toFixed(3)})`;
      x.beginPath(); x.moveTo(a.x, a.y); x.lineTo(b.x, b.y); x.stroke();
    }
  };
  x.lineWidth = 1;
  for (let lat = -60; lat <= 60; lat += 30) {
    const la = (lat * Math.PI) / 180, pts = [];
    for (let k = 0; k <= 48; k++) { const lo = (k / 48) * 2 * Math.PI; pts.push([Math.cos(la) * Math.cos(lo), Math.sin(la), Math.cos(la) * Math.sin(lo)]); }
    ring(pts);
  }
  for (let lo = 0; lo < 180; lo += 30) {
    const l0 = (lo * Math.PI) / 180, pts = [];
    for (let k = 0; k <= 48; k++) { const la = (k / 48) * 2 * Math.PI; pts.push([Math.cos(la) * Math.cos(l0), Math.sin(la), Math.cos(la) * Math.sin(l0)]); }
    ring(pts);
  }
  // songs, far ones first
  const t = (performance.now() - MS.t0) / 1000;
  const playing = S.status && S.status.track_id;
  const picked = new Set(MS.picked);
  MS.dots = MS.data.songs.map((d) => {
    // a gentle drift so the cloud feels alive
    const wob = 0.012, k = d.id * 1.7;
    const p = proj([d.pos[0] + Math.sin(t * 0.7 + k) * wob, d.pos[1] + Math.cos(t * 0.6 + k) * wob, d.pos[2] + Math.sin(t * 0.5 + k * 0.3) * wob]);
    return { ...p, id: d.id, m: d.moods[0], moods: d.moods };
  }).sort((a, b) => a.z - b.z);
  for (const d of MS.dots) {
    const col = MS.data.labels[d.m].color;
    const on = MS.sel < 0 || picked.has(d.id) || d.m === MS.sel;
    const now = d.id === playing;
    const depth = (d.z + 1) / 2;
    const r = (now ? 7 : on && MS.sel >= 0 ? 5 : 3.6) * d.f;
    x.globalAlpha = on ? 0.35 + 0.65 * depth : 0.12;
    x.fillStyle = now ? "#fff" : col;
    if (now || (on && MS.sel >= 0)) { x.shadowColor = now ? "#fff" : col; x.shadowBlur = now ? 16 : 8; }
    x.beginPath(); x.arc(d.x, d.y, r, 0, 7); x.fill();
    x.shadowBlur = 0;
  }
  x.globalAlpha = 1;
  // mood labels just outside the sphere
  MS.hit = [];
  const labs = MS.data.labels.map((l, i) => ({ ...proj(l.pos.map((v) => v * 1.13)), i, l })).sort((a, b) => a.z - b.z);
  // a label hidden behind a nearer one fades right back
  const boxes = [];
  for (const L of [...labs].reverse()) {
    const depth = (L.z + 1) / 2, sel = L.i === MS.sel;
    L.size = Math.round((10 + 4 * depth) * (sel ? 1.25 : 1));
    x.font = `${sel ? 800 : 600} ${L.size}px system-ui, -apple-system, sans-serif`;
    L.tw = x.measureText(L.l.name).width;
    const b = [L.x - L.tw / 2 - 6, L.y - L.size * 0.75, L.x + L.tw / 2 + 6, L.y + L.size * 0.75];
    L.covered = !sel && boxes.some((o) => b[0] < o[2] && b[2] > o[0] && b[1] < o[3] && b[3] > o[1]);
    if (!L.covered) boxes.push(b);
  }
  for (const L of labs) {
    const depth = (L.z + 1) / 2, sel = L.i === MS.sel;
    const size = L.size;
    x.font = `${sel ? 800 : 600} ${size}px system-ui, -apple-system, sans-serif`;
    const tw = L.tw;
    x.globalAlpha = sel ? 1 : L.covered ? 0.1 : 0.28 + 0.72 * depth;
    x.fillStyle = "rgba(0,0,0,.45)";
    x.beginPath(); x.roundRect ? x.roundRect(L.x - tw / 2 - 6, L.y - size * 0.75, tw + 12, size * 1.5, 8) : x.rect(L.x - tw / 2 - 6, L.y - size * 0.75, tw + 12, size * 1.5); x.fill();
    x.fillStyle = sel ? "#fff" : L.l.color;
    x.textAlign = "center"; x.textBaseline = "middle";
    x.fillText(L.l.name, L.x, L.y);
    if (L.z > -0.3 && !L.covered) MS.hit.push({ i: L.i, x0: L.x - tw / 2 - 6, x1: L.x + tw / 2 + 6, y0: L.y - size * 0.75, y1: L.y + size * 0.75 });
  }
  x.globalAlpha = 1;
  // what's under the pointer
  const tip = $("mm-tip");
  if (MS.mouse && tip) {
    const d = nearestDot(MS.mouse[0], MS.mouse[1], 9);
    const lab = MS.hit.find((hh) => MS.mouse[0] >= hh.x0 && MS.mouse[0] <= hh.x1 && MS.mouse[1] >= hh.y0 && MS.mouse[1] <= hh.y1);
    c.style.cursor = d || lab ? "pointer" : "grab";
    if (d) {
      const tr = S.byId.get(d.id);
      tip.hidden = false;
      tip.innerHTML = tr ? `<b>${esc(tr.title)}</b> — ${esc(tr.artist)}<br><span>${d.moods.map((m) => esc(MS.data.labels[m].name)).join(" · ")}</span>` : "";
      tip.style.left = Math.min(w - 220, MS.mouse[0] + 14) + "px"; tip.style.top = MS.mouse[1] + 14 + "px";
    } else tip.hidden = true;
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
    if (S.source === "moodmap" && p.done % 10 === 0) invoke("mood_sphere").then((m) => { MS.data = m; drawChips(); if ($("mm-sub")) $("mm-sub").textContent = p.done < p.total ? `Learning how your songs sound: ${p.done} of ${p.total}.` : "Every song, placed by how it feels. Drag to turn it; click a mood to make a playlist of it."; });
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
  if (MS.data && S.source === "moodmap") drawMood();
  if ($("np-quality")) $("np-quality").innerHTML = badgeHtml(t);
  if (NPV.mode !== "art") npVisual();
}
