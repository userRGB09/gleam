//! Gleam Media Player by Seventh.

mod art;
pub mod db;
pub mod dupes;
mod encore;
pub mod getinfo;
pub mod library;
pub mod lyrics;
mod vizplug;
mod decode;
pub mod dj;
pub mod online;
pub mod sing;
pub mod djsession;
pub mod player;
mod settings;
mod viz;

use parking_lot::Mutex;
use player::{Cmd, Player, QueueItem};
use rusqlite::Connection;
use settings::Settings;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

pub struct AppState {
    db: Arc<Mutex<Connection>>,
    settings: Mutex<Settings>,
    player: Player,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    art_cache: Mutex<HashMap<(String, u32), Option<String>>>,
    scanning: Arc<AtomicBool>,
    net: Arc<online::Net>,
    /// covers fetched for lookups, by release, ready to write
    covers: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    /// album editions looked up, by release
    releases: Arc<Mutex<HashMap<String, online::ReleaseInfo>>>,
    jobs: Arc<Jobs>,
    sing: Arc<sing::Worker>,
    sing_settings: Mutex<player::SingSettings>,
    dj: Arc<djsession::Dj>,
}

#[derive(Default)]
struct Jobs {
    dj: AtomicBool,
    dj_stop: AtomicBool,
    fix: AtomicBool,
    fix_stop: AtomicBool,
    encore: AtomicBool,
    encore_stop: AtomicBool,
    review: Mutex<Vec<ReviewItem>>,
}

#[derive(Clone, serde::Serialize)]
struct ReviewItem {
    ids: Vec<i64>,
    album: String,
    artist: String,
    message: String,
}

type R<T> = Result<T, String>;
fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

// ---------------------------------------------------------------- library

fn start_scan(app: &AppHandle) {
    let st = app.state::<AppState>();
    if st.scanning.swap(true, Ordering::SeqCst) {
        return; // one at a time
    }
    let folders = st.settings.lock().folders.clone();
    let db = st.db.clone();
    let flag = st.scanning.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = app.emit("scan-progress", 0usize);
        let a2 = app.clone();
        let res = library::scan(&db, &folders, &move |n| {
            let _ = a2.emit("scan-progress", n);
        });
        flag.store(false, Ordering::SeqCst);
        let _ = app.emit("library-changed", res);
    });
}

fn restart_watcher(app: &AppHandle) {
    let st = app.state::<AppState>();
    let folders = st.settings.lock().folders.clone();
    let a = app.clone();
    let w = library::watch(&folders, Arc::new(move || start_scan(&a)));
    *st.watcher.lock() = w;
}

#[tauri::command]
async fn get_tracks(st: State<'_, AppState>) -> R<Vec<db::Track>> {
    db::all_tracks(&st.db.lock()).map_err(err)
}

#[tauri::command]
fn rescan(app: AppHandle) {
    start_scan(&app);
}

#[tauri::command]
fn get_settings(st: State<AppState>) -> Settings {
    st.settings.lock().clone()
}

#[tauri::command]
fn save_settings(app: AppHandle, st: State<AppState>, settings: Settings) -> R<()> {
    let folders_changed = st.settings.lock().folders != settings.folders;
    settings.save().map_err(err)?;
    st.dj.set_voice(&settings.dj_voice, &settings.dj_talk);
    st.player.send(Cmd::Crossfade(settings.crossfade));
    *st.settings.lock() = settings;
    if folders_changed {
        restart_watcher(&app);
        start_scan(&app);
    }
    Ok(())
}

