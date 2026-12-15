// Burn to CD or DVD: an audio CD for any CD player, an MP3 disc for MP3 car
// stereos, or a data disc of the files as they are.

const BURN = { ids: [], name: "", kind: "audio", drive: null, busy: false };

async function openBurn(ids, name) {
  BURN.ids = ids.filter((id) => S.byId.has(id));
  BURN.name = name || "Gleam";
  if (!$("burn")) {
    document.body.insertAdjacentHTML("beforeend", `<div class="modal" id="burn" hidden><div class="dialog burn-dlg" role="dialog" aria-labelledby="burn-title">
      <div class="dlg-head"><h2 id="burn-title">Burn to Disc</h2><span class="muted" id="burn-sub"></span></div>
      <div class="burn-body">
        <div class="seg" id="burn-kind"><button data-k="audio">Audio CD</button><button data-k="mp3">MP3 CD or DVD</button><button data-k="data">Data Disc</button></div>
        <p class="muted small" id="burn-about"></p>
        <div class="burn-drive" id="burn-drive"></div>
        <div class="burn-fit" id="burn-fit"></div>
        <div class="meter" id="burn-meter" hidden><i id="burn-bar"></i></div><div class="small" id="burn-status"></div>
      </div>
      <div class="dlg-foot"><button class="sbtn" id="burn-recheck">Check Drive Again</button><span class="grow"></span><button class="sbtn" id="burn-close">Close</button><button class="sbtn primary" id="burn-go">Burn</button></div>
    </div></div>`);
    $("burn-kind").querySelectorAll("button").forEach((b) => (b.onclick = () => { BURN.kind = b.dataset.k; drawBurn(); }));
    $("burn-close").onclick = () => { if (!BURN.busy) $("burn").hidden = true; };
    $("burn-recheck").onclick = checkDrive;
    $("burn-go").onclick = startBurn;
    listen("burn-progress", (e) => {
      const p = e.payload;
      if (p.stage === "prep") { $("burn-bar").style.width = `${(p.done / Math.max(1, p.total)) * 60}%`; $("burn-status").textContent = `Getting songs ready: ${p.done + 1} of ${p.total} · ${p.title}`; }
      else if (p.stage === "burn") { $("burn-bar").style.width = "80%"; if (p.line && p.line.trim()) $("burn-status").textContent = p.line.trim().slice(0, 120); }
      else {
        BURN.busy = false;
        $("burn-go").disabled = false;
        $("burn-bar").style.width = p.stage === "done" ? "100%" : "0";
        $("burn-status").textContent = p.stage === "done" ? "Done! The disc is ready." : `Couldn't burn the disc: ${p.message}`;
        if (p.stage === "done") setStatus(`Burned “${BURN.name}”`);
      }
    });
  }
  $("burn-sub").textContent = `${BURN.name} · ${plural(BURN.ids.length, "song")}`;
  $("burn-status").textContent = "";
  $("burn-meter").hidden = true;
  $("burn").hidden = false;
  drawBurn();
  checkDrive();
}

const BURN_ABOUT = {
  audio: "Plays in any CD player and car stereo. Up to 80 minutes, with a short gap between songs.",
  mp3: "MP3s in artist and album folders, with a playlist. For MP3-capable car stereos and players: about 150 songs on a CD, over 1,000 on a DVD.",
  data: "The song files as they are (FLAC stays FLAC), for a backup or another computer.",
};

async function checkDrive() {
  $("burn-drive").innerHTML = `<span class="muted small">Looking for a disc drive…</span>`;
  const ds = await invoke("burn_drives").catch(() => []);
  BURN.drive = ds[0] || null;
  drawBurn();
}

async function drawBurn() {
  $("burn-kind").querySelectorAll("button").forEach((b) => b.classList.toggle("on", b.dataset.k === BURN.kind));
  $("burn-about").textContent = BURN_ABOUT[BURN.kind];
  const d = BURN.drive;
  const dvd = d && /DVD|BD/i.test(d.media);
  let problem = "";
  if (!d) problem = "No CD or DVD drive found. Connect one (a USB drive works), then press Check Drive Again.";
  else if (d.media === "none") problem = "Put a blank disc in the drive, then press Check Drive Again.";
  else if (!d.blank) problem = "This disc isn't blank. Use a blank CD-R or DVD-R (or erase a rewritable one first).";
  else if (BURN.kind === "audio" && dvd) problem = "Audio CDs need a CD. This is a DVD: choose MP3 CD or DVD, or put in a blank CD.";
  $("burn-drive").innerHTML = d ? `<b>${esc(d.name)}</b> <span class="muted">· ${d.media === "none" ? "no disc" : esc(d.media) + (d.blank ? ", blank" : "")}</span>${d.note ? `<div class="muted small">${esc(d.note)}</div>` : ""}` : "";
  const f = await invoke("burn_fit", { kind: BURN.kind, ids: BURN.ids, drive: d }).catch(() => null);
  if (f) {
    const used = BURN.kind === "audio" ? `${fmtLong(f.secs)} of ${Math.round(f.capacity_secs / 60)} minutes` : `${(f.bytes / 1e6).toFixed(0)} MB of ${(f.capacity_bytes / 1e6).toFixed(0)} MB`;
    const pct = BURN.kind === "audio" ? f.secs / f.capacity_secs : f.bytes / f.capacity_bytes;
    $("burn-fit").innerHTML = `<div class="cap"><div class="cap-bar"><i class="cap-used" style="width:${Math.min(100, pct * 100)}%;${pct > 1 ? "background:#d9534f" : ""}"></i></div></div>
      <div class="small">${used}${f.fits < f.songs ? ` · <b>only the first ${f.fits} of ${f.songs} songs fit.</b> Burn those, or remove some songs first.` : " · it all fits"}</div>`;
    BURN.fits = f.fits;
  }
  $("burn-status").textContent = problem;
  $("burn-go").disabled = !!problem || BURN.busy || !BURN.fits;
  $("burn-go").textContent = f && f.fits < f.songs ? `Burn ${f.fits} Songs` : "Burn";
}

async function startBurn() {
  const ids = BURN.ids.slice(0, BURN.fits || BURN.ids.length);
  try {
    BURN.busy = true;
    $("burn-go").disabled = true;
    $("burn-meter").hidden = false;
    $("burn-bar").style.width = "0";
    await invoke("burn_start", { kind: BURN.kind, ids, drive: BURN.drive, name: BURN.name });
  } catch (e) { BURN.busy = false; $("burn-status").textContent = String(e); $("burn-go").disabled = false; }
}
