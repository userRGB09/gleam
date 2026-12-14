// Gleam Media Player — effects on the music and on Encore DJ's voice
// (EQ, echo, reverb, chorus, flanger, robot, telephone, lo-fi, drive,
// stereo width, and pitch for the voice).
"use strict";

const FX = { tab: "song", lists: null, cur: null, t: 0 };

const FX_GROUPS = [
  ["Echo", [["echo_mix", "Amount", 0, 1, 0.01, "%"], ["echo_ms", "Time", 40, 1200, 10, "ms"], ["echo_feedback", "Repeats", 0, 0.9, 0.01, "%"]]],
  ["Reverb", [["reverb_mix", "Amount", 0, 1, 0.01, "%"], ["reverb_size", "Room size", 0, 1, 0.01, "%"], ["reverb_damp", "Damping", 0, 1, 0.01, "%"]]],
  ["Chorus", [["chorus_mix", "Amount", 0, 1, 0.01, "%"], ["chorus_rate", "Speed", 0.1, 5, 0.05, "Hz"], ["chorus_depth", "Depth", 0, 1, 0.01, "%"]]],
  ["Flanger", [["flanger_mix", "Amount", 0, 1, 0.01, "%"], ["flanger_rate", "Speed", 0.05, 2, 0.01, "Hz"], ["flanger_feedback", "Feedback", 0, 0.9, 0.01, "%"]]],
  ["Robot", [["robot_mix", "Amount", 0, 1, 0.01, "%"], ["robot_hz", "Tone", 20, 400, 1, "Hz"]]],
  ["Lo-Fi", [["lofi_mix", "Amount", 0, 1, 0.01, "%"], ["lofi_bits", "Bits", 3, 16, 1, ""], ["lofi_rate", "Crunch", 1, 16, 1, "×"]]],
  ["Color", [["telephone", "Telephone", 0, 1, 0.01, "%"], ["drive", "Drive", 0, 1, 0.01, "%"], ["width", "Stereo width", 0, 2, 0.01, "%"]]],
];
const EQ_BANDS = ["60", "250", "1k", "4k", "12k"];

function fxShow(v, unit) {
  if (unit === "%") return Math.round(v * 100) + "%";
  if (unit === "ms") return Math.round(v) + " ms";
  if (unit === "Hz") return (v < 10 ? v.toFixed(2) : Math.round(v)) + " Hz";
  if (unit === "st") return (v > 0 ? "+" : "") + v.toFixed(0) + " st";
  return Math.round(v) + unit;
}

async function openFx(tab) {
  FX.lists = FX.lists || (await invoke("fx_lists"));
  S.settings = await invoke("get_settings");
  FX.tab = tab || FX.tab;
  $("fx").hidden = false;
  drawFx();
}