/// Add music the person picked or dropped on the window. In "organize" mode
/// the songs are copied into the Gleam Media folder (in the background, with
/// "import-progress" events); in "watch" mode their folders are watched.
#[tauri::command]
fn add_music(app: AppHandle, st: State<AppState>, paths: Vec<String>) -> R<usize> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let mut s = st.settings.lock().clone();
    if s.mode == "organize" {
        if !s.folders.iter().any(|f| f == &s.organize_folder) {
            s.folders.push(s.organize_folder.clone());
            s.save().map_err(err)?;
            *st.settings.lock() = s.clone();
            restart_watcher(&app);
        }
        let root = PathBuf::from(&s.organize_folder);
        let app2 = app.clone();
        std::thread::spawn(move || {
            let files = library::collect_audio(&paths);
            let total = files.len();
            let _ = app2.emit("import-progress", (0usize, total));
            let mut done = 0usize;
            for chunk in files.chunks(25) {
                library::organize_copy(chunk, &root);
                done += chunk.len();
                let _ = app2.emit("import-progress", (done, total));
            }
            start_scan(&app2);
        });
        return Ok(0);
    }
    let mut added = 0;
    for p in &paths {
        let dir = if p.is_dir() { p.clone() } else { p.parent().map(|d| d.to_path_buf()).unwrap_or_default() };
        let d = dir.to_string_lossy().into_owned();
        if !d.is_empty() && !s.folders.iter().any(|f| d.starts_with(f.as_str())) {
            s.folders.push(d);
            added += 1;
        }
    }
    s.save().map_err(err)?;
    *st.settings.lock() = s;
    restart_watcher(&app);
    start_scan(&app);
    Ok(added)
}

#[tauri::command]
fn set_rating(st: State<AppState>, id: i64, stars: i64) -> R<()> {
    db::set_rating(&st.db.lock(), id, stars).map_err(err)
}

