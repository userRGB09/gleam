// Gleam Media Player — the "live" layer: icons and glows that move with the
// music, the window title, the album's colors in Now Playing, and the
// album-art theme option.
"use strict";

const LIVE = { lastId: null, artColor: null };

// ------------------------------------------------------------ colors from a cover
function coverColor(url) {
  return new Promise((res) => {
    const img = new Image();
    img.onload = () => {
      const c = document.createElement("canvas");
      c.width = c.height = 24;
      const x = c.getContext("2d");
      x.drawImage(img, 0, 0, 24, 24);
      const d = x.getImageData(0, 0, 24, 24).data;
      // weigh vivid, mid-bright pixels; group them by hue
      const bins = new Array(36).fill(0).map(() => ({ w: 0, s: 0, l: 0 }));
      let any = 0;
      for (let i = 0; i < d.length; i += 4) {
        const r = d[i] / 255, g = d[i + 1] / 255, b = d[i + 2] / 255;
        const mx = Math.max(r, g, b), mn = Math.min(r, g, b), l = (mx + mn) / 2, dd = mx - mn;
        if (dd < 0.08) continue;
        const s = dd / (1 - Math.abs(2 * l - 1));
        let h = mx === r ? ((g - b) / dd) % 6 : mx === g ? (b - r) / dd + 2 : (r - g) / dd + 4;
        h = (h * 60 + 360) % 360;
        const w = s * (1 - Math.abs(l - 0.5) * 1.4);
        const bin = bins[Math.floor(h / 10)];
        bin.w += w; bin.s += s * w; bin.l += l * w;
        any += w;
      }
      if (!any) return res(null);
      let bi = 0;
      bins.forEach((b, i) => { if (b.w > bins[bi].w) bi = i; });
      const b = bins[bi];
      res({ hue: bi * 10 + 5, sat: Math.round((b.s / b.w) * 100), light: Math.round((b.l / b.w) * 100) });
    };
    img.onerror = () => res(null);
    img.src = url;
  });
}

async function liveTrackChanged(t) {
  const win = window.__TAURI__ && window.__TAURI__.window;
  try { if (win) win.getCurrentWindow().setTitle(t ? `${t.title} — ${t.artist}` : "Gleam Media Player"); } catch (e) { /* not allowed: fine */ }
  if (!t) return;
  const art = await artFor(t.id, 300).catch(() => null);
  const np = document.querySelector("#v-nowplaying .np");
  if (np) {
    np.style.setProperty("--np-art", art ? `url("${art}")` : "none");
    np.classList.remove("np-fade");
    void np.offsetWidth;
    np.classList.add("np-fade");
  }
  LIVE.artColor = art ? await coverColor(art) : null;
  const c = LIVE.artColor;
  document.documentElement.style.setProperty("--art-glow", c ? `hsla(${c.hue}, ${Math.max(55, c.sat)}%, 55%, .55)` : "transparent");
  // the album-art theme option
  const th = S.settings && S.settings.theme;
  if (th && th.followArt && c && typeof applyTheme === "function") {
    applyTheme({ ...th, hue: c.hue, accent: (c.hue + (th.accentShift || 0) + 360) % 360, saturation: Math.max(35, Math.min(85, c.sat)) });
  }
}

// ------------------------------------------------------------ beat
let LIVE_BUSY = false;
function liveLoop() {
  setTimeout(liveLoop, 70);
  const playing = S.status && S.status.state === "playing";
  document.body.classList.toggle("is-playing", !!playing);
  if (!playing || LIVE_BUSY || document.hidden) {
    if (!playing) document.documentElement.style.setProperty("--lvl", "0");
    return;
  }
  LIVE_BUSY = true;
  invoke("viz", { bands: 8 }).then((f) => {
    LIVE_BUSY = false;
    if (!f) return;
    const r = document.documentElement.style;
    r.setProperty("--lvl", Math.min(1, f.level * 1.6).toFixed(3));
    for (let i = 0; i < 3; i++) r.setProperty(`--b${i + 1}`, Math.min(1, 0.2 + (f.bands[i * 2 + 1] || 0) * 1.3).toFixed(3));
  }).catch(() => { LIVE_BUSY = false; });
}

// ------------------------------------------------------------ icons
const TAB_ICONS = {
  home: `<svg viewBox="0 0 16 16"><path d="M2 7.5 8 2.5l6 5V14H10V10H6v4H2z" fill="currentColor"/></svg>`,
  nowplaying: `<span class="eq" aria-hidden="true"><i></i><i></i><i></i></span>`,
  library: `<svg viewBox="0 0 16 16"><rect x="2" y="2" width="3" height="12" rx="1" fill="currentColor"/><rect x="6.5" y="2" width="3" height="12" rx="1" fill="currentColor" opacity=".75"/><rect x="11" y="3" width="3" height="11" rx="1" transform="rotate(-12 12.5 8.5)" fill="currentColor" opacity=".55"/></svg>`,
  sync: `<svg viewBox="0 0 16 16"><rect x="4" y="1" width="8" height="14" rx="2" fill="none" stroke="currentColor" stroke-width="1.4"/><circle cx="8" cy="10.4" r="2.2" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="5.6" y="3" width="4.8" height="3.4" rx=".6" fill="currentColor"/></svg>`,
};

function initLive() {
  document.querySelectorAll(".tab[data-tab]").forEach((b) => {
    const ic = TAB_ICONS[b.dataset.tab];
    if (ic && !b.querySelector(".tab-ic")) b.insertAdjacentHTML("afterbegin", `<span class="tab-ic">${ic}</span>`);
  });
  liveLoop();
}
