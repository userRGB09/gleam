// Gleam Media Player — Now Playing: visualizers (built-in and add-on),
// full screen, synced lyrics and Sing.
"use strict";

const BUILTIN_VIZ = [["bars", "Bars"], ["wave", "Wave"], ["sunrays", "Sunrays"]];
const NP = { plugins: [], lyrics: null, lineIdx: -1, sing: { vocals: 1, key: 0, speed: 1 }, singOn: false, fsTimer: 0 };

async function initNowPlaying() {
  await refreshVizPicker();
  setViz(S.settings.visualizer || "bars", false);
  NP.showLyrics = S.settings.show_lyrics !== false;
  $("np-lyrics-btn").setAttribute("aria-pressed", NP.showLyrics);
  $("np-lyrics").hidden = !NP.showLyrics;
  $("np-lyrics-btn").onclick = () => setShowLyrics(!NP.showLyrics);
  $("np-full-btn").onclick = enterFullScreen;
  $("np-sing-btn").onclick = () => toggleSingPanel();
  $("viz-more").onclick = openGallery;
  $("gal-close").onclick = () => ($("gallery").hidden = true);
  $("gal-file").onclick = addVizFromFile;
  wireFullScreen();
  wireSing();
  wireSingAi();
  wireDj();
  window.addEventListener("message", (e) => {
    if (e.data && e.data.type === "viz-error") setStatus(`This visualizer stopped: ${e.data.message}`);
  });
  invoke("set_crossfade", { secs: S.settings.crossfade || 0 }).catch(() => {});
}

function setShowLyrics(on) {
  NP.showLyrics = on;
  $("np-lyrics-btn").setAttribute("aria-pressed", on);
  $("np-lyrics").hidden = !on;
  $("fs-lyrics").hidden = !on;
  S.settings.show_lyrics = on;
  invoke("save_settings", { settings: S.settings });
}

// ------------------------------------------------------------ visualizers
async function refreshVizPicker() {
  NP.plugins = await invoke("viz_plugins").catch(() => []);
  const items = [...BUILTIN_VIZ, ...NP.plugins.map((p) => ["plugin:" + p.id, p.name])];
  $("viz-pick").innerHTML = items.map(([k, n]) => `<button data-viz="${esc(k)}" class="${S.viz === k ? "on" : ""}">${esc(n)}</button>`).join("");
  $("viz-pick").querySelectorAll("button").forEach((b) => (b.onclick = () => setViz(b.dataset.viz)));
}

function setViz(v, save = true) {
  if (v.startsWith("plugin:") && !NP.plugins.some((p) => "plugin:" + p.id === v)) v = "bars";
  S.viz = v;
  document.querySelectorAll("#viz-pick button").forEach((b) => b.classList.toggle("on", b.dataset.viz === v));
  mountPlugin();
  if (save && S.settings && S.settings.visualizer !== v) {
    S.settings.visualizer = v;
    invoke("save_settings", { settings: S.settings });
  }
}

function cycleViz() {
  const all = [...BUILTIN_VIZ.map((b) => b[0]), ...NP.plugins.map((p) => "plugin:" + p.id)];
  setViz(all[(all.indexOf(S.viz) + 1) % all.length]);
}

// Add-on visualizers draw inside a sandboxed frame: scripts may run, but the
// frame has no origin, no network (CSP) and no access to Gleam itself.
const HOST = `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:">
<style>html,body{margin:0;height:100%;overflow:hidden;background:transparent}canvas{display:block;width:100%;height:100%}</style></head>
<body><canvas id="c"></canvas><script>
(function(){
  var viz=null, frame=null, ready=false, canvas=document.getElementById('c');
  window.gleam={ visualizer:function(v){ viz=v; }, canvas:canvas };
  addEventListener('message', function(e){ if(e.data && e.data.type==='frame'){ frame=e.data.frame; } });
  function report(err){ parent.postMessage({type:'viz-error', message:String(err && err.message || err)}, '*'); viz=null; }
  function loop(t){
    requestAnimationFrame(loop);
    if(!viz || !frame) return;
    var d=window.devicePixelRatio||1, w=innerWidth, h=innerHeight;
    if(canvas.width!==Math.round(w*d)||canvas.height!==Math.round(h*d)){ canvas.width=Math.round(w*d); canvas.height=Math.round(h*d); ready=false; }
    var info={ canvas:canvas, width:w, height:h, dpr:d };
    try{
      if(!ready){ ready=true; if(viz.setup) viz.setup(info); else if(viz.resize) viz.resize(info); }
      var f=Object.assign({}, frame, info, { time:t/1000 });
      viz.draw(f);
    }catch(err){ report(err); }
  }
  requestAnimationFrame(loop);
})();
<\/script><script>
__CODE__
<\/script></body></html>`;