#[tauri::command]
// async: runs off the main thread, so reading covers never stalls the window
async fn artwork(st: State<'_, AppState>, id: i64, size: u32) -> R<Option<String>> {
    let Some(t) = db::get_track(&st.db.lock(), id) else { return Ok(None) };
    // songs from the same folder and album share one picture
    let dir = std::path::Path::new(&t.path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let key = (format!("{}\u{1}{}", dir, t.album), size);
    if let Some(v) = st.art_cache.lock().get(&key) {
        return Ok(v.clone());
    }
    let v = art::artwork_data_url(std::path::Path::new(&t.path), size);
    st.art_cache.lock().insert(key, v.clone());
    Ok(v)
}

// ---------------------------------------------------------------- playback

#[tauri::command]
fn js_log(msg: String) {
    eprintln!("[js] {msg}");
}

#[tauri::command]
async fn play(st: State<'_, AppState>, ids: Vec<i64>, start: usize) -> R<()> {
    let db = st.db.lock();
    let items: Vec<QueueItem> = ids
        .iter()
        .filter_map(|id| db::get_track(&db, *id))
        .map(|t| QueueItem { id: t.id, path: t.path, duration: t.duration, mix: None })
        .collect();
    drop(db);
    if items.is_empty() {
        return Err("Nothing to play".into());
    }
    let start = start.min(items.len() - 1);
    st.player.send(Cmd::SetQueue(items, start));
    Ok(())
}

#[tauri::command]
fn transport(st: State<AppState>, action: String) {
    if action == "next" {
        // skipped early: the DJ will play it less
        let (id, pos, dur) = {
            let s = st.player.status.lock();
            (s.track_id, s.position, s.duration)
        };
        if let Some(id) = id {
            if dur > 0.0 && pos < dur * 0.3 {
                let _ = db::count_skip(&st.db.lock(), id);
            }
        }
    }
    st.player.send(match action.as_str() {
        "toggle" => Cmd::Toggle,
        "play" => Cmd::Play,
        "pause" => Cmd::Pause,
        "next" => Cmd::Next,
        "prev" => Cmd::Prev,
        _ => Cmd::Stop,
    });
}

#[tauri::command]
fn seek(st: State<AppState>, secs: f64) {
    st.player.send(Cmd::Seek(secs));
}

#[tauri::command]
fn set_volume(st: State<AppState>, volume: f32) {
    st.player.send(Cmd::Volume(volume));
    let mut s = st.settings.lock();
    s.volume = volume;
    let _ = s.save();
}

// ---------------------------------------------------------------- get info

#[derive(serde::Serialize)]
struct TrackDetails {
    track: db::Track,
    file: String,
    folder: String,
    analysis: Option<db::Analysis>,
    key_name: String,
    lyrics: String,
    timed_lyrics: bool,
    art: Option<String>,
}

#[tauri::command]
async fn track_info(st: State<'_, AppState>, id: i64) -> R<TrackDetails> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let p = std::path::Path::new(&t.path);
    let analysis = db::get_analysis(&st.db.lock(), &t.path, (t.duration * 1000.0) as i64);
    let lrc = p.with_extension("lrc");
    let (lyrics, timed) = match std::fs::read_to_string(&lrc) {
        Ok(text) => (text, true),
        Err(_) => (read_lyrics_tag(p), false),
    };
    Ok(TrackDetails {
        file: p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        folder: p.parent().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
        key_name: analysis.as_ref().map(|a| dj::key_name(&a.key)).unwrap_or_default(),
        analysis,
        lyrics,
        timed_lyrics: timed,
        art: art::artwork_data_url(p, 300),
        track: t,
    })
}

fn read_lyrics_tag(p: &std::path::Path) -> String {
    use lofty::prelude::*;
    lofty::probe::Probe::open(p)
        .and_then(|x| x.read())
        .ok()
        .and_then(|f| f.primary_tag().or_else(|| f.first_tag()).and_then(|t| t.get_string(&lofty::tag::ItemKey::Lyrics).map(|s| s.to_string())))
        .unwrap_or_default()
}

/// Saves changes typed into the Get Info window.
#[tauri::command]
async fn save_track_info(app: AppHandle, st: State<'_, AppState>, id: i64, tags: getinfo::Tags) -> R<db::Track> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let p = std::path::Path::new(&t.path);
    getinfo::write_tags(p, Some(&tags), None, None, None, None)?;
    getinfo::refresh(&st.db, p);
    st.art_cache.lock().clear();
    let _ = app.emit("library-changed", ());
    db::get_track(&st.db.lock(), id).ok_or_else(|| "song not found".into())
}

fn acoustid_user_key(st: &AppState) -> String {
    st.settings.lock().acoustid_user_key.clone()
}

/// Looks songs up online and proposes new info (nothing is written yet).
#[tauri::command]
async fn lookup_songs(st: State<'_, AppState>, ids: Vec<i64>, release_id: Option<String>) -> R<getinfo::Proposal> {
    let tracks = db::tracks_by_ids(&st.db.lock(), &ids);
    let fps = db::fingerprints(&st.db.lock());
    let net = st.net.clone();
    let covers = st.covers.clone();
    let user_key = acoustid_user_key(&st);
    let prop = tauri::async_runtime::spawn_blocking(move || {
        getinfo::lookup(&net, getinfo::LookupInput { tracks, release_id, acoustid_user_key: &user_key, fingerprints: fps }, &covers)
    })
    .await
    .map_err(err)??;
    if let Some(rel) = &prop.release {
        st.releases.lock().insert(rel.id.clone(), rel.clone());
    }
    Ok(prop)
}

/// Writes an approved lookup into the files.
#[tauri::command]
async fn apply_lookup(app: AppHandle, st: State<'_, AppState>, release_id: String, rows: Vec<getinfo::Row>, opts: getinfo::ApplyOptions) -> R<getinfo::ApplyReport> {
    let rel = st.releases.lock().get(&release_id).cloned().ok_or("look the album up again first")?;
    let cover = st.covers.lock().get(&release_id).cloned().filter(|c| !c.is_empty());
    let (net, db) = (st.net.clone(), st.db.clone());
    let rep = tauri::async_runtime::spawn_blocking(move || getinfo::apply(&net, &db, &rows, &rel, cover.as_deref(), &opts))
        .await
        .map_err(err)?;
    st.art_cache.lock().clear();
    let _ = app.emit("library-changed", ());
    Ok(rep)
}

/// Albums with gaps (no cover, year, genre or album name), grouped.
fn albums_missing_info(tracks: &[db::Track]) -> Vec<Vec<db::Track>> {
    let want = db::MISSING_ALBUM | db::MISSING_YEAR | db::MISSING_GENRE | db::MISSING_ART | db::MISSING_ARTIST;
    let mut groups: Vec<((String, String), Vec<db::Track>)> = Vec::new();
    let mut index: HashMap<(String, String), usize> = HashMap::new();
    for t in tracks {
        let key = (
            if t.album_artist.is_empty() { t.artist.to_lowercase() } else { t.album_artist.to_lowercase() },
            t.album.to_lowercase(),
        );
        let i = *index.entry(key.clone()).or_insert_with(|| {
            groups.push((key, Vec::new()));
            groups.len() - 1
        });
        groups[i].1.push(t.clone());
    }
    groups.into_iter().map(|g| g.1).filter(|g| g.iter().any(|t| t.missing & want != 0)).collect()
}

/// Looks up every album with missing info. Sure matches are written
/// straight away; the rest wait in a list for the person to check.
#[tauri::command]
fn fix_missing_start(app: AppHandle, st: State<AppState>) -> R<usize> {
    if st.jobs.fix.swap(true, Ordering::SeqCst) {
        return Err("already fixing song info".into());
    }
    st.jobs.fix_stop.store(false, Ordering::SeqCst);
    st.jobs.review.lock().clear();
    let tracks = db::all_tracks(&st.db.lock()).map_err(err)?;
    let albums = albums_missing_info(&tracks);
    let total = albums.len();
    let (net, db, covers, releases, jobs) = (st.net.clone(), st.db.clone(), st.covers.clone(), st.releases.clone(), st.jobs.clone());
    let user_key = acoustid_user_key(&st);
    std::thread::spawn(move || {
        let mut fixed = 0usize;
        for (i, album) in albums.into_iter().enumerate() {
            if jobs.fix_stop.load(Ordering::SeqCst) {
                break;
            }
            let name = format!("{} – {}", album[0].artist, album[0].album);
            let _ = app.emit("fix-progress", serde_json::json!({ "done": i, "total": total, "fixed": fixed, "review": jobs.review.lock().len(), "current": name }));
            let ids: Vec<i64> = album.iter().map(|t| t.id).collect();
            let fps = db::fingerprints(&db.lock());
            let res = getinfo::lookup(&net, getinfo::LookupInput { tracks: album.clone(), release_id: None, acoustid_user_key: &user_key, fingerprints: fps }, &covers);
            match res {
                Ok(p) if p.confident => {
                    let rel = p.release.clone().unwrap_or_default();
                    releases.lock().insert(rel.id.clone(), rel.clone());
                    let cover = covers.lock().get(&rel.id).cloned().filter(|c| !c.is_empty());
                    let opts = getinfo::ApplyOptions { info: true, artwork: true, lyrics: true };
                    getinfo::apply(&net, &db, &p.rows, &rel, cover.as_deref(), &opts);
                    fixed += 1;
                    if fixed % 5 == 0 {
                        let _ = app.emit("library-changed", ());
                    }
                }
                Ok(p) => jobs.review.lock().push(ReviewItem {
                    ids,
                    album: album[0].album.clone(),
                    artist: album[0].artist.clone(),
                    message: if p.message.is_empty() { "Not sure which album this is.".into() } else { p.message },
                }),
                Err(e) => jobs.review.lock().push(ReviewItem { ids, album: album[0].album.clone(), artist: album[0].artist.clone(), message: e }),
            }
        }
        jobs.fix.store(false, Ordering::SeqCst);
        let _ = app.emit("fix-progress", serde_json::json!({ "done": total, "total": total, "fixed": fixed, "review": jobs.review.lock().len(), "current": "", "finished": true }));
        let _ = app.emit("library-changed", ());
    });
    Ok(total)
}

#[tauri::command]
fn fix_missing_stop(st: State<AppState>) {
    st.jobs.fix_stop.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn fix_review(st: State<AppState>) -> Vec<ReviewItem> {
    st.jobs.review.lock().clone()
}

#[derive(serde::Serialize)]
struct OnlineStatus {
    acoustid_built_in: bool,
    acoustid_user_key: bool,
}

#[tauri::command]
fn online_status(st: State<AppState>) -> OnlineStatus {
    OnlineStatus {
        acoustid_built_in: online::ACOUSTID_APP_KEY.is_some_and(|k| !k.is_empty()),
        acoustid_user_key: !st.settings.lock().acoustid_user_key.is_empty(),
    }
}

// ------------------------------------------------------------- duplicates

#[tauri::command]
async fn find_duplicates(st: State<'_, AppState>) -> R<Vec<dupes::DupeGroup>> {
    let tracks = db::all_tracks(&st.db.lock()).map_err(err)?;
    let fps = db::fingerprints(&st.db.lock());
    tauri::async_runtime::spawn_blocking(move || dupes::find(&tracks, &fps)).await.map_err(err)
}

#[derive(serde::Serialize)]
struct TrashReport {
    trashed: usize,
    failed: Vec<String>,
}

/// Moves songs to the Trash and takes them out of the library.
#[tauri::command]
async fn trash_tracks(app: AppHandle, st: State<'_, AppState>, ids: Vec<i64>) -> R<TrashReport> {
    let paths: Vec<String> = db::tracks_by_ids(&st.db.lock(), &ids).into_iter().map(|t| t.path).collect();
    let (ok, failed) = tauri::async_runtime::spawn_blocking(move || dupes::trash_files(&paths)).await.map_err(err)?;
    {
        let c = st.db.lock();
        for p in &ok {
            let _ = db::remove_path(&c, p);
        }
    }
    let _ = app.emit("library-changed", ());
    Ok(TrashReport { trashed: ok.len(), failed })
}

// ---------------------------------------------------------------- DJ prep

/// Analyses songs for Encore DJ in the background (all cores but one).
#[tauri::command]
fn dj_analyze(app: AppHandle, st: State<AppState>, ids: Option<Vec<i64>>) -> R<usize> {
    if st.jobs.dj.swap(true, Ordering::SeqCst) {
        return Err("already analysing".into());
    }
    st.jobs.dj_stop.store(false, Ordering::SeqCst);
    let all = match ids {
        Some(ids) => db::tracks_by_ids(&st.db.lock(), &ids),
        None => db::all_tracks(&st.db.lock()).map_err(err)?,
    };
    let todo: Vec<db::Track> = {
        let c = st.db.lock();
        all.into_iter().filter(|t| db::get_analysis(&c, &t.path, (t.duration * 1000.0) as i64).is_none()).collect()
    };
    let total = todo.len();
    let queue = Arc::new(Mutex::new(todo));
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).max(1);
    let (db, jobs) = (st.db.clone(), st.jobs.clone());
    let running = Arc::new(std::sync::atomic::AtomicUsize::new(workers));
    let _ = app.emit("dj-progress", serde_json::json!({ "done": 0, "total": total, "current": "" }));
    for _ in 0..workers {
        let (queue, done, db, jobs, app, running) = (queue.clone(), done.clone(), db.clone(), jobs.clone(), app.clone(), running.clone());
        std::thread::spawn(move || {
            loop {
                if jobs.dj_stop.load(Ordering::SeqCst) {
                    break;
                }
                let Some(t) = queue.lock().pop() else { break };
                if let Ok((a, fp)) = dj::analyze_file(std::path::Path::new(&t.path)) {
                    let bytes: Vec<u8> = fp.iter().flat_map(|w| w.to_le_bytes()).collect();
                    let _ = db::put_analysis(&db.lock(), &t.path, &a, Some(&bytes));
                }
                let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = app.emit("dj-progress", serde_json::json!({ "done": n, "total": total, "current": format!("{} – {}", t.artist, t.title) }));
            }
            if running.fetch_sub(1, Ordering::SeqCst) == 1 {
                jobs.dj.store(false, Ordering::SeqCst);
                let _ = app.emit("dj-progress", serde_json::json!({ "done": done.load(Ordering::SeqCst), "total": total, "current": "", "finished": true }));
                let _ = app.emit("library-changed", ());
            }
        });
    }
    Ok(total)
}

#[tauri::command]
fn dj_stop(st: State<AppState>) {
    st.jobs.dj_stop.store(true, Ordering::SeqCst);
}

/// Runs off the main thread: on a Mac, the first look at a USB drive can
/// wait on a privacy prompt, and the window must stay usable meanwhile.
#[tauri::command]
async fn encore_devices() -> R<Vec<encore::Device>> {
    tauri::async_runtime::spawn_blocking(encore::devices).await.map_err(err)
}

/// Writes DJ analysis for every song on an Encore iPod.
#[tauri::command]
fn encore_prepare(app: AppHandle, st: State<AppState>, root: String) -> R<()> {
    if st.jobs.encore.swap(true, Ordering::SeqCst) {
        return Err("already preparing an iPod".into());
    }
    st.jobs.encore_stop.store(false, Ordering::SeqCst);
    let library = db::all_tracks(&st.db.lock()).map_err(err)?;
    let (db, jobs) = (st.db.clone(), st.jobs.clone());
    std::thread::spawn(move || {
        let a2 = app.clone();
        let res = encore::prepare(
            std::path::Path::new(&root),
            &library,
            &db,
            &move |done, total, cur| {
                let _ = a2.emit("encore-progress", serde_json::json!({ "done": done, "total": total, "current": cur }));
            },
            &jobs.encore_stop,
        );
        jobs.encore.store(false, Ordering::SeqCst);
        let _ = app.emit("encore-done", match res {
            Ok(r) => serde_json::json!({ "ok": true, "report": r }),
            Err(e) => serde_json::json!({ "ok": false, "error": e }),
        });
    });
    Ok(())
}

#[tauri::command]
fn encore_stop(st: State<AppState>) {
    st.jobs.encore_stop.store(true, Ordering::SeqCst);
}

/// Shows a song's file in Finder / Explorer / the file manager.
#[tauri::command]
fn reveal(st: State<AppState>, id: i64) -> R<()> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let p = std::path::Path::new(&t.path);
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg("-R").arg(p).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(p.parent().unwrap_or(p)).spawn();
    r.map(|_| ()).map_err(err)
}

