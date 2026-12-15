// Music videos: Gleam looks on YouTube for each song you add and offers the
// three most likely real music videos (the official one first). You choose
// one, or none.

const VP = { list: [] };

const shortNum = (n) => n >= 1e9 ? (n / 1e9).toFixed(1).replace(/\.0$/, "") + "B" : n >= 1e6 ? (n / 1e6).toFixed(1).replace(/\.0$/, "") + "M" : n >= 1e3 ? (n / 1e3).toFixed(1).replace(/\.0$/, "") + "K" : String(n);
function vidDate(d) {
  if (/^\d{4}-\d{2}-\d{2}$/.test(d)) {
    const [y, m, day] = d.split("-").map(Number);
    return new Date(y, m - 1, day).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
  }
  return d || "";
}

function vidCard(c, trackId) {
  return `<div class="vid-card">
    <a href="#" class="vid-thumb" data-watch="${esc(c.id)}" title="Watch on YouTube"><img src="${esc(c.thumb)}" alt="" loading="lazy"><span class="vid-len">${esc(c.length)}</span></a>
    <div class="vid-meta">
      <b class="vid-title" title="${esc(c.title)}">${esc(c.title)}</b>
      <span class="vid-ch">${esc(c.channel)}${c.official ? ` <span class="vid-official" title="The artist's official channel">♪</span>` : ""}</span>
      <span class="vid-stats">${shortNum(c.views)} views · ${esc(vidDate(c.date))}</span>
      <span class="vid-stats">${c.likes != null ? `👍 ${shortNum(c.likes)}` : "likes hidden"}</span>
    </div>
    <button class="sbtn primary" data-pick="${esc(c.id)}" data-t="${trackId}">Add This Video</button>
  </div>`;
}

function drawVidPick() {
  const body = $("vidpick-body");
  if (!VP.list.length) {
    body.innerHTML = `<p class="muted">No music videos waiting. Gleam looks for them when you add songs.</p>`;
    $("vidpick-sub").textContent = "";
    return;
  }
  $("vidpick-sub").textContent = plural(VP.list.length, "song");
  body.innerHTML = VP.list.map((s) => {
    const t = S.byId.get(s.track_id);
    if (!t) return "";
    return `<section class="vid-song" data-t="${s.track_id}"><div class="vid-song-head"><b>${esc(t.title)}</b><span class="muted"> ${esc(t.artist)}</span><span class="grow"></span><button class="sbtn" data-none="${s.track_id}">No Video</button></div>
      <div class="vid-cards">${s.candidates.map((c) => vidCard(c, s.track_id)).join("")}</div></section>`;
  }).join("");
  body.querySelectorAll("[data-watch]").forEach((a) => (a.onclick = (e) => { e.preventDefault(); invoke("open_youtube", { id: a.dataset.watch }); }));
  body.querySelectorAll("[data-pick]").forEach((b) => (b.onclick = () => choose(+b.dataset.t, b.dataset.pick)));
  body.querySelectorAll("[data-none]").forEach((b) => (b.onclick = () => choose(+b.dataset.none, null)));
}

async function choose(trackId, video) {
  try { await invoke("video_choose", { id: trackId, video }); } catch (e) { return setStatus(String(e)); }
  VP.list = VP.list.filter((s) => s.track_id !== trackId);
  const t = S.byId.get(trackId);
  if (video && t) setStatus(`Linked a music video to “${t.title}”.`);
  drawVidPick();
  updateVidBadge();
}

async function refreshVidPick() {
  VP.list = await invoke("video_suggestions").catch(() => []);
  updateVidBadge();
  if (!$("vidpick").hidden) drawVidPick();
}

function updateVidBadge() {
  $("src-vidpick").hidden = !VP.list.length;
  $("vidpick-count").textContent = VP.list.length || "";
}

function openVidPick() {
  drawVidPick();
  $("vidpick").hidden = false;
}

/// For the song playing: find its video now and offer the three.
async function findVideoFor(id) {
  const t = S.byId.get(id);
  $("vidpick").hidden = false;
  $("vidpick-sub").textContent = "";
  $("vidpick-body").innerHTML = `<div class="busy"><div class="spin"></div>Looking on YouTube for “${esc(t ? t.title : "")}”…</div>`;
  try {
    const c = await invoke("video_find", { id });
    VP.list = [{ track_id: id, candidates: c }, ...VP.list.filter((s) => s.track_id !== id)];
    if (!c.length) $("vidpick-body").innerHTML = `<p class="muted">YouTube has no music video for this song that Gleam trusts.</p>`;
    else drawVidPick();
  } catch (e) {
    $("vidpick-body").innerHTML = `<p class="muted">Couldn't search YouTube: ${esc(String(e))}</p>`;
  }
}

function initVidPick() {
  $("src-vidpick").onclick = openVidPick;
  $("vidpick-close").onclick = () => { $("vidpick").hidden = true; };
  listen("video-suggestions", refreshVidPick);
  refreshVidPick();
  // the YouTube button: play the linked video, or find one
  $("np-yt").onclick = async () => {
    const id = S.status && S.status.track_id;
    if (id == null) return;
    const yt = await invoke("song_youtube", { id }).catch(() => null);
    if (yt) return invoke("open_youtube", { id: yt });
    findVideoFor(id);
  };
}
