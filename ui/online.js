// Gleam Media Player — online: Gleam Messenger (Gleamers' profiles, the
// feed, best friends, guestbooks, DMs with emoji, nudges and games,
// listening parties, shared DJ sets), the Marketplace, and Gleam Charts.
// The server is Supabase (supabase/schema.sql); everything here goes through
// the small API object below, so the app works the same against a test
// stand-in.
"use strict";

const GM = { me: null, view: "feed", arg: null, sb: null, chan: null, party: null, unread: 0, convo: null };
const EMOJI = ["😀", "😂", "😍", "😎", "🥺", "😭", "😡", "👍", "👎", "🙏", "🔥", "✨", "🎵", "🎧", "💿", "❤️", "💔", "⭐", "🌙", "☀️", "🎉", "👀", "💯", "🤘"];

// ------------------------------------------------------------ the API
function supa() {
  if (GM.sb) return GM.sb;
  if (!window.supabase || !CLOUD.url) return null;
  GM.sb = window.supabase.createClient(CLOUD.url, CLOUD.key, { auth: { persistSession: true, storage: window.localStorage } });
  return GM.sb;
}
const ok = (r) => { if (r.error) throw new Error(r.error.message); return r.data; };
const API = {
  async session() { const s = supa(); return s ? (await s.auth.getSession()).data.session : null; },
  async signUp(email, password, username) {
    const r = ok(await supa().auth.signUp({ email, password, options: { data: { username } } }));
    if (r.session) await API.ensureProfile(username);
    return r;
  },
  async signIn(email, password) { return ok(await supa().auth.signInWithPassword({ email, password })); },
  async signOut() { await supa().auth.signOut(); },
  async ensureProfile(username) {
    const u = (await supa().auth.getUser()).data.user;
    if (!u) return null;
    const have = (await supa().from("profiles").select("*").eq("id", u.id).maybeSingle()).data;
    if (have) return have;
    const name = (username || u.user_metadata.username || "gleamer" + u.id.slice(0, 5)).toLowerCase();
    return ok(await supa().from("profiles").insert({ id: u.id, username: name, display_name: name }).select().single());
  },
  async profile(by) { return ok(await supa().from("profiles").select("*").or(`username.eq.${by},id.eq.${/^[0-9a-f-]{36}$/.test(by) ? by : "00000000-0000-0000-0000-000000000000"}`).maybeSingle()); },
  async updateMe(fields) { return ok(await supa().from("profiles").update(fields).eq("id", GM.me.id).select().single()); },
  async search(q) { return ok(await supa().from("profiles").select("*").or(`username.ilike.%${q}%,display_name.ilike.%${q}%`).limit(40)); },
  async following(id) { return ok(await supa().from("follows").select("followee, profiles!follows_followee_fkey(*)").eq("follower", id)).map((x) => x.profiles); },
  async followers(id) { return ok(await supa().from("follows").select("follower, profiles!follows_follower_fkey(*)").eq("followee", id)).map((x) => x.profiles); },
  async follow(id, on) { return on ? ok(await supa().from("follows").insert({ follower: GM.me.id, followee: id })) : ok(await supa().from("follows").delete().eq("follower", GM.me.id).eq("followee", id)); },
  async posts(ids, limit = 40) { return ok(await supa().from("posts").select("*, profiles(*)").in("author", ids).order("created_at", { ascending: false }).limit(limit)); },
  async post(kind, body, data) { return ok(await supa().from("posts").insert({ author: GM.me.id, kind, body, data }).select().single()); },
  async guestbook(id) { return ok(await supa().from("guestbook").select("*, profiles!guestbook_author_fkey(*)").eq("owner", id).order("created_at", { ascending: false }).limit(50)); },
  async sign(owner, body) { return ok(await supa().from("guestbook").insert({ owner, author: GM.me.id, body })); },
  async messages(other) { return ok(await supa().from("messages").select("*").or(`and(sender.eq.${GM.me.id},recipient.eq.${other}),and(sender.eq.${other},recipient.eq.${GM.me.id})`).order("created_at").limit(300)); },
  async send(to, kind, body, data) { return ok(await supa().from("messages").insert({ sender: GM.me.id, recipient: to, kind, body, data }).select().single()); },
  async markRead(from) { await supa().from("messages").update({ read: true }).eq("sender", from).eq("recipient", GM.me.id).eq("read", false); },
  async unread() { return ok(await supa().from("messages").select("sender").eq("recipient", GM.me.id).eq("read", false)); },
  async block(id) { return ok(await supa().from("blocks").insert({ blocker: GM.me.id, blocked: id })); },
  async report(kind, id, reason) { return ok(await supa().from("reports").insert({ reporter: GM.me.id, target_kind: kind, target_id: String(id), reason })); },
  async chart() { return ok(await supa().from("chart_week").select("*").limit(50)); },
  async logPlay(artist, title) { await supa().from("plays").insert({ user_id: GM.me.id, artist, title }); },
  async market(q) {
    let r = supa().from("market_songs").select("*, profiles(username, display_name)").order("created_at", { ascending: false }).limit(60);
    if (q) r = r.or(`title.ilike.%${q}%,artist_name.ilike.%${q}%,genre.ilike.%${q}%`);
    return ok(await r);
  },
  async purchases() { return ok(await supa().from("purchases").select("song").eq("buyer", GM.me.id)).map((p) => p.song); },
  async getFree(song) { return ok(await supa().from("purchases").insert({ buyer: GM.me.id, song, amount_cents: 0 })); },
  async checkout(song) { const r = await supa().functions.invoke("checkout", { body: { song_id: song } }); if (r.error) throw new Error((r.data && r.data.error) || r.error.message); return r.data; },
  async download(song) { const r = await supa().functions.invoke("download", { body: { song_id: song } }); if (r.error) throw new Error((r.data && r.data.error) || r.error.message); return r.data.url; },
  publicUrl(bucket, path) { return path ? supa().storage.from(bucket).getPublicUrl(path).data.publicUrl : ""; },
  async upload(bucket, object, opts) {
    const s = await API.session();
    return invoke("cloud_upload", { base: CLOUD.url, key: CLOUD.key, token: s.access_token, bucket, object, file: opts.file || null, data: opts.data || null, contentType: opts.type });
  },
  async listSong(row) { return ok(await supa().from("market_songs").insert(row).select().single()); },
  live(onMsg, onProfile) {
    const s = supa();
    if (GM.chan) s.removeChannel(GM.chan);
    GM.chan = s.channel("me-" + GM.me.id)
      .on("postgres_changes", { event: "INSERT", schema: "public", table: "messages", filter: `recipient=eq.${GM.me.id}` }, (p) => onMsg(p.new))
      .on("postgres_changes", { event: "UPDATE", schema: "public", table: "profiles" }, (p) => onProfile(p.new))
      .subscribe();
  },
  partyChannel(host) { return supa().channel("party-" + host, { config: { broadcast: { self: false } } }); },
};

