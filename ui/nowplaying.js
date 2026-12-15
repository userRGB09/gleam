// Gleam Media Player — Now Playing: visualizers (built-in and add-on),
// full screen, synced lyrics and Sing.
"use strict";

const BUILTIN_VIZ = [["bars", "Bars"], ["wave", "Wave"], ["sunrays", "Sunrays"], ["milkdrop", "MilkDrop"], ["shaders", "Shaders"],
  ["builtin:alchemy", "Alchemy"], ["builtin:bars-waves", "Bars & Waves"], ["builtin:ambience", "Ambience"], ["builtin:battery", "Battery"]];
// visualizers drawn in a frame (add-ons, the built-in ones written as add-ons, MilkDrop)
const framed = (v) => v.startsWith("plugin:") || v.startsWith("builtin:") || v === "milkdrop" || v === "shaders";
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
  wireMilk();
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
  const plugin = framed(S.viz);
  $("viz").style.visibility = plugin ? "hidden" : "visible";
  $("fs-canvas").style.visibility = plugin ? "hidden" : "visible";
  $("milk-bar").hidden = S.viz !== "milkdrop" && S.viz !== "shaders";
  if (!plugin) return;
  if (S.viz === "milkdrop") return mountMilk();
  if (S.viz === "shaders") return mountShaders();
  let code;
  try {
    code = S.viz.startsWith("builtin:")
      ? await fetch(`viz/${S.viz.slice(8)}.js`).then((r) => r.text())
      : await invoke("viz_plugin_code", { id: S.viz.slice(7) });
  } catch (e) { setStatus(String(e)); return; }
  const f = document.createElement("iframe");
  f.setAttribute("sandbox", "allow-scripts");
  f.setAttribute("title", "Visualizer");
  f.srcdoc = HOST.replace("__CODE__", () => code.replace(/<\/script/gi, "<\\/script"));
  ($("fs").hidden ? $("viz-wrap") : $("fs-stage")).appendChild(f);
  NP.frame = f;
}

// ---------- MilkDrop: butterchurn (WebGL 2) in a sandboxed frame. It needs
// eval to compile presets, which the frame allows; it still has no network
// and no access to Gleam.
const MILK_HOST = `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval'; style-src 'unsafe-inline'; img-src data: blob:">
<style>html,body{margin:0;height:100%;overflow:hidden;background:#000}canvas{display:block;width:100%;height:100%}</style></head>
<body><canvas id="c"></canvas><script>
(function(){
  var canvas=document.getElementById('c'), vis=null, frame=null, ac=null, builtin={};
  var L=new Uint8Array(1024), R=new Uint8Array(1024), M=new Uint8Array(1024);
  function say(m){ parent.postMessage(m,'*'); }
  function size(){ var d=window.devicePixelRatio||1, w=innerWidth, h=innerHeight; canvas.width=Math.round(w*d); canvas.height=Math.round(h*d); if(vis) vis.setRendererSize(canvas.width, canvas.height); }
  addEventListener('resize', size);
  addEventListener('message', function(e){
    var m=e.data||{};
    try{
      if(m.type==='libs'){
        m.code.forEach(function(c){ (0,eval)(c); });
        var bc=window.butterchurn && (window.butterchurn.default||window.butterchurn);
        var gl=document.createElement('canvas').getContext('webgl2');
        if(!bc || !gl){ say({type:'milk-error', message:'MilkDrop needs WebGL 2, which this computer’s graphics don’t offer.'}); return; }
        ac=new (window.AudioContext||window.webkitAudioContext)();
        size();
        vis=bc.createVisualizer(ac, canvas, {width:canvas.width, height:canvas.height, pixelRatio:1, textureRatio:1});
        builtin=(window.butterchurnPresetsMinimal && window.butterchurnPresetsMinimal.getPresets()) || {};
        say({type:'milk-ready', builtin:Object.keys(builtin)});
        requestAnimationFrame(loop);
      } else if(m.type==='preset' && vis){
        var conv=function(t){ var s=String(t||'').trim(); if(s.charAt(0)==='{'){ return JSON.parse(s); } return window.milkdropPresetConverter.convertPreset(s); };
        Promise.resolve().then(function(){ return m.builtin ? builtin[m.builtin] : conv(m.milk); }).then(function(p){
          vis.loadPreset(p, m.blend==null?2.7:m.blend);
          say({type:'milk-loaded', name:m.name});
        }).catch(function(err){ say({type:'milk-error', message:String(err && err.message || err), name:m.name}); });
      } else if(m.type==='frame'){ frame=m.frame; }
    }catch(err){ say({type:'milk-error', message:String(err && err.message || err), name:m.name}); }
  });
  function loop(){
    requestAnimationFrame(loop);
    if(!vis) return;
    var w=frame ? frame.wave : null;
    for(var i=0;i<1024;i++){
      var v=w ? w[Math.floor(i*w.length/1024)] : 0;
      var b=Math.max(0, Math.min(255, Math.round(128+v*127)));
      L[i]=b; R[i]=b; M[i]=b;
    }
    try{ vis.render({audioLevels:{timeByteArray:M, timeByteArrayL:L, timeByteArrayR:R}}); }catch(err){}
  }
  say({type:'milk-host'});
})();
<\/script></body></html>`;