// ------------------------------------------------------------- Sing

/// Asks for separated vocals for a song and the one after it.
fn request_sing(st: &AppState, id: i64) {
    let next = {
        let q = st.player.queue.lock();
        let i = q.iter().position(|x| x.id == id);
        i.and_then(|i| q.get(i + 1).cloned())
    };
    if let Some(t) = db::get_track(&st.db.lock(), id) {
        st.sing.request(t.id, t.path);
    }
    if let Some(n) = next {
        st.sing.request(n.id, n.path);
    }
}

#[tauri::command]
fn set_sing(st: State<AppState>, sing: player::SingSettings) {
    let s = player::SingSettings {
        vocals: sing.vocals.clamp(0.0, 1.0),
        key: sing.key.clamp(-6.0, 6.0).round(),
        speed: sing.speed.clamp(0.5, 1.5),
    };
    *st.sing_settings.lock() = s;
    st.player.send(Cmd::Sing(s));
    if s.vocals < 0.999 {
        if let Some(id) = st.player.status.lock().track_id {
            request_sing(&st, id);
        }
    }
}

#[tauri::command]
fn sing_info() -> sing::SingInfo {
    sing::info()
}

/// Downloads the AI vocal model (once), with "sing-install" progress events.
#[tauri::command]
fn sing_install(app: AppHandle, st: State<AppState>) {
    let net = st.net.clone();
    std::thread::spawn(move || {
        let a2 = app.clone();
        let res = sing::install(&net, &move |done, total| {
            let _ = a2.emit("sing-install", serde_json::json!({ "done": done, "total": total }));
        });
        let _ = app.emit("sing-install", match res {
            Ok(()) => serde_json::json!({ "finished": true }),
            Err(e) => serde_json::json!({ "finished": true, "error": e }),
        });
        let st = app.state::<AppState>();
        if st.sing_settings.lock().vocals < 0.999 {
            if let Some(id) = st.player.status.lock().track_id {
                request_sing(&st, id);
            }
        }
    });
}

