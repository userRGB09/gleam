//! Song credits: who sang and played each instrument, who wrote and produced
//! it. From MusicBrainz (the recording's and the song's relationships), and
//! editable; edits are kept and win over what's found online.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Credit {
    /// "Vocals", "Guitar", "Drums", "Producer", "Songwriter", ...
    pub role: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Credits {
    pub credits: Vec<Credit>,
    /// "musicbrainz", "edited" or "" (none yet)
    pub source: String,
}

pub fn init(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS credits (track_id INTEGER PRIMARY KEY, data TEXT NOT NULL, source TEXT NOT NULL)")?;
    Ok(())
}

pub fn get(db: &Connection, id: i64) -> Option<Credits> {
    db.query_row("SELECT data, source FROM credits WHERE track_id = ?1", params![id], |r| {
        let d: String = r.get(0)?;
        let s: String = r.get(1)?;
        Ok(Credits { credits: serde_json::from_str(&d).unwrap_or_default(), source: s })
    })
    .ok()
}

pub fn put(db: &Connection, id: i64, c: &Credits) -> anyhow::Result<()> {
    db.execute(
        "INSERT INTO credits (track_id, data, source) VALUES (?1, ?2, ?3) ON CONFLICT(track_id) DO UPDATE SET data = excluded.data, source = excluded.source",
        params![id, serde_json::to_string(&c.credits)?, c.source],
    )?;
    Ok(())
}

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Reads credits from a MusicBrainz recording (and its work).
pub fn from_recording(net: &crate::online::Net, mbid: &str) -> Result<Vec<Credit>, String> {
    let r = net.mb(&format!("recording/{mbid}?inc=artist-credits+artist-rels+work-rels+work-level-rels+recording-level-rels"))?;
    let mut out: Vec<Credit> = Vec::new();
    let mut add = |role: String, name: &str| {
        let c = Credit { role, name: name.to_string() };
        if !name.is_empty() && !out.contains(&c) {
            out.push(c);
        }
    };
    let rels = |v: &Value| v["relations"].as_array().cloned().unwrap_or_default();
    let artist = |rel: &Value| rel["artist"]["name"].as_str().unwrap_or("").to_string();
    for rel in rels(&r) {
        let ty = rel["type"].as_str().unwrap_or("");
        let attrs: Vec<String> = rel["attributes"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let who = artist(&rel);
        match ty {
            "instrument" => {
                let parts: Vec<&String> = attrs.iter().filter(|a| !matches!(a.as_str(), "additional" | "guest" | "solo")).collect();
                if parts.is_empty() {
                    add("Instruments".into(), &who);
                }
                for a in parts {
                    add(title_case(a), &who);
                }
            }
            "vocal" => {
                let kind = attrs.iter().find(|a| a.contains("vocal")).map(|a| title_case(a)).unwrap_or_else(|| "Vocals".into());
                add(kind, &who);
            }
            "performer" | "performing orchestra" => add("Performer".into(), &who),
            "producer" => add("Producer".into(), &who),
            "mix" => add("Mixing".into(), &who),
            "recording" => add("Recording Engineer".into(), &who),
            "engineer" | "audio" | "sound" => add("Engineer".into(), &who),
            "mastering" => add("Mastering".into(), &who),
            "programming" => add("Programming".into(), &who),
            "arranger" | "instrument arranger" | "vocal arranger" | "orchestrator" => add("Arranger".into(), &who),
            "conductor" => add("Conductor".into(), &who),
            "remixer" => add("Remixer".into(), &who),
            "performance" => {
                // the song itself: its writers
                for wr in rels(&rel["work"]) {
                    let wty = wr["type"].as_str().unwrap_or("");
                    let name = artist(&wr);
                    match wty {
                        "composer" => add("Composer".into(), &name),
                        "lyricist" => add("Lyricist".into(), &name),
                        "writer" => add("Songwriter".into(), &name),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    drop(add);
    // the main artist, if nothing else names them
    if out.is_empty() {
        if let Some(a) = r["artist-credit"].as_array() {
            for x in a {
                out.push(Credit { role: "Artist".into(), name: x["name"].as_str().unwrap_or("").to_string() });
            }
        }
    }
    // performers first, then writers, then the people behind the glass
    let rank = |role: &str| match role {
        "Lead Vocals" | "Vocals" => 0,
        "Background Vocals" | "Backing Vocals" | "Other Vocals" => 1,
        "Composer" | "Lyricist" | "Songwriter" => 4,
        "Producer" => 5,
        "Mixing" | "Recording Engineer" | "Engineer" | "Mastering" => 6,
        "Artist" | "Performer" => 0,
        _ => 2,
    };
    out.sort_by_key(|c| rank(&c.role));
    Ok(out)
}

/// Finds the song on MusicBrainz by title and artist (and length).
pub fn find_recording(net: &crate::online::Net, title: &str, artist: &str, secs: f64) -> Result<Option<String>, String> {
    let q = format!("recording:\"{}\" AND artist:\"{}\"", title.replace('"', ""), artist.replace('"', ""));
    let r = net.mb(&format!("recording?query={}&limit=10", urlencoding::encode(&q)))?;
    let best = r["recordings"].as_array().and_then(|a| {
        a.iter()
            .filter(|x| x["score"].as_i64().unwrap_or(0) >= 85)
            .min_by_key(|x| {
                let len = x["length"].as_f64().unwrap_or(0.0) / 1000.0;
                if len > 0.0 && secs > 0.0 { ((len - secs).abs() * 10.0) as i64 } else { 500 }
            })
            .and_then(|x| x["id"].as_str().map(String::from))
    });
    Ok(best)
}
