// Gleam Media Player — musician tools in Now Playing: Stems Pro, Practice
// mode (loop, speed, chords), song credits, recording, Sleep & Wake, and
// karaoke scoring in the Sing panel.
"use strict";

const TOOL = { open: null };
const STEMS = { ctl: { on: false, gains: [1, 1, 1, 1, 1, 1, 1, 1] }, job: null, info: null, solo: -1 };
const PRACTICE = { a: null, b: null, chords: [], chordsFor: null };
const SLEEP = { at: 0, mode: "", timer: 0, wake: "", wakeTimer: 0, volume: null };
const REC = { on: false, list: [], t0: 0 };

function openTool(name) {
  const same = TOOL.open === name;
  TOOL.open = same ? null : name;
  document.querySelectorAll("[data-tool]").forEach((b) => b.setAttribute("aria-pressed", b.dataset.tool === TOOL.open));
  $("tool-panel").hidden = !TOOL.open;
  if (TOOL.open) drawTool();
}

function drawTool() {
  ({ stems: drawStems, practice: drawPractice, credits: drawCredits, sleep: drawSleep })[TOOL.open]?.();
}

// ------------------------------------------------------------ Stems Pro
async function drawStems() {
  STEMS.info = STEMS.info || (await invoke("stems_info").catch(() => null));
  const info = STEMS.info;
  const p = $("tool-panel");
  if (!info || !info.supported) {
    p.innerHTML = `<h3>Stems</h3><p class="small muted">Stems Pro needs ONNX Runtime, which isn't available for this kind of computer (for example, Intel Macs).</p>`;
    return;
  }
  if (!info.installed) {
    p.innerHTML = `<h3>Stems Pro</h3><p class="small">Split any song into vocals, bass, the drum kit (kick, snare, toms, hi-hats, cymbals) and everything else, then turn each part up, down or off while it plays.</p>
      <p class="small muted">The AI models are a one-time download of about ${info.download_mb} MB, and run on this computer.</p>
      <button class="sbtn primary" id="stems-get">Download Stems Pro</button><div class="meter" id="stems-bar" hidden><i></i></div>`;
    $("stems-get").onclick = () => { $("stems-get").disabled = true; $("stems-get").textContent = "Downloading…"; $("stems-bar").hidden = false; invoke("stems_install"); };
    return;
  }
  const [ctl, job] = await invoke("stems_state");
  STEMS.ctl = ctl;
  STEMS.job = job;
  const cur = S.status && S.status.track_id;
  const ready = job && job.track_id === cur && job.state === "ready";
  const working = job && job.track_id === cur && job.state === "working";
  p.innerHTML = `<div class="tool-head"><h3>Stems Pro</h3><label class="switch"><input type="checkbox" id="stems-on" ${ctl.on ? "checked" : ""}><span>${ctl.on ? "On" : "Off"}</span></label></div>
    <div class="small muted" id="stems-status">${!ctl.on ? "Turn on to split this song into its parts." : ready ? "Ready: every part is live." : working ? `${esc(job.message || "Working")}… ${Math.round(job.progress * 100)}%` : job && job.state === "error" ? esc(job.message) : "Getting ready…"}</div>
    <div class="stem-rows ${ctl.on && ready ? "" : "dim"}">${info.parts.map(([id, name], i) => (i === 2 ? `
      <div class="stem-row"><span>Drums</span><input type="range" min="0" max="200" value="${Math.round((ctl.gains.slice(2, 7).reduce((a, b) => a + b) / 5) * 100)}" data-kit aria-label="Whole drum kit level"><b>${Math.round((ctl.gains.slice(2, 7).reduce((a, b) => a + b) / 5) * 100)}%</b><button class="mini-b${ctl.gains.slice(2, 7).every((g) => g === 0) ? " on" : ""}" data-kitmute title="Mute the kit">M</button><span></span></div>` : "") + `
      <div class="stem-row${i >= 2 && i <= 6 ? " kit" : ""}"><span>${esc(name)}</span>
        <input type="range" min="0" max="200" value="${Math.round(ctl.gains[i] * 100)}" data-i="${i}" aria-label="${esc(name)} level">
        <b>${Math.round(ctl.gains[i] * 100)}%</b>
        <button class="mini-b${ctl.gains[i] === 0 ? " on" : ""}" data-mute="${i}" title="Mute">M</button>
        <button class="mini-b${STEMS.solo === i ? " on" : ""}" data-solo="${i}" title="Solo">S</button></div>`).join("")}</div>
    <p class="small muted">The drum kit is split from the drum part by sound (pitch and how each hit rings), so a busy kit can bleed between pieces. The first time a song plays it takes a little while; after that it's instant.</p>
    <div class="tool-foot"><button class="sbtn" id="stems-reset">Reset Levels</button></div>`;
  $("stems-on").onchange = (e) => pushStems({ ...STEMS.ctl, on: e.target.checked });
  p.querySelectorAll("input[data-i]").forEach((r) => (r.oninput = () => {
    const g = [...STEMS.ctl.gains];
    g[+r.dataset.i] = r.value / 100;
    r.nextElementSibling.textContent = `${r.value}%`;
    STEMS.solo = -1;
    pushStems({ ...STEMS.ctl, gains: g }, true);
  }));
  const kit = p.querySelector("[data-kit]");
  kit.oninput = () => {
    const g = [...STEMS.ctl.gains];
    for (let k = 2; k <= 6; k++) g[k] = kit.value / 100;
    kit.nextElementSibling.textContent = `${kit.value}%`;
    p.querySelectorAll("input[data-i]").forEach((r) => { const k = +r.dataset.i; if (k >= 2 && k <= 6) { r.value = kit.value; r.nextElementSibling.textContent = `${kit.value}%`; } });
    pushStems({ ...STEMS.ctl, gains: g }, true);
  };
  p.querySelector("[data-kitmute]").onclick = () => {
    const g = [...STEMS.ctl.gains], off = g.slice(2, 7).every((x) => x === 0);
    for (let k = 2; k <= 6; k++) g[k] = off ? 1 : 0;
    pushStems({ ...STEMS.ctl, on: true, gains: g });
  };
  p.querySelectorAll("[data-mute]").forEach((b) => (b.onclick = () => {
    const i = +b.dataset.mute, g = [...STEMS.ctl.gains];
    g[i] = g[i] === 0 ? 1 : 0;
    STEMS.solo = -1;
    pushStems({ ...STEMS.ctl, on: true, gains: g });
  }));
  p.querySelectorAll("[data-solo]").forEach((b) => (b.onclick = () => {
    const i = +b.dataset.solo;
    STEMS.solo = STEMS.solo === i ? -1 : i;
    const g = STEMS.solo < 0 ? [1, 1, 1, 1, 1, 1, 1, 1] : STEMS.ctl.gains.map((_, k) => (k === i ? 1 : 0));
    pushStems({ ...STEMS.ctl, on: true, gains: g });
  }));
  $("stems-reset").onclick = () => { STEMS.solo = -1; pushStems({ ...STEMS.ctl, gains: [1, 1, 1, 1, 1, 1, 1, 1] }); };
}