async function mountPlugin() {
  document.querySelectorAll(".viz-wrap iframe, .fs-stage iframe").forEach((f) => f.remove());
  NP.frame = null;
  const plugin = S.viz.startsWith("plugin:");
  $("viz").style.visibility = plugin ? "hidden" : "visible";
  $("fs-canvas").style.visibility = plugin ? "hidden" : "visible";
  if (!plugin) return;
  let code;
  try { code = await invoke("viz_plugin_code", { id: S.viz.slice(7) }); } catch (e) { setStatus(String(e)); return; }
  const f = document.createElement("iframe");
  f.setAttribute("sandbox", "allow-scripts");
  f.setAttribute("title", "Visualizer");
  f.srcdoc = HOST.replace("__CODE__", () => code.replace(/<\/script/gi, "<\\/script"));
  ($("fs").hidden ? $("viz-wrap") : $("fs-stage")).appendChild(f);
  NP.frame = f;
}

function feedPlugin(f, ts) {
  if (!NP.frame || !NP.frame.contentWindow) return;
  const t = S.status.track_id != null ? S.byId.get(S.status.track_id) : null;
  const cs = getComputedStyle(document.documentElement);
  const frame = {
    bands: f ? f.bands : new Array(64).fill(0),
    wave: f ? f.wave : new Array(512).fill(0),
    level: f ? f.level : 0,
    beat: f ? !!f.beat : false,
    playing: S.status.state === "playing",
    position: S.status.position || 0,
    bpm: t ? t.bpm : 0,
    key: t ? t.key : "",
    track: t ? { title: t.title, artist: t.artist, album: t.album } : null,
    colors: { accent: cs.getPropertyValue("--orange").trim(), light: cs.getPropertyValue("--orange-hi").trim(), skin: document.documentElement.dataset.skin },
  };
  NP.frame.contentWindow.postMessage({ type: "frame", frame }, "*");
}

// ---------- gallery
async function openGallery() {
  $("gallery").hidden = false;
  const body = $("gal-body");
  const installed = NP.plugins.map((p) => `<div class="gal-item"><div><b>${esc(p.name)}</b><span class="muted">${esc([p.author, p.version && "v" + p.version].filter(Boolean).join(" · "))}${p.description ? " — " + esc(p.description) : ""}</span></div>
      <button class="sbtn" data-use="${esc(p.id)}">Use</button><button class="sbtn" data-rm="${esc(p.id)}">Remove</button></div>`).join("");
  body.innerHTML = `<h3>Installed</h3>${installed || `<p class="muted">No add-on visualizers yet.</p>`}<h3>Get more</h3><div id="gal-list"><div class="busy"><div class="spin"></div>Loading the gallery…</div></div>`;
  body.querySelectorAll("[data-use]").forEach((b) => (b.onclick = () => { setViz("plugin:" + b.dataset.use); $("gallery").hidden = true; }));
  body.querySelectorAll("[data-rm]").forEach((b) => (b.onclick = async () => {
    await invoke("viz_remove", { id: b.dataset.rm });
    if (S.viz === "plugin:" + b.dataset.rm) setViz("bars");
    await refreshVizPicker();
    openGallery();
  }));
  let list;
  try { list = await invoke("viz_gallery"); } catch (e) {
    $("gal-list").innerHTML = `<p class="muted">${esc(String(e))}</p>`;
    return;
  }
  $("gal-list").innerHTML = list.length ? list.map((g, i) => `<div class="gal-item"><div><b>${esc(g.name)}</b><span class="muted">${esc([g.author, g.version && "v" + g.version].filter(Boolean).join(" · "))}${g.description ? " — " + esc(g.description) : ""}</span></div>
      <button class="sbtn${g.installed ? "" : " primary"}" data-get="${i}">${g.installed ? "Update" : "Get"}</button></div>`).join("") : `<p class="muted">The gallery is empty.</p>`;
  $("gal-list").querySelectorAll("[data-get]").forEach((b) => (b.onclick = async () => {
    b.disabled = true;
    b.textContent = "Getting…";
    try {
      const p = await invoke("viz_install_url", { url: list[+b.dataset.get].url });
      await refreshVizPicker();
      setViz("plugin:" + p.id);
      openGallery();
    } catch (e) { b.textContent = "Couldn't get it"; setStatus(String(e)); }
  }));
}