#[tauri::command]
fn set_crossfade(st: State<AppState>, secs: f32) {
    st.player.send(Cmd::Crossfade(secs));
}

// ---------------------------------------------------------- Encore DJ

#[tauri::command]
async fn dj_start(app: AppHandle, st: State<'_, AppState>) -> R<djsession::DjState> {
    let (dj, db, player) = (st.dj.clone(), st.db.clone(), st.player.clone());
    tauri::async_runtime::spawn_blocking(move || dj.start(&db, &player)).await.map_err(err)??;
    let s = st.dj.state.lock().clone();
    let _ = app.emit("dj-state", s.clone());
    Ok(s)
}

#[tauri::command]
fn dj_end(app: AppHandle, st: State<AppState>) {
    st.dj.stop();
    let _ = app.emit("dj-state", st.dj.state.lock().clone());
}

/// "Switch it up", or a request when `text` is given.
#[tauri::command]
async fn dj_switch(app: AppHandle, st: State<'_, AppState>, text: Option<String>) -> R<String> {
    let (dj, db, player) = (st.dj.clone(), st.db.clone(), st.player.clone());
    let current = st.player.status.lock().track_id;
    let line = tauri::async_runtime::spawn_blocking(move || {
        let req = text.filter(|t| !t.trim().is_empty()).map(|t| {
            let tracks = db::all_tracks(&db.lock()).unwrap_or_default();
            djsession::parse_request(&t, &tracks, current)
        });
        dj.switch(&db, &player, current, req)
    })
    .await
    .map_err(err)??;
    let _ = app.emit("dj-state", st.dj.state.lock().clone());
    Ok(line)
}