function drawFx() {
  const voice = FX.tab === "voice";
  FX.cur = JSON.parse(JSON.stringify(voice ? S.settings.voice_fx : S.settings.song_fx));
  const c = FX.cur;
  document.querySelectorAll("#fx-tabs button").forEach((b) => b.classList.toggle("on", b.dataset.t === FX.tab));
  $("fx-on").checked = c.on;
  $("fx-on-l").textContent = c.on ? "On" : "Off";
  $("fx").querySelector(".fx-dlg").classList.toggle("off", !c.on);
  $("fx-try").hidden = !voice;
  $("fx-note").textContent = voice ? "Effects on the Encore DJ host's voice. Pitch changes the voice, not the music." : "Effects on the music. They apply to everything that plays, Encore DJ included.";
  const names = voice ? FX.lists.voice : FX.lists.song;
  $("fx-presets").innerHTML = names.map((n) => `<button data-p="${esc(n)}" class="${c.preset === n ? "on" : ""}">${esc(n)}</button>`).join("");
  $("fx-presets").querySelectorAll("button").forEach((b) => (b.onclick = async () => {
    const p = await invoke("fx_preset", { name: b.dataset.p });
    if (b.dataset.p === "Off") p.on = false;
    await saveFx(p);
    drawFx();
    if (voice && p.on) tryVoice();
  }));
  const knob = (k, label, min, max, step, unit) =>
    `<label class="knob"><span>${label}</span><input type="range" data-k="${k}" min="${min}" max="${max}" step="${step}" value="${c[k]}"><b>${fxShow(c[k], unit)}</b></label>`;
  let html = `<fieldset><legend>Equalizer</legend>${EQ_BANDS.map((n, i) => `<label class="knob"><span>${n} Hz</span><input type="range" data-eq="${i}" min="-12" max="12" step="0.5" value="${c.eq[i]}"><b>${c.eq[i] > 0 ? "+" : ""}${c.eq[i]} dB</b></label>`).join("")}</fieldset>`;
  if (voice) html += `<fieldset><legend>Voice</legend>${knob("pitch", "Pitch", -12, 12, 1, "st")}</fieldset>`;
  html += FX_GROUPS.map(([g, ks]) => `<fieldset><legend>${g}</legend>${ks.map((k) => knob(...k)).join("")}</fieldset>`).join("");
  $("fx-grid").innerHTML = html;
  $("fx-grid").querySelectorAll("input[data-k]").forEach((inp) => (inp.oninput = () => {
    const k = inp.dataset.k;
    const unit = (FX_GROUPS.flatMap((g) => g[1]).find((x) => x[0] === k) || [0, 0, 0, 0, 0, "st"])[5];
    c[k] = +inp.value;
    inp.nextElementSibling.textContent = fxShow(c[k], unit);
    fxChanged();
  }));
  $("fx-grid").querySelectorAll("input[data-eq]").forEach((inp) => (inp.oninput = () => {
    const v = +inp.value;
    c.eq[+inp.dataset.eq] = v;
    inp.nextElementSibling.textContent = (v > 0 ? "+" : "") + v + " dB";
    fxChanged();
  }));
}

function fxChanged() {
  const c = FX.cur;
  c.on = true;
  c.preset = "Custom";
  $("fx-on").checked = true;
  $("fx-on-l").textContent = "On";
  $("fx").querySelector(".fx-dlg").classList.remove("off");
  $("fx-presets").querySelectorAll("button").forEach((b) => b.classList.remove("on"));
  clearTimeout(FX.t);
  FX.t = setTimeout(() => saveFx(c), 120);
}

async function saveFx(c) {
  if (FX.tab === "voice") {
    await invoke("set_voice_fx", { fx: c });
    S.settings.voice_fx = c;
  } else {
    await invoke("set_song_fx", { fx: c });
    S.settings.song_fx = c;
  }
  $("np-fx-btn").setAttribute("aria-pressed", !!(S.settings.song_fx && S.settings.song_fx.on));
}

function tryVoice() {
  const h = (DJ.hosts || []).find((x) => x.id === (S.settings.dj_host || "encore"));
  invoke("dj_say", { text: `This is ${h ? h.name : "your Encore DJ"}, live on Gleam.` }).catch((e) => setStatus(String(e)));
}

function initEffects() {
  $("np-fx-btn").onclick = () => openFx("song");
  $("fx-done").onclick = () => ($("fx").hidden = true);
  $("fx-try").onclick = tryVoice;
  $("fx-tabs").querySelectorAll("button").forEach((b) => (b.onclick = () => { FX.tab = b.dataset.t; drawFx(); }));
  $("fx-on").onchange = async (e) => {
    FX.cur.on = e.target.checked;
    await saveFx(FX.cur);
    drawFx();
  };
  $("fx-reset").onclick = async () => {
    await saveFx(await invoke("fx_preset", { name: FX.tab === "voice" ? "Announcer" : "Off" }).then((p) => (FX.tab === "voice" ? p : { ...p, on: false })));
    drawFx();
  };
  invoke("get_settings").then((s) => $("np-fx-btn").setAttribute("aria-pressed", !!(s.song_fx && s.song_fx.on))).catch(() => {});
}