// ------------------------------------------------------------ helpers
const ago = (t) => {
  const s = (Date.now() - new Date(t).getTime()) / 1000;
  return s < 60 ? "just now" : s < 3600 ? `${Math.floor(s / 60)} min ago` : s < 86400 ? `${Math.floor(s / 3600)} hr ago` : new Date(t).toLocaleDateString();
};
function pfp(p, size = 48, best = false) {
  const url = p && p.avatar_url;
  const ch = p ? (p.display_name || p.username || "?")[0].toUpperCase() : "?";
  const hue = p ? [...(p.id || "x")].reduce((a, c) => a + c.charCodeAt(0), 0) % 360 : 0;
  return `<span class="pfp" style="width:${size}px;height:${size}px;${url ? `background-image:url('${esc(url)}')` : `background:hsl(${hue},55%,55%)`}">${url ? "" : esc(ch)}${best ? `<i class="pfp-star" title="Best Friend">★</i>` : ""}</span>`;
}
const isBest = (p) => GM.me && p && GM.me.best_friend === p.id;
function nowLine(p) {
  if (!p || !p.now_playing || !p.now_playing_at) return "";
  const fresh = Date.now() - new Date(p.now_playing_at).getTime() < 15 * 60 * 1000;
  return fresh ? `<span class="np-line">🎧 ${esc(p.now_playing.title)} — ${esc(p.now_playing.artist)}</span>` : "";
}
function gmGo(view, arg) { GM.view = view; GM.arg = arg; renderSocial(); }

// ------------------------------------------------------------ sign in
async function renderSocial() {
  const el = $("gm");
  if (!supa() && !window.API_MOCK) { el.innerHTML = `<div class="empty-state"><div class="es-title">Gleam Messenger is offline</div><p>Couldn't load the online parts of Gleam.</p></div>`; return; }
  if (!GM.me) {
    const s = await API.session().catch(() => null);
    if (s) { GM.me = await API.ensureProfile().catch(() => null); if (GM.me) startLive(); }
  }
  if (!GM.me) return renderWelcome(el);
  el.innerHTML = `<div class="gm-top"><span class="gm-logo">Gleam <b>Messenger</b></span><nav class="gm-nav">${[["feed", "Home"], ["profile", "Profile"], ["people", "Gleamers"], ["messages", "Messages"], ["charts", "Charts"], ["party", "Listening Party"]].map(([v, n]) => `<button data-v="${v}" class="${GM.view === v ? "on" : ""}">${n}${v === "messages" && GM.unread ? ` <i class="gm-count">${GM.unread}</i>` : ""}</button>`).join("")}</nav>
    <span class="grow"></span>${pfp(GM.me, 26)}<b class="gm-me">${esc(GM.me.display_name || GM.me.username)}</b><button class="gm-link" id="gm-out">Sign Out</button></div><div class="gm-body" id="gm-body"></div>`;
  el.querySelectorAll(".gm-nav button").forEach((b) => (b.onclick = () => gmGo(b.dataset.v, b.dataset.v === "profile" ? GM.me.username : null)));
  $("gm-out").onclick = async () => { await API.signOut(); GM.me = null; renderSocial(); };
  const body = $("gm-body");
  try {
    await ({ feed: gmFeed, profile: gmProfile, people: gmPeople, messages: gmMessages, charts: gmCharts, party: gmParty }[GM.view] || gmFeed)(body, GM.arg);
  } catch (e) { body.innerHTML = `<div class="gm-box"><p>Something went wrong: ${esc(e.message || String(e))}</p></div>`; }
}

function renderWelcome(el) {
  el.innerHTML = `<div class="gm-welcome"><div class="gm-hero"><h1>Gleam <b>Messenger</b></h1><p>Your music, your people. Make a profile with your own theme and profile song, see what Gleamers are listening to, swap reviews and DJ sets, and chat with friends: emoji, nudges and games while the music plays.</p></div>
    <div class="gm-forms"><form class="gm-box" id="gm-in"><h2>Sign In</h2><input type="email" placeholder="Email" required autocomplete="email"><input type="password" placeholder="Password" required autocomplete="current-password"><button class="obtn">Sign In</button><div class="gm-err"></div></form>
    <form class="gm-box" id="gm-up"><h2>Join Gleam</h2><input placeholder="Username (letters, numbers, _ and .)" required pattern="[a-zA-Z0-9_.]{3,24}"><input type="email" placeholder="Email" required autocomplete="email"><input type="password" placeholder="Password (8+ characters)" minlength="8" required autocomplete="new-password">
      <label class="radio small"><input type="checkbox" required> I'm 13 or older</label><label class="radio small"><input type="checkbox" required> I'll be kind, and only share music I have the right to share</label><button class="obtn">Join</button><div class="gm-err"></div></form></div></div>`;
  $("gm-in").onsubmit = async (e) => {
    e.preventDefault();
    const [em, pw] = e.target.querySelectorAll("input");
    try { await API.signIn(em.value, pw.value); GM.me = await API.ensureProfile(); startLive(); renderSocial(); } catch (x) { e.target.querySelector(".gm-err").textContent = x.message; }
  };
  $("gm-up").onsubmit = async (e) => {
    e.preventDefault();
    const [un, em, pw] = e.target.querySelectorAll("input");
    try {
      const r = await API.signUp(em.value, pw.value, un.value.toLowerCase());
      if (!r.session) { e.target.querySelector(".gm-err").textContent = "Check your email to confirm your account, then sign in."; return; }
      GM.me = await API.ensureProfile(un.value.toLowerCase()); startLive(); renderSocial();
    } catch (x) { e.target.querySelector(".gm-err").textContent = x.message; }
  };
}

