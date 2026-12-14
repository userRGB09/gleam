// Gleam Media Player — the theme designer: make your own SunMetal (or a
// light, Aero-style glass theme) with hue, saturation, brightness, contrast,
// luminosity, sunrays or frosted glass, transparency, blur, accent and glow.
"use strict";

const THEME_DEFAULT = {
  name: "My SunMetal",
  base: "dark", // "dark" (SunMetal) or "light" (Aero)
  hue: 28,
  saturation: 60,
  brightness: 0, // -50..50
  contrast: 0, // -50..50
  luminosity: 55, // gloss on toolbars and buttons, 0..100
  accent: 30,
  glow: 45, // 0..100
  style: "sunrays", // "sunrays", "glass" or "plain"
  sunrays: 60, // 0..100
  transparency: 0, // 0..90 (%)
  blur: 18, // px
  desktop: false, // see the desktop through the window (macOS, Windows)
  followArt: false, // hue and accent follow the cover that's playing
};

const THEME_PRESETS = [
  { ...THEME_DEFAULT, name: "SunMetal Classic" },
  { ...THEME_DEFAULT, name: "Aero Sky", base: "light", hue: 205, saturation: 70, accent: 200, luminosity: 85, style: "glass", transparency: 35, blur: 22, glow: 35, sunrays: 0 },
  { ...THEME_DEFAULT, name: "Aurora", base: "dark", hue: 165, saturation: 65, accent: 150, luminosity: 60, style: "glass", transparency: 45, blur: 26, glow: 60 },
  { ...THEME_DEFAULT, name: "Ruby Sunset", base: "dark", hue: 350, saturation: 70, accent: 8, luminosity: 50, style: "sunrays", sunrays: 80, glow: 70 },
  { ...THEME_DEFAULT, name: "Midnight Glass", base: "dark", hue: 230, saturation: 40, accent: 265, luminosity: 40, style: "glass", transparency: 55, blur: 30, glow: 50, brightness: -10 },
  { ...THEME_DEFAULT, name: "Lime Light", base: "light", hue: 90, saturation: 55, accent: 95, luminosity: 75, style: "sunrays", sunrays: 45, glow: 30 },
];

const VARS = ["--td-bg", "--rays", "--bg", "--panel", "--text", "--muted", "--line", "--line-soft", "--row-alt", "--orange", "--orange-hi", "--orange-dk", "--chrome-top", "--chrome-bot", "--side-top", "--side-bot", "--lcd-top", "--lcd-bot", "--lcd-edge", "--btn-top", "--btn-bot", "--btn-edge", "--sel-text", "--track", "--glow", "--gloss", "--glass-blur", "--side"];

const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
function hsla(h, s, l, a = 1) {
  return `hsla(${Math.round(h)}, ${clamp(s, 0, 100).toFixed(1)}%, ${clamp(l, 0, 100).toFixed(1)}%, ${a})`;
}