async function addVizFromFile() {
  let path;
  try {
    path = await invoke("plugin:dialog|open", { options: { multiple: false, filters: [{ name: "Gleam visualizer", extensions: ["gleamviz", "js"] }] } });
  } catch (e) { return; }
  if (!path) return;
  try {
    const p = await invoke("viz_install_file", { path });
    await refreshVizPicker();
    setViz("plugin:" + p.id);
    openGallery();
  } catch (e) { setStatus(String(e)); }
}

// ------------------------------------------------------------ full screen
function win() { return T.window && T.window.getCurrentWindow ? T.window.getCurrentWindow() : null; }

async function enterFullScreen() {
  $("fs").hidden = false;
  $("fs-lyrics").hidden = !NP.showLyrics;
  const t = S.status.track_id != null ? S.byId.get(S.status.track_id) : null;
  if (t) updateFsInfo(t);
  mountPlugin();
  wakeFs();
  try { await win()?.setFullscreen(true); } catch (e) { /* stays a full-window view */ }
}

async function exitFullScreen() {
  $("fs").hidden = true;
  mountPlugin();
  try { await win()?.setFullscreen(false); } catch (e) {}
}

function wakeFs() {
  $("fs").classList.add("awake");
  clearTimeout(NP.fsTimer);
  NP.fsTimer = setTimeout(() => $("fs").classList.remove("awake"), 2500);
}

async function updateFsInfo(t) {
  $("fs-title").textContent = t.title;
  $("fs-artist").textContent = `${t.artist}${t.album ? " — " + t.album : ""}`;
  const url = await artFor(t.id, 300);
  $("fs-art").hidden = !url;
  if (url) $("fs-art").src = url;
}

function wireFullScreen() {
  $("fs").addEventListener("mousemove", wakeFs);
  $("fs").addEventListener("click", wakeFs);
  $("fs-exit").onclick = exitFullScreen;
  $("fs-prev").onclick = () => invoke("transport", { action: "prev" });
  $("fs-next").onclick = () => invoke("transport", { action: "next" });
  $("fs-play").onclick = () => invoke("transport", { action: "toggle" });
  $("fs-viz").onclick = cycleViz;
  $("fs-lyr").onclick = () => setShowLyrics(!NP.showLyrics);
  $("fs").addEventListener("dblclick", exitFullScreen);
}

// ------------------------------------------------------------ lyrics
async function loadLyrics(t) {
  NP.lyrics = null;
  NP.lineIdx = -1;
  NP.trackId = t.id;
  $("lyr-lines").innerHTML = `<div class="lyr-empty muted">Looking for lyrics…</div>`;
  $("lyr-foot").textContent = "";
  $("fs-now").textContent = "";
  $("fs-next").textContent = "";
  let l;
  try { l = await invoke("lyrics_for", { id: t.id, fetch: true }); } catch (e) { l = null; }
  if (NP.trackId !== t.id) return; // the song changed meanwhile
  NP.lyrics = l;
  const box = $("lyr-lines");
  if (!l || (!l.lines.length && !l.instrumental)) {
    box.innerHTML = `<div class="lyr-empty">No lyrics for this song.</div>`;
    return;
  }
  if (l.instrumental) {
    box.innerHTML = `<div class="lyr-empty">Instrumental. No lyrics needed.</div>`;
    return;
  }
  box.classList.toggle("lyr-plain", !l.timed);
  box.innerHTML = l.lines.map((ln, i) => `<p class="lyr-line" data-i="${i}">${lineHtml(ln) || "♪"}</p>`).join("");
  if (l.timed) {
    box.querySelectorAll(".lyr-line").forEach((p) => (p.onclick = () => {
      const ln = l.lines[+p.dataset.i];
      if (ln.t != null) invoke("seek", { secs: ln.t });
    }));
  }
  $("lyr-foot").textContent = l.timed ? (l.source === "lrclib" ? "Lyrics from LRCLIB" : "") : "These lyrics aren't timed.";
  if (!l.timed) $("fs-now").textContent = "";
}