#[tauri::command]
fn dj_state(st: State<AppState>) -> djsession::DjState {
    st.dj.state.lock().clone()
}

#[tauri::command]
async fn dj_voices() -> R<Vec<String>> {
    tauri::async_runtime::spawn_blocking(djsession::voices).await.map_err(err)
}

// ------------------------------------------------------------- lyrics

/// Lyrics for a song: its .lrc, its tag, or LRCLIB (saved as .lrc).
#[tauri::command]
async fn lyrics_for(st: State<'_, AppState>, id: i64, fetch: bool) -> R<lyrics::Lyrics> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let net = st.net.clone();
    let save = st.settings.lock().save_lyrics;
    tauri::async_runtime::spawn_blocking(move || lyrics::for_track(&net, &t, fetch, save)).await.map_err(err)
}

// --------------------------------------------------------- visualizers

#[tauri::command]
fn viz_plugins() -> Vec<vizplug::VizPlugin> {
    vizplug::installed()
}

#[tauri::command]
fn viz_plugin_code(id: String) -> R<String> {
    vizplug::code(&id).ok_or_else(|| "visualizer not found".into())
}

#[tauri::command]
async fn viz_gallery(st: State<'_, AppState>) -> R<Vec<vizplug::GalleryItem>> {
    let net = st.net.clone();
    tauri::async_runtime::spawn_blocking(move || vizplug::gallery(&net)).await.map_err(err)?
}

