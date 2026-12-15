//! Gleam Media Player by Seventh.

mod art;
pub mod db;
mod decode;
pub mod dj;
pub mod djgrid;
pub mod djsession;
pub mod dupes;
mod encore;
pub mod fx;
pub mod getinfo;
pub mod library;
pub mod lyrics;
pub mod mic;
pub mod menu;
pub mod mixplan;
pub mod mixsession;
pub mod online;
pub mod player;
pub mod playlists;
mod settings;
pub mod sing;
pub mod stt;
pub mod stems;
pub mod music;
pub mod credits;
pub mod discover;
pub mod video;
pub mod ytfind;
pub mod mood;
pub mod tagedit;
pub mod usb;
pub mod burn;
pub mod radio;
pub mod convert;
pub mod sync;
mod viz;
mod vizplug;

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
    stems: Arc<stems::Worker>,
    sing_settings: Mutex<player::SingSettings>,
    dj: Arc<djsession::Dj>,
    mix: Arc<mixsession::MixSession>,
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
        find_videos(&app);
    });
}

static FINDING_VIDEOS: AtomicBool = AtomicBool::new(false);

/// Looks for music videos for newly added songs, a few seconds apart, and
/// tells the window when there are some to choose from.
fn find_videos(app: &AppHandle) {
    let st = app.state::<AppState>();
    let since = {
        let mut s = st.settings.lock();
        if !s.find_videos {
            return;
        }
        if s.videos_since == 0 {
            s.videos_since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            let _ = s.save();
        }
        s.videos_since
    };
    if FINDING_VIDEOS.swap(true, Ordering::SeqCst) {
        return;
    }
    let (db, net, app) = (st.db.clone(), st.net.clone(), app.clone());
    std::thread::spawn(move || {
        loop {
            let todo = ytfind::todo(&db.lock(), since, 20);
            if todo.is_empty() {
                break;
            }
            for id in todo {
                let Some(t) = db::get_track(&db.lock(), id) else { continue };
                match ytfind::find(&net, &t.title, &t.artist, t.duration) {
                    Ok(c) if !c.is_empty() => ytfind::store(&db.lock(), id, &c, "new"),
                    Ok(_) => ytfind::store(&db.lock(), id, &[], "none"),
                    Err(_) => {
                        // offline or YouTube changed: try again another time
                        FINDING_VIDEOS.store(false, Ordering::SeqCst);
                        return;
                    }
                }
                let n = ytfind::waiting(&db.lock()).len();
                let _ = app.emit("video-suggestions", n);
                std::thread::sleep(std::time::Duration::from_secs(4));
            }
        }
        FINDING_VIDEOS.store(false, Ordering::SeqCst);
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
    st.dj.set_talk(&settings.dj_talk);
    st.dj.set_host(&settings.dj_host);
    st.dj.set_voice_fx(settings.voice_fx.clone());
    st.player.send(Cmd::Crossfade(settings.crossfade));
    st.player.send(Cmd::SongFx(settings.song_fx.clone()));
    *mixplan::FEEL.lock() = settings.dj_feel.clone();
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
        let dir = if p.is_dir() {
            p.clone()
        } else {
            p.parent().map(|d| d.to_path_buf()).unwrap_or_default()
        };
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
    let Some(t) = db::get_track(&st.db.lock(), id) else {
        return Ok(None);
    };
    // songs from the same folder and album share one picture
    let dir = std::path::Path::new(&t.path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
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
        .map(|t| QueueItem {
            id: t.id,
            path: t.path,
            duration: t.duration,
            mix: None,
        })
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
    if action == "next" && st.mix.active() {
        let now = st.player.status.lock().track_id;
        st.mix.on_skip(&st.db, now);
    }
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
        file: p
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default(),
        folder: p
            .parent()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default(),
        key_name: analysis
            .as_ref()
            .map(|a| dj::key_name(&a.key))
            .unwrap_or_default(),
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
        .and_then(|f| {
            f.primary_tag().or_else(|| f.first_tag()).and_then(|t| {
                t.get_string(&lofty::tag::ItemKey::Lyrics)
                    .map(|s| s.to_string())
            })
        })
        .unwrap_or_default()
}

/// Saves changes typed into the Get Info window.
#[tauri::command]
async fn save_track_info(
    app: AppHandle,
    st: State<'_, AppState>,
    id: i64,
    tags: getinfo::Tags,
) -> R<db::Track> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let p = std::path::Path::new(&t.path);
    getinfo::write_tags(p, Some(&tags), None, None, None, None)?;
    getinfo::refresh(&st.db, p);
    st.art_cache.lock().clear();
    let _ = app.emit("library-changed", ());
    db::get_track(&st.db.lock(), id).ok_or_else(|| "song not found".into())
}

// ------------------------------------------------------------ Get Info editing

#[derive(serde::Serialize)]
struct ExtraInfo {
    id: i64,
    #[serde(flatten)]
    extra: tagedit::Extra,
}

/// The fields iTunes shows that the library list doesn't keep.
#[tauri::command]
async fn track_extra(st: State<'_, AppState>, ids: Vec<i64>) -> R<Vec<ExtraInfo>> {
    let tracks = db::tracks_by_ids(&st.db.lock(), &ids);
    tauri::async_runtime::spawn_blocking(move || tracks.iter().map(|t| ExtraInfo { id: t.id, extra: tagedit::read(std::path::Path::new(&t.path)) }).collect())
        .await
        .map_err(err)
}

#[derive(serde::Serialize, Default)]
struct EditReport {
    updated: usize,
    errors: Vec<String>,
}

/// Saves Get Info edits: only the fields given, into every song's file.
#[tauri::command]
async fn edit_tracks(app: AppHandle, st: State<'_, AppState>, ids: Vec<i64>, fields: HashMap<String, String>, rating: Option<i64>, reset_plays: bool) -> R<EditReport> {
    let tracks = db::tracks_by_ids(&st.db.lock(), &ids);
    let db = st.db.clone();
    let rep = tauri::async_runtime::spawn_blocking(move || {
        let mut rep = EditReport::default();
        for t in &tracks {
            let p = std::path::Path::new(&t.path);
            if !fields.is_empty() {
                if let Err(e) = tagedit::write(p, &fields, &tagedit::Art::Keep) {
                    rep.errors.push(format!("{}: {e}", t.title));
                    continue;
                }
                getinfo::refresh(&db, p);
            }
            if let Some(r) = rating {
                let _ = db::set_rating(&db.lock(), t.id, r.clamp(0, 5));
            }
            if reset_plays {
                let _ = db::reset_plays(&db.lock(), t.id);
            }
            rep.updated += 1;
        }
        rep
    })
    .await
    .map_err(err)?;
    st.art_cache.lock().clear();
    let _ = app.emit("library-changed", ());
    Ok(rep)
}

/// Fills in the album artist where it's missing, so albums with guest
/// artists stay together (on Encore too): the main artist when every song
/// shares one, "Various Artists" (and compilation) when they don't.
/// `ids`: just these songs' albums; none = the whole library.
#[tauri::command]
async fn fix_album_artists(app: AppHandle, st: State<'_, AppState>, ids: Option<Vec<i64>>) -> R<EditReport> {
    let all = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let scope: Option<std::collections::HashSet<(String, String)>> = ids.map(|ids| {
        all.iter().filter(|t| ids.contains(&t.id)).map(|t| (t.album.to_lowercase(), folder_of(&t.path))).collect()
    });
    let mut albums: HashMap<(String, String), Vec<db::Track>> = HashMap::new();
    for t in all {
        if t.album.is_empty() {
            continue;
        }
        let k = (t.album.to_lowercase(), folder_of(&t.path));
        if scope.as_ref().is_some_and(|s| !s.contains(&k)) {
            continue;
        }
        albums.entry(k).or_default().push(t);
    }
    let db = st.db.clone();
    let rep = tauri::async_runtime::spawn_blocking(move || {
        let mut rep = EditReport::default();
        for (_, songs) in albums {
            if songs.iter().all(|t| !t.album_artist.is_empty()) {
                continue;
            }
            let mut count: HashMap<String, usize> = HashMap::new();
            for t in &songs {
                *count.entry(library::primary_artist(&t.artist)).or_default() += 1;
            }
            let (top, n) = count.iter().max_by_key(|x| *x.1).map(|(a, n)| (a.clone(), *n)).unwrap_or_default();
            let various = count.len() >= 3 && n * 2 < songs.len();
            let mut f = HashMap::new();
            f.insert("album_artist".to_string(), if various { "Various Artists".to_string() } else { top });
            if various {
                f.insert("compilation".to_string(), "1".to_string());
            }
            for t in songs.iter().filter(|t| t.album_artist.is_empty()) {
                let p = std::path::Path::new(&t.path);
                match tagedit::write(p, &f, &tagedit::Art::Keep) {
                    Ok(()) => rep.updated += 1,
                    Err(e) => rep.errors.push(format!("{}: {e}", t.title)),
                }
                getinfo::refresh(&db, p);
            }
        }
        rep
    })
    .await
    .map_err(err)?;
    let _ = app.emit("library-changed", ());
    Ok(rep)
}

fn folder_of(p: &str) -> String {
    std::path::Path::new(p).parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The songs a cover change reaches: these songs, or their whole albums.
fn cover_targets(st: &AppState, ids: &[i64], scope: &str) -> Vec<db::Track> {
    let picked = db::tracks_by_ids(&st.db.lock(), ids);
    if scope != "album" {
        return picked;
    }
    let all = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let key = |t: &db::Track| (t.album.to_lowercase(), library::primary_artist(if t.album_artist.is_empty() { &t.artist } else { &t.album_artist }).to_lowercase());
    let keys: std::collections::HashSet<_> = picked.iter().filter(|t| !t.album.is_empty()).map(key).collect();
    let mut out: Vec<db::Track> = all.into_iter().filter(|t| keys.contains(&key(t))).collect();
    for t in picked {
        if !out.iter().any(|o| o.id == t.id) {
            out.push(t);
        }
    }
    out
}

/// Sets a cover from an image (bytes as base64, or a file) on songs or albums.
#[tauri::command]
async fn set_cover(app: AppHandle, st: State<'_, AppState>, ids: Vec<i64>, scope: String, data: Option<String>, path: Option<String>) -> R<EditReport> {
    use base64::Engine;
    let bytes = match (data, path) {
        (Some(d), _) => base64::engine::general_purpose::STANDARD.decode(d.split(',').next_back().unwrap_or("")).map_err(err)?,
        (None, Some(p)) => std::fs::read(&p).map_err(err)?,
        _ => return Err("no image".into()),
    };
    let targets = cover_targets(&st, &ids, &scope);
    let db = st.db.clone();
    let rep = tauri::async_runtime::spawn_blocking(move || -> R<EditReport> {
        let jpeg = tagedit::to_cover(&bytes)?;
        let mut rep = EditReport::default();
        let mut folders = std::collections::HashSet::new();
        for t in &targets {
            let p = std::path::Path::new(&t.path);
            match tagedit::write(p, &HashMap::new(), &tagedit::Art::Set(jpeg.clone())) {
                Ok(()) => rep.updated += 1,
                Err(e) => rep.errors.push(format!("{}: {e}", t.title)),
            }
            // the album's folder image too, for Encore and other players
            if scope == "album" {
                if let Some(dir) = p.parent() {
                    if folders.insert(dir.to_path_buf()) {
                        let _ = std::fs::write(dir.join("cover.jpg"), &jpeg);
                    }
                }
            }
            getinfo::refresh(&db, p);
        }
        Ok(rep)
    })
    .await
    .map_err(err)??;
    st.art_cache.lock().clear();
    let _ = app.emit("library-changed", ());
    Ok(rep)
}

#[tauri::command]
async fn remove_cover(app: AppHandle, st: State<'_, AppState>, ids: Vec<i64>, scope: String) -> R<EditReport> {
    let targets = cover_targets(&st, &ids, &scope);
    let db = st.db.clone();
    let rep = tauri::async_runtime::spawn_blocking(move || {
        let mut rep = EditReport::default();
        for t in &targets {
            let p = std::path::Path::new(&t.path);
            match tagedit::write(p, &HashMap::new(), &tagedit::Art::Remove) {
                Ok(()) => rep.updated += 1,
                Err(e) => rep.errors.push(format!("{}: {e}", t.title)),
            }
            getinfo::refresh(&db, p);
        }
        rep
    })
    .await
    .map_err(err)?;
    st.art_cache.lock().clear();
    let _ = app.emit("library-changed", ());
    Ok(rep)
}

/// Saves edited lyrics: timed ones as Song.lrc (for Sing and Encore),
/// plain words into the file's tag.
#[tauri::command]
fn save_lyrics(st: State<AppState>, id: i64, text: String) -> R<()> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let p = std::path::Path::new(&t.path);
    let timed = text.lines().any(|l| {
        let l = l.trim_start();
        l.starts_with('[') && l.chars().nth(1).is_some_and(|c| c.is_ascii_digit())
    });
    let lrc = p.with_extension("lrc");
    if timed {
        std::fs::write(&lrc, &text).map_err(err)?;
    } else {
        if lrc.exists() && text.trim().is_empty() {
            let _ = std::fs::remove_file(&lrc);
        }
        let mut f = HashMap::new();
        f.insert("lyrics".to_string(), text);
        tagedit::write(p, &f, &tagedit::Art::Keep)?;
    }
    Ok(())
}

fn acoustid_user_key(st: &AppState) -> String {
    st.settings.lock().acoustid_user_key.clone()
}

/// Looks songs up online and proposes new info (nothing is written yet).
#[tauri::command]
async fn lookup_songs(
    st: State<'_, AppState>,
    ids: Vec<i64>,
    release_id: Option<String>,
) -> R<getinfo::Proposal> {
    let tracks = db::tracks_by_ids(&st.db.lock(), &ids);
    let fps = db::fingerprints(&st.db.lock());
    let net = st.net.clone();
    let covers = st.covers.clone();
    let user_key = acoustid_user_key(&st);
    let prop = tauri::async_runtime::spawn_blocking(move || {
        getinfo::lookup(
            &net,
            getinfo::LookupInput {
                tracks,
                release_id,
                acoustid_user_key: &user_key,
                fingerprints: fps,
            },
            &covers,
        )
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
async fn apply_lookup(
    app: AppHandle,
    st: State<'_, AppState>,
    release_id: String,
    rows: Vec<getinfo::Row>,
    opts: getinfo::ApplyOptions,
) -> R<getinfo::ApplyReport> {
    let rel = st
        .releases
        .lock()
        .get(&release_id)
        .cloned()
        .ok_or("look the album up again first")?;
    let cover = st
        .covers
        .lock()
        .get(&release_id)
        .cloned()
        .filter(|c| !c.is_empty());
    let (net, db) = (st.net.clone(), st.db.clone());
    let rep = tauri::async_runtime::spawn_blocking(move || {
        getinfo::apply(&net, &db, &rows, &rel, cover.as_deref(), &opts)
    })
    .await
    .map_err(err)?;
    st.art_cache.lock().clear();
    let _ = app.emit("library-changed", ());
    Ok(rep)
}

/// Albums with gaps (no cover, year, genre or album name), grouped.
fn albums_missing_info(tracks: &[db::Track]) -> Vec<Vec<db::Track>> {
    let want = db::MISSING_ALBUM
        | db::MISSING_YEAR
        | db::MISSING_GENRE
        | db::MISSING_ART
        | db::MISSING_ARTIST;
    let mut groups: Vec<((String, String), Vec<db::Track>)> = Vec::new();
    let mut index: HashMap<(String, String), usize> = HashMap::new();
    for t in tracks {
        let key = (
            if t.album_artist.is_empty() {
                t.artist.to_lowercase()
            } else {
                t.album_artist.to_lowercase()
            },
            t.album.to_lowercase(),
        );
        let i = *index.entry(key.clone()).or_insert_with(|| {
            groups.push((key, Vec::new()));
            groups.len() - 1
        });
        groups[i].1.push(t.clone());
    }
    groups
        .into_iter()
        .map(|g| g.1)
        .filter(|g| g.iter().any(|t| t.missing & want != 0))
        .collect()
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
    let (net, db, covers, releases, jobs) = (
        st.net.clone(),
        st.db.clone(),
        st.covers.clone(),
        st.releases.clone(),
        st.jobs.clone(),
    );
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
            let res = getinfo::lookup(
                &net,
                getinfo::LookupInput {
                    tracks: album.clone(),
                    release_id: None,
                    acoustid_user_key: &user_key,
                    fingerprints: fps,
                },
                &covers,
            );
            match res {
                Ok(p) if p.confident => {
                    let rel = p.release.clone().unwrap_or_default();
                    releases.lock().insert(rel.id.clone(), rel.clone());
                    let cover = covers
                        .lock()
                        .get(&rel.id)
                        .cloned()
                        .filter(|c| !c.is_empty());
                    let opts = getinfo::ApplyOptions {
                        info: true,
                        artwork: true,
                        lyrics: true,
                    };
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
                    message: if p.message.is_empty() {
                        "Not sure which album this is.".into()
                    } else {
                        p.message
                    },
                }),
                Err(e) => jobs.review.lock().push(ReviewItem {
                    ids,
                    album: album[0].album.clone(),
                    artist: album[0].artist.clone(),
                    message: e,
                }),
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

/// Duplicates among the songs given (from the right-click menu).
#[tauri::command]
async fn find_duplicates_in(st: State<'_, AppState>, ids: Vec<i64>) -> R<Vec<dupes::DupeGroup>> {
    let tracks = db::tracks_by_ids(&st.db.lock(), &ids);
    let fps = db::fingerprints(&st.db.lock());
    tauri::async_runtime::spawn_blocking(move || dupes::find(&tracks, &fps)).await.map_err(err)
}

/// Keeps one copy of each song: its play count becomes all the copies'
/// together, it gets the best rating any copy had, and the other copies go
/// to the Trash.
#[tauri::command]
async fn resolve_duplicates(app: AppHandle, st: State<'_, AppState>, groups: Vec<(i64, Vec<i64>)>) -> R<TrashReport> {
    let mut drop_ids = Vec::new();
    {
        let c = st.db.lock();
        for (keep, others) in &groups {
            let all = db::tracks_by_ids(&c, &[vec![*keep], others.clone()].concat());
            let plays: i64 = all.iter().map(|t| t.plays).sum();
            let rating = all.iter().map(|t| t.rating).max().unwrap_or(0);
            let _ = c.execute("UPDATE tracks SET plays = ?2, rating = ?3 WHERE id = ?1", rusqlite::params![keep, plays, rating]);
            drop_ids.extend(others.iter().copied());
        }
    }
    trash_tracks(app, st, drop_ids).await
}

#[tauri::command]
async fn find_duplicates(st: State<'_, AppState>) -> R<Vec<dupes::DupeGroup>> {
    let tracks = db::all_tracks(&st.db.lock()).map_err(err)?;
    let fps = db::fingerprints(&st.db.lock());
    tauri::async_runtime::spawn_blocking(move || dupes::find(&tracks, &fps))
        .await
        .map_err(err)
}

#[derive(serde::Serialize)]
struct TrashReport {
    trashed: usize,
    failed: Vec<String>,
}

/// Moves songs to the Trash and takes them out of the library.
#[tauri::command]
async fn trash_tracks(app: AppHandle, st: State<'_, AppState>, ids: Vec<i64>) -> R<TrashReport> {
    let paths: Vec<String> = db::tracks_by_ids(&st.db.lock(), &ids)
        .into_iter()
        .map(|t| t.path)
        .collect();
    let (ok, failed) = tauri::async_runtime::spawn_blocking(move || dupes::trash_files(&paths))
        .await
        .map_err(err)?;
    {
        let c = st.db.lock();
        for p in &ok {
            let _ = db::remove_path(&c, p);
        }
    }
    let _ = app.emit("library-changed", ());
    Ok(TrashReport {
        trashed: ok.len(),
        failed,
    })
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
        all.into_iter()
            .filter(|t| db::get_analysis(&c, &t.path, (t.duration * 1000.0) as i64).is_none())
            .collect()
    };
    let total = todo.len();
    let queue = Arc::new(Mutex::new(todo));
    let done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .saturating_sub(1)
        .max(1);
    let (db, jobs) = (st.db.clone(), st.jobs.clone());
    let running = Arc::new(std::sync::atomic::AtomicUsize::new(workers));
    let _ = app.emit(
        "dj-progress",
        serde_json::json!({ "done": 0, "total": total, "current": "" }),
    );
    for _ in 0..workers {
        let (queue, done, db, jobs, app, running) = (
            queue.clone(),
            done.clone(),
            db.clone(),
            jobs.clone(),
            app.clone(),
            running.clone(),
        );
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
    tauri::async_runtime::spawn_blocking(encore::devices)
        .await
        .map_err(err)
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
                let _ = a2.emit(
                    "encore-progress",
                    serde_json::json!({ "done": done, "total": total, "current": cur }),
                );
            },
            &jobs.encore_stop,
        );
        jobs.encore.store(false, Ordering::SeqCst);
        let _ = app.emit(
            "encore-done",
            match res {
                Ok(r) => serde_json::json!({ "ok": true, "report": r }),
                Err(e) => serde_json::json!({ "ok": false, "error": e }),
            },
        );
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
    let r = std::process::Command::new("explorer")
        .arg(format!("/select,{}", p.display()))
        .spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open")
        .arg(p.parent().unwrap_or(p))
        .spawn();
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
    // Encore DJ keeps every song in its own key and at its own tempo (it
    // only beatmatches during a blend), so key and speed stay put in DJ mode
    let dj = st.dj.active();
    let s = player::SingSettings {
        vocals: sing.vocals.clamp(0.0, 1.0),
        key: if dj {
            0.0
        } else {
            sing.key.clamp(-6.0, 6.0).round()
        },
        speed: if dj { 1.0 } else { sing.speed.clamp(0.5, 1.5) },
    };
    *st.sing_settings.lock() = s;
    st.player.send(Cmd::Sing(s));
    if s.vocals < 0.999 {
        let playing = st.player.status.lock().track_id;
        if let Some(id) = playing {
            request_sing(&st, id);
        }
    }
}

// ------------------------------------------------------------ discover: sound search, map, radio, Rewind

static LEARNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Measures how every song sounds (once), in the background, with
/// "sound-progress" events. Search by sound and the Mood Map use this.
#[tauri::command]
fn sound_learn(app: AppHandle, st: State<AppState>) -> (usize, usize) {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let known = discover::all_sounds(&st.db.lock());
    let an = playlists::get_analysis_map(&st.db.lock(), &tracks);
    let todo: Vec<db::Track> = tracks.iter().filter(|t| !known.contains_key(&t.path)).cloned().collect();
    let total = tracks.len();
    let have = total - todo.len();
    if todo.is_empty() || LEARNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return (have, total);
    }
    let db = st.db.clone();
    std::thread::spawn(move || {
        let mut done = have;
        for t in todo {
            let bpm = an.get(&t.path).map(|a| a.bpm as f32).unwrap_or(t.bpm as f32);
            if let Ok(s) = discover::measure(&t.path, bpm) {
                discover::put_sound(&db.lock(), &t.path, &s);
            }
            done += 1;
            let _ = app.emit("sound-progress", serde_json::json!({ "done": done, "total": total }));
        }
        LEARNING.store(false, std::sync::atomic::Ordering::SeqCst);
    });
    (have, total)
}

#[tauri::command]
fn sound_search(st: State<AppState>, text: String) -> Vec<discover::SoundHit> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let sounds = discover::all_sounds(&st.db.lock());
    discover::search(&tracks, &sounds, &text)
}

/// Every measured song on the Mood Map: (id, energy, mood) with mood from
/// dark (0) to bright and happy (1).
#[tauri::command]
fn sound_map(st: State<AppState>) -> Vec<(i64, f32, f32)> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let sounds = discover::all_sounds(&st.db.lock());
    tracks.iter().filter_map(|t| sounds.get(&t.path).map(|s| (t.id, s.energy, (s.major * 0.6 + s.bright * 0.4).clamp(0.0, 1.0)))).collect()
}

/// Encore DJ's mixtape (like iTunes DJ): songs you love, songs that sound
/// like them and a few you haven't played much, in an order that flows.
/// `keep`: songs already on the mixtape; `seed`: build around this song.
#[tauri::command]
fn mixtape(st: State<AppState>, count: usize, keep: Vec<i64>, seed: Option<i64>) -> Vec<i64> {
    use rand::Rng;
    let (tracks, an) = lib_snapshot(&st);
    let sounds = discover::all_sounds(&st.db.lock());
    let pen = djgrid::pair_penalties(&st.db.lock());
    let mut rng = rand::thread_rng();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut chosen: Vec<i64> = keep.clone();
    let mut taken: std::collections::HashSet<i64> = keep.iter().copied().collect();
    let want = count.clamp(5, 200);
    // around a seed: songs that sound like it
    if let Some(sd) = seed.and_then(|id| tracks.iter().find(|t| t.id == id)) {
        if taken.insert(sd.id) {
            chosen.push(sd.id);
        }
        for id in discover::similar(&tracks, &sounds, sd, &taken.clone(), want / 2) {
            if taken.insert(id) {
                chosen.push(id);
            }
        }
    }
    // the rest: weighted toward loved and much-played songs, not played in
    // the last day, with some rarely-played ones for discovery
    let mut pool: Vec<(f64, i64)> = tracks
        .iter()
        .filter(|t| !taken.contains(&t.id) && t.duration > 60.0)
        .map(|t| {
            let recent = t.last_played > 0 && now - t.last_played < 86400;
            let love = t.rating as f64 * 1.2 + ((t.plays + 1) as f64).ln() - t.skips as f64 * 0.6;
            let w = if recent { 0.05 } else { (love + 1.5).max(0.3) };
            (w * rng.gen::<f64>().powf(0.7), t.id)
        })
        .collect();
    pool.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    let fresh: Vec<i64> = tracks.iter().filter(|t| t.plays == 0 && t.duration > 60.0 && !taken.contains(&t.id)).map(|t| t.id).collect();
    for (k, (_, id)) in pool.iter().enumerate() {
        if chosen.len() >= want {
            break;
        }
        // every fifth pick is something you haven't played yet
        if k % 5 == 4 && !fresh.is_empty() {
            let f = fresh[rng.gen_range(0..fresh.len())];
            if taken.insert(f) {
                chosen.push(f);
                continue;
            }
        }
        if taken.insert(*id) {
            chosen.push(*id);
        }
    }
    // keep what was already there in place; order the new songs to flow
    let new: Vec<(i64, Option<db::Analysis>)> = chosen.iter().skip(keep.len()).map(|id| (*id, tracks.iter().find(|t| t.id == *id).and_then(|t| an.get(&t.path).cloned()))).collect();
    let first = if keep.is_empty() { seed } else { None };
    let ordered = mixplan::smart_order_with(&new, &pen, first);
    keep.into_iter().chain(ordered).collect()
}

// ------------------------------------------------------------ radio

#[tauri::command]
async fn radio_search(st: State<'_, AppState>, text: String, tag: String, country: String) -> R<Vec<radio::Station>> {
    let net = st.net.clone();
    tauri::async_runtime::spawn_blocking(move || radio::search(&net, &text, &tag, &country)).await.map_err(err)?
}

/// A station starts playing (in the window): Gleam's own playback pauses,
/// and what the station is playing is followed.
#[tauri::command]
fn radio_play(app: AppHandle, st: State<AppState>, station: radio::Station) {
    st.player.send(Cmd::Pause);
    let net = st.net.clone();
    let id = station.id.clone();
    std::thread::spawn(move || radio::clicked(&net, &id));
    let name = station.name.clone();
    radio::watch(station.url.clone(), Arc::new(move |t| {
        let _ = app.emit("radio-now", serde_json::json!({ "station": name, "title": t }));
    }));
}

#[tauri::command]
fn radio_stop() {
    radio::stop_watch();
}

#[tauri::command]
fn radio_favorites(st: State<AppState>) -> Vec<radio::Station> {
    radio::favorites(&st.db.lock())
}

#[tauri::command]
fn radio_set_favorite(st: State<AppState>, station: radio::Station, on: bool) -> R<()> {
    radio::set_favorite(&st.db.lock(), &station, on).map_err(err)
}

#[tauri::command]
fn radio_tag(st: State<AppState>, title: String, station: String) -> R<()> {
    radio::tag(&st.db.lock(), &title, &station).map_err(err)
}

#[tauri::command]
fn radio_tags(st: State<AppState>) -> Vec<radio::Tagged> {
    radio::tags(&st.db.lock())
}

#[tauri::command]
fn radio_untag(st: State<AppState>, id: i64) {
    radio::untag(&st.db.lock(), id);
}

// ------------------------------------------------------------ burning

#[tauri::command]
async fn burn_drives() -> R<Vec<burn::Drive>> {
    tauri::async_runtime::spawn_blocking(burn::drives).await.map_err(err)
}

#[tauri::command]
fn burn_fit(st: State<AppState>, kind: String, ids: Vec<i64>, drive: Option<burn::Drive>) -> burn::Fit {
    let songs = db::tracks_by_ids(&st.db.lock(), &ids);
    burn::fit(&kind, &songs, drive.as_ref())
}

static BURNING: AtomicBool = AtomicBool::new(false);

/// Prepares the songs and burns them, with "burn-progress" events.
#[tauri::command]
fn burn_start(app: AppHandle, st: State<AppState>, kind: String, ids: Vec<i64>, drive: burn::Drive, name: String) -> R<()> {
    if BURNING.swap(true, Ordering::SeqCst) {
        return Err("Already burning a disc.".into());
    }
    let songs = db::tracks_by_ids(&st.db.lock(), &ids);
    std::thread::spawn(move || {
        let dir = std::env::temp_dir().join("gleam-burn");
        let n = songs.len();
        let a2 = app.clone();
        let res = burn::stage(&kind, &songs, &dir, &move |i, title| {
            let _ = a2.emit("burn-progress", serde_json::json!({ "stage": "prep", "done": i, "total": n, "title": title }));
        })
        .and_then(|_| {
            let _ = app.emit("burn-progress", serde_json::json!({ "stage": "burn", "line": "Burning…" }));
            let a3 = app.clone();
            burn::burn(&kind, &dir, &drive, &name, &move |l| {
                let _ = a3.emit("burn-progress", serde_json::json!({ "stage": "burn", "line": l }));
            })
        });
        let _ = std::fs::remove_dir_all(&dir);
        let _ = app.emit("burn-progress", match res {
            Ok(()) => serde_json::json!({ "stage": "done" }),
            Err(e) => serde_json::json!({ "stage": "error", "message": e }),
        });
        BURNING.store(false, Ordering::SeqCst);
    });
    Ok(())
}

/// The Mood Sphere: moods around a sphere, every measured song inside it.
#[tauri::command]
fn mood_sphere(st: State<AppState>) -> mood::Sphere {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let sounds = discover::all_sounds(&st.db.lock());
    mood::sphere(&tracks, &sounds)
}

/// The songs that fit a mood best (for playing it or making a playlist).
#[tauri::command]
fn mood_songs(st: State<AppState>, mood: usize, count: usize) -> Vec<i64> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let sounds = discover::all_sounds(&st.db.lock());
    mood::songs_for(&mood::sphere(&tracks, &sounds), mood, count.clamp(1, 500))
}

