// Radio: free internet stations from Radio Browser, by genre, country or
// name. What's playing shows when the station sends it, and Tag saves that
// song to look up later (like iTunes Tagging).

const RADIO = { tab: "browse", tag: "", country: "", text: "", list: [], favs: [], playing: null, now: "", audio: null };
const GENRES = ["pop", "rock", "hip hop", "dance", "electronic", "jazz", "classical", "lofi", "r&b", "country", "indie", "80s", "90s", "chillout", "ambient", "metal", "latin", "reggae", "soul", "news"];
const COUNTRIES = [["", "Anywhere"], ["US", "United States"], ["GB", "United Kingdom"], ["CA", "Canada"], ["AU", "Australia"], ["DE", "Germany"], ["FR", "France"], ["NL", "Netherlands"], ["JP", "Japan"], ["BR", "Brazil"], ["MX", "Mexico"], ["ES", "Spain"], ["IT", "Italy"], ["SE", "Sweden"], ["KR", "South Korea"], ["NG", "Nigeria"]];

async function renderRadio(el) {
  $("crumb").innerHTML = `Library <b>›</b> <strong>Radio</strong>`;
  RADIO.favs = await invoke("radio_favorites").catch(() => []);
  el.innerHTML = `<div class="pl-head"><div><h1>Radio</h1><div class="muted">Free stations from around the world, from Radio Browser.</div></div></div>
    <div class="radio-now" id="radio-now" ${RADIO.playing ? "" : "hidden"}></div>
    <div class="radio-bar"><div class="seg" id="radio-tabs"><button data-t="browse">Stations</button><button data-t="favs">Favorites</button><button data-t="tags">Tagged Songs</button></div>
      <input id="radio-q" placeholder="Search stations" value="${esc(RADIO.text)}"><select id="radio-c">${COUNTRIES.map(([c, n]) => `<option value="${c}" ${c === RADIO.country ? "selected" : ""}>${n}</option>`).join("")}</select></div>
    <div class="radio-genres" id="radio-genres">${GENRES.map((g) => `<button class="ms-chip${g === RADIO.tag ? " on" : ""}" data-g="${esc(g)}">${esc(g)}</button>`).join("")}</div>
    <div id="radio-list"></div>`;
  $("radio-tabs").querySelectorAll("button").forEach((b) => { b.classList.toggle("on", b.dataset.t === RADIO.tab); b.onclick = () => { RADIO.tab = b.dataset.t; renderRadio(el); }; });
  let t = 0;
  $("radio-q").oninput = (e) => { RADIO.text = e.target.value; clearTimeout(t); t = setTimeout(() => { RADIO.tab = "browse"; loadStations(); }, 400); };
  $("radio-c").onchange = (e) => { RADIO.country = e.target.value; RADIO.tab = "browse"; loadStations(); };
  $("radio-genres").querySelectorAll("button").forEach((b) => (b.onclick = () => { RADIO.tag = RADIO.tag === b.dataset.g ? "" : b.dataset.g; RADIO.tab = "browse"; renderRadio(el); }));
  $("radio-genres").hidden = RADIO.tab !== "browse";
  drawRadioNow();
  if (RADIO.tab === "favs") drawStations(RADIO.favs, "No favorites yet. Press ☆ on a station to keep it here.");
  else if (RADIO.tab === "tags") drawTags();
  else loadStations();
}

async function loadStations() {
  const box = $("radio-list");
  if (!box) return;
  box.innerHTML = `<div class="busy"><div class="spin"></div>Finding stations…</div>`;
  try {
    RADIO.list = await invoke("radio_search", { text: RADIO.text, tag: RADIO.tag, country: RADIO.country });
    drawStations(RADIO.list, "No stations found. Try another word or genre.");
  } catch (e) { box.innerHTML = `<p class="muted" style="margin:16px">${esc(String(e))}</p>`; }
}

function drawStations(list, empty) {
  const box = $("radio-list");
  if (!box) return;
  if (!list.length) { box.innerHTML = `<p class="muted" style="margin:16px">${esc(empty)}</p>`; return; }
  const fav = new Set(RADIO.favs.map((f) => f.id));
  box.innerHTML = `<div class="radio-grid">${list.map((s, i) => `<div class="radio-st${RADIO.playing && RADIO.playing.id === s.id ? " on" : ""}" data-i="${i}">
    <div class="radio-ic">${s.favicon ? `<img src="${esc(s.favicon)}" alt="" loading="lazy" onerror="this.remove()">` : ""}<span>📻</span></div>
    <div class="radio-meta"><b title="${esc(s.name)}">${esc(s.name)}</b><span class="muted small">${esc([s.country, s.codec && s.bitrate ? `${s.codec} ${s.bitrate} kbps` : s.codec].filter(Boolean).join(" · "))}</span><span class="muted small radio-tags">${esc(s.tags.split(",").slice(0, 4).join(", "))}</span></div>
    <button class="mini-b" data-fav="${i}" title="Favorite">${fav.has(s.id) ? "★" : "☆"}</button></div>`).join("")}</div>`;
  box.querySelectorAll(".radio-st").forEach((el) => (el.onclick = (e) => { if (e.target.closest("[data-fav]")) return; playStation(list[+el.dataset.i]); }));
  box.querySelectorAll("[data-fav]").forEach((b) => (b.onclick = async () => {
    const s = list[+b.dataset.fav], on = !fav.has(s.id);
    await invoke("radio_set_favorite", { station: s, on });
    RADIO.favs = await invoke("radio_favorites").catch(() => RADIO.favs);
    drawStations(list, empty);
  }));
}