/** The CSS variables for a theme. */
function themeVars(t) {
  const dark = t.base !== "light";
  const H = t.hue, S = t.saturation, A = t.accent;
  const b = t.brightness / 50; // -1..1
  const c = 1 + t.contrast / 100; // 0.5..1.5
  const lum = t.luminosity / 100;
  const alpha = 1 - t.transparency / 100;
  const glass = t.style === "glass";
  // lightness of the surfaces, moved by brightness; text pushed away by contrast
  const L = (light, darkL) => clamp((dark ? darkL : light) + b * (dark ? 8 : 6), 0, 100);
  const bgL = L(93, 7), panelL = L(99, 10);
  const textL = dark ? clamp(panelL + (94 - panelL) * c, 50, 100) : clamp(panelL - (panelL - 12) * c, 0, 50);
  const mutedL = dark ? clamp(panelL + (68 - panelL) * c, 35, 90) : clamp(panelL - (panelL - 40) * c, 10, 70);
  const surf = S * (dark ? 0.45 : 0.25);
  const v = {
    "--bg": hsla(H, surf, bgL, alpha),
    "--panel": hsla(H, surf * 0.8, panelL, glass ? alpha * 0.85 : alpha),
    "--text": hsla(H, dark ? 25 : 12, textL),
    "--muted": hsla(H, dark ? 22 : 10, mutedL),
    "--line": dark ? hsla(A, 80, 70, 0.28) : hsla(H, 18, 70, 0.9),
    "--line-soft": dark ? "rgba(255,255,255,.07)" : hsla(H, 20, 90, 0.9),
    "--row-alt": dark ? "rgba(255,255,255,.03)" : hsla(H, 40, 96, alpha * 0.7),
    "--orange": hsla(A, 85, dark ? 63 : 54),
    "--orange-hi": hsla(A, 100, dark ? 80 : 74),
    "--orange-dk": hsla(A, 70, dark ? 45 : 40),
    "--chrome-top": hsla(H, S * (dark ? 0.55 : 0.35), dark ? clamp(15 + lum * 14 + b * 6, 0, 60) : clamp(92 + lum * 7 + b * 3, 60, 100), alpha),
    "--chrome-bot": hsla(H, S * (dark ? 0.5 : 0.3), dark ? clamp(8 + b * 5, 0, 50) : clamp(84 - (1 - lum) * 6 + b * 4, 50, 98), alpha),
    "--side-top": hsla(H, surf, dark ? clamp(11 + b * 6, 0, 50) : clamp(94 + b * 4, 60, 100), alpha),
    "--side-bot": hsla(H, surf, dark ? clamp(7 + b * 5, 0, 50) : clamp(89 + b * 4, 60, 100), alpha),
    "--side": hsla(H, surf, dark ? clamp(9 + b * 6, 0, 50) : clamp(92 + b * 4, 60, 100), alpha),
    "--lcd-top": hsla(H, S * (dark ? 0.4 : 0.5), dark ? clamp(9 + b * 4, 0, 40) : 98, Math.max(alpha, 0.7)),
    "--lcd-bot": hsla(H, S * (dark ? 0.4 : 0.4), dark ? clamp(5 + b * 3, 0, 40) : 92, Math.max(alpha, 0.7)),
    "--lcd-edge": dark ? hsla(A, 80, 70, 0.45) : hsla(H, 25, 70),
    "--btn-top": dark ? hsla(H, S * 0.5, clamp(22 + lum * 16, 0, 60)) : "#ffffff",
    "--btn-bot": dark ? hsla(H, S * 0.5, 11) : hsla(H, S * 0.3, clamp(86 - (1 - lum) * 8, 60, 95)),
    "--btn-edge": dark ? hsla(A, 60, 80, 0.35) : hsla(H, 15, 62),
    "--sel-text": dark ? hsla(A, 60, 10) : "#ffffff",
    "--track": dark ? "rgba(255,255,255,.14)" : hsla(H, 12, 84),
    "--glow": hsla(A, 95, 60, (t.glow / 100) * 0.9),
    "--gloss": `rgba(255,255,255,${(lum * (dark ? 0.16 : 0.55)).toFixed(3)})`,
    "--glass-blur": `${t.blur}px`,
  };
  return v;
}

function themeBackdrop(t) {
  const dark = t.base !== "light";
  const H = t.hue, A = t.accent, S = t.saturation;
  const base = t.desktop ? "transparent" : hsla(H, S * (dark ? 0.5 : 0.35), dark ? 6 : 90);
  if (t.style === "sunrays") {
    const a = (t.sunrays / 100) * (dark ? 0.32 : 0.45);
    const rays = `repeating-conic-gradient(from 200deg at 8% -10%, ${hsla(A, 100, dark ? 70 : 80, a)} 0deg 4deg, transparent 4deg 11deg)`;
    const sun = `radial-gradient(ellipse 70% 55% at 8% -10%, ${hsla(A, 100, dark ? 62 : 75, a * 1.6)}, transparent 70%)`;
    return `${sun}, ${rays}, ${base}`;
  }
  if (t.style === "glass") {
    // soft color fields for the frosted panels to blur
    const blob = (x, y, h, l, al) => `radial-gradient(40% 50% at ${x}% ${y}%, ${hsla(h, 90, l, al)}, transparent 70%)`;
    return [blob(12, 18, A, dark ? 45 : 70, 0.55), blob(85, 30, H + 40, dark ? 40 : 75, 0.5), blob(55, 95, H - 30, dark ? 38 : 72, 0.5), base].join(", ");
  }
  return base;
}

