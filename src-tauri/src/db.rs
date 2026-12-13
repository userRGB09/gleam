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
}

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
         CREATE INDEX IF NOT EXISTS tracks_album ON tracks(album_artist, album);",
    )?;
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
    })
}

const COLS: &str = "id, path, title, artist, album, album_artist, genre, year, track, disc, \
                    duration, rating, plays, added, bpm, key";

pub fn all_tracks(db: &Connection) -> anyhow::Result<Vec<Track>> {
    let mut st = db.prepare(&format!(
        "SELECT {COLS} FROM tracks ORDER BY
           CASE WHEN album_artist = '' THEN artist ELSE album_artist END COLLATE NOCASE,
           album COLLATE NOCASE, disc, track, title COLLATE NOCASE"
    ))?;
    let rows = st.query_map([], row_to_track)?;
    Ok(rows.filter_map(Result::ok).collect())
}

pub fn get_track(db: &Connection, id: i64) -> Option<Track> {
    let mut stmt = db.prepare_cached(&format!("SELECT {COLS} FROM tracks WHERE id = ?1")).ok()?;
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
                             disc, duration, added)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(path) DO UPDATE SET
           mtime = excluded.mtime, title = excluded.title, artist = excluded.artist,
           album = excluded.album, album_artist = excluded.album_artist, genre = excluded.genre,
           year = excluded.year, track = excluded.track, disc = excluded.disc,
           duration = excluded.duration",
        params![
            t.path, mtime, t.title, t.artist, t.album, t.album_artist, t.genre, t.year, t.track,
            t.disc, t.duration, t.added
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
    Ok(())
}

pub fn set_rating(db: &Connection, id: i64, stars: i64) -> anyhow::Result<()> {
    db.execute("UPDATE tracks SET rating = ?2 WHERE id = ?1", params![id, stars.clamp(0, 5)])?;
    Ok(())
}

pub fn count_play(db: &Connection, id: i64) -> anyhow::Result<()> {
    db.execute("UPDATE tracks SET plays = plays + 1 WHERE id = ?1", [id])?;
    Ok(())
}