const MILK = { libs: null, list: [], i: 0, timer: 0, ready: false };
async function milkLibs() {
  if (!MILK.libs) MILK.libs = await Promise.all(["butterchurn.min.js", "butterchurnPresetsMinimal.min.js", "milkdrop-preset-converter.min.js"].map((f) => fetch("vendor/" + f).then((r) => r.text())));
  return MILK.libs;
}
async function mountMilk() {
  const f = document.createElement("iframe");
  f.setAttribute("sandbox", "allow-scripts");
  f.setAttribute("title", "MilkDrop");
  MILK.ready = false;
  f.srcdoc = MILK_HOST;
  ($("fs").hidden ? $("viz-wrap") : $("fs-stage")).appendChild(f);
  NP.frame = f;
  MILK.own = await invoke("milk_presets").catch(() => []);
  // the frame says when it's listening ("milk-host"); then it gets the libraries
}
function milkShow(name) { $("milk-name").textContent = name || ""; $("milk-name").title = name || ""; }
async function milkLoad(i, blend) {
  if (!MILK.ready || !NP.frame || !MILK.list.length) return;
  MILK.i = (i + MILK.list.length) % MILK.list.length;
  const it = MILK.list[MILK.i];
  const msg = { type: "preset", name: it.name, blend };
  if (it.own) msg.milk = await invoke("milk_preset", { name: it.name }).catch(() => "");
  else msg.builtin = it.name;
  NP.frame.contentWindow.postMessage(msg, "*");
  milkShow(it.name);
  clearTimeout(MILK.timer);
  if (MILK.auto) MILK.timer = setTimeout(() => milkLoad(MILK.i + 1), 25000);
}
window.addEventListener("message", (e) => {
  const m = e.data || {};
  if (!NP.frame || e.source !== NP.frame.contentWindow) return;
  if (m.type === "milk-host") {
    const f = NP.frame;
    milkLibs().then((libs) => { if (NP.frame === f) f.contentWindow.postMessage({ type: "libs", code: libs }, "*"); });
  } else if (m.type === "milk-ready") {
    MILK.ready = true;
    MILK.list = [...(MILK.own || []).map((n) => ({ name: n, own: true })), ...m.builtin.map((n) => ({ name: n }))];
    milkLoad(MILK.own && MILK.own.length && MILK.lastOwn ? 0 : Math.floor(Math.random() * MILK.list.length), 0);
  } else if (m.type === "milk-error") {
    setStatus(m.name ? `This MilkDrop preset didn't load (${m.message}). Skipping it.` : m.message);
    if (m.name) setTimeout(() => milkLoad(MILK.i + 1, 0), 400);
  }
});
MILK.auto = true;
function wireMilk() {
  // the preset bar drives MilkDrop or Shaders, whichever is showing
  $("milk-prev").onclick = () => (S.viz === "shaders" ? shaderLoad(SHADERS.i - 1) : milkLoad(MILK.i - 1));
  $("milk-next").onclick = () => (S.viz === "shaders" ? shaderLoad(SHADERS.i + 1) : milkLoad(MILK.i + 1));
  $("milk-auto").onclick = () => {
    if (S.viz === "shaders") {
      SHADERS.auto = !SHADERS.auto;
      $("milk-auto").setAttribute("aria-pressed", SHADERS.auto);
      clearTimeout(SHADERS.timer);
      if (SHADERS.auto) SHADERS.timer = setTimeout(() => shaderLoad(SHADERS.i + 1), 30000);
      return;
    }
    MILK.auto = !MILK.auto;
    $("milk-auto").setAttribute("aria-pressed", MILK.auto);
    clearTimeout(MILK.timer);
    if (MILK.auto) MILK.timer = setTimeout(() => milkLoad(MILK.i + 1), 25000);
  };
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
  const milk = await invoke("milk_presets").catch(() => []);
  const milkHtml = milk.map((n) => `<div class="gal-item"><div><b>${esc(n)}</b><span class="muted">MilkDrop preset</span></div><button class="sbtn" data-milk-rm="${esc(n)}">Remove</button></div>`).join("");
  const shaders = await invoke("shader_list").catch(() => []);
  const shaderHtml = shaders.map((n) => `<div class="gal-item"><div><b>${esc(n)}</b><span class="muted">Shader</span></div><button class="sbtn" data-sh-rm="${esc(n)}">Remove</button></div>`).join("");
  body.innerHTML = `<h3>Installed</h3>${installed || `<p class="muted">No add-on visualizers yet.</p>`}
    <h3>MilkDrop presets</h3>${milkHtml || `<p class="muted">MilkDrop comes with ${29} presets. Add your own .milk files (or Butterchurn .json presets) with Add from File; they join the MilkDrop rotation.</p>`}
    <h3>Shaders</h3>${shaderHtml || `<p class="muted">Shaders comes with 4 of Gleam's own. Add Shadertoy or GLSL Sandbox shaders (.frag, .glsl) with Add from File. The music arrives as iChannel0, like on Shadertoy, plus gleamBass, gleamMid, gleamTreble, gleamLevel and gleamBeat.</p>`}
    <p class="muted small">Packs: a .zip (or .pack) full of .milk, .json, .frag, .glsl or .gleamviz files adds them all at once.</p>
    <p class="muted small">About Windows Media Player visualizations: those are Windows-only programs (DLL plug-ins) that only run inside Windows Media Player, so Gleam can't load them. Alchemy, Bars &amp; Waves, Ambience and Battery are Gleam's own takes on those classics.</p>
    <h3>Get more</h3><div id="gal-list"><div class="busy"><div class="spin"></div>Loading the gallery…</div></div>`;
  body.querySelectorAll("[data-use]").forEach((b) => (b.onclick = () => { setViz("plugin:" + b.dataset.use); $("gallery").hidden = true; }));
  body.querySelectorAll("[data-sh-rm]").forEach((b) => (b.onclick = async () => {
    await invoke("shader_remove", { name: b.dataset.shRm });
    if (S.viz === "shaders") mountPlugin();
    openGallery();
  }));
  body.querySelectorAll("[data-milk-rm]").forEach((b) => (b.onclick = async () => {
    await invoke("milk_remove", { name: b.dataset.milkRm });
    if (S.viz === "milkdrop") mountPlugin();
    openGallery();
  }));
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
    path = await invoke("plugin:dialog|open", { options: { multiple: true, filters: [{ name: "Visualizers, presets, shaders and packs", extensions: ["gleamviz", "js", "milk", "json", "frag", "glsl", "fs", "zip", "pack"] }] } });
  } catch (e) { return; }
  if (!path) return;
  await installVizPaths(Array.isArray(path) ? path : [path]);
}

// files dropped on the window or picked: presets, shaders, add-ons, packs
async function installVizPaths(paths) {
  let last = null, milk = 0, shaders = 0, skipped = 0;
  for (const one of paths) {
    try {
      if (/\.(zip|pack)$/i.test(one)) {
        const r = await invoke("viz_install_pack", { path: one });
        milk += r.milk; shaders += r.shaders; skipped += r.skipped;
        if (r.plugins.length) last = r.plugins[r.plugins.length - 1];
        if (r.milk) MILK.lastOwn = true;
        continue;
      }
      const p = await invoke("viz_install_file", { path: one });
      if (p.format === "milkdrop/1") { milk++; MILK.lastOwn = true; } else if (p.format === "shader/1") shaders++; else last = p;
    } catch (e) { setStatus(`${one.split(/[\\/]/).pop()}: ${e}`); }
  }
  await refreshVizPicker();
  const parts = [milk && plural(milk, "MilkDrop preset"), shaders && plural(shaders, "shader")].filter(Boolean);
  if (parts.length) setStatus(`Added ${parts.join(" and ")}${skipped ? ` (${skipped} other files skipped)` : ""}.`);
  if (shaders && !milk) { SHADERS.bad.clear(); setViz("shaders"); }
  else if (milk) setViz("milkdrop");
  else if (last) setViz("plugin:" + last.id);
  openGallery();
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
  if (!s.active) $("dj-hosts").hidden = true;
  $("np-kicker").textContent = s.active ? "ENCORE DJ" : "NOW PLAYING";
  $("dj-seg").textContent = s.segment || "";
  if (s.caption) $("dj-say").textContent = `“${s.caption}”`;
  const n = s.up_next != null ? S.byId.get(s.up_next) : null;
  $("dj-upnext").hidden = !n;
  $("dj-next").textContent = n ? `${n.title} — ${n.artist}` : "";
  $("dj-next-why").textContent = s.up_next_why || "";
  const host = (DJ.hosts || []).find((h) => h.id === s.host);
  $("dj-host").textContent = host ? `Host: ${host.name}` : "Host";
  $("dj-talk").setAttribute("aria-pressed", s.commentary !== false);
  $("dj-talk").textContent = s.commentary !== false ? "Commentary On" : "Commentary Off";
  const hist = s.history || [];
  $("dj-hist-n").textContent = hist.length ? `(${hist.length})` : "";
  $("dj-hist-list").innerHTML = hist.slice().reverse().map((h) => {
    const t = S.byId.get(h.id);
    if (!t) return "";
    const playing = S.status && S.status.track_id === h.id;
    return `<li><div><b>${esc(t.title)} <span>— ${esc(t.artist)}</span></b><span>${esc(h.block)}${h.why ? " · " + esc(h.why) : ""}${h.note ? ` · <em>${esc(h.note)}</em>` : ""}</span></div>${playing ? `<span>Playing</span>` : `<button data-replay="${h.id}">Play Next</button>`}</li>`;
  }).join("");
  $("dj-hist-list").querySelectorAll("[data-replay]").forEach((b) => (b.onclick = () => steer("replay", +b.dataset.replay)));
  $("fs-dj").textContent = s.active ? `Encore DJ · ${s.segment || ""}` : "";
  lockSingForDj(s.active);
}

// Encore DJ plays every song in its own key and tempo; it only beatmatches
// during a blend. Sing's vocal level still works; key and speed wait.
function lockSingForDj(on) {
  for (const id of ["sing-key-dn", "sing-key-up", "sing-speed"]) if ($(id)) $(id).disabled = on;
  let note = $("sing-locked");
  if (!note) {
    note = document.createElement("div");
    note.id = "sing-locked";
    note.className = "sing-locked";
    note.textContent = "Encore DJ keeps each song in its own key and tempo, so Key and Speed are off while it plays.";
    $("sing-panel").insertBefore(note, $("sing-panel").children[1]);
  }
  note.hidden = !on;
}

async function drawPills() {
  const pills = await invoke("dj_suggestions").catch(() => []);
  $("dj-pills").innerHTML = pills.slice(0, 9).map((p) => `<button>${esc(p)}</button>`).join("");
  $("dj-pills").querySelectorAll("button").forEach((b) => (b.onclick = () => askDj(b.textContent)));
}

async function askDj(text) {
  $("dj-say").textContent = "On it…";
  try {
    const line = await invoke("dj_switch", { text });
    if (line) $("dj-say").textContent = `“${line}”`;
  } catch (err) { $("dj-say").textContent = String(err); }
  drawPills();
}

async function steer(action, target) {
  try {
    const msg = await invoke("dj_steer", { action, target: target ?? null });
    setStatus(msg);
  } catch (e) { setStatus(String(e)); }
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
    drawPills();
  } catch (e) {
    $("dj-card").hidden = true;
    setStatus(String(e));
  }
  $("np-dj-btn").disabled = false;
}

function drawHosts() {
  const cur = DJ.state.host || (S.settings || {}).dj_host || "encore";
  $("dj-hosts").innerHTML = (DJ.hosts || []).map((h) => `<button data-host="${h.id}" class="${h.id === cur ? "on" : ""}"><b>${esc(h.name)}</b><span>${esc(h.blurb)}</span></button>`).join("");
  $("dj-hosts").querySelectorAll("button").forEach((b) => (b.onclick = async () => {
    S.settings = await invoke("dj_set", { host: b.dataset.host, talk: null });
    drawHosts();
    const h = DJ.hosts.find((x) => x.id === b.dataset.host);
    invoke("dj_say", { text: `Hi, I'm ${h.name}. ${h.blurb}` }).catch(() => {});
  }));
}