/// Plays songs in this order, mixed like a DJ set (Mood Map paths, radio).
#[tauri::command]
fn play_mixed(st: State<AppState>, ids: Vec<i64>, append: bool) -> R<()> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let an = playlists::get_analysis_map(&st.db.lock(), &tracks);
    let find = |id: i64| tracks.iter().find(|t| t.id == id);
    let mut prev: Option<&db::Track> = if append { st.player.queue.lock().last().and_then(|q| find(q.id)) } else { None };
    let mut q = Vec::new();
    for id in ids {
        let Some(t) = find(id) else { continue };
        let mix = prev.map(|p| mixplan::plan(p, an.get(&p.path), t, an.get(&t.path), &mixplan::PairSetting::default()));
        q.push(QueueItem { id: t.id, path: t.path.clone(), duration: t.duration, mix });
        prev = Some(t);
    }
    if q.is_empty() {
        return Err("Nothing to play.".into());
    }
    if append {
        st.player.send(Cmd::Append(q));
    } else {
        st.dj.stop();
        st.player.send(Cmd::SetQueue(q, 0));
    }
    Ok(())
}

/// Song radio: the song, then songs that sound like it.
#[tauri::command]
fn song_radio(st: State<AppState>, id: i64, more: bool) -> R<Vec<i64>> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let sounds = discover::all_sounds(&st.db.lock());
    let seed = tracks.iter().find(|t| t.id == id).ok_or("song not found")?.clone();
    let skip: std::collections::HashSet<i64> = st.player.queue.lock().iter().map(|q| q.id).collect();
    let mut ids = discover::similar(&tracks, &sounds, &seed, &skip, 20);
    if !more {
        ids.insert(0, id);
    }
    play_mixed(st, ids.clone(), more)?;
    Ok(ids)
}

