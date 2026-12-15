//! Internet radio: tens of thousands of free stations from Radio Browser
//! (radio-browser.info, a community directory with a free, open API), what
//! each one is playing (the ICY "StreamTitle" stations send), favorites,
//! and tagging: saving a song heard on the radio to look up later.

use parking_lot::Mutex;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub url: String,
    pub favicon: String,
    pub tags: String,
    pub country: String,
    pub codec: String,
    pub bitrate: i64,
    pub votes: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Tagged {
    pub id: i64,
    pub artist: String,
    pub title: String,
    pub station: String,
    pub at: i64,
}

pub fn init(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS radio_favs (id TEXT PRIMARY KEY, data TEXT NOT NULL, added INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS radio_tags (id INTEGER PRIMARY KEY, artist TEXT NOT NULL, title TEXT NOT NULL, station TEXT NOT NULL, at INTEGER NOT NULL);",
    )?;
    Ok(())
}

const SERVERS: [&str; 3] = ["https://de1.api.radio-browser.info", "https://nl1.api.radio-browser.info", "https://at1.api.radio-browser.info"];

fn get(net: &crate::online::Net, path: &str) -> Result<Value, String> {
    let custom = std::env::var("GLEAM_RADIO_URL").ok();
    let bases: Vec<String> = match custom {
        Some(c) => vec![c],
        None => SERVERS.iter().map(|s| s.to_string()).collect(),
    };
    let mut last = String::new();
    for b in bases {
        match net.get_json(&format!("{b}{path}"), &[]) {
            Ok(Some(v)) => return Ok(v),
            Ok(None) => last = "not found".into(),
            Err(e) => last = e,
        }
    }
    Err(format!("couldn't reach the radio directory ({last})"))
}

fn station(v: &Value) -> Option<Station> {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let url = {
        let r = s("url_resolved");
        if r.is_empty() { s("url") } else { r }
    };
    if url.is_empty() || v["lastcheckok"].as_i64() == Some(0) {
        return None;
    }
    Some(Station {
        id: s("stationuuid"),
        name: s("name").trim().to_string(),
        url,
        favicon: s("favicon"),
        tags: s("tags"),
        country: s("country"),
        codec: s("codec"),
        bitrate: v["bitrate"].as_i64().unwrap_or(0),
        votes: v["votes"].as_i64().unwrap_or(0),
    })
}

/// Stations by words, genre tag or country (best-voted first).
pub fn search(net: &crate::online::Net, text: &str, tag: &str, country: &str) -> Result<Vec<Station>, String> {
    let enc = |x: &str| urlencoding::encode(x).into_owned();
    let mut q = String::from("/json/stations/search?hidebroken=true&order=votes&reverse=true&limit=80");
    if !text.trim().is_empty() {
        q += &format!("&name={}", enc(text.trim()));
    }
    if !tag.trim().is_empty() {
        q += &format!("&tag={}", enc(tag.trim()));
    }
    if !country.trim().is_empty() {
        q += &format!("&countrycode={}", enc(country.trim()));
    }
    let v = get(net, &q)?;
    Ok(v.as_array().map(|a| a.iter().filter_map(station).collect()).unwrap_or_default())
}

/// Tells the directory a station was played (its etiquette asks for this).
pub fn clicked(net: &crate::online::Net, id: &str) {
    let _ = get(net, &format!("/json/url/{id}"));
}

pub fn favorites(db: &Connection) -> Vec<Station> {
    let Ok(mut q) = db.prepare("SELECT data FROM radio_favs ORDER BY added DESC") else { return vec![] };
    q.query_map([], |r| r.get::<_, String>(0)).map(|r| r.flatten().filter_map(|d| serde_json::from_str(&d).ok()).collect()).unwrap_or_default()
}

