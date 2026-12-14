// Gleam Media Player — the menu bar's actions, and Check for Updates.
"use strict";

function songTargets() {
  if (S.sel && S.sel.size) return [...S.sel];
  return S.status && S.status.track_id != null ? [S.status.track_id] : [];
}

const MENU_ACTIONS = {
  settings: () => openSettings(),
  themes: () => { openSettings().then(() => openThemeDesigner()); },
  updates: () => checkUpdates(true),
  new_playlist: async () => { const id = await invoke("playlist_create", { name: "Untitled Playlist", smart: null, ids: null }); await loadPlaylists(); showSource("pl:" + id); renamePlaylist(id); },
  new_smart: () => { openPlaylistDialog(); $("pl-smart").checked = true; $("pl-rules").hidden = false; },
  add_music: () => $("btn-add").click(),
  add_viz: () => { showTab("nowplaying"); openGallery().then(() => $("gal-file") && $("gal-file").click()); },
  rescan: () => $("btn-rescan").click(),
  fix_info: () => $("btn-fix").click(),
  find: () => { showTab("library"); $("search").focus(); $("search").select(); },
  get_info: () => { const ids = songTargets(); if (ids.length) openInfo(ids); },
  look_up: () => { const ids = songTargets(); if (ids.length) openInfo(ids, "lookup"); },
  add_to_playlist: () => { const ids = songTargets(); if (ids.length) addToPlaylist(ids); },
  analyze: () => { const ids = songTargets(); if (ids.length) startDj(ids); },
  reveal: () => { const ids = songTargets(); if (ids.length) invoke("reveal", { id: ids[0] }); },
  play: () => invoke("transport", { action: "toggle" }),
  next: () => invoke("transport", { action: "next" }),
  prev: () => invoke("transport", { action: "prev" }),
  vol_up: () => { const v = Math.min(1, (S.status ? S.status.volume : 0.8) + 0.08); invoke("set_volume", { volume: v }); },
  vol_down: () => { const v = Math.max(0, (S.status ? S.status.volume : 0.8) - 0.08); invoke("set_volume", { volume: v }); },
  dj: () => $("np-dj-btn").click(),
  dj_switch: () => { if (DJ.state && DJ.state.active) $("dj-switch").click(); else startDjSession(); },
  sing: () => { showTab("nowplaying"); $("np-sing-btn").click(); },
  effects: () => openFx("song"),
  tab_home: () => showTab("home"),
  tab_nowplaying: () => showTab("nowplaying"),
  tab_library: () => showTab("library"),
  tab_sync: () => showTab("sync"),
  lyrics: () => { showTab("nowplaying"); $("np-lyrics-btn").click(); },
  fullscreen_viz: () => ($("fs").hidden ? enterFullScreen() : exitFullScreen()),
  next_viz: () => cycleViz(),
  more_viz: () => { showTab("nowplaying"); openGallery(); },
  mini: () => {},
  widget: () => invoke("show_widget", { show: true }),
  albumgaze: () => $("view-gaze").click(),
  mood_map: () => showSource("moodmap"),
  rewind: () => showSource("rewind"),
  videos: () => showSource("videos"),
  help: () => openUrl("https://github.com/userRGB09/gleam#readme"),
  report: () => openUrl("https://github.com/userRGB09/gleam/issues/new"),
  shortcuts: () => showShortcuts(),
  whats_new: () => openUrl("https://github.com/userRGB09/gleam/releases"),
};
for (let n = 0; n <= 5; n++) {
  MENU_ACTIONS["rate_" + n] = async () => { for (const id of songTargets()) await invoke("set_rating", { id, stars: n }); setStatus(n ? `Rated ${"★".repeat(n)}` : "Rating cleared"); };
}

function openUrl(url) {
  invoke("open_url", { url }).catch((e) => setStatus(String(e)));
}