// ------------------------------------------------------------ feed
async function gmFeed(body) {
  const following = await API.following(GM.me.id);
  const ids = [GM.me.id, ...following.map((p) => p.id)];
  const posts = await API.posts(ids);
  const t = S.status && S.byId.get(S.status.track_id);
  body.innerHTML = `<div class="gm-cols"><div class="gm-main"><div class="gm-box gm-compose"><div class="seg" id="cp-kind"><button data-k="status" class="on">Status</button><button data-k="review">Review</button><button data-k="set">Share a DJ Set</button>${t ? `<button data-k="now">Now Playing</button>` : ""}</div>
      <div id="cp-extra"></div><textarea id="cp-text" placeholder="What's on your mind? (or your playlist)" maxlength="2000"></textarea><div class="cp-foot"><span class="muted small" id="cp-hint"></span><button class="obtn" id="cp-go">Share</button></div></div>
      <div id="feed">${posts.map(postHtml).join("") || `<div class="gm-box muted">Nothing here yet. Follow some Gleamers, or share what you're listening to.</div>`}</div></div>
    <aside class="gm-side"><div class="gm-box"><h3>Listening now</h3>${following.filter((p) => nowLine(p)).map((p) => `<div class="mini-p" data-u="${esc(p.username)}">${pfp(p, 28, isBest(p))}<div><b>${esc(p.display_name || p.username)}</b>${nowLine(p)}</div></div>`).join("") || `<p class="muted small">No one you follow is listening right now.</p>`}</div></aside></div>`;
  let kind = "status";
  const extra = () => {
    $("cp-extra").innerHTML = kind === "review" ? `<div class="cp-row"><input id="cp-song" placeholder="Song or album" value="${t ? esc(t.title + " — " + t.artist) : ""}"><span class="cp-stars" id="cp-stars">${[1, 2, 3, 4, 5].map((n) => `<i data-n="${n}">★</i>`).join("")}</span></div>`
      : kind === "set" ? `<select id="cp-pl">${(PL.list || []).filter((p) => p.kind !== "smart").map((p) => `<option value="${p.id}">${esc(p.name)} (${p.count})</option>`).join("")}</select>` : "";
    $("cp-hint").textContent = kind === "set" ? "Friends can add your set to their library: songs they have are matched, with your transitions." : kind === "now" ? `${t ? t.title + " — " + t.artist : ""}` : "";
    let stars = 0;
    document.querySelectorAll("#cp-stars i").forEach((i) => (i.onclick = () => { stars = +i.dataset.n; $("cp-stars").dataset.v = stars; document.querySelectorAll("#cp-stars i").forEach((x) => x.classList.toggle("on", +x.dataset.n <= stars)); }));
  };
  body.querySelectorAll("#cp-kind button").forEach((b) => (b.onclick = () => { kind = b.dataset.k; body.querySelectorAll("#cp-kind button").forEach((x) => x.classList.toggle("on", x === b)); extra(); }));
  $("cp-go").onclick = async () => {
    const text = $("cp-text").value.trim();
    let data = null;
    if (kind === "review") { const st = +($("cp-stars").dataset.v || 0); if (!st) return setStatus("Give it some stars."); data = { item: $("cp-song").value, stars: st }; }
    if (kind === "set") {
      const v = await invoke("playlist_get", { id: +$("cp-pl").value });
      data = { name: v.name, songs: v.items.map((i) => { const tt = S.byId.get(i.track_id); return tt ? { artist: tt.artist, title: tt.title, mix: i.mix } : null; }).filter(Boolean) };
    }
    if (kind === "now" && t) data = { artist: t.artist, title: t.title, album: t.album };
    if (kind === "status" && !text) return;
    await API.post(kind, text, data);
    gmFeed(body);
  };
  bindPosts(body);
  body.querySelectorAll(".mini-p").forEach((m) => (m.onclick = () => gmGo("profile", m.dataset.u)));
}

function postHtml(p) {
  const a = p.profiles || {};
  const d = p.data || {};
  const what = p.kind === "review" ? `rated <b>${esc(d.item)}</b> <span class="stars">${"★".repeat(d.stars)}${"☆".repeat(5 - d.stars)}</span>`
    : p.kind === "set" ? `shared a DJ set: <b>${esc(d.name)}</b> (${(d.songs || []).length} songs) <button class="gm-link" data-set="${esc(p.id)}">Add to My Library</button>`
    : p.kind === "now" ? `is listening to <b>${esc(d.title)}</b> by ${esc(d.artist)}` : "";
  return `<div class="post" data-id="${esc(p.id)}">${pfp(a, 44, isBest(a))}<div class="post-b"><div><a class="gm-name" data-u="${esc(a.username)}">${esc(a.display_name || a.username)}</a> ${what}</div>${p.body ? `<p>${esc(p.body)}</p>` : ""}<span class="muted small">${ago(p.created_at)}</span></div></div>`;
}
function bindPosts(root) {
  root.querySelectorAll(".gm-name").forEach((n) => (n.onclick = () => gmGo("profile", n.dataset.u)));
  root.querySelectorAll("[data-set]").forEach((b) => (b.onclick = async () => {
    const post = (await API.posts([GM.me.id, ...(await API.following(GM.me.id)).map((p) => p.id)], 200)).find((x) => x.id === b.dataset.set);
    if (!post) return;
    const norm = (s) => (s || "").toLowerCase().replace(/[^a-z0-9]/g, "");
    const ids = [], mixes = [];
    for (const s of post.data.songs) {
      const t = S.tracks.find((x) => norm(x.title) === norm(s.title) && norm(x.artist) === norm(s.artist));
      if (t) { ids.push(t.id); mixes.push(s.mix); }
    }
    if (!ids.length) return setStatus("None of the songs in that set are in your library.");
    const id = await invoke("playlist_create", { name: post.data.name, smart: null, ids });
    for (let i = 1; i < mixes.length; i++) if (mixes[i] && mixes[i].preset) await invoke("playlist_set_mix", { id, pos: i, mix: mixes[i] }).catch(() => {});
    await loadPlaylists();
    setStatus(`Added “${post.data.name}”: ${ids.length} of ${post.data.songs.length} songs were in your library`);
  }));
}

// ------------------------------------------------------------ profiles
async function gmProfile(body, username) {
  const p = await API.profile(username || GM.me.username);
  if (!p) { body.innerHTML = `<div class="gm-box">No Gleamer called ${esc(username)}.</div>`; return; }
  const mine = p.id === GM.me.id;
  const [following, followers, posts, book] = await Promise.all([API.following(p.id), API.followers(p.id), API.posts([p.id], 20), API.guestbook(p.id)]);
  const iFollow = followers.some((f) => f.id === GM.me.id);
  const friends = following.filter((f) => followers.some((g) => g.id === f.id));
  let song = null;
  if (p.profile_song) song = (await API.market().catch(() => [])).find((m) => m.id === p.profile_song) || null;
  body.innerHTML = `<div class="prof" id="prof"><div class="prof-head">${pfp(p, 120, isBest(p))}<div class="prof-id"><h1>${esc(p.display_name || p.username)}</h1><span class="muted">@${esc(p.username)}${p.is_artist ? " · Artist" : ""}</span>
      ${p.mood ? `<div class="prof-mood"><b>Mood:</b> ${esc(p.mood)}</div>` : ""}${nowLine(p)}
      <div class="prof-acts">${mine ? `<button class="obtn" id="pf-edit">Edit Profile</button>` : `<button class="obtn" id="pf-follow">${iFollow ? "Following ✓" : "Follow"}</button>
        <button class="sbtn${isBest(p) ? " on" : ""}" id="pf-best">${isBest(p) ? "★ Best Friend" : "☆ Best Friend"}</button><button class="sbtn" id="pf-msg">Message</button><button class="gm-link" id="pf-more">Block or Report…</button>`}</div></div>
      ${song ? `<div class="prof-song"><span class="muted small">Profile song</span><b>${esc(song.title)}</b><span>${esc(song.artist_name)}</span><audio controls autoplay src="${esc(API.publicUrl("previews", song.preview_path))}"></audio></div>` : ""}</div>
    <div class="prof-cols"><div><div class="gm-box"><h3>About ${esc(p.display_name || p.username)}</h3><p>${esc(p.about || "Hasn't written anything yet.")}</p></div>
      <div class="gm-box"><h3>Friends (${friends.length})</h3><div class="friend-grid">${friends.map((f) => `<div class="fr" data-u="${esc(f.username)}">${pfp(f, 56, isBest(f))}<span>${esc(f.display_name || f.username)}</span></div>`).join("") || `<p class="muted small">Friends are Gleamers who follow each other.</p>`}</div></div></div>
    <div><div class="gm-box"><h3>Latest</h3>${posts.map(postHtml).join("") || `<p class="muted small">No posts yet.</p>`}</div>
      <div class="gm-box"><h3>Guestbook</h3>${mine ? "" : `<form id="gb-form" class="gb-form"><input placeholder="Leave a comment…" maxlength="1000"><button class="sbtn">Post</button></form>`}${book.map((g) => `<div class="post">${pfp(g.profiles, 36, isBest(g.profiles))}<div class="post-b"><a class="gm-name" data-u="${esc(g.profiles.username)}">${esc(g.profiles.display_name || g.profiles.username)}</a><p>${esc(g.body)}</p><span class="muted small">${ago(g.created_at)}</span></div></div>`).join("") || `<p class="muted small">Be the first to sign ${mine ? "your" : "this"} guestbook.</p>`}</div></div></div></div>`;
  // their profile wears their own theme
  if (p.theme && typeof themeVars === "function") {
    const v = themeVars({ ...THEME_DEFAULT, ...p.theme });
    const box = $("prof");
    for (const [k, val] of Object.entries(v)) box.style.setProperty(k, val);
    box.classList.add("themed");
    box.style.setProperty("--prof-bg", themeBackdrop({ ...THEME_DEFAULT, ...p.theme, desktop: false }));
  }
  bindPosts(body);
  body.querySelectorAll(".fr").forEach((f) => (f.onclick = () => gmGo("profile", f.dataset.u)));
  if (mine) { $("pf-edit").onclick = () => editProfile(p); return; }
  $("pf-follow").onclick = async () => { await API.follow(p.id, !iFollow); gmProfile(body, p.username); };
  $("pf-best").onclick = async () => { GM.me = await API.updateMe({ best_friend: isBest(p) ? null : p.id }); gmProfile(body, p.username); };
  $("pf-msg").onclick = () => gmGo("messages", p.id);
  $("pf-more").onclick = async () => {
    const r = await askText(`Report ${p.username}? Say what happened (or type BLOCK to block them)`, "");
    if (!r) return;
    if (r.trim().toUpperCase() === "BLOCK") { await API.block(p.id); setStatus(`Blocked ${p.username}. They can't message you or sign your guestbook.`); }
    else { await API.report("profile", p.id, r); setStatus("Thanks. Gleam will look at your report."); }
  };
  const gb = $("gb-form");
  if (gb) gb.onsubmit = async (e) => { e.preventDefault(); const v = gb.querySelector("input").value.trim(); if (v) { await API.sign(p.id, v); gmProfile(body, p.username); } };
}