// ---------- spoken requests
const VOICE = { on: false, timer: 0 };
async function micClick() {
  if (VOICE.on) return micStop();
  const info = await invoke("voice_info").catch(() => null);
  if (!info || !info.supported) { setStatus("Spoken requests aren't available on this kind of computer. Typing works."); return; }
  if (!info.installed) { $("dj-voice-get").hidden = false; return; }
  try { await invoke("voice_listen"); } catch (e) { setStatus(String(e)); return; }
  VOICE.on = true;
  $("dj-mic").classList.add("on");
  $("dj-listen").hidden = false;
  $("dj-listen-text").textContent = "Listening… click the mic again when you're done.";
  const t0 = Date.now();
  VOICE.timer = setInterval(async () => {
    const [lvl, secs] = await invoke("voice_level").catch(() => [0, 0]);
    $("dj-lvl").style.width = Math.min(100, lvl * 160) + "%";
    if (secs >= 10 || Date.now() - t0 > 11000) micStop();
  }, 90);
}
async function micStop() {
  if (!VOICE.on) return;
  VOICE.on = false;
  clearInterval(VOICE.timer);
  $("dj-mic").classList.remove("on");
  $("dj-listen-text").textContent = "Understanding…";
  let text = "";
  try { text = await invoke("voice_stop", { cancel: false }); } catch (e) { setStatus(String(e)); }
  $("dj-listen").hidden = true;
  text = (text || "").replace(/^[\s"“]+|[\s".”!?]+$/g, "");
  if (!text) { setStatus("I didn't catch that. Try again, a little closer to the mic."); return; }
  $("dj-ask-text").value = text;
  askDj(text);
  setTimeout(() => ($("dj-ask-text").value = ""), 1500);
}