let THEME_LIVE = null;
function applyTheme(t) {
  const root = document.documentElement;
  THEME_LIVE = t || null;
  let bg = document.getElementById("theme-bg");
  if (!t) {
    for (const k of VARS) root.style.removeProperty(k);
    delete root.dataset.custom;
    delete root.dataset.glass;
    if (bg) bg.remove();
    applySkin((S.settings || {}).skin);
    invoke("set_window_glass", { on: false, dark: false }).catch(() => {});
    return;
  }
  root.dataset.skin = t.base === "light" ? "classic" : "sunmetal";
  root.dataset.custom = t.style;
  root.dataset.glass = t.style === "glass" || t.transparency > 0 ? "on" : "off";
  const v = themeVars(t);
  for (const [k, val] of Object.entries(v)) root.style.setProperty(k, val);
  // the designer panel stays solid so its controls are easy to read
  root.style.setProperty("--td-bg", hsla(t.hue, t.saturation * (t.base === "light" ? 0.25 : 0.45), t.base === "light" ? 95 : 9));
  // sunrays fan out from the top-left of the main view
  const ra = (t.sunrays / 100) * (t.base === "light" ? 0.35 : 0.22);
  root.style.setProperty("--rays", `radial-gradient(ellipse 65% 60% at 0% 0%, ${hsla(t.accent, 100, t.base === "light" ? 75 : 62, ra * 1.5)}, transparent 70%), repeating-conic-gradient(from 95deg at 0% 0%, ${hsla(t.accent, 100, t.base === "light" ? 80 : 70, ra)} 0deg 3deg, transparent 3deg 9deg)`);
  if (!bg) {
    bg = document.createElement("div");
    bg.id = "theme-bg";
    document.body.prepend(bg);
  }
  bg.style.background = themeBackdrop(t);
  if (t.desktop !== THEME_DESKTOP) {
    THEME_DESKTOP = !!t.desktop;
    invoke("set_window_glass", { on: !!t.desktop, dark: t.base !== "light" }).catch(() => {});
  }
}
let THEME_DESKTOP = false;

// ------------------------------------------------------------ designer
const TD = { t: null, saved: null };
const TD_CONTROLS = [
  ["Color", [["hue", "Hue", 0, 360, "°"], ["saturation", "Saturation", 0, 100, "%"], ["brightness", "Brightness", -50, 50, ""], ["contrast", "Contrast", -50, 50, ""], ["luminosity", "Luminosity", 0, 100, "%"]]],
  ["Accent", [["accent", "Accent hue", 0, 360, "°"], ["glow", "Glow", 0, 100, "%"]]],
  ["Glass", [["sunrays", "Sunrays", 0, 100, "%"], ["transparency", "Transparency", 0, 90, "%"], ["blur", "Blur", 0, 40, "px"]]],
];

function openThemeDesigner(start) {
  TD.saved = S.settings.theme || null;
  TD.t = { ...THEME_DEFAULT, ...(start || S.settings.theme || {}) };
  $("settings").hidden = true;
  $("td").hidden = false;
  drawThemeDesigner();
  applyTheme(TD.t);
}