function editProfile(p) {
  const body = $("gm-body");
  body.innerHTML = `<div class="gm-box gm-edit"><h2>Edit Profile</h2>
    <label class="field"><span>Name</span><input id="pe-name" value="${esc(p.display_name)}" maxlength="40"></label>
    <label class="field"><span>Mood</span><input id="pe-mood" value="${esc(p.mood)}" maxlength="60" placeholder="chill, hyped, nostalgic…"></label>
    <label class="field"><span>About me</span><textarea id="pe-about" maxlength="1500">${esc(p.about)}</textarea></label>
    <div class="field"><span>Picture</span><button class="sbtn" id="pe-pic">Choose a Picture…</button></div>
    <label class="radio"><input type="checkbox" id="pe-theme" ${p.theme ? "checked" : ""}> Use my Gleam theme on my profile ${S.settings && S.settings.theme ? `(${esc(S.settings.theme.name)})` : "(make one in the Theme Designer)"}</label>
    <label class="radio"><input type="checkbox" id="pe-artist" ${p.is_artist ? "checked" : ""}> I make music (sell or share it in the Marketplace)</label>
    <label class="radio"><input type="checkbox" id="pe-share" ${localStorage.getItem("gleam-share-plays") !== "no" ? "checked" : ""}> Share what I'm playing with friends and Gleam Charts</label>
    <div class="cp-foot"><button class="sbtn" id="pe-cancel">Cancel</button><button class="obtn" id="pe-save">Save</button></div></div>`;
  let avatar = p.avatar_url;
  $("pe-pic").onclick = async () => {
    const f = await invoke("plugin:dialog|open", { options: { multiple: false, filters: [{ name: "Pictures", extensions: ["jpg", "jpeg", "png", "webp"] }] } }).catch(() => null);
    if (!f) return;
    const ext = f.split(".").pop().toLowerCase();
    const obj = `${GM.me.id}/avatar-${Date.now()}.${ext}`;
    await API.upload("avatars", obj, { file: f, type: ext === "png" ? "image/png" : ext === "webp" ? "image/webp" : "image/jpeg" });
    avatar = API.publicUrl("avatars", obj);
    setStatus("Picture uploaded");
  };
  $("pe-cancel").onclick = () => gmGo("profile", p.username);
  $("pe-save").onclick = async () => {
    localStorage.setItem("gleam-share-plays", $("pe-share").checked ? "yes" : "no");
    GM.me = await API.updateMe({ display_name: $("pe-name").value.trim(), mood: $("pe-mood").value.trim(), about: $("pe-about").value.trim(), avatar_url: avatar, theme: $("pe-theme").checked ? (S.settings && S.settings.theme) || null : null, is_artist: $("pe-artist").checked });
    gmGo("profile", GM.me.username);
  };
}

// ------------------------------------------------------------ people
async function gmPeople(body) {
  body.innerHTML = `<div class="gm-box"><h2>Find Gleamers</h2><input id="pp-q" placeholder="Search by username or name" class="gm-search"><div id="pp-res" class="pp-res"></div></div>`;
  const run = async () => {
    const q = $("pp-q").value.trim();
    const list = q ? await API.search(q) : await API.following(GM.me.id);
    $("pp-res").innerHTML = list.filter((p) => p.id !== GM.me.id).map((p) => `<div class="pp" data-u="${esc(p.username)}">${pfp(p, 48, isBest(p))}<div><b>${esc(p.display_name || p.username)}</b><span class="muted small">@${esc(p.username)}${p.mood ? " · " + esc(p.mood) : ""}</span>${nowLine(p)}</div></div>`).join("") || `<p class="muted small">${q ? "No one found." : "You're not following anyone yet. Search above."}</p>`;
    $("pp-res").querySelectorAll(".pp").forEach((x) => (x.onclick = () => gmGo("profile", x.dataset.u)));
  };
  let t;
  $("pp-q").oninput = () => { clearTimeout(t); t = setTimeout(run, 250); };
  run();
}

