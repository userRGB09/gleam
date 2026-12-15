//! Finding music: scanning folders, reading tags, watching for changes and
//! (in "organize" mode) copying music into Gleam's own folder.

use crate::db::{MISSING_ALBUM, MISSING_ARTIST, MISSING_ART, MISSING_GENRE, MISSING_NUMBER, MISSING_TITLE, MISSING_YEAR};
use crate::db::{self, Track};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::ItemKey;
use parking_lot::Mutex;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const AUDIO_EXT: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "mp4", "flac", "ogg", "oga", "wav", "aif", "aiff", "alac",
];

pub fn is_audio(p: &Path) -> bool {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.starts_with("._") || name.starts_with('.') {
        return false; // macOS resource forks and hidden files
    }
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXT.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn mtime_of(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Read one file's tags. Missing tags fall back to the file and folder names.
pub fn read_track(p: &Path) -> Track {
    let mut t = Track {
        path: p.to_string_lossy().into_owned(),
        added: now(),
        ..Default::default()
    };
    t.size = std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0);
    let mut has_pic = false;
    if let Ok(tagged) = Probe::open(p).and_then(|pr| pr.read()) {
        let props = tagged.properties();
        t.duration = props.duration().as_secs_f64();
        t.bitrate = props.audio_bitrate().or(props.overall_bitrate()).unwrap_or(0) as i64;
        t.format = format_name(p, &tagged);
        has_pic = tagged.tags().iter().any(|tag| !tag.pictures().is_empty());
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            t.mb_recording = tag.get_string(&ItemKey::MusicBrainzRecordingId).unwrap_or("").to_string();
            t.mb_release = tag.get_string(&ItemKey::MusicBrainzReleaseId).unwrap_or("").to_string();
            t.title = tag.title().map(|s| s.trim().to_string()).unwrap_or_default();
            t.artist = tag.artist().map(|s| s.trim().to_string()).unwrap_or_default();
            t.album = tag.album().map(|s| s.trim().to_string()).unwrap_or_default();
            t.genre = tag.genre().map(|s| s.trim().to_string()).unwrap_or_default();
            t.year = tag.year().unwrap_or(0) as i64;
            t.track = tag.track().unwrap_or(0) as i64;
            t.disc = tag.disk().unwrap_or(0) as i64;
            t.album_artist = tag
                .get_string(&ItemKey::AlbumArtist)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
        }
    }
    let m = |empty: bool, bit: i64| if empty { bit } else { 0 };
    t.missing = m(t.title.is_empty(), MISSING_TITLE)
        | m(t.album.is_empty(), MISSING_ALBUM)
        | m(t.artist.is_empty(), MISSING_ARTIST)
        | m(t.year == 0, MISSING_YEAR)
        | m(t.genre.is_empty(), MISSING_GENRE)
        | m(t.track == 0, MISSING_NUMBER)
        | m(!has_pic && !crate::art::has_folder_image(p), MISSING_ART);
    if t.title.is_empty() {
        t.title = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    if t.album.is_empty() {
        t.album = p
            .parent()
            .and_then(|d| d.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    if t.artist.is_empty() {
        t.artist = "Unknown Artist".into();
    }
    t
}

fn format_name(p: &Path, tagged: &lofty::file::TaggedFile) -> String {
    use lofty::file::FileType;
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match tagged.file_type() {
        FileType::Mpeg => "MP3".into(),
        FileType::Flac => "FLAC".into(),
        FileType::Vorbis => "Ogg Vorbis".into(),
        FileType::Opus => "Opus".into(),
        FileType::Wav => "WAV".into(),
        FileType::Aiff => "AIFF".into(),
        FileType::Mp4 | FileType::Aac => {
            // ALAC files carry a much higher bitrate than any AAC file
            if tagged.properties().audio_bitrate().unwrap_or(0) > 400 && ext != "aac" {
                "Apple Lossless".into()
            } else {
                "AAC".into()
            }
        }
        _ => ext.to_ascii_uppercase(),
    }
}

/// Lossless formats keep every bit of the original recording.
pub fn is_lossless(format: &str) -> bool {
    matches!(format, "FLAC" | "Apple Lossless" | "WAV" | "AIFF")
}

#[derive(Clone, Copy, Default, serde::Serialize)]
pub struct ScanResult {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub total: usize,
}

/// Bring the database in line with the folders: add new files, re-read
/// changed ones, forget files that are gone. `progress` gets the number of
/// files looked at so far.
pub fn scan(db: &Mutex<Connection>, folders: &[String], progress: &dyn Fn(usize)) -> ScanResult {
    let mut res = ScanResult::default();
    let mut seen = std::collections::HashSet::new();
    let mut n = 0usize;
    for folder in folders {
        for entry in walkdir::WalkDir::new(folder).follow_links(true).into_iter().filter_map(Result::ok) {
            let p = entry.path();
            if !entry.file_type().is_file() || !is_audio(p) {
                continue;
            }
            n += 1;
            if n % 50 == 0 {
                progress(n);
            }
            let ps = p.to_string_lossy().into_owned();
            seen.insert(ps.clone());
            let mt = mtime_of(p);
            let known = { let c = db.lock(); db::known_mtime(&c, &ps) };
            if known == Some(mt) {
                continue;
            }
            let t = read_track(p); // slow part: done without holding the lock
            let c = db.lock();
            if db::upsert(&c, &t, mt).is_ok() {
                if known.is_some() { res.updated += 1 } else { res.added += 1 }
            }
        }
    }
    // Forget files that disappeared, but only from folders that are still
    // reachable (an unplugged drive shouldn't empty the library).
    let reachable: Vec<&String> = folders.iter().filter(|f| Path::new(f).exists()).collect();
    let c = db.lock();
    if let Ok(paths) = db::all_paths(&c) {
        for p in paths {
            let in_reachable = reachable.iter().any(|f| p.starts_with(f.as_str()));
            let in_any = folders.iter().any(|f| p.starts_with(f.as_str()));
            if (!in_any || in_reachable) && !seen.contains(&p) {
                let _ = db::remove_path(&c, &p);
                res.removed += 1;
            }
        }
    }
    res.total = seen.len();
    progress(n);
    res
}

/// Copy files into the organize folder as Artist/Album/NN Title.ext.
/// Returns the new paths.
pub fn organize_copy(files: &[PathBuf], dest_root: &Path) -> Vec<PathBuf> {
    let clean = |s: &str| -> String {
        let s: String = s
            .chars()
            .map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
            .collect();
        let s = s.trim().trim_matches('.').to_string();
        if s.is_empty() { "Unknown".into() } else { s.chars().take(80).collect() }
    };
    let mut out = vec![];
    for f in files {
        let t = read_track(f);
        let artist = if t.album_artist.is_empty() { &t.artist } else { &t.album_artist };
        let dir = dest_root.join(clean(artist)).join(clean(&t.album));
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("mp3");
        let name = if t.track > 0 {
            format!("{:02} {}.{}", t.track, clean(&t.title), ext)
        } else {
            format!("{}.{}", clean(&t.title), ext)
        };
        let dst = dir.join(name);
        if dst.exists() {
            out.push(dst);
            continue;
        }
        if std::fs::create_dir_all(&dir).is_ok() && std::fs::copy(f, &dst).is_ok() {
            out.push(dst);
        }
    }
    out
}

/// Expand files and folders into a list of audio files.
pub fn collect_audio(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = vec![];
    for p in paths {
        if p.is_dir() {
            for e in walkdir::WalkDir::new(p).into_iter().filter_map(Result::ok) {
                if e.file_type().is_file() && is_audio(e.path()) {
                    v.push(e.path().to_path_buf());
                }
            }
        } else if is_audio(p) {
            v.push(p.clone());
        }
    }
    v
}

/// Watch the folders; call `changed` (debounced, from a background thread)
/// when files appear, change or disappear.
pub fn watch(folders: &[String], changed: Arc<dyn Fn() + Send + Sync>) -> Option<notify::RecommendedWatcher> {
    use notify::{RecursiveMode, Watcher};
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let mut w = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
        if let Ok(ev) = ev {
            if ev.paths.iter().any(|p| is_audio(p) || p.is_dir()) {
                let _ = tx.send(());
            }
        }
    })
    .ok()?;
    for f in folders {
        let _ = w.watch(Path::new(f), RecursiveMode::Recursive);
    }
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            // wait for 2 quiet seconds so a big copy triggers one rescan
            while rx.recv_timeout(Duration::from_secs(2)).is_ok() {}
            changed();
        }
    });
    Some(w)
}

/// The main artist of a credit: "Daft Punk feat. Pharrell Williams" and
/// "Daft Punk (feat. Panda Bear)" are both "Daft Punk".
pub fn primary_artist(a: &str) -> String {
    let low = a.to_lowercase();
    let mut cut = a.len();
    for w in [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " (feat", " [feat", " (ft", " [ft"] {
        if let Some(i) = low.find(w) {
            cut = cut.min(i);
        }
    }
    a[..cut].trim().trim_end_matches(',').trim().to_string()
}

#[cfg(test)]
mod artist_tests {
    #[test]
    fn primary_artists() {
        use super::primary_artist as p;
        assert_eq!(p("Daft Punk feat. Pharrell Williams"), "Daft Punk");
        assert_eq!(p("Daft Punk (feat. Panda Bear)"), "Daft Punk");
        assert_eq!(p("Simon & Garfunkel"), "Simon & Garfunkel");
        assert_eq!(p("Drake ft Rihanna"), "Drake");
        assert_eq!(p("Featured"), "Featured");
    }
}
