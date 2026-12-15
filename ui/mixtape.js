// Encore DJ Mixtape, like iTunes DJ: a list of songs that keeps itself
// full. Add songs from anywhere (right-click), take songs off, refresh the
// picks, then play it as a mix, save it as a playlist, or burn it to a disc.

const MT = { ids: [], count: 25, asked: false };
try { Object.assign(MT, JSON.parse(localStorage.getItem("gleam.mixtape") || "{}")); } catch (e) {}
const mtSave = () => { try { localStorage.setItem("gleam.mixtape", JSON.stringify({ ids: MT.ids, count: MT.count })); } catch (e) {} };

async function mixtapeFill(seed) {
  // songs no longer in the library drop off
  MT.ids = MT.ids.filter((id) => S.byId.has(id));
  MT.ids = await invoke("mixtape", { count: MT.count, keep: MT.ids, seed: seed ?? null });
  mtSave();
}

async function mixtapeAdd(ids) {
  MT.ids = [...MT.ids.filter((id) => !ids.includes(id)), ...ids];
  mtSave();
  setStatus(`Added ${plural(ids.length, "song")} to the Encore DJ Mixtape`);
  if (S.source === "mixtape") render();
}

async function renderMixtape(el) {
  $("crumb").innerHTML = `Library <b>›</b> <strong>Encore DJ Mixtape</strong>`;
  if (MT.ids.filter((id) => S.byId.has(id)).length < Math.min(MT.count, S.tracks.length)) {
    el.innerHTML = `<div class="busy"><div class="spin"></div>Encore DJ is picking songs…</div>`;
    const fresh = !MT.ids.length;
    await mixtapeFill();
    if (fresh) MT.asked = false;
  }
  if (S.source !== "mixtape") return;
  const tracks = MT.ids.map((id) => S.byId.get(id)).filter(Boolean);
  S.visible = tracks;
  const secs = tracks.reduce((a, t) => a + t.duration, 0);
  const fitsCd = secs <= 80 * 60;
  el.innerHTML = `<div class="pl-head"><div><h1>Encore DJ Mixtape</h1><div class="muted">${plural(tracks.length, "song")} · ${fmtLong(secs)}${fitsCd ? " · fits on an audio CD" : ""}</div></div><span class="grow"></span>
      <div class="pl-actions"><button class="obtn" id="mt-play">Play as a Mix</button><button class="sbtn" id="mt-refresh" title="Pick new songs (keeps none)">Refresh</button>
      <button class="sbtn" id="mt-save">Save as Playlist</button><button class="sbtn" id="mt-burn">Burn to Disc…</button>
      <label class="mt-n">Songs <select id="mt-n">${[10, 15, 25, 50, 100].map((n) => `<option ${n === MT.count ? "selected" : ""}>${n}</option>`).join("")}</select></label></div></div>
    ${MT.asked ? "" : `<div class="mt-ask" id="mt-ask"><span>Your mixtape is ready. Burn it to a CD or DVD now, or save it to burn later?</span><button class="sbtn primary" id="mt-ask-burn">Burn Now</button><button class="sbtn" id="mt-ask-later">Save for Later</button><button class="sbtn" id="mt-ask-no">Not Now</button></div>`}
    <table class="t mt-table"><thead><tr><th class="c-n">#</th><th>Title</th><th>Artist</th><th class="c-len">Length</th><th class="c-bpm">BPM</th><th class="c-key">Key</th><th></th></tr></thead><tbody>
    ${tracks.map((t, i) => `<tr data-id="${t.id}" draggable="true"><td>${i + 1}</td><td>${esc(t.title)}</td><td>${esc(t.artist)}</td><td>${fmt(t.duration)}</td><td class="c-bpm">${t.bpm ? Math.round(t.bpm) : ""}</td><td class="c-key">${esc(t.key)}</td><td><button class="mini-b" data-rm="${t.id}" title="Take off the mixtape">✕</button></td></tr>`).join("")}
    </tbody></table>
    <p class="muted small" style="margin:8px 16px">Add songs from anywhere: right-click and choose Add to Encore DJ Mixtape. Drag rows to change the order.</p>`;
  bindRows(el);
  el.querySelectorAll("[data-rm]").forEach((b) => (b.onclick = (e) => { e.stopPropagation(); MT.ids = MT.ids.filter((x) => x !== +b.dataset.rm); mtSave(); render(); }));
  // drag to reorder
  let drag = null;
  el.querySelectorAll(".mt-table tr[data-id]").forEach((tr) => {
    tr.ondragstart = () => (drag = +tr.dataset.id);
    tr.ondragover = (e) => { e.preventDefault(); tr.classList.add("drag-over"); };
    tr.ondragleave = () => tr.classList.remove("drag-over");
    tr.ondrop = (e) => {
      e.preventDefault();
      const to = +tr.dataset.id;
      if (drag == null || drag === to) return;
      const ids = MT.ids.filter((x) => x !== drag);
      ids.splice(ids.indexOf(to), 0, drag);
      MT.ids = ids; mtSave(); render();
    };
  });
  $("mt-play").onclick = () => invoke("play_mixed", { ids: MT.ids, append: false }).then(() => setStatus("Playing your Encore DJ Mixtape, mixed")).catch((e) => setStatus(String(e)));
  $("mt-refresh").onclick = async () => { MT.ids = []; MT.asked = false; render(); };
  $("mt-n").onchange = (e) => { MT.count = +e.target.value; if (MT.ids.length > MT.count) MT.ids = MT.ids.slice(0, MT.count); mtSave(); render(); };
  $("mt-save").onclick = () => saveMixtape(false);
  $("mt-burn").onclick = () => openBurn(MT.ids, "Encore DJ Mixtape");
  if ($("mt-ask")) {
    $("mt-ask-burn").onclick = () => { MT.asked = true; $("mt-ask").remove(); openBurn(MT.ids, "Encore DJ Mixtape"); };
    $("mt-ask-later").onclick = () => { MT.asked = true; $("mt-ask").remove(); saveMixtape(true); };
    $("mt-ask-no").onclick = () => { MT.asked = true; $("mt-ask").remove(); };
  }
}

async function saveMixtape(toBurn) {
  const d = new Date().toLocaleDateString(undefined, { month: "short", day: "numeric" });
  const name = await askText(toBurn ? "Save the mixtape to burn later" : "Name the playlist", `Mixtape · ${d}`);
  if (!name) return;
  try {
    const id = await invoke("playlist_create", { name, smart: null, ids: MT.ids });
    if (toBurn) {
      const later = JSON.parse(localStorage.getItem("gleam.burnLater") || "[]");
      localStorage.setItem("gleam.burnLater", JSON.stringify([...later, id]));
    }
    await loadPlaylists();
    setStatus(toBurn ? `Saved “${name}”. Burn it any time from the playlist's Burn to Disc… button.` : `Saved “${name}”`);
  } catch (e) { setStatus(String(e)); }
}
