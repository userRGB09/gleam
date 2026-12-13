//! Gleam Media Player by Seventh.

mod art;
mod db;
mod library;
mod decode;
mod player;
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
        .map(|t| QueueItem { id: t.id, path: t.path, duration: t.duration })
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
            let player = Player::start(
                settings.volume,
                Arc::new(move |ev| match ev {
                    player::Event::TrackStarted(id) => {
                        let _ = handle.emit("track-changed", id);
                    }
                    player::Event::TrackFinished(id) => {
                        let _ = db::count_play(&db2.lock(), id);
                    }
                }),
            );
            app.manage(AppState {
                db,
                settings: Mutex::new(settings),
                player,
                watcher: Mutex::new(None),
                art_cache: Mutex::new(HashMap::new()),
                scanning: Arc::new(AtomicBool::new(false)),
            });
            let h = app.handle().clone();
            restart_watcher(&h);
            start_scan(&h);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            js_log,
            get_tracks, rescan, get_settings, save_settings, add_music, set_rating, artwork,
            play, transport, seek, set_volume, status, queue, viz
        ])
        .run(tauri::generate_context!())
        .expect("error while running Gleam");
}

/// Opens a file with Gleam's decoder (used by the decoder test example).
pub fn decode_test(path: &str) -> Result<decode::FileSource, String> {
    decode::FileSource::open(std::path::Path::new(path))
}