function drawThemeDesigner() {
  const t = TD.t;
  $("td-name").value = t.name;
  $("td-base").querySelectorAll("button").forEach((b) => b.classList.toggle("on", b.dataset.v === t.base));
  $("td-style").querySelectorAll("button").forEach((b) => b.classList.toggle("on", b.dataset.v === t.style));
  $("td-desktop").checked = !!t.desktop;
  $("td-follow").checked = !!t.followArt;
  $("td-presets").innerHTML = [...THEME_PRESETS, ...(S.settings.custom_themes || [])].map((p, i) => {
    const v = themeVars(p);
    return `<button data-i="${i}" title="${esc(p.name)}"><span class="sw" style="background:linear-gradient(135deg, ${v["--chrome-top"]}, ${v["--bg"]} 55%, ${v["--orange"]})"></span>${esc(p.name)}</button>`;
  }).join("");
  $("td-presets").querySelectorAll("button").forEach((b) => (b.onclick = () => {
    const all = [...THEME_PRESETS, ...(S.settings.custom_themes || [])];
    TD.t = { ...THEME_DEFAULT, ...all[+b.dataset.i] };
    drawThemeDesigner();
    applyTheme(TD.t);
  }));
  $("td-controls").innerHTML = TD_CONTROLS.map(([g, ks]) => `<fieldset><legend>${g}</legend>${ks.map(([k, label, min, max, unit]) => {
    const off = (k === "sunrays" && t.style !== "sunrays") || (k === "blur" && t.style !== "glass" && !t.transparency);
    return `<label class="knob${off ? " off" : ""}"><span>${label}</span><input type="range" data-k="${k}" min="${min}" max="${max}" value="${t[k]}" ${off ? "disabled" : ""}><b>${t[k]}${unit}</b></label>`;
  }).join("")}</fieldset>`).join("");
  $("td-controls").querySelectorAll("input[data-k]").forEach((inp) => (inp.oninput = () => {
    const k = inp.dataset.k;
    t[k] = +inp.value;
    const unit = TD_CONTROLS.flatMap((g) => g[1]).find((x) => x[0] === k)[4];
    inp.nextElementSibling.textContent = t[k] + unit;
    applyTheme(t);
  }));
  const own = (S.settings.custom_themes || []).some((x) => x.name === t.name);
  $("td-delete").hidden = !own;
}

function wireThemeDesigner() {
  $("td-name").oninput = (e) => (TD.t.name = e.target.value);
  $("td-base").querySelectorAll("button").forEach((b) => (b.onclick = () => { TD.t.base = b.dataset.v; drawThemeDesigner(); applyTheme(TD.t); }));
  $("td-style").querySelectorAll("button").forEach((b) => (b.onclick = () => {
    TD.t.style = b.dataset.v;
    if (b.dataset.v === "glass" && !TD.t.transparency) TD.t.transparency = 35;
    drawThemeDesigner();
    applyTheme(TD.t);
  }));
  $("td-follow").onchange = (e) => {
    TD.t.followArt = e.target.checked;
    const c = typeof LIVE !== "undefined" && LIVE.artColor;
    if (TD.t.followArt && c) { TD.t.hue = c.hue; TD.t.accent = c.hue; TD.t.saturation = Math.max(35, Math.min(85, c.sat)); }
    drawThemeDesigner();
    applyTheme(TD.t);
    if (TD.t.followArt) setStatus(c ? "Colors now follow the album art" : "Colors will follow the album art once a song plays");
  };
  $("td-desktop").onchange = (e) => {
    TD.t.desktop = e.target.checked;
    if (TD.t.desktop && TD.t.transparency < 30) TD.t.transparency = 40;
    drawThemeDesigner();
    applyTheme(TD.t);
  };
  $("td-reset").onclick = () => { TD.t = { ...THEME_DEFAULT }; drawThemeDesigner(); applyTheme(TD.t); };
  $("td-cancel").onclick = () => { $("td").hidden = true; applyTheme(TD.saved); };
  $("td-use").onclick = async () => {
    const t = { ...TD.t, name: (TD.t.name || "My Theme").trim() };
    const list = (S.settings.custom_themes || []).filter((x) => x.name !== t.name);
    if (!THEME_PRESETS.some((p) => p.name === t.name)) list.push(t);
    S.settings = { ...S.settings, theme: t, custom_themes: list };
    await invoke("save_settings", { settings: S.settings });
    $("td").hidden = true;
    applyTheme(t);
    setStatus(`Using “${t.name}”`);
  };
  $("td-delete").onclick = async () => {
    const list = (S.settings.custom_themes || []).filter((x) => x.name !== TD.t.name);
    S.settings = { ...S.settings, custom_themes: list };
    await invoke("save_settings", { settings: S.settings });
    drawThemeDesigner();
  };
  invoke("window_glass_supported").then((ok) => ($("td-desktop-row").hidden = !ok)).catch(() => {});
}

function initThemes() {
  wireThemeDesigner();
  $("set-theme-design").onclick = () => openThemeDesigner();
  $("set-theme-off").onclick = async () => {
    S.settings = { ...S.settings, theme: null };
    if (draft) draft.theme = null;
    await invoke("save_settings", { settings: S.settings });
    applyTheme(null);
  };
  if (S.settings && S.settings.theme) applyTheme(S.settings.theme);
}