async function pushStems(ctl, quiet) {
  STEMS.ctl = ctl;
  await invoke("set_stems", { ctl });
  if (!quiet && TOOL.open === "stems") drawStems();
}

// ------------------------------------------------------------ Practice
async function drawPractice() {
  const p = $("tool-panel");
  const id = S.status && S.status.track_id;
  const fmtT = (t) => (t == null ? "—" : fmt(t));
  p.innerHTML = `<div class="tool-head"><h3>Practice</h3></div>
    <div class="chord-now"><span class="muted small">Chord</span><b id="chord-cur">…</b><span class="muted small">Next</span><b id="chord-next" class="next"></b></div><div class="chord-strip" id="chord-strip"></div>
    <div class="prac-row"><span>Loop</span><button class="sbtn" id="pr-a">Set A (${fmtT(PRACTICE.a)})</button><button class="sbtn" id="pr-b">Set B (${fmtT(PRACTICE.b)})</button><button class="sbtn" id="pr-clear">Clear</button></div>
    <div class="prac-row"><span>Speed</span><input type="range" id="pr-speed" min="50" max="100" step="5" value="${Math.round(NP.sing.speed * 100)}"><b id="pr-speed-v">${Math.round(NP.sing.speed * 100)}%</b></div>
    <div class="prac-row"><span>Play along</span><select id="pr-mute"><option value="-1">Hear everything</option>${(STEMS.info ? STEMS.info.parts : [["vocals", "Vocals"], ["bass", "Bass"]]).map(([k, n], i) => `<option value="${i}">Mute the ${esc(n.toLowerCase())}</option>`).join("")}<option value="drums">Mute the whole drum kit</option></select></div>
    <p class="small muted">Slowing down keeps the pitch. Muting a part uses Stems Pro.</p>`;
  $("pr-a").onclick = () => { PRACTICE.a = S.status.position; if (PRACTICE.b != null && PRACTICE.b <= PRACTICE.a) PRACTICE.b = null; drawPractice(); };
  $("pr-b").onclick = () => { PRACTICE.b = S.status.position; if (PRACTICE.a == null) PRACTICE.a = 0; drawPractice(); };
  $("pr-clear").onclick = () => { PRACTICE.a = PRACTICE.b = null; drawPractice(); };
  $("pr-speed").oninput = (e) => {
    if (DJ.state && DJ.state.active) { setStatus("Encore DJ keeps every song at its own speed. Stop the DJ to practice slower."); e.target.value = 100; return; }
    NP.sing.speed = e.target.value / 100; $("pr-speed-v").textContent = `${e.target.value}%`; pushSing();
  };
  $("pr-mute").onchange = (e) => {
    const v = e.target.value, g = [1, 1, 1, 1, 1, 1, 1, 1];
    if (v === "drums") for (let i = 2; i <= 6; i++) g[i] = 0;
    else if (+v >= 0) g[+v] = 0;
    pushStems({ on: v !== "-1" || STEMS.ctl.on, gains: g }, true);
    if (v !== "-1" && STEMS.info && !STEMS.info.installed) setStatus("Muting a part needs Stems Pro: open Stems to download it.");
  };
  if (id != null && PRACTICE.chordsFor !== id) {
    PRACTICE.chordsFor = id;
    PRACTICE.chords = [];
    $("chord-cur").textContent = "Listening…";
    try {
      PRACTICE.chords = await invoke("chords_for", { id });
      if (!PRACTICE.chords.some((c) => c.name !== "N") && $("chord-cur")) $("chord-cur").textContent = "No chords heard";
    } catch (e) {
      PRACTICE.chordsFor = null;
      if ($("chord-cur")) $("chord-cur").textContent = "—";
      setStatus(`Couldn't find the chords: ${e}`);
    }
  }
}