// ------------------------------------------------------------ messages
async function gmMessages(body, other) {
  const following = await API.following(GM.me.id), followers = await API.followers(GM.me.id);
  const friends = following.filter((f) => followers.some((g) => g.id === f.id));
  const unread = await API.unread().catch(() => []);
  GM.convo = other || GM.convo || (friends[0] && friends[0].id) || null;
  body.innerHTML = `<div class="im"><div class="im-list"><div class="im-h">Friends</div>${friends.map((f) => `<div class="im-f${f.id === GM.convo ? " on" : ""}" data-id="${f.id}">${pfp(f, 32, isBest(f))}<div><b>${esc(f.display_name || f.username)}</b>${nowLine(f) || `<span class="muted small">${esc(f.mood || "")}</span>`}</div>${unread.some((u) => u.sender === f.id) ? `<i class="gm-count">•</i>` : ""}</div>`).join("") || `<p class="muted small" style="padding:10px">Messages are between friends: Gleamers who follow each other.</p>`}</div>
    <div class="im-chat" id="im-chat">${GM.convo ? "" : `<div class="im-empty muted">Pick a friend to chat with.</div>`}</div></div>`;
  body.querySelectorAll(".im-f").forEach((f) => (f.onclick = () => gmMessages(body, f.dataset.id)));
  if (GM.convo) openChat(friends.find((f) => f.id === GM.convo) || (await API.profile(GM.convo)));
}

async function openChat(f) {
  if (!f) return;
  const box = $("im-chat");
  box.innerHTML = `<div class="im-top">${pfp(f, 36, isBest(f))}<div><b>${esc(f.display_name || f.username)}</b>${nowLine(f)}</div><span class="grow"></span><button class="sbtn" id="im-nudge" title="Shake their window">Nudge!</button><button class="sbtn" id="im-game">Games ▾</button><button class="sbtn" id="im-song" title="Send what you're playing">🎵</button></div>
    <div class="im-log" id="im-log"></div><div class="im-emoji" id="im-emoji" hidden>${EMOJI.map((e) => `<button>${e}</button>`).join("")}</div>
    <form class="im-send" id="im-send"><button type="button" class="sbtn" id="im-emo">😀</button><input id="im-text" placeholder="Type a message…" maxlength="2000" autocomplete="off"><button class="obtn">Send</button></form>
    <div class="im-games" id="im-games" hidden><button data-g="ttt">Tic-Tac-Toe</button><button data-g="c4">Connect Four</button></div>`;
  const msgs = await API.messages(f.id);
  GM.thread = { f, msgs };
  drawThread();
  API.markRead(f.id).then(updateUnread);
  $("im-send").onsubmit = async (e) => { e.preventDefault(); const v = $("im-text").value.trim(); if (!v) return; $("im-text").value = ""; addMsg(await API.send(f.id, "text", v)); };
  $("im-emo").onclick = () => ($("im-emoji").hidden = !$("im-emoji").hidden);
  $("im-emoji").querySelectorAll("button").forEach((b) => (b.onclick = () => { $("im-text").value += b.textContent; $("im-text").focus(); }));
  $("im-nudge").onclick = async () => { addMsg(await API.send(f.id, "nudge", "")); shake($("im-log")); };
  $("im-song").onclick = async () => { const t = S.status && S.byId.get(S.status.track_id); if (!t) return setStatus("Play a song first."); addMsg(await API.send(f.id, "song", "", { artist: t.artist, title: t.title, album: t.album })); };
  $("im-game").onclick = () => ($("im-games").hidden = !$("im-games").hidden);
  $("im-games").querySelectorAll("button").forEach((b) => (b.onclick = async () => {
    $("im-games").hidden = true;
    const g = b.dataset.g;
    const state = { game: g, id: crypto.randomUUID(), board: g === "ttt" ? Array(9).fill("") : Array(42).fill(""), x: GM.me.id, o: f.id, turn: f.id, winner: "" };
    addMsg(await API.send(f.id, "game", `${GM.me.display_name || GM.me.username} started ${g === "ttt" ? "Tic-Tac-Toe" : "Connect Four"}`, state));
  }));
}

function addMsg(m) { if (GM.thread) { GM.thread.msgs.push(m); drawThread(); } }

function drawThread() {
  const { f, msgs } = GM.thread;
  const log = $("im-log");
  if (!log) return;
  // a game shows once, as its latest state
  const latest = {};
  msgs.filter((m) => m.kind === "game").forEach((m) => (latest[m.data.id] = m));
  log.innerHTML = msgs.map((m) => {
    const me = m.sender === GM.me.id;
    const who = me ? GM.me : f;
    if (m.kind === "nudge") return `<div class="im-sys">${esc(who.display_name || who.username)} sent a nudge!</div>`;
    if (m.kind === "game") return latest[m.data.id] === m ? gameHtml(m.data) : "";
    if (m.kind === "song") return `<div class="im-m${me ? " me" : ""}"><b>${esc(who.display_name || who.username)}:</b> 🎵 <i>${esc(m.data.title)}</i> by ${esc(m.data.artist)} <button class="gm-link" data-play="${esc(m.data.artist)}|${esc(m.data.title)}">Play</button></div>`;
    return `<div class="im-m${me ? " me" : ""}"><b>${esc(who.display_name || who.username)}:</b> ${esc(m.body)}</div>`;
  }).join("");
  log.scrollTop = log.scrollHeight;
  log.querySelectorAll("[data-play]").forEach((b) => (b.onclick = () => {
    const [a, t] = b.dataset.play.split("|");
    const tr = S.tracks.find((x) => x.title.toLowerCase() === t.toLowerCase() && x.artist.toLowerCase() === a.toLowerCase());
    tr ? playIds([tr.id], 0) : setStatus("That song isn't in your library. Look for it in the Marketplace.");
  }));
  log.querySelectorAll("[data-cell]").forEach((c) => (c.onclick = () => gameMove(c.dataset.g, +c.dataset.cell)));
}

function gameWinner(s) {
  const B = s.board;
  if (s.game === "ttt") {
    for (const [a, b, c] of [[0, 1, 2], [3, 4, 5], [6, 7, 8], [0, 3, 6], [1, 4, 7], [2, 5, 8], [0, 4, 8], [2, 4, 6]]) if (B[a] && B[a] === B[b] && B[a] === B[c]) return B[a];
    return B.every(Boolean) ? "draw" : "";
  }
  const at = (r, c) => (r >= 0 && r < 6 && c >= 0 && c < 7 ? B[r * 7 + c] : "");
  for (let r = 0; r < 6; r++) for (let c = 0; c < 7; c++) {
    const v = at(r, c);
    if (!v) continue;
    for (const [dr, dc] of [[0, 1], [1, 0], [1, 1], [1, -1]]) if ([1, 2, 3].every((k) => at(r + dr * k, c + dc * k) === v)) return v;
  }
  return B.every(Boolean) ? "draw" : "";
}