function wireDj() {
  $("np-dj-btn").onclick = () => (DJ.state.active ? invoke("dj_end") : startDjSession());
  $("ql-dj").onclick = startDjSession;
  $("dj-stop").onclick = () => invoke("dj_end");
  $("dj-switch").onclick = async () => {
    $("dj-switch").disabled = true;
    try { await invoke("dj_switch", { text: null }); } catch (e) { setStatus(String(e)); }
    $("dj-switch").disabled = false;
    drawPills();
  };
  $("dj-refine").onclick = () => steer("refine");
  document.querySelectorAll("[data-steer]").forEach((b) => (b.onclick = () => steer(b.dataset.steer)));
  $("dj-host").onclick = () => { $("dj-hosts").hidden = !$("dj-hosts").hidden; drawHosts(); };
  $("dj-talk").onclick = async () => {
    const on = DJ.state.commentary !== false;
    S.settings = await invoke("dj_set", { host: null, talk: on ? "never" : "sometimes" });
  };
  $("dj-ask").onsubmit = (e) => {
    e.preventDefault();
    const text = $("dj-ask-text").value.trim();
    if (!text) return;
    $("dj-ask-text").value = "";
    askDj(text);
  };
  $("dj-mic").onclick = micClick;
  $("dj-voice-no").onclick = () => ($("dj-voice-get").hidden = true);
  $("dj-voice-dl").onclick = () => {
    $("dj-voice-dl").disabled = true;
    $("dj-voice-dl").textContent = "Downloading…";
    $("dj-voice-bar").hidden = false;
    invoke("voice_install");
  };
  listen("voice-install", (e) => {
    const p = e.payload;
    if (p.total) $("dj-voice-bar").querySelector("i").style.width = `${(p.done / p.total) * 100}%`;
    if (p.finished) {
      $("dj-voice-dl").disabled = false;
      $("dj-voice-dl").textContent = "Download";
      $("dj-voice-bar").hidden = true;
      if (p.error) setStatus(`Couldn't download the speech model: ${p.error}`);
      else { $("dj-voice-get").hidden = true; setStatus("Spoken requests are ready. Click the mic and ask."); }
    }
  });
  listen("dj-state", (e) => { drawDjCard(e.payload); setTimeout(renderQueue, 200); });
  invoke("dj_hosts").then((h) => { DJ.hosts = h; drawDjCard(DJ.state); }).catch(() => {});
  invoke("dj_state").then((s) => { drawDjCard(s); if (s.active) drawPills(); }).catch(() => {});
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
  $("set-djvoice").innerHTML = `<option value="">The host's voice</option>` + voices.map((v) => `<option>${esc(v)}</option>`).join("");
  const hosts = DJ.hosts || (await invoke("dj_hosts").catch(() => []));
  $("set-djhost").innerHTML = hosts.map((h) => `<option value="${h.id}">${esc(h.name)}: ${esc(h.blurb)}</option>`).join("");
  $("set-djhost").value = draft.dj_host || "encore";
  $("set-djhost").onchange = async (e) => {
    draft.dj_host = e.target.value;
    const h = hosts.find((x) => x.id === e.target.value);
    if (h) draft.voice_fx = await invoke("fx_preset", { name: h.fx });
    draft.dj_voice = "";
    $("set-djvoice").value = "";
  };
  $("set-djvoice").value = draft.dj_voice || "";
  $("set-djtalk").value = draft.dj_talk || "sometimes";
  $("set-djvoice").onchange = (e) => (draft.dj_voice = e.target.value);
  $("set-djtalk").onchange = (e) => (draft.dj_talk = e.target.value);
}