#[tauri::command]
fn rewind(st: State<AppState>, year: i64) -> discover::Rewind {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let sounds = discover::all_sounds(&st.db.lock());
    discover::rewind(&st.db.lock(), &tracks, &sounds, year)
}

// ------------------------------------------------------------ Encore Sync, converter

#[derive(serde::Deserialize, Clone, Debug)]
struct SyncWhat {
    all: bool,
    #[serde(default)]
    playlists: Vec<i64>,
    /// "keep", "aac256", "aac128", "mp3_320", "mp3_256", "mp3_192", "alac"
    #[serde(default)]
    convert: String,
    /// file kinds a USB player plays (empty = anything)
    #[serde(default)]
    plays: Vec<String>,
}

/// The playlists that go along (as .m3u8 files): the chosen ones, or every
/// playlist when syncing everything.
fn sync_lists(st: &AppState, what: &SyncWhat) -> Vec<(String, Vec<i64>)> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let an = playlists::get_analysis_map(&st.db.lock(), &tracks);
    let c = st.db.lock();
    let all = playlists::list(&c, &tracks, &an);
    all.into_iter()
        .filter(|p| what.all || what.playlists.contains(&p.id))
        .map(|p| (p.name.clone(), playlists::track_ids(&c, p.id, &tracks, &an)))
        .filter(|(_, ids)| !ids.is_empty())
        .collect()
}