function lineHtml(ln) {
  if (!ln.words || !ln.words.length) return esc(ln.text);
  const first = ln.text.indexOf(ln.words[0][1].trim());
  const lead = first > 0 ? esc(ln.text.slice(0, first)) : "";
  return lead + ln.words.map(([t, w], k) => `<span class="w" data-k="${k}">${esc(w)}</span>`).join("");
}

function nowPos() {
  const c = S.clock;
  if (!c) return 0;
  return c.playing ? c.pos + ((performance.now() - c.at) / 1000) * c.speed : c.pos;
}

function tickLyrics() {
  const l = NP.lyrics;
  if (!l || !l.timed || !l.lines.length) return;
  const pos = nowPos() + 0.15; // show a line just before it's sung
  let i = -1;
  for (let k = 0; k < l.lines.length; k++) {
    if (l.lines[k].t <= pos) i = k;
    else break;
  }
  if (i !== NP.lineIdx) {
    NP.lineIdx = i;
    const lines = $("lyr-lines").querySelectorAll(".lyr-line");
    lines.forEach((p, k) => {
      p.classList.toggle("now", k === i);
      p.classList.toggle("past", k < i);
    });
    const cur = lines[i];
    if (cur && !$("np-lyrics").hidden) {
      const sc = $("lyr-scroll");
      sc.scrollTop = cur.offsetTop - sc.clientHeight / 2 + cur.clientHeight / 2;
    }
    const ln = l.lines[i], nx = l.lines[i + 1];
    $("fs-now").innerHTML = ln ? lineHtml(ln) : "";
    $("fs-next").textContent = nx ? nx.text : "";
  }
  // word by word, when the .lrc has word timing
  const ln = l.lines[i];
  if (ln && ln.words && ln.words.length) {
    for (const root of [$("lyr-lines").querySelector(".lyr-line.now"), $("fs-now")]) {
      root?.querySelectorAll(".w").forEach((w) => w.classList.toggle("on", ln.words[+w.dataset.k][0] <= pos));
    }
  }
}

// ------------------------------------------------------------ Sing
function toggleSingPanel(force) {
  const on = force ?? $("sing-panel").hidden;
  $("sing-panel").hidden = !on;
  $("np-sing-btn").setAttribute("aria-pressed", on);
  if (on) drawSingAi();
  if (on && NP.sing.vocals === 1) {
    // opening Sing turns the singer down, like Encore
    NP.sing.vocals = 0.15;
    pushSing();
  }
  drawSing();
}

function drawSing() {
  $("sing-vocals").value = Math.round(NP.sing.vocals * 100);
  $("sing-vocals-v").textContent = `${Math.round(NP.sing.vocals * 100)}%`;
  $("sing-key-v").textContent = NP.sing.key > 0 ? `+${NP.sing.key}` : `${NP.sing.key}`;
  $("sing-speed").value = Math.round(NP.sing.speed * 100);
  $("sing-speed-v").textContent = `${Math.round(NP.sing.speed * 100)}%`;
}

let singTimer = 0;
function pushSing() {
  clearTimeout(singTimer);
  singTimer = setTimeout(() => invoke("set_sing", { sing: NP.sing }).catch((e) => setStatus(String(e))), 60);
  drawSing();
}

function wireSing() {
  $("sing-vocals").oninput = (e) => { NP.sing.vocals = e.target.value / 100; pushSing(); };
  $("sing-speed").oninput = (e) => { NP.sing.speed = e.target.value / 100; pushSing(); };
  $("sing-key-dn").onclick = () => { NP.sing.key = Math.max(-6, NP.sing.key - 1); pushSing(); };
  $("sing-key-up").onclick = () => { NP.sing.key = Math.min(6, NP.sing.key + 1); pushSing(); };
  $("sing-reset").onclick = () => { NP.sing = { vocals: 1, key: 0, speed: 1 }; pushSing(); };
  listen("sing-progress", (e) => {
    NP.singJob = e.payload;
    drawSingStatus();
  });
  setInterval(drawSingStatus, 1000);
}

