//! The library database (SQLite).

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

#[derive(Clone, Debug, Serialize, Default)]
pub struct Track {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: i64,
    pub track: i64,
    pub disc: i64,
    pub duration: f64,
    pub rating: i64,
    pub plays: i64,
    pub added: i64,
    pub bpm: f64,
    pub key: String,
    /// "MP3", "AAC", "ALAC", "FLAC"...
    pub format: String,
    /// kbps
    pub bitrate: i64,
    pub size: i64,
    pub mb_recording: String,
    pub mb_release: String,
    /// What the file itself lacks (MISSING_* bits). Gleam fills gaps in the
    /// list from folder names, so this keeps track of what is really there.
    pub missing: i64,
    /// last time it finished playing (unix seconds), and times skipped early
    pub last_played: i64,
    pub skips: i64,
}

pub const MISSING_ALBUM: i64 = 1;
pub const MISSING_ARTIST: i64 = 2;
pub const MISSING_YEAR: i64 = 4;
pub const MISSING_GENRE: i64 = 8;
pub const MISSING_NUMBER: i64 = 16;
pub const MISSING_ART: i64 = 32;
pub const MISSING_TITLE: i64 = 64;

/// One song's DJ analysis (same fields as Gleam Prep's analysis.txt).
#[derive(Clone, Debug, Serialize, Default)]
pub struct Analysis {
    pub bpm: f64,
    pub key: String,
    pub energy: i64,
    pub downbeat: i64,
    pub intro: i64,
    pub outro: i64,
    pub length: i64,
}

/// Bump when read_track learns something new: every file is read again.
const SCHEMA: i64 = 2;

pub fn open() -> anyhow::Result<Connection> {
    let path = crate::settings::data_dir().join("library.db");
    let db = Connection::open(path)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS tracks (
            id INTEGER PRIMARY KEY,
            path TEXT UNIQUE NOT NULL,
            mtime INTEGER NOT NULL DEFAULT 0,
            title TEXT NOT NULL DEFAULT '',
            artist TEXT NOT NULL DEFAULT '',
            album TEXT NOT NULL DEFAULT '',
            album_artist TEXT NOT NULL DEFAULT '',
            genre TEXT NOT NULL DEFAULT '',
            year INTEGER NOT NULL DEFAULT 0,
            track INTEGER NOT NULL DEFAULT 0,
            disc INTEGER NOT NULL DEFAULT 0,
            duration REAL NOT NULL DEFAULT 0,
            rating INTEGER NOT NULL DEFAULT 0,
            plays INTEGER NOT NULL DEFAULT 0,
            added INTEGER NOT NULL DEFAULT 0,
            bpm REAL NOT NULL DEFAULT 0,
            key TEXT NOT NULL DEFAULT ''
         );
         CREATE INDEX IF NOT EXISTS tracks_album ON tracks(album_artist, album);
         CREATE TABLE IF NOT EXISTS analysis (
            path TEXT PRIMARY KEY,
            length INTEGER NOT NULL,
            bpm10 INTEGER NOT NULL,
            key TEXT NOT NULL,
            energy INTEGER NOT NULL,
            downbeat INTEGER NOT NULL,
            intro INTEGER NOT NULL,
            outro INTEGER NOT NULL,
            fingerprint BLOB
         );",
    )?;
    let have: Vec<String> = db
        .prepare("PRAGMA table_info(tracks)")?
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .collect();
    for (col, ty) in [
        ("format", "TEXT NOT NULL DEFAULT ''"),
        ("bitrate", "INTEGER NOT NULL DEFAULT 0"),
        ("size", "INTEGER NOT NULL DEFAULT 0"),
        ("mb_recording", "TEXT NOT NULL DEFAULT ''"),
        ("mb_release", "TEXT NOT NULL DEFAULT ''"),
        ("missing", "INTEGER NOT NULL DEFAULT 0"),
        ("last_played", "INTEGER NOT NULL DEFAULT 0"),
        ("skips", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !have.iter().any(|c| c == col) {
            db.execute_batch(&format!("ALTER TABLE tracks ADD COLUMN {col} {ty}"))?;
        }
    }
    let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v < SCHEMA {
        // forget modification times so the next scan reads every file again
        db.execute_batch(&format!("UPDATE tracks SET mtime = 0; PRAGMA user_version = {SCHEMA};"))?;
    }
    Ok(db)
}