fn device_for(root: &str, kind: &str, what: &SyncWhat) -> R<sync::Device> {
    if kind == "encore" {
        return Ok(sync::Device::encore(encore_root(root)?, &what.convert));
    }
    let r = std::path::PathBuf::from(root);
    if !r.is_dir() {
        return Err("That player isn't connected anymore.".into());
    }
    Ok(sync::Device { root: r, kind: "usb".into(), convert: what.convert.clone(), plays: what.plays.clone() })
}

/// USB music players and drives that are plugged in (not Encore iPods).
#[tauri::command]
fn usb_players() -> Vec<usb::Player> {
    usb::list()
}

#[tauri::command]
async fn device_plan(st: State<'_, AppState>, root: String, kind: String, what: SyncWhat) -> R<sync::Plan> {
    let dev = device_for(&root, &kind, &what)?;
    let songs = sync_songs(&st, &what);
    tauri::async_runtime::spawn_blocking(move || sync::plan(&dev, &songs)).await.map_err(err)
}

#[tauri::command]
fn device_run(app: AppHandle, st: State<AppState>, root: String, kind: String, what: SyncWhat) -> R<()> {
    let dev = device_for(&root, &kind, &what)?;
    if SYNCING.swap(true, Ordering::SeqCst) {
        return Err("Already syncing.".into());
    }
    SYNC_STOP.store(false, Ordering::SeqCst);
    let songs = sync_songs(&st, &what);
    let lists = sync_lists(&st, &what);
    std::thread::spawn(move || {
        let a2 = app.clone();
        let res = sync::run(&dev, &songs, &lists, &SYNC_STOP, &move |p| {
            let _ = a2.emit("sync-progress", p);
        });
        let _ = app.emit("sync-progress", match res {
            Ok(p) => p,
            Err(e) => sync::Progress { finished: true, error: Some(e), ..Default::default() },
        });
        SYNCING.store(false, Ordering::SeqCst);
    });
    Ok(())
}

fn sync_songs(st: &AppState, what: &SyncWhat) -> Vec<db::Track> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    if what.all {
        return tracks;
    }
    let an = playlists::get_analysis_map(&st.db.lock(), &tracks);
    let mut ids: std::collections::HashSet<i64> = std::collections::HashSet::new();
    for p in &what.playlists {
        ids.extend(playlists::track_ids(&st.db.lock(), *p, &tracks, &an));
    }
    tracks.into_iter().filter(|t| ids.contains(&t.id)).collect()
}

fn encore_root(root: &str) -> R<std::path::PathBuf> {
    let r = std::path::PathBuf::from(root);
    if !r.join(".rockbox").is_dir() {
        return Err("That isn't an iPod with Encore (there's no .rockbox folder on it).".into());
    }
    Ok(r)
}

#[tauri::command]
async fn sync_plan(st: State<'_, AppState>, root: String, what: SyncWhat) -> R<sync::Plan> {
    device_plan(st, root, "encore".into(), what).await
}

static SYNC_STOP: AtomicBool = AtomicBool::new(false);
static SYNCING: AtomicBool = AtomicBool::new(false);

/// Syncs in the background with "sync-progress" events.
#[tauri::command]
fn sync_run(app: AppHandle, st: State<AppState>, root: String, what: SyncWhat) -> R<()> {
    device_run(app, st, root, "encore".into(), what)
}

#[tauri::command]
fn sync_stop() {
    SYNC_STOP.store(true, Ordering::SeqCst);
}

/// An iPod picked by hand (when it doesn't show up by itself).
#[tauri::command]
fn encore_pick(root: String) -> R<encore::Device> {
    let r = encore_root(&root)?;
    let name = r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| root.clone());
    Ok(encore::Device { root, name })
}

#[tauri::command]
fn convert_formats() -> Vec<convert::FormatInfo> {
    convert::formats()
}

static CONVERT_STOP: AtomicBool = AtomicBool::new(false);

/// Converts songs in the background ("convert-progress" events) into
/// Gleam Media/Converted, and adds them to the library if asked.
#[tauri::command]
fn convert_songs(app: AppHandle, st: State<AppState>, ids: Vec<i64>, target: convert::Target, add: bool) -> R<String> {
    let tracks: Vec<db::Track> = ids.iter().filter_map(|id| db::get_track(&st.db.lock(), *id)).collect();
    let out = settings::gleam_media_dir().parent().map(|p| p.join("Gleam Converted")).unwrap_or_else(|| settings::data_dir().join("converted")).join(target.format.to_uppercase());
    CONVERT_STOP.store(false, Ordering::SeqCst);
    let out2 = out.clone();
    std::thread::spawn(move || {
        let total = tracks.len();
        let mut made = Vec::new();
        let mut errors = Vec::new();
        for (i, t) in tracks.iter().enumerate() {
            if CONVERT_STOP.load(Ordering::SeqCst) {
                break;
            }
            let _ = app.emit("convert-progress", serde_json::json!({ "done": i, "total": total, "current": t.title }));
            let dir = out2.join(t.artist.replace(['/', '\\', ':'], "_")).join(t.album.replace(['/', '\\', ':'], "_"));
            match convert::convert(std::path::Path::new(&t.path), &dir, &target) {
                Ok(p) => made.push(p.to_string_lossy().into_owned()),
                Err(e) => errors.push(format!("{}: {e}", t.title)),
            }
        }
        if add && !made.is_empty() {
            let _ = app.emit("convert-add", made.clone());
        }
        let _ = app.emit("convert-progress", serde_json::json!({ "done": total, "total": total, "finished": true, "made": made.len(), "errors": errors, "folder": out2 }));
    });
    Ok(out.to_string_lossy().into_owned())
}

#[tauri::command]
fn convert_stop() {
    CONVERT_STOP.store(true, Ordering::SeqCst);
}

// ------------------------------------------------------------ Gleam online (Supabase)

/// Uploads a file (or bytes) to Supabase Storage as the signed-in user.
#[tauri::command]
async fn cloud_upload(base: String, key: String, token: String, bucket: String, object: String, file: Option<String>, data: Option<String>, content_type: String) -> R<String> {
    use base64::Engine;
    if !base.starts_with("https://") || !base.ends_with(".supabase.co") {
        return Err("not Gleam's server".into());
    }
    let bytes = match (file, data) {
        (Some(f), _) => std::fs::read(&f).map_err(err)?,
        (None, Some(d)) => base64::engine::general_purpose::STANDARD.decode(d.split_once(',').map(|x| x.1).unwrap_or(&d)).map_err(err)?,
        _ => return Err("nothing to upload".into()),
    };
    let url = format!("{base}/storage/v1/object/{bucket}/{}", object.split('/').map(|p| urlencoding::encode(p).into_owned()).collect::<Vec<_>>().join("/"));
    tauri::async_runtime::spawn_blocking(move || {
        ureq::post(&url)
            .set("Authorization", &format!("Bearer {token}"))
            .set("apikey", &key)
            .set("Content-Type", &content_type)
            .set("x-upsert", "true")
            .send_bytes(&bytes)
            .map_err(|e| format!("The upload didn't work: {e}"))?;
        Ok(object)
    })
    .await
    .map_err(err)?
}

/// Downloads a bought Marketplace song (a signed link) and adds it to the
/// library.
#[tauri::command]
async fn cloud_download(app: AppHandle, url: String, name: String) -> R<String> {
    if !url.starts_with("https://") || !url.contains(".supabase.co/storage/") {
        return Err("not a Marketplace link".into());
    }
    let safe: String = name.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).take(120).collect();
    let path = std::env::temp_dir().join("gleam-market").join(safe);
    let p2 = path.clone();
    tauri::async_runtime::spawn_blocking(move || -> R<()> {
        let r = ureq::get(&url).call().map_err(|e| format!("The download didn't work: {e}"))?;
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut r.into_reader(), &mut buf).map_err(err)?;
        std::fs::create_dir_all(p2.parent().unwrap()).map_err(err)?;
        std::fs::write(&p2, buf).map_err(err)
    })
    .await
    .map_err(err)??;
    let _ = app.emit("cloud-downloaded", path.to_string_lossy().to_string());
    Ok(path.to_string_lossy().into_owned())
}

/// A 30-second preview of a song, as a base64 MP3.
#[tauri::command]
async fn make_preview(path: String) -> R<String> {
    use base64::Engine;
    let b = tauri::async_runtime::spawn_blocking(move || convert::preview_mp3(std::path::Path::new(&path))).await.map_err(err)??;
    Ok(base64::engine::general_purpose::STANDARD.encode(b))
}

/// The cover of a song file (for a Marketplace listing), as a base64 JPEG.
#[tauri::command]
fn cover_jpeg(path: String) -> Option<String> {
    use base64::Engine;
    let raw = art::raw_cover(std::path::Path::new(&path))?;
    let jpg = art::to_baseline_jpeg(&raw, 600)?;
    Some(base64::engine::general_purpose::STANDARD.encode(jpg))
}

// ------------------------------------------------------------ videos, widget, cards

#[tauri::command]
fn videos(st: State<AppState>) -> Vec<video::Video> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    video::list(&st.db.lock(), &tracks)
}

#[tauri::command]
fn add_videos(paths: Vec<String>) -> R<usize> {
    video::add(&paths)
}

#[tauri::command]
fn video_played(st: State<AppState>, path: String) {
    video::count_play(&st.db.lock(), &path);
}

/// Links a YouTube video to a song (a link or an ID); empty removes it.
#[tauri::command]
fn set_song_youtube(st: State<AppState>, id: i64, link: String) -> R<Option<String>> {
    if link.trim().is_empty() {
        video::set_youtube(&st.db.lock(), id, None).map_err(err)?;
        return Ok(None);
    }
    let y = video::youtube_id(&link).ok_or("That doesn't look like a YouTube link.")?;
    video::set_youtube(&st.db.lock(), id, Some(&y)).map_err(err)?;
    Ok(Some(y))
}

/// Three music videos for a song, found now (and kept, so you can choose later).
#[tauri::command]
async fn video_find(st: State<'_, AppState>, id: i64) -> R<Vec<ytfind::Candidate>> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let net = st.net.clone();
    let c = tauri::async_runtime::spawn_blocking(move || ytfind::find(&net, &t.title, &t.artist, t.duration)).await.map_err(err)??;
    ytfind::store(&st.db.lock(), id, &c, if c.is_empty() { "none" } else { "new" });
    Ok(c)
}

#[derive(serde::Serialize)]
struct VideoChoice {
    track_id: i64,
    candidates: Vec<ytfind::Candidate>,
}

/// Songs with music videos waiting for you to choose.
#[tauri::command]
fn video_suggestions(st: State<AppState>) -> Vec<VideoChoice> {
    ytfind::waiting(&st.db.lock()).into_iter().map(|(track_id, candidates)| VideoChoice { track_id, candidates }).collect()
}