function gameHtml(s) {
  const myTurn = s.turn === GM.me.id && !s.winner;
  const mark = (v) => (v === "x" ? "✕" : v === "o" ? "◯" : "");
  const res = s.winner ? (s.winner === "draw" ? "It's a draw!" : (s.winner === "x") === (s.x === GM.me.id) ? "You won! 🎉" : "They won this one.") : myTurn ? "Your turn" : "Their turn";
  const cells = s.game === "ttt"
    ? `<div class="g-ttt">${s.board.map((v, i) => `<button data-g="${s.id}" data-cell="${i}" ${v || !myTurn ? "disabled" : ""}>${mark(v)}</button>`).join("")}</div>`
    : `<div class="g-c4">${s.board.map((v, i) => `<button class="c4-${v}" data-g="${s.id}" data-cell="${i % 7}" ${!myTurn ? "disabled" : ""}></button>`).join("")}</div>`;
  return `<div class="im-game"><b>${s.game === "ttt" ? "Tic-Tac-Toe" : "Connect Four"}</b><span class="muted small">${res}</span>${cells}</div>`;
}

async function gameMove(gid, cell) {
  const { f, msgs } = GM.thread;
  const last = [...msgs].reverse().find((m) => m.kind === "game" && m.data.id === gid);
  if (!last) return;
  const s = JSON.parse(JSON.stringify(last.data));
  if (s.turn !== GM.me.id || s.winner) return;
  const me = s.x === GM.me.id ? "x" : "o";
  if (s.game === "ttt") { if (s.board[cell]) return; s.board[cell] = me; }
  else { let r = 5; while (r >= 0 && s.board[r * 7 + cell]) r--; if (r < 0) return; s.board[r * 7 + cell] = me; }
  s.winner = gameWinner(s);
  s.turn = f.id;
  addMsg(await API.send(f.id, "game", "", s));
}

function shake(el) {
  el.classList.remove("shake"); void el.offsetWidth; el.classList.add("shake");
  try {
    const w = window.__TAURI__.window.getCurrentWindow();
    w.outerPosition().then(async (p) => { for (const d of [12, -12, 9, -9, 5, -5, 0]) { await w.setPosition(new window.__TAURI__.dpi.PhysicalPosition(p.x + d, p.y)); await new Promise((r) => setTimeout(r, 30)); } });
  } catch (e) { /* the window can't move: the chat shakes instead */ }
}

// ------------------------------------------------------------ live updates
function startLive() {
  try {
    API.live((m) => {
      if (GM.thread && GM.thread.f.id === m.sender && S.tab === "social" && GM.view === "messages") { addMsg(m); API.markRead(m.sender); }
      else { GM.unread++; updateBadge(); }
      if (m.kind === "nudge") { shake(document.body); setStatus("You got a nudge!"); }
    }, (p) => { if (p.id === GM.me.id) GM.me = { ...GM.me, ...p }; });
  } catch (e) { /* offline */ }
  updateUnread();
}
async function updateUnread() { GM.unread = (await API.unread().catch(() => [])).length; updateBadge(); }
function updateBadge() { $("msg-badge").hidden = !GM.unread; $("msg-badge").textContent = GM.unread; }

// what you're playing: on your profile, and (if you share) in Gleam Charts
async function onlineTrackChanged(t) {
  if (!GM.me || !t || localStorage.getItem("gleam-share-plays") === "no") return;
  API.updateMe({ now_playing: { artist: t.artist, title: t.title, album: t.album }, now_playing_at: new Date().toISOString() }).then((p) => (GM.me = p)).catch(() => {});
  API.logPlay(t.artist, t.title).catch(() => {});
  if (GM.party && GM.party.host) partySend();
}

// ------------------------------------------------------------ charts
async function gmCharts(body) {
  const rows = await API.chart().catch(() => []);
  body.innerHTML = `<div class="gm-box"><h2>Gleam Charts</h2><p class="muted small">What Gleamers played most this week (counted by how many people played each song).</p>
    <ol class="chart">${rows.map((r, i) => { const t = S.tracks.find((x) => x.title.toLowerCase() === r.title_key && x.artist.toLowerCase() === r.artist_key); return `<li><span class="ch-n">${i + 1}</span><div><b>${esc(r.title)}</b><span class="muted">${esc(r.artist)}</span></div><span class="muted small">${r.listeners} listeners · ${r.plays} plays</span>${t ? `<button class="sbtn" data-id="${t.id}">Play</button>` : `<span class="muted small">Not in your library</span>`}</li>`; }).join("") || `<p class="muted">The chart fills in as Gleamers listen.</p>`}</ol></div>`;
  body.querySelectorAll("[data-id]").forEach((b) => (b.onclick = () => playIds([+b.dataset.id], 0)));
}

// ------------------------------------------------------------ listening parties
async function gmParty(body) {
  const following = await API.following(GM.me.id);
  const p = GM.party;
  body.innerHTML = `<div class="gm-cols"><div class="gm-main"><div class="gm-box"><h2>Listening Party</h2>
    ${p ? `<p>${p.host ? "You're hosting. Friends who join hear what you play, in time with you." : `You're at ${esc(p.hostName)}'s party.`}</p><div class="party-now" id="party-now"></div><div class="im-log party-log" id="party-log"></div><form class="im-send" id="party-send"><input placeholder="Say something to the party…" maxlength="500"><button class="obtn">Send</button></form><button class="sbtn" id="party-leave">${p.host ? "End the Party" : "Leave"}</button>`
      : `<p>Start a party and your friends can listen along: Gleam plays the same song for them, at the same moment, from their own library (or the Marketplace preview).</p><button class="obtn" id="party-start">Start a Party</button>`}</div></div>
    <aside class="gm-side"><div class="gm-box"><h3>Friends' parties</h3><p class="muted small">Join a friend who's hosting:</p>${following.map((f) => `<div class="mini-p">${pfp(f, 28, isBest(f))}<div><b>${esc(f.display_name || f.username)}</b>${nowLine(f)}</div><button class="sbtn" data-join="${f.id}" data-name="${esc(f.display_name || f.username)}">Join</button></div>`).join("") || `<p class="muted small">Follow some Gleamers first.</p>`}</div></aside></div>`;
  if (!p) {
    $("party-start").onclick = () => startParty(true, GM.me.id, GM.me.display_name || GM.me.username);
  } else {
    $("party-leave").onclick = () => { leaveParty(); gmParty(body); };
    $("party-send").onsubmit = (e) => { e.preventDefault(); const i = e.target.querySelector("input"); if (!i.value.trim()) return; partyChat(GM.me.display_name || GM.me.username, i.value.trim()); GM.party.ch.send({ type: "broadcast", event: "chat", payload: { who: GM.me.display_name || GM.me.username, text: i.value.trim() } }); i.value = ""; };
    drawPartyNow();
  }
  body.querySelectorAll("[data-join]").forEach((b) => (b.onclick = () => startParty(false, b.dataset.join, b.dataset.name)));
}