function drawSingStatus() {
  if ($("sing-panel").hidden) return;
  const st = S.status || {};
  const j = NP.singJob;
  let text;
  if (st.sing_stems) text = `Using separated vocals${j && j.engine ? ` (made with ${j.engine})` : ""}.`;
  else if (j && j.track_id === st.track_id && j.state === "working") text = `Separating the vocals with ${j.engine}… ${Math.round(j.progress * 100)}%. Until then, a simpler filter turns the singer down.`;
  else if (j && j.state === "unavailable") text = j.message;
  else if (j && j.state === "error") text = `Couldn't separate the vocals: ${j.message}`;
  else if (NP.sing.vocals < 1) text = "Getting the vocals ready…";
  else text = "";
  $("sing-status").textContent = text;
}

// ------------------------------------------------------------ Encore DJ
const DJ = { state: { active: false } };

function drawDjCard(s) {
  DJ.state = s;
  $("np-dj-btn").setAttribute("aria-pressed", s.active);
  $("dj-card").hidden = !s.active;
  $("np-kicker").textContent = s.active ? "ENCORE DJ" : "NOW PLAYING";
  $("dj-seg").textContent = s.segment || "";
  $("dj-say").textContent = s.caption ? `“${s.caption}”` : "";
  const n = s.up_next != null ? S.byId.get(s.up_next) : null;
  $("dj-next").textContent = n ? `Up next: ${n.title} — ${n.artist}` : "";
  $("fs-dj").textContent = s.active ? `Encore DJ · ${s.segment || ""}` : "";
}

async function startDjSession() {
  showTab("nowplaying");
  $("np-dj-btn").disabled = true;
  $("dj-card").hidden = false;
  $("dj-say").textContent = "Picking your first songs…";
  // analyse the rest of the library meanwhile: the DJ mixes better with it
  invoke("dj_analyze", { ids: null }).catch(() => {});
  try {
    drawDjCard(await invoke("dj_start"));
  } catch (e) {
    $("dj-card").hidden = true;
    setStatus(String(e));
  }
  $("np-dj-btn").disabled = false;
}

function wireDj() {
  $("np-dj-btn").onclick = () => (DJ.state.active ? invoke("dj_end") : startDjSession());
  $("ql-dj").onclick = startDjSession;
  $("dj-stop").onclick = () => invoke("dj_end");
  $("dj-switch").onclick = async () => {
    $("dj-switch").disabled = true;
    try { await invoke("dj_switch", { text: null }); } catch (e) { setStatus(String(e)); }
    $("dj-switch").disabled = false;
  };
  $("dj-ask").onsubmit = async (e) => {
    e.preventDefault();
    const text = $("dj-ask-text").value.trim();
    if (!text) return;
    $("dj-ask-text").value = "";
    $("dj-say").textContent = "On it…";
    try { await invoke("dj_switch", { text }); } catch (err) { $("dj-say").textContent = String(err); }
  };
  listen("dj-state", (e) => { drawDjCard(e.payload); setTimeout(renderQueue, 200); });
  invoke("dj_state").then(drawDj).catch(() => {});
}

// ---------- AI vocals download (Sing)
async function drawSingAi() {
  const info = await invoke("sing_info").catch(() => null);
  NP.singInfo = info;
  $("sing-ai").hidden = !info || !info.supported || info.installed;
  if (info && !info.supported && !$("sing-panel").hidden) $("sing-status").textContent = info.message;
}

function wireSingAi() {
  $("sing-get").onclick = () => {
    $("sing-get").disabled = true;
    $("sing-get").textContent = "Downloading…";
    $("sing-get-bar").hidden = false;
    invoke("sing_install");
  };
  listen("sing-install", (e) => {
    const p = e.payload;
    if (p.total) $("sing-get-bar").querySelector("i").style.width = `${(p.done / p.total) * 100}%`;
    if (p.finished) {
      $("sing-get").disabled = false;
      $("sing-get").textContent = "Download AI Vocals";
      $("sing-get-bar").hidden = true;
      if (p.error) setStatus(`Couldn't download the AI vocals: ${p.error}`);
      drawSingAi();
    }
  });
}

async function fillDjSettings() {
  const voices = await invoke("dj_voices").catch(() => []);
  $("set-djvoice").innerHTML = `<option value="">System voice</option>` + voices.map((v) => `<option>${esc(v)}</option>`).join("");
  $("set-djvoice").value = draft.dj_voice || "";
  $("set-djtalk").value = draft.dj_talk || "sometimes";
  $("set-djvoice").onchange = (e) => (draft.dj_voice = e.target.value);
  $("set-djtalk").onchange = (e) => (draft.dj_talk = e.target.value);
}