/// Your choice: a video's id, or none.
#[tauri::command]
fn video_choose(st: State<AppState>, id: i64, video: Option<String>) -> R<()> {
    let db = st.db.lock();
    match video {
        Some(v) => {
            let y = video::youtube_id(&v).ok_or("bad video")?;
            video::set_youtube(&db, id, Some(&y)).map_err(err)?;
            ytfind::set_state(&db, id, "chosen");
        }
        None => ytfind::set_state(&db, id, "none"),
    }
    Ok(())
}

#[tauri::command]
fn song_youtube(st: State<AppState>, id: i64) -> Option<String> {
    video::youtube_of(&st.db.lock(), id)
}

/// YouTube plays in YouTube's own player, in a Gleam window: YouTube doesn't
/// allow its videos inside desktop apps' pages.
#[tauri::command]
fn open_youtube(app: AppHandle, id: String) -> R<()> {
    let id = video::youtube_id(&id).ok_or("bad video")?;
    let url = format!("https://www.youtube.com/watch?v={id}");
    if let Some(w) = app.get_webview_window("youtube") {
        let _ = w.navigate(url.parse().map_err(err)?);
        let _ = w.set_focus();
        return Ok(());
    }
    tauri::WebviewWindowBuilder::new(&app, "youtube", tauri::WebviewUrl::External(url.parse().map_err(err)?))
        .title("Gleam · YouTube")
        .inner_size(960.0, 640.0)
        .build()
        .map_err(err)?;
    Ok(())
}

/// The desktop widget: now playing and a small visualizer on the desktop.
#[tauri::command]
fn show_widget(app: AppHandle, show: bool) -> R<()> {
    if let Some(w) = app.get_webview_window("widget") {
        if show {
            let _ = w.show();
        } else {
            let _ = w.close();
        }
        return Ok(());
    }
    if !show {
        return Ok(());
    }
    let w = tauri::WebviewWindowBuilder::new(&app, "widget", tauri::WebviewUrl::App("mini.html?widget".into()))
        .title("Gleam Widget")
        .inner_size(240.0, 300.0)
        .resizable(false)
        .decorations(false)
        .transparent(cfg!(any(target_os = "macos", target_os = "windows")))
        .always_on_bottom(true)
        .skip_taskbar(true)
        .build()
        .map_err(err)?;
    #[cfg(target_os = "macos")]
    let _ = &w;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = w.remove_menu();
    }
    Ok(())
}

/// Saves a picture the window made (a lyric card) as a PNG.
#[tauri::command]
fn save_png(path: String, data: String) -> R<()> {
    use base64::Engine;
    let b64 = data.split_once(',').map(|x| x.1).unwrap_or(&data);
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).map_err(err)?;
    if !bytes.starts_with(b"\x89PNG") {
        return Err("not a PNG".into());
    }
    let p = std::path::Path::new(&path);
    let p = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) { p.to_path_buf() } else { p.with_extension("png") };
    std::fs::write(p, bytes).map_err(err)
}

// ------------------------------------------------------------ song credits

/// A song's credits: saved ones, else looked up on MusicBrainz (when
/// `lookup` is true) and saved.
#[tauri::command]
async fn song_credits(st: State<'_, AppState>, id: i64, lookup: bool) -> R<credits::Credits> {
    if let Some(c) = credits::get(&st.db.lock(), id) {
        // "musicbrainz" rows are from before the fuller lookup: redo those
        let fresh = c.source == "edited" || (c.source == "auto" && !c.credits.is_empty());
        if fresh || !lookup {
            return Ok(c);
        }
    }
    if !lookup {
        return Ok(credits::Credits::default());
    }
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let net = st.net.clone();
    let (dt, gt) = {
        let s = st.settings.lock();
        (s.discogs_token.trim().to_string(), s.genius_token.trim().to_string())
    };
    let found = tauri::async_runtime::spawn_blocking(move || -> R<credits::Credits> {
        let tagged = if t.mb_recording.len() >= 32 { Some(t.mb_recording.clone()) } else { crate::getinfo::recording_id_of(&t.path) };
        credits::lookup(
            &net,
            credits::Lookup { title: &t.title, artist: &t.artist, album: &t.album, secs: t.duration, mbid: tagged, discogs_token: &dt, genius_token: &gt },
        )
    })
    .await
    .map_err(err)??;
    credits::put(&st.db.lock(), id, &found).map_err(err)?;
    Ok(found)
}

#[tauri::command]
fn credits_forget(st: State<AppState>, id: i64) -> R<()> {
    let db = st.db.lock();
    // edits stay unless asked; a fresh look-up replaces found credits only
    if credits::get(&db, id).map(|c| c.source != "edited").unwrap_or(false) {
        db.execute("DELETE FROM credits WHERE track_id = ?1", rusqlite::params![id]).map_err(err)?;
    }
    Ok(())
}

#[tauri::command]
fn save_credits(st: State<AppState>, id: i64, credits: Vec<credits::Credit>) -> R<()> {
    let sources = credits::get(&st.db.lock(), id).map(|c| c.sources).unwrap_or_default();
    let c = credits::Credits { credits: credits.into_iter().filter(|c| !c.name.trim().is_empty()).collect(), source: "edited".into(), sources };
    credits::put(&st.db.lock(), id, &c).map_err(err)
}

// ------------------------------------------------------------ karaoke, practice, recording

/// Mono at a quarter of 44.1 kHz, plenty for pitch and chords.
fn quarter_mono(stereo: &[f32]) -> Vec<f32> {
    stereo.chunks(8).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect()
}

/// Starts karaoke scoring for a song: its melody (from Sing's separated
/// vocals) and the microphone. Errors with "preparing" while Sing works.
#[tauri::command]
async fn karaoke_start(st: State<'_, AppState>, id: i64) -> R<Vec<f32>> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let Some(v) = sing::cached(&t.path) else {
        if !sing::info().installed {
            return Err("Karaoke scoring needs Sing's AI vocal model. Turn on Sing once to download it.".into());
        }
        st.sing.request(t.id, t.path.clone());
        return Err("preparing".into());
    };
    tauri::async_runtime::spawn_blocking(mic::start_stream).await.map_err(err)??;
    let melody = tauri::async_runtime::spawn_blocking(move || music::pitch_track(&quarter_mono(&v), sing::RATE / 4)).await.map_err(err)?;
    Ok(melody)
}