fn row_to_track(r: &rusqlite::Row) -> rusqlite::Result<Track> {
    Ok(Track {
        id: r.get(0)?,
        path: r.get(1)?,
        title: r.get(2)?,
        artist: r.get(3)?,
        album: r.get(4)?,
        album_artist: r.get(5)?,
        genre: r.get(6)?,
        year: r.get(7)?,
        track: r.get(8)?,
        disc: r.get(9)?,
        duration: r.get(10)?,
        rating: r.get(11)?,
        plays: r.get(12)?,
        added: r.get(13)?,
        bpm: r.get(14)?,
        key: r.get(15)?,
        format: r.get(16)?,
        bitrate: r.get(17)?,
        size: r.get(18)?,
        mb_recording: r.get(19)?,
        mb_release: r.get(20)?,
        missing: r.get(21)?,
        last_played: r.get(22)?,
        skips: r.get(23)?,
    })
}

const COLS: &str = "tracks.id, tracks.path, title, artist, album, album_artist, genre, year, track, disc, \
                    duration, rating, plays, added, \
                    COALESCE(analysis.bpm10, 0) / 10.0, COALESCE(analysis.key, ''), \
                    format, bitrate, size, mb_recording, mb_release, missing, last_played, skips";
const FROM: &str = "tracks LEFT JOIN analysis ON analysis.path = tracks.path";

pub fn all_tracks(db: &Connection) -> anyhow::Result<Vec<Track>> {
    let mut st = db.prepare(&format!(
        "SELECT {COLS} FROM {FROM} ORDER BY
           CASE WHEN album_artist = '' THEN artist ELSE album_artist END COLLATE NOCASE,
           album COLLATE NOCASE, disc, track, title COLLATE NOCASE"
    ))?;
    let rows = st.query_map([], row_to_track)?;
    Ok(rows.filter_map(Result::ok).collect())
}

pub fn get_track(db: &Connection, id: i64) -> Option<Track> {
    let mut stmt = db.prepare_cached(&format!("SELECT {COLS} FROM {FROM} WHERE tracks.id = ?1")).ok()?;
    stmt.query_row([id], row_to_track).optional().ok().flatten()
}

/// Modification time recorded for a path, if the path is known.
pub fn known_mtime(db: &Connection, path: &str) -> Option<i64> {
    db.query_row("SELECT mtime FROM tracks WHERE path = ?1", [path], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

pub fn upsert(db: &Connection, t: &Track, mtime: i64) -> anyhow::Result<()> {
    db.execute(
        "INSERT INTO tracks (path, mtime, title, artist, album, album_artist, genre, year, track,
                             disc, duration, added, format, bitrate, size, mb_recording,
                             mb_release, missing)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
         ON CONFLICT(path) DO UPDATE SET
           mtime = excluded.mtime, title = excluded.title, artist = excluded.artist,
           album = excluded.album, album_artist = excluded.album_artist, genre = excluded.genre,
           year = excluded.year, track = excluded.track, disc = excluded.disc,
           duration = excluded.duration, format = excluded.format, bitrate = excluded.bitrate,
           size = excluded.size, mb_recording = excluded.mb_recording,
           mb_release = excluded.mb_release, missing = excluded.missing",
        params![
            t.path, mtime, t.title, t.artist, t.album, t.album_artist, t.genre, t.year, t.track,
            t.disc, t.duration, t.added, t.format, t.bitrate, t.size, t.mb_recording,
            t.mb_release, t.missing
        ],
    )?;
    Ok(())
}

pub fn all_paths(db: &Connection) -> anyhow::Result<Vec<String>> {
    let mut st = db.prepare("SELECT path FROM tracks")?;
    let rows = st.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.filter_map(Result::ok).collect())
}

