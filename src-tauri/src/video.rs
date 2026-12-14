//! Music videos: video files in Gleam Media/Videos (or added there), matched
//! to songs by artist and title, and YouTube videos linked to songs.

use rusqlite::{params, Connection};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub const VIDEO_EXT: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv"];

#[derive(Serialize, Clone, Debug)]
pub struct Video {
    pub path: String,
    pub title: String,
    pub artist: String,
    /// the song it belongs to, if one matches
    pub track_id: Option<i64>,
    pub plays: i64,
    pub added: i64,
}

pub fn init(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS video_plays (path TEXT PRIMARY KEY, plays INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE IF NOT EXISTS song_youtube (track_id INTEGER PRIMARY KEY, youtube TEXT NOT NULL);",
    )?;
    Ok(())
}

pub fn dir() -> PathBuf {
    let d = crate::settings::gleam_media_dir().join("Videos");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// "Artist - Title (Official Video)" → ("Artist", "Title")
fn split_name(stem: &str) -> (String, String) {
    let clean = |s: &str| {
        let mut t = s.to_string();
        for junk in ["(official video)", "(official music video)", "[official video]", "(music video)", "(lyric video)", "(hd)", "[hd]", "(official)"] {
            if let Some(i) = t.to_lowercase().find(junk) {
                t.replace_range(i..i + junk.len(), "");
            }
        }
        t.trim().to_string()
    };
    match stem.split_once(" - ") {
        Some((a, t)) => (clean(a), clean(t)),
        None => (String::new(), clean(stem)),
    }
}

pub fn list(db: &Connection, tracks: &[crate::db::Track]) -> Vec<Video> {
    let mut out = Vec::new();
    let mut stack = vec![dir()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !VIDEO_EXT.contains(&ext.as_str()) {
                continue;
            }
            let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let (artist, title) = split_name(&stem);
            let (na, nt) = (norm(&artist), norm(&title));
            let track_id = tracks
                .iter()
                .find(|t| norm(&t.title) == nt && (na.is_empty() || norm(&t.artist) == na))
                .map(|t| t.id);
            let path = p.to_string_lossy().into_owned();
            let plays = db.query_row("SELECT plays FROM video_plays WHERE path = ?1", params![path], |r| r.get(0)).unwrap_or(0);
            let added = crate::library::mtime_of(&p);
            out.push(Video { path, title, artist, track_id, plays, added });
        }
    }
    out.sort_by(|a, b| b.added.cmp(&a.added));
    out
}

pub fn count_play(db: &Connection, path: &str) {
    let _ = db.execute("INSERT INTO video_plays (path, plays) VALUES (?1, 1) ON CONFLICT(path) DO UPDATE SET plays = plays + 1", params![path]);
}

/// Copies video files into the Videos folder.
pub fn add(paths: &[String]) -> Result<usize, String> {
    let mut n = 0;
    for p in paths {
        let src = Path::new(p);
        let ext = src.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !VIDEO_EXT.contains(&ext.as_str()) {
            continue;
        }
        let to = dir().join(src.file_name().ok_or("bad file name")?);
        if !to.exists() {
            std::fs::copy(src, &to).map_err(|e| e.to_string())?;
        }
        n += 1;
    }
    Ok(n)
}

/// A YouTube video ID from a link or an ID.
pub fn youtube_id(s: &str) -> Option<String> {
    let s = s.trim();
    let ok = |id: &str| id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok(s) {
        return Some(s.to_string());
    }
    for key in ["v=", "youtu.be/", "/embed/", "/shorts/", "/live/"] {
        if let Some(i) = s.find(key) {
            let id: String = s[i + key.len()..].chars().take(11).collect();
            if ok(&id) {
                return Some(id);
            }
        }
    }
    None
}

pub fn set_youtube(db: &Connection, id: i64, yt: Option<&str>) -> anyhow::Result<()> {
    match yt {
        Some(y) => db.execute("INSERT OR REPLACE INTO song_youtube (track_id, youtube) VALUES (?1, ?2)", params![id, y])?,
        None => db.execute("DELETE FROM song_youtube WHERE track_id = ?1", params![id])?,
    };
    Ok(())
}

pub fn youtube_of(db: &Connection, id: i64) -> Option<String> {
    db.query_row("SELECT youtube FROM song_youtube WHERE track_id = ?1", params![id], |r| r.get(0)).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_and_links() {
        assert_eq!(super::split_name("Mira Sol - Lowlight (Official Video)"), ("Mira Sol".into(), "Lowlight".into()));
        assert_eq!(super::youtube_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(super::youtube_id("https://youtu.be/dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert!(super::youtube_id("hello").is_none());
    }
}