/// The note you're singing right now (Hz, 0 if none) and how loud.
#[tauri::command]
fn karaoke_hear() -> (f32, f32) {
    let Some((x, rate)) = mic::latest(0.09) else { return (0.0, 0.0) };
    let level = (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt();
    // to about 11 kHz like the melody
    let k = (rate / 11025).max(1) as usize;
    let y: Vec<f32> = x.chunks(k).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
    (music::pitch(&y, rate / k as u32), level)
}

/// Opens the system's privacy settings for the microphone.
#[tauri::command]
fn open_privacy(what: String) -> R<()> {
    let _ = what;
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone").spawn().map_err(err)?;
    #[cfg(target_os = "windows")]
    std::process::Command::new("cmd").args(["/C", "start", "ms-settings:privacy-microphone"]).spawn().map_err(err)?;
    Ok(())
}

#[tauri::command]
fn karaoke_stop() {
    mic::cancel();
}

static CHORDS: parking_lot::Mutex<Option<(i64, Vec<music::Chord>)>> = parking_lot::Mutex::new(None);

/// The song's chords, for practice mode.
#[tauri::command]
async fn chords_for(st: State<'_, AppState>, id: i64) -> R<Vec<music::Chord>> {
    if let Some((cid, c)) = CHORDS.lock().as_ref() {
        if *cid == id {
            return Ok(c.clone());
        }
    }
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let c = tauri::async_runtime::spawn_blocking(move || -> R<Vec<music::Chord>> {
        let (mut mix, _) = sing::decode_stereo(&t.path)?;
        // the singer can pull the chord off; leave them out when Sing has them apart
        if let Some(v) = sing::cached(&t.path) {
            for (m, x) in mix.iter_mut().zip(v.iter()) {
                *m -= *x;
            }
        }
        Ok(music::chords(&quarter_mono(&mix), sing::RATE / 4))
    })
    .await
    .map_err(err)??;
    *CHORDS.lock() = Some((id, c.clone()));
    Ok(c)
}

static RECORDING: parking_lot::Mutex<Option<(std::path::PathBuf, std::thread::JoinHandle<std::io::Result<f64>>)>> = parking_lot::Mutex::new(None);

fn recordings_dir() -> std::path::PathBuf {
    let d = settings::gleam_media_dir().parent().map(|p| p.join("Gleam Recordings")).unwrap_or_else(|| settings::data_dir().join("recordings"));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Starts recording what Gleam plays, to a WAV file.
#[tauri::command]
fn record_start(stamp: Option<String>) -> R<String> {
    if RECORDING.lock().is_some() {
        return Err("Already recording.".into());
    }
    // the window sends its local date and time; fall back to UTC
    let stamp = stamp.filter(|x| x.len() < 40 && x.chars().all(|c| c.is_ascii_alphanumeric() || " -.".contains(c))).unwrap_or_else(chrono_like_now);
    let name = format!("Gleam Mix {stamp}.wav");
    let path = recordings_dir().join(name);
    let mut w = music::WavWriter::create(&path, player::RECORD_RATE).map_err(err)?;
    let (tx, rx) = std::sync::mpsc::channel::<Vec<f32>>();
    let h = std::thread::spawn(move || -> std::io::Result<f64> {
        while let Ok(b) = rx.recv() {
            w.write(&b)?;
        }
        w.finish()
    });
    *player::RECORDER.lock() = Some(tx);
    *RECORDING.lock() = Some((path.clone(), h));
    Ok(path.to_string_lossy().into_owned())
}

/// Stops recording; writes the tracklist beside the WAV. Returns its path.
#[tauri::command]
fn record_stop(tracklist: Vec<(f64, String)>) -> R<String> {
    *player::RECORDER.lock() = None; // closes the channel: the writer finishes
    let (path, h) = RECORDING.lock().take().ok_or("Not recording.")?;
    let secs = h.join().map_err(|_| "the recorder stopped".to_string())?.map_err(err)?;
    let fmt = |t: f64| format!("{}:{:02}:{:02}", (t / 3600.0) as u64, ((t / 60.0) as u64) % 60, (t as u64) % 60);
    let mut txt = format!("{}\nLength {}\n\n", path.file_stem().unwrap_or_default().to_string_lossy(), fmt(secs));
    for (t, s) in tracklist {
        txt.push_str(&format!("{}  {}\n", fmt(t), s));
    }
    let _ = std::fs::write(path.with_extension("txt"), txt);
    Ok(path.to_string_lossy().into_owned())
}

fn chrono_like_now() -> String {
    // YYYY-MM-DD HH.MM without a date crate: from the Unix time, in UTC
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02} {:02}.{:02}", rem / 3600, (rem / 60) % 60)
}

fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// ------------------------------------------------------------ Stems Pro

fn request_stems(st: &AppState, id: i64) {
    let next = {
        let q = st.player.queue.lock();
        let i = q.iter().position(|x| x.id == id);
        i.and_then(|i| q.get(i + 1).cloned())
    };
    if let Some(t) = db::get_track(&st.db.lock(), id) {
        st.stems.request(t.id, t.path);
    }
    if let Some(n) = next {
        st.stems.request(n.id, n.path);
    }
}

#[tauri::command]
fn stems_info() -> stems::StemsInfo {
    stems::info()
}

#[tauri::command]
fn stems_install(app: AppHandle, st: State<AppState>) {
    let net = st.net.clone();
    std::thread::spawn(move || {
        let a2 = app.clone();
        let res = stems::install(&net, &move |done, total| {
            let _ = a2.emit("stems-install", serde_json::json!({ "done": done, "total": total }));
        });
        let _ = app.emit("stems-install", match res {
            Ok(()) => serde_json::json!({ "finished": true }),
            Err(e) => serde_json::json!({ "finished": true, "error": e }),
        });
    });
}

/// Stems Pro on or off, and each part's level (0 = off, 1 = as recorded,
/// up to 2 = twice as loud).
#[tauri::command]
fn set_stems(st: State<AppState>, ctl: player::StemCtl) {
    let mut c = ctl;
    for g in c.gains.iter_mut() {
        *g = g.clamp(0.0, 2.0);
    }
    let was = player::STEM_CTL.lock().on;
    *player::STEM_CTL.lock() = c;
    if c.on && !was {
        let playing = st.player.status.lock().track_id;
        if let Some(id) = playing {
            request_stems(&st, id);
        }
    }
}

#[tauri::command]
fn stems_state(st: State<AppState>) -> (player::StemCtl, stems::StemJob) {
    (*player::STEM_CTL.lock(), st.stems.last.lock().clone())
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
            let _ = a2.emit(
                "sing-install",
                serde_json::json!({ "done": done, "total": total }),
            );
        });
        let _ = app.emit(
            "sing-install",
            match res {
                Ok(()) => serde_json::json!({ "finished": true }),
                Err(e) => serde_json::json!({ "finished": true, "error": e }),
            },
        );
        let st = app.state::<AppState>();
        if st.sing_settings.lock().vocals < 0.999 {
            let playing = st.player.status.lock().track_id;
            if let Some(id) = playing {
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
    // no key change or tempo change while the DJ plays
    {
        let mut s = st.sing_settings.lock();
        s.key = 0.0;
        s.speed = 1.0;
        st.player.send(Cmd::Sing(*s));
    }
    st.mix.stop();
    tauri::async_runtime::spawn_blocking(move || dj.start(&db, &player))
        .await
        .map_err(err)??;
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
        let req = text
            .filter(|t| !t.trim().is_empty() && !t.to_lowercase().contains("surprise"))
            .map(|t| {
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

/// Steering: skip, not this, less like this, more like this, refine Up Next,
/// or replay a song from the session.
#[tauri::command]
async fn dj_steer(
    app: AppHandle,
    st: State<'_, AppState>,
    action: String,
    target: Option<i64>,
) -> R<String> {
    let (dj, db, player) = (st.dj.clone(), st.db.clone(), st.player.clone());
    let current = st.player.status.lock().track_id;
    let msg = tauri::async_runtime::spawn_blocking(move || {
        dj.steer(&db, &player, current, &action, target)
    })
    .await
    .map_err(err)??;
    let _ = app.emit("dj-state", st.dj.state.lock().clone());
    Ok(msg)
}

#[tauri::command]
fn dj_suggestions(st: State<AppState>) -> Vec<String> {
    let tracks = db::all_tracks(&st.db.lock()).unwrap_or_default();
    let cur = st
        .player
        .status
        .lock()
        .track_id
        .and_then(|id| tracks.iter().find(|t| t.id == id).cloned());
    djsession::suggestions(&tracks, cur.as_ref())
}

#[tauri::command]
fn dj_hosts() -> Vec<djsession::Host> {
    djsession::HOSTS.to_vec()
}

/// Pick a host (and its voice effect), or turn commentary on/off; saved.
#[tauri::command]
fn dj_set(
    app: AppHandle,
    st: State<AppState>,
    host: Option<String>,
    talk: Option<String>,
) -> R<Settings> {
    let mut s = st.settings.lock().clone();
    if let Some(h) = host {
        let h = djsession::host(&h);
        s.dj_host = h.id.to_string();
        s.dj_voice = String::new();
        s.voice_fx = fx::preset(h.fx);
        st.dj.set_host(h.id);
        st.dj.set_voice("", &s.dj_talk);
        st.dj.set_voice_fx(s.voice_fx.clone());
    }
    if let Some(t) = talk {
        s.dj_talk = t;
        st.dj.set_talk(&s.dj_talk);
    }
    s.save().map_err(err)?;
    *st.settings.lock() = s.clone();
    let _ = app.emit("dj-state", st.dj.state.lock().clone());
    Ok(s)
}

// ---------------------------------------------------- voice requests

#[tauri::command]
fn voice_info() -> stt::SttInfo {
    stt::info()
}

/// Downloads the speech model (once), with "voice-install" progress events.
#[tauri::command]
fn voice_install(app: AppHandle, st: State<AppState>) {
    let net = st.net.clone();
    std::thread::spawn(move || {
        let a2 = app.clone();
        let res = stt::install(&net, &move |done, total| {
            let _ = a2.emit(
                "voice-install",
                serde_json::json!({ "done": done, "total": total }),
            );
        });
        let _ = app.emit(
            "voice-install",
            match res {
                Ok(()) => serde_json::json!({ "finished": true }),
                Err(e) => serde_json::json!({ "finished": true, "error": e }),
            },
        );
    });
}

#[tauri::command]
async fn voice_listen() -> R<()> {
    tauri::async_runtime::spawn_blocking(mic::start)
        .await
        .map_err(err)?
}

#[tauri::command]
fn voice_level() -> (f32, f32) {
    mic::level()
}

/// Stops listening and returns what was said (empty if nothing).
#[tauri::command]
async fn voice_stop(cancel: Option<bool>) -> R<String> {
    if cancel.unwrap_or(false) {
        mic::cancel();
        return Ok(String::new());
    }
    tauri::async_runtime::spawn_blocking(|| {
        let audio = mic::stop();
        if audio.len() < (stt::RATE as usize) / 3 {
            return Ok(String::new());
        }
        stt::recognize(&audio)
    })
    .await
    .map_err(err)?
}

// ------------------------------------------------------------ updates

static PENDING_UPDATE: parking_lot::Mutex<Option<tauri_plugin_updater::Update>> = parking_lot::Mutex::new(None);

#[derive(serde::Serialize)]
struct UpdateInfo {
    current: String,
    available: Option<String>,
    notes: String,
    date: String,
}

/// Looks for a newer Gleam on GitHub Releases.
#[tauri::command]
async fn check_update(app: AppHandle) -> R<UpdateInfo> {
    use tauri_plugin_updater::UpdaterExt;
    let current = app.package_info().version.to_string();
    let up = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| format!("Couldn't check for updates: {e}"))?;
    let info = match &up {
        Some(u) => UpdateInfo { current: current.clone(), available: Some(u.version.clone()), notes: u.body.clone().unwrap_or_default(), date: u.date.map(|d| d.to_string()).unwrap_or_default() },
        None => UpdateInfo { current, available: None, notes: String::new(), date: String::new() },
    };
    *PENDING_UPDATE.lock() = up;
    Ok(info)
}

/// Downloads and installs the update found by check_update, with
/// "update-progress" events, then restarts Gleam.
#[tauri::command]
async fn install_update(app: AppHandle) -> R<()> {
    let up = PENDING_UPDATE.lock().take().ok_or("Check for updates first.")?;
    let a = app.clone();
    let mut got = 0u64;
    up.download_and_install(
        move |chunk, total| {
            got += chunk as u64;
            let _ = a.emit("update-progress", serde_json::json!({ "done": got, "total": total }));
        },
        || {},
    )
    .await
    .map_err(|e| format!("The update didn't install: {e}"))?;
    app.restart();
}

#[tauri::command]
fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

// ------------------------------------------------------------ mini player

/// The song that's playing (for the mini player and widgets).
#[tauri::command]
fn now_playing_track(st: State<AppState>) -> Option<db::Track> {
    let id = st.player.status.lock().track_id?;
    db::get_track(&st.db.lock(), id)
}

/// Opens a web page in the browser (help, reporting a problem, releases).
#[tauri::command]
fn open_url(url: String) -> R<()> {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_whitespace() || c == '"' || c == '&' && false) {
        return Err("only https links".into());
    }
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(&url).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", &url]).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(&url).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn focus_main(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

#[tauri::command]
fn show_mini(app: AppHandle, show: bool) -> R<()> {
    open_mini(&app, show)
}

fn open_mini(app: &AppHandle, show: bool) -> R<()> {
    if let Some(w) = app.get_webview_window("mini") {
        if show {
            let _ = w.show();
            let _ = w.set_focus();
        } else {
            let _ = w.close();
        }
        return Ok(());
    }
    if !show {
        return Ok(());
    }
    let w = tauri::WebviewWindowBuilder::new(app, "mini", tauri::WebviewUrl::App("mini.html".into()))
        .title("Gleam Mini Player")
        .inner_size(380.0, 118.0)
        .min_inner_size(300.0, 118.0)
        .max_inner_size(620.0, 118.0)
        .decorations(false)
        .transparent(cfg!(any(target_os = "macos", target_os = "windows")))
        .always_on_top(true)
        .skip_taskbar(false)
        .build()
        .map_err(err)?;
    #[cfg(target_os = "macos")]
    let _ = &w;
    #[cfg(not(target_os = "macos"))]
    {
        // the menu bar belongs to the main window, not the mini player (on a
        // Mac it is the app's own and stays at the top of the screen)
        let _ = w.remove_menu();
    }
    Ok(())
}

// ------------------------------------------------------------ desktop glass

/// See-through window glass: macOS vibrancy, Windows 11 Mica (or Acrylic).
/// Returns false where the system can't do it (Linux), and the theme then
/// keeps its glass inside the window.
#[tauri::command]
fn set_window_glass(app: AppHandle, on: bool, dark: bool) -> bool {
    use window_vibrancy::*;
    let Some(w) = app.get_webview_window("main") else {
        return false;
    };
    if cfg!(target_os = "macos") {
        let _ = clear_vibrancy(&w);
        if !on {
            return true;
        }
        let m = if dark {
            NSVisualEffectMaterial::HudWindow
        } else {
            NSVisualEffectMaterial::Sidebar
        };
        apply_vibrancy(&w, m, Some(NSVisualEffectState::Active), None).is_ok()
    } else if cfg!(target_os = "windows") {
        let _ = clear_mica(&w);
        let _ = clear_acrylic(&w);
        if !on {
            return true;
        }
        apply_mica(&w, Some(dark)).is_ok()
            || apply_acrylic(
                &w,
                Some(if dark {
                    (18, 18, 18, 140)
                } else {
                    (240, 240, 240, 140)
                }),
            )
            .is_ok()
    } else {
        let _ = (w, on, dark);
        false
    }
}

#[tauri::command]
fn window_glass_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

#[tauri::command]
async fn dj_voices() -> R<Vec<String>> {
    tauri::async_runtime::spawn_blocking(djsession::voices)
        .await
        .map_err(err)
}

// ------------------------------------------------------------ playlists

fn lib_snapshot(st: &AppState) -> (Vec<db::Track>, HashMap<String, db::Analysis>) {
    let c = st.db.lock();
    let tracks = db::all_tracks(&c).unwrap_or_default();
    let an = playlists::get_analysis_map(&c, &tracks);
    // songs with music videos, for the Music Videos playlist
    let mut vids: std::collections::HashSet<i64> = c
        .prepare("SELECT track_id FROM song_youtube")
        .and_then(|mut q| q.query_map([], |r| r.get::<_, i64>(0)).map(|x| x.flatten().collect()))
        .unwrap_or_default();
    vids.extend(video::list(&c, &tracks).into_iter().filter_map(|v| v.track_id));
    *playlists::VIDEO_IDS.lock() = Some(vids);
    (tracks, an)
}

#[tauri::command]
async fn playlists_list(st: State<'_, AppState>) -> R<Vec<playlists::Playlist>> {
    let (t, a) = lib_snapshot(&st);
    Ok(playlists::list(&st.db.lock(), &t, &a))
}

#[tauri::command]
fn playlist_templates() -> Vec<(String, playlists::Rules)> {
    playlists::templates()
}

#[tauri::command]
fn playlist_create(
    app: AppHandle,
    st: State<AppState>,
    name: String,
    smart: Option<playlists::Rules>,
    ids: Option<Vec<i64>>,
) -> R<i64> {
    let c = st.db.lock();
    let id = playlists::create(
        &c,
        &name,
        if smart.is_some() { "smart" } else { "normal" },
        smart.as_ref(),
    )
    .map_err(err)?;
    if let Some(ids) = ids {
        playlists::add(&c, id, &ids, None).map_err(err)?;
    }
    let _ = app.emit("playlists-changed", id);
    Ok(id)
}

#[tauri::command]
fn playlist_rename(app: AppHandle, st: State<AppState>, id: i64, name: String) -> R<()> {
    playlists::rename(&st.db.lock(), id, &name).map_err(err)?;
    let _ = app.emit("playlists-changed", id);
    Ok(())
}

#[tauri::command]
fn playlist_set_rules(
    app: AppHandle,
    st: State<AppState>,
    id: i64,
    rules: playlists::Rules,
) -> R<()> {
    playlists::set_rules(&st.db.lock(), id, &rules).map_err(err)?;
    let _ = app.emit("playlists-changed", id);
    Ok(())
}

#[tauri::command]
fn playlist_delete(app: AppHandle, st: State<AppState>, id: i64) -> R<()> {
    playlists::delete(&st.db.lock(), id).map_err(err)?;
    let _ = app.emit("playlists-changed", id);
    Ok(())
}

#[derive(serde::Serialize)]
struct PlaylistView {
    id: i64,
    name: String,
    smart: bool,
    rules: Option<playlists::Rules>,
    items: Vec<PlaylistRow>,
}

#[derive(serde::Serialize)]
struct PlaylistRow {
    pos: usize,
    track_id: i64,
    mix: mixplan::PairSetting,
    /// the planned transition into this song (where, how long, tempo)
    plan: Option<player::MixPlan>,
    analysis: Option<db::Analysis>,
}

#[tauri::command]
async fn playlist_get(st: State<'_, AppState>, id: i64) -> R<PlaylistView> {
    let (tracks, an) = lib_snapshot(&st);
    let c = st.db.lock();
    let ids = playlists::track_ids(&c, id, &tracks, &an);
    let all = playlists::list(&c, &tracks, &an);
    let meta = all
        .iter()
        .find(|p| p.id == id)
        .ok_or("playlist not found")?;
    let saved = playlists::items(&c, id);
    let queue = playlists::mix_queue(&c, id, &tracks, &an);
    let items = ids
        .iter()
        .enumerate()
        .map(|(pos, tid)| PlaylistRow {
            pos,
            track_id: *tid,
            mix: if meta.kind == "smart" {
                Default::default()
            } else {
                saved.get(pos).map(|i| i.mix.clone()).unwrap_or_default()
            },
            plan: queue.get(pos).and_then(|q| q.mix.clone()),
            analysis: tracks
                .iter()
                .find(|t| t.id == *tid)
                .and_then(|t| an.get(&t.path).cloned()),
        })
        .collect();
    Ok(PlaylistView {
        id,
        name: meta.name.clone(),
        smart: meta.kind == "smart",
        rules: meta.rules.clone(),
        items,
    })
}

#[tauri::command]
fn playlist_add(
    app: AppHandle,
    st: State<AppState>,
    id: i64,
    ids: Vec<i64>,
    at: Option<usize>,
) -> R<()> {
    playlists::add(&st.db.lock(), id, &ids, at).map_err(err)?;
    let _ = app.emit("playlists-changed", id);
    Ok(())
}

#[tauri::command]
fn playlist_remove(app: AppHandle, st: State<AppState>, id: i64, positions: Vec<usize>) -> R<()> {
    playlists::remove(&st.db.lock(), id, &positions).map_err(err)?;
    let _ = app.emit("playlists-changed", id);
    Ok(())
}

#[tauri::command]
fn playlist_move(
    app: AppHandle,
    st: State<AppState>,
    id: i64,
    positions: Vec<usize>,
    to: usize,
) -> R<()> {
    playlists::reorder(&st.db.lock(), id, &positions, to).map_err(err)?;
    let _ = app.emit("playlists-changed", id);
    Ok(())
}

#[tauri::command]
fn playlist_set_mix(
    app: AppHandle,
    st: State<AppState>,
    id: i64,
    pos: usize,
    mix: mixplan::PairSetting,
) -> R<()> {
    playlists::set_mix(&st.db.lock(), id, pos, &mix).map_err(err)?;
    let _ = app.emit("playlists-changed", id);
    Ok(())
}

/// Smart Reorder: arranges the playlist so tempo and key flow from song
/// to song (songs are analysed first if they haven't been).
#[tauri::command]
async fn playlist_smart_reorder(app: AppHandle, st: State<'_, AppState>, id: i64) -> R<usize> {
    let (tracks, mut an) = lib_snapshot(&st);
    let ids = playlists::track_ids(&st.db.lock(), id, &tracks, &an);
    let db = st.db.clone();
    let todo: Vec<db::Track> = ids
        .iter()
        .filter_map(|i| tracks.iter().find(|t| t.id == *i))
        .filter(|t| !an.contains_key(&t.path))
        .cloned()
        .collect();
    let found = tauri::async_runtime::spawn_blocking(move || {
        let mut got = Vec::new();
        for t in todo {
            if let Ok((a, fp)) = dj::analyze_file(std::path::Path::new(&t.path)) {
                let bytes: Vec<u8> = fp.iter().flat_map(|w| w.to_le_bytes()).collect();
                let _ = db::put_analysis(&db.lock(), &t.path, &a, Some(&bytes));
                got.push((t.path.clone(), a));
            }
        }
        got
    })
    .await
    .map_err(err)?;
    an.extend(found);
    let items: Vec<(i64, Option<db::Analysis>)> = ids
        .iter()
        .map(|i| {
            (
                *i,
                tracks
                    .iter()
                    .find(|t| t.id == *i)
                    .and_then(|t| an.get(&t.path).cloned()),
            )
        })
        .collect();
    let order = mixplan::smart_order(&items);
    playlists::set_order(&st.db.lock(), id, &order).map_err(err)?;
    let _ = app.emit("playlists-changed", id);
    Ok(order.len())
}

/// Plays a playlist, mixed (with its transitions) or straight.
#[tauri::command]
async fn playlist_play(st: State<'_, AppState>, id: i64, start: usize, mix: bool) -> R<()> {
    let (tracks, an) = lib_snapshot(&st);
    let mut q = playlists::mix_queue(&st.db.lock(), id, &tracks, &an);
    if !mix {
        for it in &mut q {
            it.mix = None;
        }
    }
    if q.is_empty() {
        return Err("this playlist is empty".into());
    }
    st.dj.stop();
    st.mix.stop();
    st.player.send(Cmd::SetQueue(q, start));
    Ok(())
}

/// Encore DJ mixes a playlist: reads every song closely (once), orders them
/// to flow ("smart") or keeps your order ("yours"), and plays the mix.
#[tauri::command]
async fn dj_mix_playlist(app: AppHandle, st: State<'_, AppState>, id: i64, order: String, first: Option<i64>, talk: bool) -> R<mixsession::MixState> {
    let (tracks, an) = lib_snapshot(&st);
    let ids = playlists::track_ids(&st.db.lock(), id, &tracks, &an);
    if ids.len() < 2 {
        return Err("Add at least two songs to the playlist to mix it.".into());
    }
    let name = playlists::name(&st.db.lock(), id).unwrap_or_else(|| "your playlist".into());
    let db = st.db.clone();
    let todo: Vec<db::Track> = ids.iter().filter_map(|i| tracks.iter().find(|t| t.id == *i)).cloned().collect();
    let h = app.clone();
    let mut an2 = an.clone();
    let an = tauri::async_runtime::spawn_blocking(move || {
        let n = todo.len();
        for (k, t) in todo.iter().enumerate() {
            let _ = h.emit("mix-prep", serde_json::json!({ "done": k, "total": n, "title": t.title }));
            let _ = mixsession::prepare(&db, t, &mut an2);
        }
        let _ = h.emit("mix-prep", serde_json::json!({ "done": n, "total": n, "title": "" }));
        an2
    })
    .await
    .map_err(err)?;
    let (ids, settings) = if order == "smart" {
        let items: Vec<(i64, Option<db::Analysis>)> = ids.iter().map(|i| (*i, tracks.iter().find(|t| t.id == *i).and_then(|t| an.get(&t.path).cloned()))).collect();
        let pen = djgrid::pair_penalties(&st.db.lock());
        let o = mixplan::smart_order_with(&items, &pen, first);
        let n = o.len();
        (o, vec![mixplan::PairSetting::default(); n])
    } else {
        // your order, with the transitions you set in the Mix editor
        let set: Vec<mixplan::PairSetting> = playlists::items(&st.db.lock(), id).into_iter().map(|i| i.mix).collect();
        let start = first.and_then(|f| ids.iter().position(|x| *x == f)).unwrap_or(0);
        (ids[start..].to_vec(), set[start.min(set.len())..].to_vec())
    };
    let q = st.mix.start(&st.db, &tracks, &an, id, &name, ids, settings, talk);
    st.mix.warm_up(&st.sing);
    st.dj.stop();
    {
        let mut s = st.sing_settings.lock();
        s.key = 0.0;
        s.speed = 1.0;
        st.player.send(Cmd::Sing(*s));
    }
    st.player.send(Cmd::SetQueue(q, 0));
    let state = st.mix.state();
    if talk {
        let (dj, player) = (st.dj.clone(), st.player.clone());
        let line = format!("This is Encore DJ with a mix of {name}. {} songs, in time and in key. Here we go.", state.ids.len());
        std::thread::spawn(move || dj.say(&player, &line));
    }
    let _ = app.emit("mix-state", state.clone());
    Ok(state)
}

#[tauri::command]
fn mix_state(st: State<AppState>) -> mixsession::MixState {
    st.mix.state()
}

#[tauri::command]
fn mix_stop(app: AppHandle, st: State<AppState>) {
    st.mix.stop();
    let _ = app.emit("mix-state", st.mix.state());
}

/// A song's close reading for the Mix editor (made now if it hasn't been).
#[tauri::command]
async fn mix_grid(st: State<'_, AppState>, id: i64) -> R<Option<djgrid::Grid>> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let db = st.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut an = HashMap::new();
        if let Some(a) = db::get_analysis(&db.lock(), &t.path, (t.duration * 1000.0) as i64) {
            an.insert(t.path.clone(), a);
        }
        mixsession::prepare(&db, &t, &mut an).map(|g| (*g).clone())
    })
    .await
    .map_err(err)
}

/// Plays one transition of a playlist, from a few seconds before it.
#[tauri::command]
async fn playlist_preview(
    st: State<'_, AppState>,
    id: i64,
    pos: usize,
    mix: Option<mixplan::PairSetting>,
) -> R<()> {
    let (tracks, an) = lib_snapshot(&st);
    let ids = playlists::track_ids(&st.db.lock(), id, &tracks, &an);
    if pos == 0 || pos >= ids.len() {
        return Err("pick a transition between two songs".into());
    }
    let find = |tid: i64| {
        tracks
            .iter()
            .find(|t| t.id == tid)
            .cloned()
            .ok_or("song not found")
    };
    let (a, b) = (find(ids[pos - 1])?, find(ids[pos])?);
    let set = match mix {
        Some(m) => m,
        None => playlists::items(&st.db.lock(), id)
            .get(pos)
            .map(|i| i.mix.clone())
            .unwrap_or_default(),
    };
    {
        let (db, a2, b2) = (st.db.clone(), a.clone(), b.clone());
        let mut an2 = an.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _ = mixsession::prepare(&db, &a2, &mut an2);
            let _ = mixsession::prepare(&db, &b2, &mut an2);
        })
        .await;
    }
    let plan = mixplan::plan(&a, an.get(&a.path), &b, an.get(&b.path), &set);
    let qa = QueueItem {
        id: a.id,
        path: a.path.clone(),
        duration: a.duration,
        mix: None,
    };
    let qb = QueueItem {
        id: b.id,
        path: b.path.clone(),
        duration: b.duration,
        mix: Some(plan),
    };
    st.player.send(Cmd::Preview(qa, qb, 6.0));
    Ok(())
}

