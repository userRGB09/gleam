// Gleam Media Player — Encore: Sync, the converter, and Virtual Encore (an
// on-screen iPod that works like the real one and plays through Gleam).
"use strict";

const SYNC = { what: { all: true, playlists: [] }, busy: false, plan: null };

function syncWhat() {
  return SYNC.what;
}

async function drawSyncCard() {
  const s = (S.settings && S.settings.sync) || { all: true };
  SYNC.what = { all: s.all !== false, playlists: s.playlists || [] };
  document.querySelectorAll('input[name="sync-what"]').forEach((r) => (r.checked = (r.value === "all") === SYNC.what.all));
  const pls = (PL.list || []).filter(() => true);
  $("sync-pls").hidden = SYNC.what.all;
  $("sync-pls").innerHTML = pls.length ? pls.map((p) => `<label class="radio small"><input type="checkbox" value="${p.id}" ${SYNC.what.playlists.includes(p.id) ? "checked" : ""}> ${esc(p.name)} <span class="muted">${p.count}</span></label>`).join("") : `<p class="muted small">Make a playlist first.</p>`;
  $("sync-pls").querySelectorAll("input").forEach((c) => (c.onchange = () => { SYNC.what.playlists = [...$("sync-pls").querySelectorAll("input:checked")].map((x) => +x.value); saveSyncWhat(); }));
  await planSync();
}

async function saveSyncWhat() {
  S.settings = { ...S.settings, sync: SYNC.what };
  await invoke("save_settings", { settings: S.settings }).catch(() => {});
  planSync();
}

