// Encore DJ: choosing what to mix (your library or a playlist), the live
// mix card in Now Playing, and the "how it mixes" feel.

const MIXUI = { state: null, choice: "pl", order: "smart", prepping: false };

const FEEL_NOTES = {
  smooth: "Long blends: up to 32 bars for dance music, 16 for songs.",
  balanced: "Blends sized to the music: 16 bars for dance music, 8 for songs, quick 2-bar swaps for hip-hop.",
  quick: "Short blends and clean cuts on the downbeat.",
};

async function openDjGo(playlistId) {
  if (!PL.list || !PL.list.length) PL.list = await invoke("playlists_list").catch(() => []);
  const lists = (PL.list || []).filter((p) => p.count >= 2);
  $("djgo-list").innerHTML = lists.length
    ? lists.map((p) => `<option value="${p.id}">${esc(p.name)} (${p.count})</option>`).join("")
    : `<option value="">No playlists with two or more songs yet</option>`;
  if (playlistId != null) $("djgo-list").value = String(playlistId);
  MIXUI.choice = playlistId != null || lists.length ? "pl" : "lib";
  drawDjGo();
  fillFirst();
  $("djgo-prep").hidden = true;
  $("djgo-start").disabled = false;
  $("djgo").hidden = false;
}

async function fillFirst() {
  const id = +$("djgo-list").value;
  $("djgo-first").innerHTML = `<option value="">The DJ's choice</option>`;
  if (!id) return;
  const v = await invoke("playlist_get", { id }).catch(() => null);
  if (!v) return;
  $("djgo-first").innerHTML = `<option value="">${MIXUI.order === "smart" ? "The DJ's choice" : "The first song"}</option>` + v.items.map((it) => {
    const t = S.byId.get(it.track_id);
    return t ? `<option value="${t.id}">${esc(t.title)} · ${esc(t.artist)}</option>` : "";
  }).join("");
}

function drawDjGo() {
  $("djgo-lib").classList.toggle("on", MIXUI.choice === "lib");
  $("djgo-pl").classList.toggle("on", MIXUI.choice === "pl");
  $("djgo-plopts").hidden = MIXUI.choice !== "pl";
  $("djgo-start").textContent = MIXUI.choice === "pl" ? "Start Mix" : "Start Encore DJ";
  $("djgo-order").querySelectorAll("button").forEach((b) => b.classList.toggle("on", b.dataset.v === MIXUI.order));
  const feel = (S.settings && S.settings.dj_feel) || "balanced";
  $("djgo-feel").querySelectorAll("button").forEach((b) => b.classList.toggle("on", b.dataset.v === feel));
  $("djgo-feel-note").textContent = FEEL_NOTES[feel] || "";
}

async function startDjGo() {
  if (MIXUI.choice === "lib") {
    $("djgo").hidden = true;
    return startDjSession();
  }
  const id = +$("djgo-list").value;
  if (!id) return setStatus("Make a playlist with at least two songs first.");
  const first = $("djgo-first").value ? +$("djgo-first").value : null;
  MIXUI.prepping = true;
  $("djgo-start").disabled = true;
  $("djgo-prep").hidden = false;
  $("djgo-prep-text").textContent = "Reading the songs…";
  try {
    const st = await invoke("dj_mix_playlist", { id, order: MIXUI.order, first, talk: $("djgo-talk").checked });
    $("djgo").hidden = true;
    drawMixCard(st);
    showTab("nowplaying");
  } catch (e) {
    setStatus(String(e));
    $("djgo-prep-text").textContent = String(e);
  }
  MIXUI.prepping = false;
  $("djgo-start").disabled = false;
}

function drawMixCard(st) {
  MIXUI.state = st;
  const card = $("mix-card");
  if (!st || !st.active) { card.hidden = true; return; }
  card.hidden = false;
  $("dj-card").hidden = true;
  $("mixc-name").textContent = `Mixing “${st.name}”`;
  const i = st.index;
  const nextId = st.ids[i + 1];
  const next = nextId != null ? S.byId.get(nextId) : null;
  const plan = st.plans[i + 1];
  $("mixc-next").innerHTML = next
    ? `<span class="dj-lbl">NEXT TRANSITION</span><b>${esc(next.title)}</b> <span class="muted">${esc(next.artist)}</span>
       <div class="mixc-why"><span class="mixc-style">${esc(plan ? plan.style : "")}</span>${esc(plan ? plan.why.split(" · ").slice(1).join(" · ") : "")}</div>`
    : `<span class="dj-lbl">LAST SONG</span><b>That's the mix.</b>`;
  $("mixc-list").innerHTML = st.ids.map((id, k) => {
    const t = S.byId.get(id);
    if (!t) return "";
    const p = st.plans[k];
    return `<li class="${k === i ? "now" : k < i ? "done" : ""}" data-k="${k}">${k > 0 && p && p.style ? `<span class="mixc-chip" title="${esc(p.why)}">${esc(p.style)}</span>` : ""}<b>${esc(t.title)}</b><span class="muted"> ${esc(t.artist)}</span></li>`;
  }).join("");
  const cur = $("mixc-list").querySelector("li.now");
  if (cur) cur.scrollIntoView({ block: "nearest" });
}

function mixTick(status) {
  if (!MIXUI.state || !MIXUI.state.active) return;
  $("mixc-live").hidden = !status.mixing;
}

function initDjMix() {
  $("djgo-lib").onclick = () => { MIXUI.choice = "lib"; drawDjGo(); };
  $("djgo-pl").onclick = () => { MIXUI.choice = "pl"; drawDjGo(); };
  $("djgo-list").onchange = fillFirst;
  $("djgo-order").querySelectorAll("button").forEach((b) => (b.onclick = () => { MIXUI.order = b.dataset.v; drawDjGo(); fillFirst(); }));
  $("djgo-feel").querySelectorAll("button").forEach((b) => (b.onclick = async () => {
    S.settings.dj_feel = b.dataset.v;
    drawDjGo();
    await invoke("save_settings", { settings: S.settings }).catch(() => {});
  }));
  $("djgo-cancel").onclick = () => { $("djgo").hidden = true; };
  $("djgo-start").onclick = startDjGo;
  $("mixc-stop").onclick = async () => { await invoke("mix_stop"); drawMixCard(null); };
  $("mixc-edit").onclick = () => { if (MIXUI.state) openMix(MIXUI.state.playlist); };
  listen("mix-state", (e) => drawMixCard(e.payload));
  listen("mix-prep", (e) => {
    const { done, total, title } = e.payload;
    $("djgo-bar").style.width = `${total ? (done / total) * 100 : 0}%`;
    $("djgo-prep-text").textContent = done < total ? `Reading every beat, phrase and vocal: ${done + 1} of ${total} · ${title}` : "Planning the transitions…";
  });
  // the DJ buttons open the chooser
  $("np-dj-btn").onclick = () => {
    if (DJ.state && DJ.state.active) return invoke("dj_end");
    if (MIXUI.state && MIXUI.state.active) return $("mixc-stop").click();
    openDjGo();
  };
  $("ql-dj").onclick = () => openDjGo();
  invoke("mix_state").then(drawMixCard).catch(() => {});
}