#[tauri::command]
async fn waveform(
    st: State<'_, AppState>,
    id: i64,
    from: f64,
    to: f64,
    points: usize,
) -> R<dj::Waveform> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    tauri::async_runtime::spawn_blocking(move || {
        dj::waveform(std::path::Path::new(&t.path), from, to, points)
    })
    .await
    .map_err(err)?
}

// ------------------------------------------------------------ effects

#[derive(serde::Serialize)]
struct FxLists {
    song: Vec<&'static str>,
    voice: Vec<&'static str>,
    transitions: Vec<&'static str>,
}

#[tauri::command]
fn fx_lists() -> FxLists {
    FxLists {
        song: fx::SONG_PRESETS.to_vec(),
        voice: fx::VOICE_PRESETS.to_vec(),
        transitions: fx::TRANSITIONS.to_vec(),
    }
}

#[tauri::command]
fn fx_preset(name: String) -> fx::FxSettings {
    fx::preset(&name)
}

#[tauri::command]
fn transition_preset(name: String) -> fx::Transition {
    fx::transition(&name)
}

/// Live effect changes (saved with the settings separately).
#[tauri::command]
fn set_song_fx(st: State<AppState>, fx: fx::FxSettings) {
    st.player.send(Cmd::SongFx(fx.clone()));
    st.settings.lock().song_fx = fx;
    let _ = st.settings.lock().save();
}