const GB = (b) => (b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`);

async function planSync() {
  const dev = S.device;
  $("sync-go").disabled = !dev || SYNC.busy;
  if (!dev) { $("sync-sum").textContent = "Connect Encore to sync."; $("sync-cap").classList.add("off"); return; }
  $("sync-cap").classList.remove("off");
  $("sync-sum").textContent = "Working out what to copy…";
  try {
    const p = await invoke("sync_plan", { root: dev.root, what: syncWhat() });
    SYNC.plan = p;
    const used = p.total - p.free;
    $("sync-cap").querySelector(".cap-used").style.width = p.total ? `${(used / p.total) * 100}%` : "0";
    $("sync-cap").querySelector(".cap-add").style.width = p.total ? `${(Math.min(p.bytes_add, p.free) / p.total) * 100}%` : "0";
    const parts = [];
    if (p.add) parts.push(`${plural(p.add, "song")} to copy`);
    if (p.update) parts.push(`${plural(p.update, "song")} to update`);
    if (p.remove) parts.push(`${plural(p.remove, "song")} to take off`);
    if (p.keep) parts.push(`${plural(p.keep, "song")} already there`);
    $("sync-sum").textContent = `${parts.join(" · ") || "Nothing to sync"} · ${GB(p.bytes_add)} needed, ${GB(p.free)} free`;
    $("sync-go").disabled = !p.fits || SYNC.busy || !(p.add || p.update || p.remove);
    if (!p.fits) $("sync-status").textContent = "That's more than fits on Encore. Choose fewer playlists.";
  } catch (e) { $("sync-sum").textContent = String(e); }
}

async function startSync() {
  if (SYNC.plan && SYNC.plan.remove && !(await ask(`Take ${plural(SYNC.plan.remove, "song")} off Encore?`, "These are songs Gleam put on Encore before that aren't in what you're syncing now. Songs you added yourself stay.", "Sync"))) return;
  try {
    await invoke("sync_run", { root: S.device.root, what: syncWhat() });
    SYNC.busy = true;
    $("sync-go").textContent = "Stop";
    $("sync-go").disabled = false;
  } catch (e) { $("sync-status").textContent = String(e); }
}

// ------------------------------------------------------------ converter
const CONV = { ids: [] };
async function openConvert(ids) {
  CONV.ids = ids;
  const f = await invoke("convert_formats");
  $("conv-fmt").innerHTML = f.map((x) => `<option value="${x.id}">${esc(x.name)}${x.lossless ? " · lossless" : ""}</option>`).join("");
  const lossy = () => ["mp3", "aac"].includes($("conv-fmt").value);
  $("conv-kbps-row").hidden = !lossy();
  $("conv-fmt").onchange = () => ($("conv-kbps-row").hidden = !lossy());
  $("conv-sub").textContent = `${plural(ids.length, "song")} · saved in your Music folder under Gleam Converted`;
  $("conv-bar").hidden = true;
  $("conv-status").textContent = "";
  $("conv-go").disabled = false;
  $("conv").hidden = false;
}

// ------------------------------------------------------------ Virtual Encore
const VE = { stack: [], sel: 0, color: "silver", timer: 0 };

function veMenu(title, items) { return { title, items }; }
function veRoot() {
  return veMenu("Encore", [
    { t: "Music", go: () => veMenu("Music", [
      { t: "Playlists", go: () => veMenu("Playlists", (PL.list || []).map((p) => ({ t: p.name, go: async () => { const v = await invoke("playlist_get", { id: p.id }); return veSongs(p.name, v.items.map((i) => S.byId.get(i.track_id)).filter(Boolean)); } }))) },
      { t: "Artists", go: () => { const a = [...new Set(S.tracks.map((t) => t.album_artist || t.artist))].sort(); return veMenu("Artists", a.map((name) => ({ t: name, go: () => { const al = groupAlbums(S.tracks.filter((t) => (t.album_artist || t.artist) === name)); return veMenu(name, [{ t: "All Songs", go: () => veSongs(name, al.flatMap((g) => g.tracks)) }, ...al.map((g) => ({ t: g.album, go: () => veSongs(g.album, g.tracks) }))]); } }))); } },
      { t: "Albums", go: () => veMenu("Albums", groupAlbums(S.tracks).map((g) => ({ t: g.album, sub: g.artist, go: () => veSongs(g.album, g.tracks) }))) },
      { t: "Songs", go: () => veSongs("Songs", [...S.tracks].sort((a, b) => a.title.localeCompare(b.title))) },
      { t: "Genres", go: () => { const gs = [...new Set(S.tracks.map((t) => t.genre).filter(Boolean))].sort(); return veMenu("Genres", gs.map((g) => ({ t: g, go: () => veSongs(g, S.tracks.filter((t) => t.genre === g)) }))); } },
    ]) },
    { t: "Encore DJ", go: () => { startDjSession(); return veNowPlaying(); } },
    { t: "Shuffle Songs", act: () => { const ids = S.tracks.map((t) => t.id).sort(() => Math.random() - 0.5); playIds(ids, 0); veNow(); } },
    { t: "Now Playing", go: () => veNowPlaying() },
    { t: "Extras", go: () => veMenu("Extras", [{ t: "Clock", go: () => ({ title: "Clock", clock: true }) }, { t: "About", go: () => ({ title: "About", about: true }) }]) },
  ]);
}
function veSongs(title, list) {
  const ids = list.map((t) => t.id);
  return veMenu(title, [{ t: "Shuffle", act: () => { playIds([...ids].sort(() => Math.random() - 0.5), 0); veNow(); } }, ...list.map((t, i) => ({ t: t.title, sub: t.artist, act: () => { playIds(ids, i); veNow(); } }))]);
}
function veNowPlaying() { return { title: "Now Playing", now: true }; }
function veNow() { VE.stack.push(veNowPlaying()); VE.sel = 0; veDraw(); }

function veDraw() {
  const scr = $("venc-screen");
  const top = VE.stack[VE.stack.length - 1];
  const st = S.status || {};
  const playing = st.state === "playing";
  const head = `<div class="ve-head"><span>${playing ? "▶" : st.state === "paused" ? "❚❚" : ""}</span><b>${esc(top.title)}</b><span class="ve-batt"><i></i></span></div>`;
  if (top.now) {
    const t = st.track_id != null ? S.byId.get(st.track_id) : null;
    const pct = st.duration ? (st.position / st.duration) * 100 : 0;
    scr.innerHTML = `${head}<div class="ve-now">${t ? `<div class="ve-art" id="ve-art"></div><div class="ve-meta"><b>${esc(t.title)}</b><span>${esc(t.artist)}</span><span>${esc(t.album)}</span></div><div class="ve-prog"><i style="width:${pct}%"></i></div><div class="ve-times"><span>${fmt(st.position || 0)}</span><span>-${fmt(Math.max(0, (st.duration || 0) - (st.position || 0)))}</span></div>` : `<p class="ve-empty">Nothing playing</p>`}</div>`;
    if (t) artFor(t.id, 200).then((u) => { if (u && $("ve-art")) $("ve-art").style.backgroundImage = `url("${u}")`; });
    return;
  }
  if (top.clock) { scr.innerHTML = `${head}<div class="ve-clock">${new Date().toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}</div>`; return; }
  if (top.about) { scr.innerHTML = `${head}<div class="ve-about"><b>Encore</b><span>Virtual Encore in Gleam</span><span>${S.tracks.length} songs</span><span>© 1980–2008 Seventh</span></div>`; return; }
  const rows = 8;
  const start = Math.max(0, Math.min(VE.sel - 3, top.items.length - rows));
  scr.innerHTML = `${head}<ul class="ve-list">${top.items.slice(start, start + rows).map((it, k) => `<li class="${start + k === VE.sel ? "on" : ""}"><span>${esc(it.t)}</span>${it.go ? "<i>›</i>" : ""}</li>`).join("") || `<li class="ve-empty">No items</li>`}</ul>`;
}

function veKey(k) {
  const top = VE.stack[VE.stack.length - 1];
  if (k === "menu") { if (VE.stack.length > 1) { VE.stack.pop(); VE.sel = 0; } }
  else if (k === "play") invoke("transport", { action: "toggle" });
  else if (k === "next") invoke("transport", { action: "next" });
  else if (k === "prev") invoke("transport", { action: "prev" });
  else if (k === "up" || k === "down") {
    if (top.now) { invoke("set_volume", { volume: Math.max(0, Math.min(1, (S.status ? S.status.volume : 0.8) + (k === "down" ? 0.05 : -0.05))) }); }
    else if (top.items) VE.sel = Math.max(0, Math.min(top.items.length - 1, VE.sel + (k === "down" ? 1 : -1)));
  } else if (k === "select" && top.items) {
    const it = top.items[VE.sel];
    if (it && it.act) it.act();
    else if (it && it.go) Promise.resolve(it.go()).then((m) => { VE.stack.push(m); VE.sel = 0; veDraw(); });
  }
  veDraw();
}

function openVirtualEncore() {
  VE.stack = [veRoot()];
  VE.sel = 0;
  $("venc").hidden = false;
  veDraw();
  clearInterval(VE.timer);
  VE.timer = setInterval(() => { const top = VE.stack[VE.stack.length - 1]; if (!$("venc").hidden && (top.now || top.clock)) veDraw(); }, 500);
}

function initEncore() {
  document.querySelectorAll('input[name="sync-what"]').forEach((r) => (r.onchange = () => { SYNC.what.all = r.value === "all"; $("sync-pls").hidden = SYNC.what.all; saveSyncWhat(); }));
  $("sync-go").onclick = () => (SYNC.busy ? invoke("sync_stop") : startSync());
  listen("sync-progress", (e) => {
    const p = e.payload;
    $("sync-bar").style.width = p.total ? `${(p.done / p.total) * 100}%` : "0";
    $("sync-status").textContent = p.finished ? (p.error ? p.error : `Synced: ${plural(p.copied, "song")} copied${p.removed ? `, ${plural(p.removed, "song")} taken off` : ""}. Encore is up to date.`) : `${p.done} of ${p.total}: ${p.current}`;
    if (p.finished) { SYNC.busy = false; $("sync-go").textContent = "Sync"; planSync(); }
  });
  $("dev-pick").onclick = async () => {
    const p = await invoke("plugin:dialog|open", { options: { directory: true, multiple: false, title: "Choose your iPod" } }).catch(() => null);
    if (!p) return;
    try {
      S.device = await invoke("encore_pick", { root: p });
      $("dev-name").textContent = S.device.name;
      $("dev-sub").textContent = "Encore is connected.";
      $("enc-row").hidden = false;
      drawSyncCard();
    } catch (e) { setStatus(String(e)); }
  };
  $("venc-open").onclick = openVirtualEncore;
  $("venc-close").onclick = () => { $("venc").hidden = true; clearInterval(VE.timer); };
  document.querySelectorAll("#venc-wheel [data-k]").forEach((b) => (b.onclick = (e) => { e.stopPropagation(); veKey(b.dataset.k); }));
  $("venc-color").querySelectorAll("button").forEach((b) => (b.onclick = () => { VE.color = b.dataset.c; $("venc-body").className = "venc-body " + b.dataset.c; $("venc-color").querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b)); }));
  // the click wheel: turning it scrolls, like the real one
  const wheel = $("venc-wheel");
  let last = null, acc = 0;
  wheel.onpointerdown = (e) => { if (e.target.closest("[data-k]")) return; wheel.setPointerCapture(e.pointerId); last = Math.atan2(e.offsetY - wheel.clientHeight / 2, e.offsetX - wheel.clientWidth / 2); };
  wheel.onpointermove = (e) => {
    if (last == null) return;
    const r = wheel.getBoundingClientRect();
    const a = Math.atan2(e.clientY - r.top - r.height / 2, e.clientX - r.left - r.width / 2);
    let d = a - last;
    if (d > Math.PI) d -= 2 * Math.PI;
    if (d < -Math.PI) d += 2 * Math.PI;
    acc += d;
    last = a;
    while (Math.abs(acc) > 0.32) { veKey(acc > 0 ? "down" : "up"); acc -= Math.sign(acc) * 0.32; }
  };
  wheel.onpointerup = () => { last = null; acc = 0; };
  wheel.onwheel = (e) => { e.preventDefault(); veKey(e.deltaY > 0 ? "down" : "up"); };
  document.addEventListener("keydown", (e) => {
    if ($("venc").hidden) return;
    const m = { ArrowDown: "down", ArrowUp: "up", ArrowRight: "select", Enter: "select", ArrowLeft: "menu", Escape: "menu", " ": "play" }[e.key];
    if (m) { e.preventDefault(); e.stopPropagation(); veKey(m); }
  }, true);
  // converter
  $("conv-cancel").onclick = () => { invoke("convert_stop"); $("conv").hidden = true; };
  $("conv-go").onclick = async () => {
    $("conv-go").disabled = true;
    $("conv-bar").hidden = false;
    await invoke("convert_songs", { ids: CONV.ids, target: { format: $("conv-fmt").value, kbps: +$("conv-kbps").value }, add: $("conv-add").checked }).catch((e) => ($("conv-status").textContent = String(e)));
  };
  listen("convert-progress", (e) => {
    const p = e.payload;
    $("conv-bar").querySelector("i").style.width = p.total ? `${(p.done / p.total) * 100}%` : "0";
    $("conv-status").textContent = p.finished ? `Converted ${plural(p.made, "song")}${p.errors.length ? `. ${p.errors.length} didn't convert: ${p.errors[0]}` : "."}` : `Converting ${p.current}…`;
    if (p.finished) $("conv-go").disabled = false;
  });
  listen("convert-add", (e) => invoke("add_music", { paths: e.payload }));
}