function startParty(host, hostId, hostName) {
  leaveParty();
  const ch = API.partyChannel(hostId);
  GM.party = { host, hostId, hostName, ch, now: null, timer: 0 };
  ch.on("broadcast", { event: "state" }, ({ payload }) => { if (!host) partyFollow(payload); })
    .on("broadcast", { event: "chat" }, ({ payload }) => partyChat(payload.who, payload.text))
    .on("broadcast", { event: "hello" }, () => host && partySend())
    .subscribe((st) => { if (st === "SUBSCRIBED" && !host) ch.send({ type: "broadcast", event: "hello", payload: {} }); });
  if (host) GM.party.timer = setInterval(partySend, 3000);
  gmGo("party");
}
function leaveParty() { if (GM.party) { clearInterval(GM.party.timer); try { supa().removeChannel(GM.party.ch); } catch (e) { /* gone */ } GM.party = null; } }
function partySend() {
  const p = GM.party, st = S.status;
  if (!p || !st) return;
  const t = st.track_id != null ? S.byId.get(st.track_id) : null;
  p.ch.send({ type: "broadcast", event: "state", payload: { artist: t && t.artist, title: t && t.title, position: st.position, playing: st.state === "playing", at: Date.now() } });
  p.now = t ? { artist: t.artist, title: t.title } : null;
  drawPartyNow();
}
async function partyFollow(s) {
  const p = GM.party;
  p.now = s;
  drawPartyNow();
  if (!s.title) return;
  const t = S.tracks.find((x) => x.title.toLowerCase() === s.title.toLowerCase() && x.artist.toLowerCase() === (s.artist || "").toLowerCase());
  if (!t) { p.missing = true; drawPartyNow(); return; }
  p.missing = false;
  const want = s.position + (s.playing ? (Date.now() - s.at) / 1000 : 0);
  if (!S.status || S.status.track_id !== t.id) { await playIds([t.id], 0); setTimeout(() => invoke("seek", { secs: want + 0.8 }), 800); }
  else if (Math.abs(S.status.position - want) > 2) invoke("seek", { secs: want });
  if (S.status && (S.status.state === "playing") !== s.playing) invoke("transport", { action: s.playing ? "play" : "pause" });
}
function drawPartyNow() {
  const el = $("party-now"), p = GM.party;
  if (!el || !p) return;
  el.innerHTML = p.now && p.now.title ? `🎧 <b>${esc(p.now.title)}</b> — ${esc(p.now.artist || "")}${p.missing ? ` <span class="muted small">(not in your library: find it in the Marketplace)</span>` : ""}` : `<span class="muted">Waiting for music…</span>`;
}
function partyChat(who, text) {
  const log = $("party-log");
  if (!log) return;
  log.insertAdjacentHTML("beforeend", `<div class="im-m"><b>${esc(who)}:</b> ${esc(text)}</div>`);
  log.scrollTop = log.scrollHeight;
}

// ------------------------------------------------------------ the Marketplace
const MK = { tab: "browse", owned: [], audio: null };
async function renderStore() {
  const el = $("mk");
  if (!supa() && !window.API_MOCK) { el.innerHTML = `<div class="empty-state"><div class="es-title">The Marketplace is offline</div></div>`; return; }
  if (!GM.me) { const s = await API.session().catch(() => null); if (s) GM.me = await API.ensureProfile().catch(() => null); }
  el.innerHTML = `<div class="mk-top"><span class="gm-logo">Gleam <b>Marketplace</b></span><nav class="gm-nav">${[["browse", "Browse"], ["owned", "My Music"], ["sell", "Sell Your Music"]].map(([v, n]) => `<button data-v="${v}" class="${MK.tab === v ? "on" : ""}">${n}</button>`).join("")}</nav><span class="grow"></span><input id="mk-q" class="gm-search" placeholder="Search songs, artists, genres"></div><div id="mk-body" class="mk-body"></div>`;
  el.querySelectorAll(".gm-nav button").forEach((b) => (b.onclick = () => { MK.tab = b.dataset.v; renderStore(); }));
  let t;
  $("mk-q").oninput = () => { clearTimeout(t); t = setTimeout(() => { MK.tab = "browse"; mkBrowse($("mk-q").value.trim()); }, 300); };
  if (!GM.me && MK.tab !== "browse") { $("mk-body").innerHTML = `<div class="gm-box">Sign in on the Gleamers tab to buy, get or sell music.</div>`; return; }
  if (GM.me) MK.owned = await API.purchases().catch(() => []);
  ({ browse: mkBrowse, owned: mkOwned, sell: mkSell }[MK.tab])();
}