function tickPractice() {
  const st = S.status;
  if (!st || st.state !== "playing") return;
  const pos = S.clock ? S.clock.pos + ((performance.now() - S.clock.at) / 1000) * (S.clock.speed || 1) : st.position;
  if (PRACTICE.a != null && PRACTICE.b != null && pos >= PRACTICE.b) invoke("seek", { secs: PRACTICE.a });
  if (TOOL.open === "practice" && PRACTICE.chords.length) {
    const i = PRACTICE.chords.findIndex((c) => pos >= c.start && pos < c.end);
    const cur = PRACTICE.chords[i], next = PRACTICE.chords.slice(i + 1).find((c) => c.name !== "N");
    if ($("chord-cur")) {
      $("chord-cur").textContent = cur ? (cur.name === "N" ? "—" : cur.name) : "—";
      $("chord-next").textContent = next ? next.name : "";
    }
    const strip = $("chord-strip");
    if (strip) {
      const ahead = PRACTICE.chords.slice(Math.max(0, i), i + 9).filter((c) => c.name !== "N");
      strip.innerHTML = ahead.map((c, k) => `<span class="${k === 0 && c === cur ? "now" : ""}" style="flex:${Math.max(0.6, Math.min(4, c.end - c.start))}">${esc(c.name)}</span>`).join("");
    }
  }
}