pub fn remove_path(db: &Connection, path: &str) -> anyhow::Result<()> {
    db.execute("DELETE FROM tracks WHERE path = ?1", [path])?;
    db.execute("DELETE FROM analysis WHERE path = ?1", [path])?;
    Ok(())
}

pub fn tracks_by_ids(db: &Connection, ids: &[i64]) -> Vec<Track> {
    ids.iter().filter_map(|id| get_track(db, *id)).collect()
}

/// Stored analysis for a path, if it still matches the song's length.
pub fn get_analysis(db: &Connection, path: &str, length_ms: i64) -> Option<Analysis> {
    let mut st = db
        .prepare_cached(
            "SELECT bpm10, key, energy, downbeat, intro, outro, length FROM analysis WHERE path = ?1",
        )
        .ok()?;
    let a = st
        .query_row([path], |r| {
            Ok(Analysis {
                bpm: r.get::<_, i64>(0)? as f64 / 10.0,
                key: r.get(1)?,
                energy: r.get(2)?,
                downbeat: r.get(3)?,
                intro: r.get(4)?,
                outro: r.get(5)?,
                length: r.get(6)?,
            })
        })
        .optional()
        .ok()
        .flatten()?;
    // a different recording at the same path has a different length
    ((a.length - length_ms).abs() < 1500).then_some(a)
}

pub fn put_analysis(db: &Connection, path: &str, a: &Analysis, fp: Option<&[u8]>) -> anyhow::Result<()> {
    db.execute(
        "INSERT INTO analysis (path, length, bpm10, key, energy, downbeat, intro, outro, fingerprint)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(path) DO UPDATE SET length = excluded.length, bpm10 = excluded.bpm10,
           key = excluded.key, energy = excluded.energy, downbeat = excluded.downbeat,
           intro = excluded.intro, outro = excluded.outro, fingerprint = excluded.fingerprint",
        params![
            path, a.length, (a.bpm * 10.0).round() as i64, a.key, a.energy, a.downbeat, a.intro,
            a.outro, fp
        ],
    )?;
    Ok(())
}

/// Raw chromaprint fingerprints of analyzed songs, for the duplicate finder.
pub fn fingerprints(db: &Connection) -> std::collections::HashMap<String, Vec<u32>> {
    let mut out = std::collections::HashMap::new();
    if let Ok(mut st) = db.prepare("SELECT path, fingerprint FROM analysis WHERE fingerprint IS NOT NULL") {
        if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))) {
            for (p, b) in rows.filter_map(Result::ok) {
                let v = b.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                out.insert(p, v);
            }
        }
    }
    out
}

/// After Gleam rewrites a file's tags, record its new modification time so
/// the next scan does not think it changed by itself.
pub fn set_mtime(db: &Connection, path: &str, mtime: i64) -> anyhow::Result<()> {
    db.execute("UPDATE tracks SET mtime = ?2 WHERE path = ?1", params![path, mtime])?;
    Ok(())
}

pub fn reset_plays(db: &Connection, id: i64) -> anyhow::Result<()> {
    db.execute("UPDATE tracks SET plays = 0 WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn set_rating(db: &Connection, id: i64, stars: i64) -> anyhow::Result<()> {
    db.execute("UPDATE tracks SET rating = ?2 WHERE id = ?1", params![id, stars.clamp(0, 5)])?;
    Ok(())
}

pub fn count_play(db: &Connection, id: i64) -> anyhow::Result<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    db.execute("UPDATE tracks SET plays = plays + 1, last_played = ?2 WHERE id = ?1", params![id, now])?;
    Ok(())
}

/// Skipped in the first part of the song: the DJ plays it less.
pub fn count_skip(db: &Connection, id: i64) -> anyhow::Result<()> {
    db.execute("UPDATE tracks SET skips = skips + 1 WHERE id = ?1", [id])?;
    Ok(())
}