#[tauri::command]
async fn viz_install_url(st: State<'_, AppState>, url: String) -> R<vizplug::VizPlugin> {
    let net = st.net.clone();
    tauri::async_runtime::spawn_blocking(move || vizplug::download(&net, &url)).await.map_err(err)?
}

#[tauri::command]
fn viz_install_file(path: String) -> R<vizplug::VizPlugin> {
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let name = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    vizplug::install(&vizplug::parse(&text, &name)?)
}

#[tauri::command]
fn viz_remove(id: String) {
    vizplug::remove(&id);
}

#[tauri::command]
fn status(st: State<AppState>) -> player::Status {
    st.player.status.lock().clone()
}

#[tauri::command]
fn queue(st: State<AppState>) -> Vec<i64> {
    st.player.queue.lock().iter().map(|q| q.id).collect()
}

#[tauri::command]
fn viz(st: State<AppState>, bands: usize) -> viz::VizFrame {
    let samples: Vec<f32> = st.player.viz.lock().iter().copied().collect();
    let rate = st.player.status.lock().sample_rate;
    viz::frame(&samples, rate, bands.clamp(8, 128))
}

// ---------------------------------------------------------------- app

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let settings = Settings::load();
            let db = Arc::new(Mutex::new(db::open()?));
            let handle = app.handle().clone();
            let db2 = db.clone();
            let (etx, erx) = std::sync::mpsc::channel::<i64>();
            let etx = Mutex::new(etx);
            let player = Player::start(
                settings.volume,
                Arc::new(move |ev| match ev {
                    player::Event::TrackStarted(id) => {
                        let _ = handle.emit("track-changed", id);
                        let _ = etx.lock().send(id);
                    }
                    player::Event::TrackFinished(id) => {
                        let _ = db::count_play(&db2.lock(), id);
                    }
                    player::Event::Tick(..) => {}
                }),
            );
            let player_for_sing = player.clone();
            let dj = djsession::Dj::new();
            dj.set_voice(&settings.dj_voice, &settings.dj_talk);
            player.send(Cmd::Crossfade(settings.crossfade));
            app.manage(AppState {
                db,
                settings: Mutex::new(settings),
                player,
                watcher: Mutex::new(None),
                art_cache: Mutex::new(HashMap::new()),
                scanning: Arc::new(AtomicBool::new(false)),
                net: Arc::new(online::Net::new()),
                covers: Arc::new(Mutex::new(HashMap::new())),
                releases: Arc::new(Mutex::new(HashMap::new())),
                jobs: Arc::new(Jobs::default()),
                sing: {
                    let p2 = player_for_sing.clone();
                    let h2 = app.handle().clone();
                    Arc::new(sing::Worker::start(
                        Arc::new(move |id, v| p2.send(Cmd::Vocals(id, v))),
                        Arc::new(move |js| {
                            let _ = h2.emit("sing-progress", js);
                        }),
                    ))
                },
                sing_settings: Mutex::new(player::SingSettings::default()),
                dj: dj.clone(),
            });
            // what happens when a new song starts: Sing gets its vocals ready,
            // and the DJ plans the next song and speaks
            let h3 = app.handle().clone();
            std::thread::Builder::new().name("gleam-events".into()).spawn(move || {
                while let Ok(id) = erx.recv() {
                    let st = h3.state::<AppState>();
                    if st.sing_settings.lock().vocals < 0.999 {
                        request_sing(&st, id);
                    }
                    if st.dj.active() {
                        st.dj.on_track_started(&st.db, &st.player, id);
                        let _ = h3.emit("dj-state", st.dj.state.lock().clone());
                    }
                }
            })?;
            let h = app.handle().clone();
            restart_watcher(&h);
            start_scan(&h);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            js_log,
            get_tracks, rescan, get_settings, save_settings, add_music, set_rating, artwork,
            play, transport, seek, set_volume, status, queue, viz,
            track_info, save_track_info, lookup_songs, apply_lookup, fix_missing_start,
            fix_missing_stop, fix_review, online_status, find_duplicates, trash_tracks,
            dj_analyze, dj_stop, encore_devices, encore_prepare, encore_stop, reveal,
            lyrics_for, viz_plugins, viz_plugin_code, viz_gallery, viz_install_url, viz_install_file,
            viz_remove, set_sing, sing_info, sing_install, set_crossfade, dj_start, dj_end, dj_switch,
            dj_state, dj_voices
        ])
        .run(tauri::generate_context!())
        .expect("error while running Gleam");
}

/// Opens a file with Gleam's decoder (used by the decoder test example).
pub fn decode_test(path: &str) -> Result<decode::FileSource, String> {
    decode::FileSource::open(std::path::Path::new(path))
}