// ------------------------------------------------------------ Credits
async function drawCredits(edit) {
  const p = $("tool-panel");
  const id = S.status && S.status.track_id;
  if (id == null) { p.innerHTML = `<h3>Credits</h3><p class="small muted">Play a song to see who made it.</p>`; return; }
  const t = S.byId.get(id);
  p.innerHTML = `<div class="tool-head"><h3>Credits</h3><span class="muted small">${esc(t ? t.title : "")}</span></div><p class="small muted">Looking up the people behind this song…</p>`;
  let c;
  try { c = await invoke("song_credits", { id, lookup: true }); } catch (e) { c = { credits: [], source: "" }; setStatus(String(e)); }
  if (TOOL.open !== "credits") return;
  const rows = c.credits;
  if (edit) {
    p.innerHTML = `<div class="tool-head"><h3>Edit Credits</h3></div><div id="cr-rows">${rows.map((r) => crRow(r)).join("")}</div>
      <div class="tool-foot"><button class="sbtn" id="cr-add">Add Credit</button><span class="grow"></span><button class="sbtn" id="cr-cancel">Cancel</button><button class="sbtn primary" id="cr-save">Save</button></div>`;
    $("cr-add").onclick = () => { $("cr-rows").insertAdjacentHTML("beforeend", crRow({ role: "", name: "" })); wireCr(); };
    $("cr-cancel").onclick = () => drawCredits(false);
    $("cr-save").onclick = async () => {
      const list = [...$("cr-rows").querySelectorAll(".cr-row")].map((r) => {
        const role = r.querySelector(".cr-role").value.trim() || "Credit", name = r.querySelector(".cr-name").value.trim();
        // a credit you didn't change keeps the page it came from
        const same = role === r.dataset.role && name === r.dataset.name;
        return { role, name, source: same ? r.dataset.src || "" : "", url: same ? r.dataset.url || "" : "" };
      });
      await invoke("save_credits", { id, credits: list });
      drawCredits(false);
    };
    wireCr();
    return;
  }
  // group by role: "Guitar — A, B", each name linked to where it's written
  const groups = [];
  for (const r of rows) {
    const g = groups.find((x) => x.role === r.role);
    g ? g.people.push(r) : groups.push({ role: r.role, people: [r] });
  }
  const mark = { MusicBrainz: "MB", Discogs: "DC", Genius: "G" };
  const person = (r) => r.url ? `<a href="#" class="cr-link" data-url="${esc(r.url)}" title="From ${esc(r.source)}">${esc(r.name)}<sup class="cr-src cr-${esc((r.source || "").toLowerCase())}">${mark[r.source] || ""}</sup></a>` : esc(r.name);
  const srcs = (c.sources || []).map((s) => `<a href="#" class="cr-link" data-url="${esc(s.url)}">${esc(s.name)} ↗</a>`).join("");
  p.innerHTML = `<div class="tool-head"><h3>Credits</h3><span class="muted small">${c.source === "edited" ? "Edited by you" : rows.length ? "From the music databases" : ""}</span></div>
    ${groups.length ? `<dl class="credits">${groups.map((g) => `<dt>${esc(g.role)}</dt><dd>${g.people.map(person).join(", ")}</dd>`).join("")}</dl>` : `<p class="small muted">MusicBrainz and Discogs don't list credits for this song yet. You can add who sang, played and wrote it with Edit${c.source === "auto" ? "" : ""}. For more songs, add a free Discogs or Genius token in Settings.</p>`}
    ${srcs ? `<div class="cr-sources"><span class="muted small">Sources</span>${srcs}</div>` : ""}
    <div class="tool-foot"><button class="sbtn" id="cr-edit">Edit</button><button class="sbtn" id="cr-again" title="Look this song up again">Look Up Again</button></div>`;
  $("cr-edit").onclick = () => drawCredits(true);
  $("cr-again").onclick = async () => { await invoke("credits_forget", { id }); drawCredits(false); };
  p.querySelectorAll(".cr-link").forEach((a) => (a.onclick = (e) => { e.preventDefault(); invoke("open_url", { url: a.dataset.url }); }));
}
const CR_ROLES = ["Vocals", "Backing Vocals", "Guitar", "Bass", "Drums", "Keyboards", "Piano", "Synthesizer", "Strings", "Horns", "Percussion", "Programming", "Songwriter", "Composer", "Lyricist", "Producer", "Mixing", "Mastering", "Engineer"];
function crRow(r) {
  return `<div class="cr-row" data-role="${esc(r.role)}" data-name="${esc(r.name)}" data-src="${esc(r.source || "")}" data-url="${esc(r.url || "")}"><input class="cr-role" list="cr-roles" value="${esc(r.role)}" placeholder="Instrument or role"><input class="cr-name" value="${esc(r.name)}" placeholder="Name"><button class="mini-b" data-rm title="Remove">✕</button></div>`;
}
function wireCr() {
  if (!$("cr-roles")) document.body.insertAdjacentHTML("beforeend", `<datalist id="cr-roles">${CR_ROLES.map((r) => `<option value="${r}">`).join("")}</datalist>`);
  $("cr-rows").querySelectorAll("[data-rm]").forEach((b) => (b.onclick = () => b.parentElement.remove()));
}

// ------------------------------------------------------------ Sleep & Wake
function drawSleep() {
  const p = $("tool-panel");
  const left = SLEEP.at ? Math.max(0, Math.round((SLEEP.at - Date.now()) / 60000)) : 0;
  p.innerHTML = `<div class="tool-head"><h3>Sleep &amp; Wake</h3></div>
    <div class="prac-row"><span>Sleep</span><div class="seg" id="sl-seg">${[["off", "Off"], ["15", "15 min"], ["30", "30 min"], ["45", "45 min"], ["60", "1 hour"], ["song", "End of song"]].map(([v, n]) => `<button data-v="${v}" class="${(SLEEP.mode || "off") === v ? "on" : ""}">${n}</button>`).join("")}</div></div>
    <label class="radio small"><input type="checkbox" id="sl-dj" ${SLEEP.windDown ? "checked" : ""}> Wind down with Encore DJ (calm songs, then a slow fade)</label>
    <div class="small muted" id="sl-status">${SLEEP.mode === "song" ? "Stops after this song." : SLEEP.at ? `Fades out and stops in about ${left} min.` : ""}</div>
    <div class="prac-row" style="margin-top:12px"><span>Wake</span><input type="time" id="wk-time" value="${SLEEP.wake}"><button class="sbtn" id="wk-set">${SLEEP.wakeTimer ? "Turn Off" : "Set Alarm"}</button></div>
    <p class="small muted">Gleam wakes you with Encore DJ, starting quietly and getting louder over two minutes. Leave Gleam open and your computer awake.</p>`;
  p.querySelectorAll("#sl-seg button").forEach((b) => (b.onclick = () => setSleep(b.dataset.v)));
  $("sl-dj").onchange = (e) => (SLEEP.windDown = e.target.checked);
  $("wk-set").onclick = () => {
    if (SLEEP.wakeTimer) { clearTimeout(SLEEP.wakeTimer); SLEEP.wakeTimer = 0; SLEEP.wake = ""; drawSleep(); return; }
    const v = $("wk-time").value;
    if (!v) return;
    const [h, m] = v.split(":").map(Number), when = new Date();
    when.setHours(h, m, 0, 0);
    if (when <= new Date()) when.setDate(when.getDate() + 1);
    SLEEP.wake = v;
    SLEEP.wakeTimer = setTimeout(wakeUp, when - Date.now());
    setStatus(`Alarm set for ${when.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}`);
    drawSleep();
  };
}

function setSleep(v) {
  clearInterval(SLEEP.timer);
  SLEEP.mode = v === "off" ? "" : v;
  SLEEP.at = /^\d+$/.test(v) ? Date.now() + v * 60000 : 0;
  SLEEP.songId = v === "song" ? S.status && S.status.track_id : null;
  SLEEP.volume = null;
  if (SLEEP.mode && SLEEP.windDown) invoke("dj_switch", { text: "something chill" }).catch(() => startDjSession());
  if (SLEEP.mode) SLEEP.timer = setInterval(sleepTick, 1000);
  if (TOOL.open === "sleep") drawSleep();
}

function sleepTick() {
  const st = S.status;
  if (!st) return;
  let left = Infinity;
  if (SLEEP.at) left = (SLEEP.at - Date.now()) / 1000;
  if (SLEEP.mode === "song") left = st.track_id !== SLEEP.songId ? 0 : (st.duration - st.position);
  if (left < 60) {
    // fade over the last minute
    if (SLEEP.volume == null) SLEEP.volume = st.volume;
    invoke("set_volume", { volume: SLEEP.volume * Math.max(0, left / 60) });
  }
  if (left <= 0) {
    invoke("transport", { action: "pause" });
    if (DJ.state && DJ.state.active) invoke("dj_end");
    const v = SLEEP.volume;
    setTimeout(() => v != null && invoke("set_volume", { volume: v }), 1500);
    clearInterval(SLEEP.timer);
    SLEEP.mode = ""; SLEEP.at = 0;
    setStatus("Good night 🌙");
    if (TOOL.open === "sleep") drawSleep();
  }
}

async function wakeUp() {
  SLEEP.wakeTimer = 0;
  const target = (S.settings && S.settings.volume) || 0.8;
  await invoke("set_volume", { volume: 0.02 });
  try { await startDjSession(); } catch (e) { invoke("transport", { action: "play" }); }
  const t0 = Date.now();
  const ramp = setInterval(() => {
    const k = Math.min(1, (Date.now() - t0) / 120000);
    invoke("set_volume", { volume: 0.02 + (target - 0.02) * k });
    if (k >= 1) clearInterval(ramp);
  }, 2000);
  setStatus("Good morning ☀️");
}

// ------------------------------------------------------------ recording
async function toggleRec() {
  if (!REC.on) {
    try {
      const d = new Date(), z = (n) => String(n).padStart(2, "0");
      await invoke("record_start", { stamp: `${d.getFullYear()}-${z(d.getMonth() + 1)}-${z(d.getDate())} ${z(d.getHours())}.${z(d.getMinutes())}` });
      REC.on = true;
      REC.t0 = performance.now();
      REC.list = [];
      const t = S.status && S.byId.get(S.status.track_id);
      if (t) REC.list.push([0, `${t.artist} — ${t.title}`]);
      setStatus("Recording what Gleam plays…");
    } catch (e) { setStatus(String(e)); }
  } else {
    REC.on = false;
    try {
      const path = await invoke("record_stop", { tracklist: REC.list });
      setStatus(`Saved your mix: ${path.split(/[\\/]/).pop()} (with its tracklist)`);
    } catch (e) { setStatus(String(e)); }
  }
  $("np-rec").setAttribute("aria-pressed", REC.on);
  document.body.classList.toggle("recording", REC.on);
}

function musicTrackChanged(t) {
  if (REC.on && t) REC.list.push([(performance.now() - REC.t0) / 1000, `${t.artist} — ${t.title}`]);
  PRACTICE.a = PRACTICE.b = null;
  if (TOOL.open) drawTool();
  if (KAR.on) karStop();
}

// ------------------------------------------------------------ karaoke scoring
const KAR = { on: false, melody: [], hist: [], hits: 0, total: 0, timer: 0 };

async function karStart() {
  const id = S.status && S.status.track_id;
  if (id == null) return setStatus("Play a song first.");
  if (KAR.waiting) return;
  KAR.waiting = id;
  $("kar").hidden = false;
  $("kar-msg").textContent = "Getting ready…";
  // Sing separates the singer first (once per song); wait for it here
  // instead of asking you to press again
  for (let tries = 0; ; tries++) {
    try {
      KAR.melody = await invoke("karaoke_start", { id });
      break;
    } catch (e) {
      const m = String(e);
      if (KAR.waiting !== id || (S.status && S.status.track_id !== id)) { KAR.waiting = 0; return; }
      if (m === "preparing" && tries < 200) {
        $("kar-msg").textContent = "Learning the song's melody… (about a minute the first time)";
        await new Promise((r) => setTimeout(r, 3000));
        continue;
      }
      if (m.startsWith("Waiting for the microphone") && tries < 60) {
        $("kar-msg").textContent = m;
        await new Promise((r) => setTimeout(r, 1500));
        continue;
      }
      KAR.waiting = 0;
      $("kar-msg").innerHTML = esc(m) + (m.includes("Privacy") ? ` <a href="#" id="kar-priv">Open Settings</a>` : "");
      if ($("kar-priv")) $("kar-priv").onclick = (ev) => { ev.preventDefault(); invoke("open_privacy", { what: "microphone" }); };
      setStatus(m);
      return;
    }
  }
  KAR.waiting = 0;
  $("kar-msg").textContent = "Sing along! Your notes show in gold.";
  KAR.on = true; KAR.hist = []; KAR.hits = 0; KAR.total = 0;
  KAR.timer = setInterval(karTick, 60);
}

function karStop() {
  KAR.on = false;
  KAR.waiting = 0;
  clearInterval(KAR.timer);
  invoke("karaoke_stop");
  if (KAR.total > 20) $("kar-msg").textContent = karVerdict();
}

function karVerdict() {
  const s = KAR.total ? Math.round((KAR.hits / KAR.total) * 100) : 0;
  return s >= 85 ? `${s}: Superstar! ⭐` : s >= 65 ? `${s}: Great singing!` : s >= 40 ? `${s}: Nice, keep going!` : `${s}: Warming up…`;
}

async function karTick() {
  const st = S.status;
  if (!st || st.state !== "playing") return;
  const pos = S.clock ? S.clock.pos + ((performance.now() - S.clock.at) / 1000) * (S.clock.speed || 1) : st.position;
  const [hz, lvl] = await invoke("karaoke_hear");
  const target = KAR.melody[Math.floor(pos * 50)] || 0;
  // shifted by Sing's key change, if any
  const tgt = target ? target * Math.pow(2, (NP.sing.key || 0) / 12) : 0;
  let hit = null;
  if (tgt && lvl > 0.01) {
    KAR.total++;
    if (hz) {
      const d = 12 * Math.log2(hz / tgt), m = ((d % 12) + 12) % 12, off = Math.min(m, 12 - m);
      hit = off < 1.0;
      if (hit) KAR.hits++;
    }
  }
  KAR.hist.push({ pos, tgt, hz, hit });
  if (KAR.hist.length > 120) KAR.hist.shift();
  $("kar-score").textContent = KAR.total ? Math.round((KAR.hits / KAR.total) * 100) : 0;
  drawKar(pos);
}

function drawKar(pos) {
  const c = $("kar-lane"), w = (c.width = c.clientWidth * (devicePixelRatio || 1)), h = c.height;
  const x = c.getContext("2d");
  x.clearRect(0, 0, w, h);
  const note = (f) => (f ? 12 * Math.log2(f / 440) + 69 : null);
  // the melody ahead and behind, as bars
  const span = 6, x0 = w * 0.3, px = w / span;
  const mids = KAR.melody.slice(Math.max(0, Math.floor((pos - 2) * 50)), Math.floor((pos + 4) * 50)).filter(Boolean).map(note);
  const center = mids.length ? mids.reduce((a, b) => a + b) / mids.length : 60;
  const y = (n) => h / 2 - (n - center) * 5;
  x.fillStyle = "rgba(255,255,255,.18)";
  for (let k = Math.floor((pos - 2) * 50); k < (pos + 4) * 50; k++) {
    const f = KAR.melody[k];
    if (!f) continue;
    const xx = x0 + (k / 50 - pos) * px;
    x.fillRect(xx, y(note(f)) - 3, px / 50 + 1, 6);
  }
  x.fillStyle = "rgba(255,255,255,.5)";
  x.fillRect(x0, 0, 1, h);
  // your voice
  for (const p of KAR.hist) {
    if (!p.hz) continue;
    let n = note(p.hz);
    while (n - center > 6) n -= 12;
    while (center - n > 6) n += 12;
    x.fillStyle = p.hit ? "#ffd23f" : "rgba(255,120,120,.8)";
    x.beginPath();
    x.arc(x0 + (p.pos - pos) * px, y(n), 3.5, 0, 7);
    x.fill();
  }
}

// ------------------------------------------------------------ start
function initMusic() {
  document.querySelectorAll("[data-tool]").forEach((b) => (b.onclick = () => openTool(b.dataset.tool)));
  $("np-rec").onclick = toggleRec;
  $("kar-btn").onclick = () => (KAR.on ? karStop() : karStart());
  $("kar-stop").onclick = karStop;
  listen("stems-progress", (e) => {
    STEMS.job = e.payload;
    if (TOOL.open === "stems" && $("stems-status")) {
      const j = e.payload;
      $("stems-status").textContent = j.state === "working" ? `${j.message || "Working"}… ${Math.round(j.progress * 100)}%` : j.state === "ready" ? "Ready: every part is live." : j.message || "";
      if (j.state === "ready") drawStems();
    }
  });
  listen("stems-install", (e) => {
    const p = e.payload;
    if ($("stems-bar") && p.total) $("stems-bar").querySelector("i").style.width = `${(p.done / p.total) * 100}%`;
    if (p.finished) {
      STEMS.info = null;
      if (p.error) setStatus(`Couldn't download Stems Pro: ${p.error}`);
      else { setStatus("Stems Pro is ready."); pushStems({ ...STEMS.ctl, on: true }); }
      if (TOOL.open === "stems") drawStems();
    }
  });
  setInterval(tickPractice, 120);
}