function playStation(s) {
  if (!RADIO.audio) {
    RADIO.audio = new Audio();
    RADIO.audio.preload = "none";
    RADIO.audio.onerror = () => { if (RADIO.playing) { setStatus(`“${RADIO.playing.name}” isn't streaming right now. Try another station.`); stopRadio(); } };
  }
  RADIO.playing = s;
  RADIO.now = "";
  RADIO.audio.src = s.url;
  RADIO.audio.volume = (S.settings && S.settings.volume) || 0.8;
  RADIO.audio.play().catch(() => {});
  invoke("radio_play", { station: s });
  setStatus(`Listening to ${s.name}`);
  drawRadioNow();
  if (S.source === "radio" && RADIO.tab !== "tags") drawStations(RADIO.tab === "favs" ? RADIO.favs : RADIO.list, "");
}

function stopRadio() {
  if (RADIO.audio) { RADIO.audio.pause(); RADIO.audio.removeAttribute("src"); RADIO.audio.load(); }
  RADIO.playing = null;
  RADIO.now = "";
  invoke("radio_stop");
  drawRadioNow();
}

function drawRadioNow() {
  const el = $("radio-now");
  if (!el) return;
  el.hidden = !RADIO.playing;
  if (!RADIO.playing) return;
  el.innerHTML = `<span class="radio-live">LIVE</span><div class="radio-now-t"><b>${esc(RADIO.now || "Listening…")}</b><span class="muted small">${esc(RADIO.playing.name)}</span></div>
    <button class="sbtn" id="radio-tagbtn" ${RADIO.now ? "" : "disabled"} title="Save this song to look up later">🏷 Tag This Song</button><button class="sbtn" id="radio-stop">Stop</button>`;
  $("radio-stop").onclick = stopRadio;
  $("radio-tagbtn").onclick = async () => {
    try { await invoke("radio_tag", { title: RADIO.now, station: RADIO.playing.name }); setStatus(`Tagged “${RADIO.now}”. Find it under Radio › Tagged Songs.`); } catch (e) { setStatus(String(e)); }
  };
}

async function drawTags() {
  const box = $("radio-list");
  const tags = await invoke("radio_tags").catch(() => []);
  if (!tags.length) { box.innerHTML = `<p class="muted" style="margin:16px">Songs you tag while listening to the radio show up here, to find later.</p>`; return; }
  box.innerHTML = `<table class="t" style="margin:0 16px;width:calc(100% - 32px)"><thead><tr><th>Title</th><th>Artist</th><th>Heard on</th><th>When</th><th></th></tr></thead><tbody>
    ${tags.map((t) => `<tr><td>${esc(t.title)}</td><td>${esc(t.artist)}</td><td>${esc(t.station)}</td><td>${new Date(t.at * 1000).toLocaleString(undefined, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" })}</td>
      <td class="radio-acts"><button class="mini-b" data-yt="${t.id}" title="Look for it on YouTube">▶ YouTube</button><button class="mini-b" data-lib="${t.id}" title="Is it in my library?">In My Library?</button><button class="mini-b" data-rm="${t.id}" title="Remove">✕</button></td></tr>`).join("")}</tbody></table>`;
  box.querySelectorAll("[data-yt]").forEach((b) => (b.onclick = () => { const t = tags.find((x) => x.id === +b.dataset.yt); invoke("open_url", { url: `https://www.youtube.com/results?search_query=${encodeURIComponent(`${t.artist} ${t.title}`)}` }); }));
  box.querySelectorAll("[data-lib]").forEach((b) => (b.onclick = () => {
    const t = tags.find((x) => x.id === +b.dataset.lib);
    const hit = S.tracks.find((x) => x.title.toLowerCase() === t.title.toLowerCase() && (!t.artist || x.artist.toLowerCase().includes(t.artist.toLowerCase())));
    if (hit) { playIds([hit.id], 0); stopRadio(); setStatus(`It's in your library: playing “${hit.title}”`); } else setStatus(`“${t.title}” isn't in your library yet.`);
  }));
  box.querySelectorAll("[data-rm]").forEach((b) => (b.onclick = async () => { await invoke("radio_untag", { id: +b.dataset.rm }); drawTags(); }));
}

function initRadio() {
  listen("radio-now", (e) => {
    if (!RADIO.playing || e.payload.station !== RADIO.playing.name) return;
    RADIO.now = e.payload.title;
    drawRadioNow();
    if (!S.status || S.status.state !== "playing") { $("lcd-title").textContent = RADIO.now; $("lcd-sub").textContent = `${RADIO.playing.name} · Radio`; }
  });
  // Gleam's own playback takes over from the radio
  setInterval(() => { if (RADIO.playing && S.status && S.status.state === "playing") stopRadio(); }, 1000);
}