function showShortcuts() {
  const M = MOD, SH = IS_MAC ? "⇧" : "Shift+";
  const rows = [["Play / Pause", "Space"], ["Next / Previous", `${M}→ / ${M}←`], ["Volume", `${M}↑ / ${M}↓`], ["Find", `${M}F`], ["Get Info", `${M}I`],
    ["New Playlist", `${M}N`], ["Encore DJ", `${M}D`], ["Switch It Up", `${SH}${M}D`], ["Sing", `${M}K`], ["Effects", `${M}E`], ["Lyrics", `${M}L`],
    ["Full Screen Visualizer", `${SH}${M}F`], ["Next Visualizer", `${M}T`], ["Mini Player", `${SH}${M}M`], ["Home · Now Playing · Library · Sync", `${M}1–4`]];
  $("upd-title").textContent = "Keyboard Shortcuts";
  $("upd-body").innerHTML = `<table class="keys">${rows.map(([a, k]) => `<tr><td>${esc(a)}</td><td><kbd>${esc(k)}</kbd></td></tr>`).join("")}</table>`;
  $("upd-go").hidden = true;
  $("upd").querySelector(".upd-icon").hidden = true;
  $("upd").hidden = false;
}

// ------------------------------------------------------------ updates
let UPD_BUSY = false;
async function checkUpdates(manual) {
  if (UPD_BUSY) return;
  $("upd").querySelector(".upd-icon").hidden = false;
  UPD_BUSY = true;
  try {
    const u = await invoke("check_update");
    if (u.available) {
      $("upd-title").textContent = `Gleam ${u.available} is available`;
      $("upd-body").innerHTML = `<p>You have ${esc(u.current)}. The update downloads and installs, then Gleam restarts. Your library, playlists and settings stay as they are.</p>${u.notes ? `<div class="upd-notes">${esc(u.notes)}</div>` : ""}<div class="meter" id="upd-bar" hidden><i></i></div>`;
      $("upd-go").hidden = false;
      $("upd-go").disabled = false;
      $("upd-go").textContent = "Install and Restart";
      $("upd").hidden = false;
      $("upd-dot").hidden = false;
    } else if (manual) {
      $("upd-title").textContent = "Gleam is up to date";
      $("upd-body").innerHTML = `<p>You have the newest version, ${esc(u.current)}.</p>`;
      $("upd-go").hidden = true;
      $("upd").hidden = false;
    }
  } catch (e) {
    if (manual) {
      $("upd-title").textContent = "Couldn't check for updates";
      const none = /release JSON|404/.test(String(e));
      $("upd-body").innerHTML = none ? `<p>There's no update information online yet. You have ${esc(S.version || "")}.</p>` : `<p>${esc(String(e))}</p><p class="muted small">Check your internet connection and try again.</p>`;
      $("upd-go").hidden = true;
      $("upd").hidden = false;
    }
  }
  UPD_BUSY = false;
}

function initMenus() {
  listen("menu", (e) => {
    const f = MENU_ACTIONS[e.payload];
    if (f) { hideMenu && hideMenu(); f(); }
  });
  $("upd-close").onclick = () => ($("upd").hidden = true);
  $("upd-go").onclick = async () => {
    $("upd-go").disabled = true;
    $("upd-go").textContent = "Installing…";
    $("upd-bar").hidden = false;
    try { await invoke("install_update"); } catch (e) { setStatus(String(e)); $("upd-go").disabled = false; $("upd-go").textContent = "Try Again"; }
  };
  listen("update-progress", (e) => {
    const p = e.payload, bar = $("upd-bar");
    if (bar && p.total) bar.querySelector("i").style.width = `${(p.done / p.total) * 100}%`;
  });
  $("upd-dot").onclick = () => checkUpdates(true);
  invoke("app_version").then((v) => { S.version = v; $("ver").textContent = v; }).catch(() => {});
  // a quiet check a little after start, then every six hours
  setTimeout(() => checkUpdates(false), 8000);
  setInterval(() => checkUpdates(false), 6 * 3600 * 1000);
}