function songCard(s) {
  const owned = MK.owned.includes(s.id) || (GM.me && s.artist_id === GM.me.id);
  const price = s.price_cents ? `$${(s.price_cents / 100).toFixed(2)}` : "Free";
  return `<div class="mk-song" data-id="${s.id}"><div class="mk-cover" style="${s.cover_path ? `background-image:url('${esc(API.publicUrl("covers", s.cover_path))}')` : ""}"><button class="mk-prev" data-prev="${esc(API.publicUrl("previews", s.preview_path))}" title="Preview">▶</button></div>
    <b>${esc(s.title)}</b><span class="muted small">${esc(s.artist_name)}${s.genre ? " · " + esc(s.genre) : ""}</span>
    <div class="mk-row">${owned ? `<button class="sbtn" data-dl="${s.id}" data-name="${esc(s.artist_name + " - " + s.title)}.${esc((s.file_path.split(".").pop() || "mp3"))}">Download</button>` : `<button class="obtn mk-buy" data-buy="${s.id}" data-price="${s.price_cents}">${price === "Free" ? "Get" : price}</button>`}${s.credits ? `<button class="gm-link" data-credits="${s.id}">Credits</button>` : ""}</div></div>`;
}
function bindSongs(root, list) {
  root.querySelectorAll("[data-prev]").forEach((b) => (b.onclick = () => {
    if (MK.audio && MK.audio.src === b.dataset.prev && !MK.audio.paused) { MK.audio.pause(); b.textContent = "▶"; return; }
    if (MK.audio) MK.audio.pause();
    root.querySelectorAll("[data-prev]").forEach((x) => (x.textContent = "▶"));
    MK.audio = new Audio(b.dataset.prev);
    MK.audio.play();
    b.textContent = "❚❚";
    invoke("transport", { action: "pause" });
  }));
  root.querySelectorAll("[data-buy]").forEach((b) => (b.onclick = async () => {
    if (!GM.me) return setStatus("Sign in on the Gleamers tab first.");
    const id = b.dataset.buy;
    try {
      if (+b.dataset.price === 0) { await API.getFree(id); setStatus("It's yours: download it from My Music."); renderStore(); return; }
      const r = await API.checkout(id);
      invoke("open_url", { url: r.url });
      setStatus("Finish paying in your browser. Then come back to My Music to download.");
    } catch (e) { setStatus(e.message); }
  }));
  root.querySelectorAll("[data-dl]").forEach((b) => (b.onclick = async () => {
    b.disabled = true; b.textContent = "Downloading…";
    try { const url = await API.download(b.dataset.dl); await invoke("cloud_download", { url, name: b.dataset.name }); b.textContent = "In Your Library ✓"; } catch (e) { setStatus(e.message); b.disabled = false; b.textContent = "Download"; }
  }));
  root.querySelectorAll("[data-credits]").forEach((b) => (b.onclick = () => {
    const s = list.find((x) => x.id === b.dataset.credits);
    const lines = Object.entries(s.credits || {}).map(([k, v]) => `${k}: ${[].concat(v).join(", ")}`).join("\n");
    ask(`${s.title}: credits`, lines || "No credits listed.", "OK");
  }));
}
async function mkBrowse(q) {
  const body = $("mk-body");
  body.innerHTML = `<div class="busy">Loading…</div>`;
  const list = await API.market(q || "").catch((e) => (setStatus(e.message), []));
  body.innerHTML = `<div class="mk-hero"><h2>${q ? `Results for “${esc(q)}”` : "New on Gleam"}</h2><p class="muted">Songs from independent artists on Gleam: free downloads, and songs you can buy to support the artist.</p></div><div class="mk-grid">${list.map(songCard).join("") || `<p class="muted">No songs yet.${GM.me ? " Be the first to share yours under Sell Your Music." : ""}</p>`}</div>`;
  bindSongs(body, list);
}
async function mkOwned() {
  const body = $("mk-body");
  const all = await API.market("").catch(() => []);
  const mine = all.filter((s) => MK.owned.includes(s.id));
  const sold = all.filter((s) => s.artist_id === GM.me.id);
  body.innerHTML = `<h2>My Music</h2><div class="mk-grid">${mine.map(songCard).join("") || `<p class="muted">Songs you buy or get show up here to download.</p>`}</div>${sold.length ? `<h2>My Songs in the Marketplace</h2><div class="mk-grid">${sold.map((s) => songCard(s).replace("</div></div>", `<span class="muted small">${s.downloads} downloads</span></div></div>`)).join("")}</div>` : ""}`;
  bindSongs(body, [...mine, ...sold]);
}
function mkSell() {
  const body = $("mk-body");
  body.innerHTML = `<div class="gm-box gm-edit"><h2>Sell Your Music</h2><p class="muted small">Share songs you made. Listeners hear a 30-second preview, then get them free or buy them. Payments are in test mode for now.</p>
    <div class="field"><span>Song file</span><button class="sbtn" id="sl-file">Choose a Song…</button> <span class="muted small" id="sl-fname"></span></div>
    <label class="field"><span>Title</span><input id="sl-title" maxlength="120"></label>
    <label class="field"><span>Artist name</span><input id="sl-artist" maxlength="120" value="${esc(GM.me.display_name || GM.me.username)}"></label>
    <label class="field"><span>Album</span><input id="sl-album" maxlength="120"></label>
    <label class="field"><span>Genre</span><input id="sl-genre" maxlength="60"></label>
    <label class="field"><span>Price</span><select id="sl-price"><option value="0">Free</option><option value="99">$0.99</option><option value="129">$1.29</option><option value="199">$1.99</option></select></label>
    <label class="field"><span>Credits</span><textarea id="sl-credits" placeholder="Vocals: Name&#10;Guitar: Name&#10;Drums: Name&#10;Producer: Name"></textarea></label>
    <label class="radio"><input type="checkbox" id="sl-rights"> I made this music, or have the rights to share and sell it. No one else's songs.</label>
    <div class="cp-foot"><span class="muted small" id="sl-status"></span><button class="obtn" id="sl-go">List My Song</button></div></div>`;
  let file = null;
  $("sl-file").onclick = async () => {
    const f = await invoke("plugin:dialog|open", { options: { multiple: false, filters: [{ name: "Songs", extensions: ["mp3", "m4a", "flac", "wav", "aiff", "ogg"] }] } }).catch(() => null);
    if (!f) return;
    file = f;
    $("sl-fname").textContent = f.split(/[\\/]/).pop();
    const t = S.tracks.find((x) => x.path === f);
    if (t) { $("sl-title").value = t.title; $("sl-album").value = t.album; $("sl-genre").value = t.genre; }
    else if (!$("sl-title").value) $("sl-title").value = $("sl-fname").textContent.replace(/\.[^.]+$/, "");
  };
  $("sl-go").onclick = async () => {
    if (!file) return ($("sl-status").textContent = "Choose a song file.");
    if (!$("sl-rights").checked) return ($("sl-status").textContent = "Please confirm you have the rights to this music.");
    const title = $("sl-title").value.trim();
    if (!title) return ($("sl-status").textContent = "Give it a title.");
    $("sl-go").disabled = true;
    try {
      const id = crypto.randomUUID(), me = GM.me.id, ext = file.split(".").pop().toLowerCase();
      $("sl-status").textContent = "Making the preview…";
      const prev = await invoke("make_preview", { path: file });
      await API.upload("previews", `${me}/${id}.mp3`, { data: prev, type: "audio/mpeg" });
      const cover = await invoke("cover_jpeg", { path: file });
      if (cover) await API.upload("covers", `${me}/${id}.jpg`, { data: cover, type: "image/jpeg" });
      $("sl-status").textContent = "Uploading the song…";
      await API.upload("market", `${me}/${id}.${ext}`, { file, type: "application/octet-stream" });
      const credits = {};
      $("sl-credits").value.split("\n").forEach((l) => { const [k, ...v] = l.split(":"); if (k && v.length) credits[k.trim()] = v.join(":").split(",").map((x) => x.trim()).filter(Boolean); });
      await API.listSong({ id, artist_id: me, title, artist_name: $("sl-artist").value.trim() || GM.me.username, album: $("sl-album").value.trim(), genre: $("sl-genre").value.trim(), price_cents: +$("sl-price").value, file_path: `${me}/${id}.${ext}`, preview_path: `${me}/${id}.mp3`, cover_path: cover ? `${me}/${id}.jpg` : "", credits, rights_confirmed: true });
      setStatus(`“${title}” is in the Marketplace`);
      MK.tab = "owned"; renderStore();
    } catch (e) { $("sl-status").textContent = e.message || String(e); $("sl-go").disabled = false; }
  };
}

function initOnline() {
  listen("cloud-downloaded", (e) => invoke("add_music", { paths: [e.payload] }));
  // signed in from before: come back online quietly
  API.session().then(async (s) => { if (s) { GM.me = await API.ensureProfile().catch(() => null); if (GM.me) startLive(); } }).catch(() => {});
}