#[tauri::command]
fn set_voice_fx(st: State<AppState>, fx: fx::FxSettings) {
    st.dj.set_voice_fx(fx.clone());
    st.settings.lock().voice_fx = fx;
    let _ = st.settings.lock().save();
}

/// Says a line in the DJ's voice with its effects, to try them out.
#[tauri::command]
async fn dj_say(st: State<'_, AppState>, text: String) -> R<()> {
    let (dj, player) = (st.dj.clone(), st.player.clone());
    tauri::async_runtime::spawn_blocking(move || dj.say(&player, &text))
        .await
        .map_err(err)
}

// ------------------------------------------------------------- lyrics

/// Lyrics for a song: its .lrc, its tag, or LRCLIB (saved as .lrc).
#[tauri::command]
async fn lyrics_for(st: State<'_, AppState>, id: i64, fetch: bool) -> R<lyrics::Lyrics> {
    let t = db::get_track(&st.db.lock(), id).ok_or("song not found")?;
    let net = st.net.clone();
    let save = st.settings.lock().save_lyrics;
    tauri::async_runtime::spawn_blocking(move || lyrics::for_track(&net, &t, fetch, save))
        .await
        .map_err(err)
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
    tauri::async_runtime::spawn_blocking(move || vizplug::gallery(&net))
        .await
        .map_err(err)?
}

#[tauri::command]
async fn viz_install_url(st: State<'_, AppState>, url: String) -> R<vizplug::VizPlugin> {
    let net = st.net.clone();
    tauri::async_runtime::spawn_blocking(move || vizplug::download(&net, &url))
        .await
        .map_err(err)?
}

#[tauri::command]
fn viz_install_file(path: String) -> R<vizplug::VizPlugin> {
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > 4_000_000 {
        return Err("this file is too big to be a visualizer".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let name = std::path::Path::new(&path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    vizplug::install_any(&name, &text, &path.to_lowercase())
}

/// A .zip / .pack of presets and visualizers.
#[tauri::command]
async fn viz_install_pack(path: String) -> R<vizplug::PackResult> {
    tauri::async_runtime::spawn_blocking(move || vizplug::install_pack(std::path::Path::new(&path))).await.map_err(err)?
}

#[tauri::command]
fn shader_list() -> Vec<String> {
    vizplug::shaders()
}

#[tauri::command]
fn shader_text(name: String) -> R<String> {
    vizplug::shader_text(&name).ok_or_else(|| "shader not found".into())
}

#[tauri::command]
fn shader_remove(name: String) {
    vizplug::shader_remove(&name);
}

#[tauri::command]
fn milk_presets() -> Vec<String> {
    vizplug::milk_presets()
}

#[tauri::command]
fn milk_preset(name: String) -> R<String> {
    vizplug::milk_text(&name).ok_or_else(|| "preset not found".into())
}

#[tauri::command]
fn milk_remove(name: String) {
    vizplug::milk_remove(&name);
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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .on_menu_event(|app, ev| {
            let id = ev.id().0.clone();
            if id == "mini" {
                let _ = open_mini(app, true);
            }
            let _ = app.emit_to("main", "menu", id);
        })
        .setup(|app| {
            // automated UI tests only: runs a script file in the window each
            // time it changes (off unless GLEAM_TEST_SCRIPT is set)
            if let Ok(script) = std::env::var("GLEAM_TEST_SCRIPT") {
                let h = app.handle().clone();
                std::thread::spawn(move || {
                    let mut last = None;
                    loop {
                        std::thread::sleep(std::time::Duration::from_millis(300));
                        let m = std::fs::metadata(&script).and_then(|m| m.modified()).ok();
                        if m.is_some() && m != last {
                            last = m;
                            if let (Ok(code), Some(w)) = (std::fs::read_to_string(&script), h.get_webview_window("main")) {
                                let _ = w.eval(&format!("(async()=>{{try{{{code}\n}}catch(e){{invoke('js_log',{{msg:'TEST ERR '+e}})}}}})()"));
                            }
                        }
                    }
                });
            }
            let version = app.package_info().version.to_string();
            if let Ok(m) = menu::build(app.handle(), &version) {
                let _ = app.set_menu(m);
            }
            let settings = Settings::load();
            let db = db::open()?;
            playlists::init(&db)?;
            let _ = playlists::seed_defaults(&db);
            credits::init(&db)?;
            djgrid::init(&db)?;
            ytfind::init(&db)?;
            radio::init(&db)?;
            discover::init(&db)?;
            video::init(&db)?;
            let db = Arc::new(Mutex::new(db));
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
                        let c = db2.lock();
                        let _ = db::count_play(&c, id);
                        let secs = db::get_track(&c, id).map(|t| t.duration).unwrap_or(0.0);
                        discover::log_play(&c, id, secs);
                    }
                    player::Event::Tick(..) => {}
                }),
            );
            let player_for_sing = player.clone();
            let dj = djsession::Dj::new();
            dj.set_voice(&settings.dj_voice, &settings.dj_talk);
            dj.set_talk(&settings.dj_talk);
            dj.set_host(&settings.dj_host);
            dj.set_voice_fx(settings.voice_fx.clone());
            player.send(Cmd::Crossfade(settings.crossfade));
            player.send(Cmd::SongFx(settings.song_fx.clone()));
            *mixplan::FEEL.lock() = settings.dj_feel.clone();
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
                stems: {
                    let p3 = player_for_sing.clone();
                    let h4 = app.handle().clone();
                    Arc::new(stems::Worker::start(
                        Arc::new(move |id, v| p3.send(Cmd::Stems(id, v))),
                        Arc::new(move |js| {
                            let _ = h4.emit("stems-progress", js);
                        }),
                    ))
                },
                sing_settings: Mutex::new(player::SingSettings::default()),
                dj: dj.clone(),
                mix: Arc::new(mixsession::MixSession::default()),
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
                    if player::STEM_CTL.lock().on {
                        request_stems(&st, id);
                    }
                    if st.dj.active() {
                        st.dj.on_track_started(&st.db, &st.player, id);
                        let _ = h3.emit("dj-state", st.dj.state.lock().clone());
                    }
                    if st.mix.active() {
                        st.mix.on_track_started(&st.db, &st.player, &st.sing, id);
                        let _ = h3.emit("mix-state", st.mix.state());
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
            lyrics_for, viz_plugins, viz_plugin_code, viz_gallery, viz_install_url, viz_install_file, viz_install_pack, shader_list, shader_text, shader_remove,
            viz_remove, set_sing, sing_info, sing_install, set_crossfade, dj_start, dj_end, dj_switch,
            dj_state, dj_voices, dj_steer, dj_suggestions, dj_hosts, dj_set,
            stems_info, stems_install, set_stems, stems_state,
            cloud_upload, cloud_download, make_preview, cover_jpeg,
            sync_plan, sync_run, sync_stop, encore_pick, convert_formats, convert_songs, convert_stop,
            videos, add_videos, video_played, set_song_youtube, song_youtube, open_youtube, show_widget, save_png,
            song_credits, save_credits, credits_forget, sound_learn, sound_search, sound_map, play_mixed, song_radio, rewind,
            karaoke_start, karaoke_hear, karaoke_stop, open_privacy, chords_for, record_start, record_stop,
            set_window_glass, window_glass_supported, check_update, install_update, app_version, show_mini, now_playing_track, focus_main, open_url, milk_presets, milk_preset, milk_remove,
            voice_info, voice_install, voice_listen, voice_level, voice_stop,
            fx_lists, fx_preset, transition_preset, set_song_fx, set_voice_fx, dj_say,
            playlists_list, playlist_templates, playlist_create, playlist_rename, playlist_set_rules,
            playlist_delete, playlist_get, playlist_add, playlist_remove, playlist_move, playlist_set_mix,
            playlist_smart_reorder, playlist_play, playlist_preview, waveform,
            dj_mix_playlist, mix_state, mix_stop, mix_grid,
            video_find, video_suggestions, video_choose, mood_sphere, mood_songs,
            track_extra, edit_tracks, set_cover, remove_cover, save_lyrics,
            usb_players, device_plan, device_run, fix_album_artists, find_duplicates_in, resolve_duplicates, mixtape, burn_drives, burn_fit, burn_start,
            radio_search, radio_play, radio_stop, radio_favorites, radio_set_favorite, radio_tag, radio_tags, radio_untag
        ])
        .run(tauri::generate_context!())
        .expect("error while running Gleam");
}

/// Opens a file with Gleam's decoder (used by the decoder test example).
pub fn decode_test(path: &str) -> Result<decode::FileSource, String> {
    decode::FileSource::open(std::path::Path::new(path))
}