pub fn set_favorite(db: &Connection, s: &Station, on: bool) -> anyhow::Result<()> {
    if on {
        db.execute("INSERT OR REPLACE INTO radio_favs (id, data, added) VALUES (?1, ?2, strftime('%s','now'))", params![s.id, serde_json::to_string(s)?])?;
    } else {
        db.execute("DELETE FROM radio_favs WHERE id = ?1", params![s.id])?;
    }
    Ok(())
}

/// "Artist - Title" (how most stations send it) -> (artist, title)
pub fn split_title(t: &str) -> (String, String) {
    match t.split_once(" - ") {
        Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
        None => (String::new(), t.trim().to_string()),
    }
}

pub fn tag(db: &Connection, now_playing: &str, station: &str) -> anyhow::Result<()> {
    let (a, t) = split_title(now_playing);
    db.execute("INSERT INTO radio_tags (artist, title, station, at) VALUES (?1, ?2, ?3, strftime('%s','now'))", params![a, t, station])?;
    Ok(())
}

pub fn tags(db: &Connection) -> Vec<Tagged> {
    let Ok(mut q) = db.prepare("SELECT id, artist, title, station, at FROM radio_tags ORDER BY at DESC") else { return vec![] };
    q.query_map([], |r| Ok(Tagged { id: r.get(0)?, artist: r.get(1)?, title: r.get(2)?, station: r.get(3)?, at: r.get(4)? }))
        .map(|r| r.flatten().collect())
        .unwrap_or_default()
}

pub fn untag(db: &Connection, id: i64) {
    let _ = db.execute("DELETE FROM radio_tags WHERE id = ?1", params![id]);
}

// ------------------------------------------------------------ now playing

/// Bumped to stop the current reader.
static GEN: AtomicU64 = AtomicU64::new(0);

/// Reads what a station is playing from its stream (ICY metadata) until
/// stopped, calling `on_title` when it changes.
pub fn watch(url: String, on_title: Arc<dyn Fn(String) + Send + Sync>) {
    let my = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        let agent = ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(10)).build();
        let Ok(resp) = agent.get(&url).set("Icy-MetaData", "1").set("User-Agent", "GleamMediaPlayer").call() else { return };
        let Some(metaint) = resp.header("icy-metaint").and_then(|v| v.trim().parse::<usize>().ok()) else { return };
        let mut r = resp.into_reader();
        let mut skip = vec![0u8; metaint];
        let last = Mutex::new(String::new());
        while GEN.load(Ordering::SeqCst) == my {
            if r.read_exact(&mut skip).is_err() {
                break;
            }
            let mut len = [0u8; 1];
            if r.read_exact(&mut len).is_err() {
                break;
            }
            let n = len[0] as usize * 16;
            if n == 0 {
                continue;
            }
            let mut meta = vec![0u8; n];
            if r.read_exact(&mut meta).is_err() {
                break;
            }
            if let Some(t) = parse_meta(&meta) {
                let mut l = last.lock();
                if *l != t {
                    *l = t.clone();
                    on_title(t);
                }
            }
        }
    });
}

pub fn stop_watch() {
    GEN.fetch_add(1, Ordering::SeqCst);
}

/// "StreamTitle='Daft Punk - Get Lucky';StreamUrl='';" -> "Daft Punk - Get Lucky"
pub fn parse_meta(b: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(b);
    let s = s.trim_end_matches('\0');
    let i = s.find("StreamTitle='")? + 13;
    let rest = &s[i..];
    let e = rest.find("';").unwrap_or(rest.len());
    let t = rest[..e].trim().to_string();
    (!t.is_empty()).then_some(t)
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_now_playing() {
        assert_eq!(super::parse_meta(b"StreamTitle='Daft Punk - Get Lucky';StreamUrl='';\0\0\0").as_deref(), Some("Daft Punk - Get Lucky"));
        assert_eq!(super::parse_meta(b"StreamTitle='';\0"), None);
        assert_eq!(super::split_title("Daft Punk - Get Lucky (Radio Edit)"), ("Daft Punk".into(), "Get Lucky (Radio Edit)".into()));
    }
}
