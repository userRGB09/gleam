//! Playlists: your own lists (in any order, with a transition saved for each
//! change from one song to the next), and smart playlists that fill
//! themselves from rules.

use crate::db::{self, Analysis, Track};
use crate::mixplan::PairSetting;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub fn init(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS playlists (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'normal',
            rules TEXT NOT NULL DEFAULT '',
            created INTEGER NOT NULL DEFAULT 0,
            sort INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS playlist_items (
            playlist_id INTEGER NOT NULL,
            pos INTEGER NOT NULL,
            track_id INTEGER NOT NULL,
            mix TEXT NOT NULL DEFAULT ''
         );
         CREATE INDEX IF NOT EXISTS pli ON playlist_items(playlist_id, pos);",
    )?;
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    /// "normal" or "smart"
    pub kind: String,
    pub rules: Option<Rules>,
    pub count: usize,
    pub duration: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Rules {
    /// "all" or "any"
    pub r#match: String,
    pub rules: Vec<Rule>,
    /// 0 = no limit
    pub limit: usize,
    /// "random", "plays", "rating", "added", "title", "artist"
    pub order: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Rule {
    /// genre, artist, album, title, year, rating, plays, bpm, key, energy,
    /// added_days, played_days, format
    pub field: String,
    /// is, is_not, contains, gt, lt
    pub op: String,
    pub value: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub pos: i64,
    pub track_id: i64,
    /// the transition into this song from the one before
    pub mix: PairSetting,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn create(
    db: &Connection,
    name: &str,
    kind: &str,
    rules: Option<&Rules>,
) -> anyhow::Result<i64> {
    let sort: i64 = db.query_row(
        "SELECT COALESCE(MAX(sort), 0) + 1 FROM playlists",
        [],
        |r| r.get(0),
    )?;
    db.execute(
        "INSERT INTO playlists (name, kind, rules, created, sort) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            name,
            kind,
            rules
                .map(|r| serde_json::to_string(r).unwrap_or_default())
                .unwrap_or_default(),
            now(),
            sort
        ],
    )?;
    Ok(db.last_insert_rowid())
}

pub fn rename(db: &Connection, id: i64, name: &str) -> anyhow::Result<()> {
    db.execute(
        "UPDATE playlists SET name = ?2 WHERE id = ?1",
        params![id, name],
    )?;
    Ok(())
}

pub fn set_rules(db: &Connection, id: i64, rules: &Rules) -> anyhow::Result<()> {
    db.execute(
        "UPDATE playlists SET rules = ?2 WHERE id = ?1",
        params![id, serde_json::to_string(rules)?],
    )?;
    Ok(())
}

pub fn delete(db: &Connection, id: i64) -> anyhow::Result<()> {
    db.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])?;
    db.execute("DELETE FROM playlists WHERE id = ?1", [id])?;
    Ok(())
}

fn row(db: &Connection, id: i64) -> Option<(String, String, Option<Rules>)> {
    db.query_row(
        "SELECT name, kind, rules FROM playlists WHERE id = ?1",
        [id],
        |r| {
            let rules: String = r.get(2)?;
            Ok((r.get(0)?, r.get(1)?, serde_json::from_str(&rules).ok()))
        },
    )
    .optional()
    .ok()
    .flatten()
}

pub fn list(
    db: &Connection,
    tracks: &[Track],
    analysis: &std::collections::HashMap<String, Analysis>,
) -> Vec<Playlist> {
    let mut out = Vec::new();
    let Ok(mut st) = db.prepare("SELECT id, name, kind, rules FROM playlists ORDER BY sort, id")
    else {
        return out;
    };
    let rows: Vec<(i64, String, String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map(|it| it.filter_map(Result::ok).collect())
        .unwrap_or_default();
    for (id, name, kind, rules) in rows {
        let ids = track_ids(db, id, tracks, analysis);
        let dur = ids
            .iter()
            .filter_map(|i| tracks.iter().find(|t| t.id == *i))
            .map(|t| t.duration)
            .sum();
        out.push(Playlist {
            id,
            name,
            kind,
            rules: serde_json::from_str(&rules).ok(),
            count: ids.len(),
            duration: dur,
        });
    }
    out
}

/// Songs of a playlist in order (smart playlists are worked out now).
pub fn track_ids(
    db: &Connection,
    id: i64,
    tracks: &[Track],
    analysis: &std::collections::HashMap<String, Analysis>,
) -> Vec<i64> {
    match row(db, id) {
        Some((_, kind, Some(rules))) if kind == "smart" => evaluate(&rules, tracks, analysis),
        Some(_) => items(db, id).into_iter().map(|i| i.track_id).collect(),
        None => Vec::new(),
    }
}

pub fn items(db: &Connection, id: i64) -> Vec<Item> {
    let Ok(mut st) = db.prepare(
        "SELECT pos, track_id, mix FROM playlist_items WHERE playlist_id = ?1 ORDER BY pos",
    ) else {
        return Vec::new();
    };
    st.query_map([id], |r| {
        let mix: String = r.get(2)?;
        Ok(Item {
            pos: r.get(0)?,
            track_id: r.get(1)?,
            mix: serde_json::from_str(&mix).unwrap_or_default(),
        })
    })
    .map(|it| it.filter_map(Result::ok).collect())
    .unwrap_or_default()
}

/// A transition belongs to a pair of songs: after the order changes, keep
/// it only where the same song still comes right before.
fn keep_pairs(old: &[(i64, PairSetting)], new: &mut [(i64, PairSetting)]) {
    let prev_of =
        |list: &[(i64, PairSetting)], k: usize| if k == 0 { None } else { Some(list[k - 1].0) };
    for k in 0..new.len() {
        let id = new[k].0;
        let was = old
            .iter()
            .position(|o| o.0 == id)
            .and_then(|j| prev_of(old, j));
        if was != prev_of(new, k) {
            new[k].1 = PairSetting::default();
        }
    }
}

/// Writes the whole list (in order) back.
fn store(db: &Connection, id: i64, list: &[(i64, PairSetting)]) -> anyhow::Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", [id])?;
    for (pos, (tid, mix)) in list.iter().enumerate() {
        let m = if *mix == PairSetting::default() {
            String::new()
        } else {
            serde_json::to_string(mix)?
        };
        tx.execute(
            "INSERT INTO playlist_items (playlist_id, pos, track_id, mix) VALUES (?1, ?2, ?3, ?4)",
            params![id, pos as i64, tid, m],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn current(db: &Connection, id: i64) -> Vec<(i64, PairSetting)> {
    items(db, id)
        .into_iter()
        .map(|i| (i.track_id, i.mix))
        .collect()
}

pub fn add(db: &Connection, id: i64, track_ids: &[i64], at: Option<usize>) -> anyhow::Result<()> {
    let old = current(db, id);
    let mut list = old.clone();
    let at = at.unwrap_or(list.len()).min(list.len());
    for (k, t) in track_ids.iter().enumerate() {
        list.insert(at + k, (*t, PairSetting::default()));
    }
    keep_pairs(&old, &mut list);
    store(db, id, &list)
}

pub fn remove(db: &Connection, id: i64, positions: &[usize]) -> anyhow::Result<()> {
    let old = current(db, id);
    let mut list: Vec<(i64, PairSetting)> = old
        .iter()
        .cloned()
        .enumerate()
        .filter(|(i, _)| !positions.contains(i))
        .map(|x| x.1)
        .collect();
    keep_pairs(&old, &mut list);
    store(db, id, &list)
}

/// Moves the songs at `positions` so they sit together at `to` (a position
/// in the list as it was).
pub fn reorder(db: &Connection, id: i64, positions: &[usize], to: usize) -> anyhow::Result<()> {
    let old = current(db, id);
    let moving: Vec<(i64, PairSetting)> = positions
        .iter()
        .filter_map(|&p| old.get(p).cloned())
        .collect();
    let before = positions.iter().filter(|&&p| p < to).count();
    let mut rest: Vec<(i64, PairSetting)> = old
        .iter()
        .cloned()
        .enumerate()
        .filter(|(i, _)| !positions.contains(i))
        .map(|x| x.1)
        .collect();
    let at = to.saturating_sub(before).min(rest.len());
    for (k, m) in moving.into_iter().enumerate() {
        rest.insert(at + k, m);
    }
    keep_pairs(&old, &mut rest);
    store(db, id, &rest)
}

pub fn set_order(db: &Connection, id: i64, ids: &[i64]) -> anyhow::Result<()> {
    let old = current(db, id);
    let mut list: Vec<(i64, PairSetting)> = ids
        .iter()
        .map(|t| {
            (
                *t,
                old.iter()
                    .find(|o| o.0 == *t)
                    .map(|o| o.1.clone())
                    .unwrap_or_default(),
            )
        })
        .collect();
    keep_pairs(&old, &mut list);
    store(db, id, &list)
}

pub fn set_mix(db: &Connection, id: i64, pos: usize, mix: &PairSetting) -> anyhow::Result<()> {
    let m = serde_json::to_string(mix)?;
    db.execute(
        "UPDATE playlist_items SET mix = ?3 WHERE playlist_id = ?1 AND pos = ?2",
        params![id, pos as i64, m],
    )?;
    Ok(())
}

pub fn name(db: &Connection, id: i64) -> Option<String> {
    row(db, id).map(|r| r.0)
}

// -------------------------------------------------------- smart playlists

fn matches(rule: &Rule, t: &Track, a: Option<&Analysis>) -> bool {
    let now = now();
    let text = |v: &str| -> bool {
        let v = v.to_lowercase();
        let want = rule.value.to_lowercase();
        match rule.op.as_str() {
            "is" => v == want,
            "is_not" => v != want,
            "not_contains" => !v.contains(&want),
            _ => v.contains(&want),
        }
    };
    let num = |v: f64| -> bool {
        let parts: Vec<f64> = rule
            .value
            .split(['-', ','])
            .filter_map(|x| x.trim().parse().ok())
            .collect();
        let Some(&want) = parts.first() else {
            return false;
        };
        match rule.op.as_str() {
            "gt" => v > want,
            "lt" => v < want,
            "is_not" => (v - want).abs() > 1e-9,
            "between" => parts.len() == 2 && v >= parts[0] && v <= parts[1],
            _ => (v - want).abs() < 1e-9,
        }
    };
    match rule.field.as_str() {
        "genre" => text(&t.genre),
        "artist" => text(&t.artist) || text(&t.album_artist),
        "album" => text(&t.album),
        "title" => text(&t.title),
        "format" => text(&t.format),
        "key" => a.is_some_and(|a| text(&a.key)),
        "year" => num(t.year as f64),
        "rating" => num(t.rating as f64),
        "plays" => num(t.plays as f64),
        "skips" => num(t.skips as f64),
        "bpm" => a.is_some_and(|a| num(a.bpm)),
        "energy" => a.is_some_and(|a| num(a.energy as f64)),
        "added_days" => num(((now - t.added) / 86400) as f64),
        "played_days" => t.last_played > 0 && num(((now - t.last_played) / 86400) as f64),
        "length" => num(t.duration / 60.0),
        "video" => VIDEO_IDS.lock().as_ref().is_some_and(|v| v.contains(&t.id)) == (rule.value != "0"),
        _ => false,
    }
}

pub fn evaluate(
    r: &Rules,
    tracks: &[Track],
    analysis: &std::collections::HashMap<String, Analysis>,
) -> Vec<i64> {
    let any = r.r#match == "any";
    let mut out: Vec<&Track> = tracks
        .iter()
        .filter(|t| {
            let a = analysis.get(&t.path);
            if r.rules.is_empty() {
                return true;
            }
            if any {
                r.rules.iter().any(|x| matches(x, t, a))
            } else {
                r.rules.iter().all(|x| matches(x, t, a))
            }
        })
        .collect();
    match r.order.as_str() {
        "plays" => out.sort_by(|a, b| b.plays.cmp(&a.plays)),
        "rating" => out.sort_by(|a, b| b.rating.cmp(&a.rating).then(b.plays.cmp(&a.plays))),
        "added" => out.sort_by(|a, b| b.added.cmp(&a.added)),
        "played" => out.sort_by(|a, b| b.last_played.cmp(&a.last_played)),
        "year" => out.sort_by(|a, b| a.year.cmp(&b.year).then(a.artist.to_lowercase().cmp(&b.artist.to_lowercase()))),
        "title" => out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase())),
        "artist" => out.sort_by(|a, b| {
            a.artist
                .to_lowercase()
                .cmp(&b.artist.to_lowercase())
                .then(a.album.cmp(&b.album))
                .then(a.track.cmp(&b.track))
        }),
        "random" => {
            use rand::seq::SliceRandom;
            out.shuffle(&mut rand::thread_rng());
        }
        _ => {}
    }
    if r.limit > 0 {
        out.truncate(r.limit);
    }
    out.into_iter().map(|t| t.id).collect()
}

/// Songs with a music video (a linked YouTube video or a video file), for
/// the "video" rule; kept up to date by the app.
pub static VIDEO_IDS: parking_lot::Mutex<Option<std::collections::HashSet<i64>>> = parking_lot::Mutex::new(None);

/// The smart playlists every library starts with, like iTunes' (made once;
/// delete one and it stays deleted).
pub fn seed_defaults(db: &Connection) -> anyhow::Result<usize> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS gleam_meta (k TEXT PRIMARY KEY, v TEXT NOT NULL)")?;
    let done: Option<String> = db.query_row("SELECT v FROM gleam_meta WHERE k = 'default_lists'", [], |r| r.get(0)).ok();
    if done.is_some() {
        return Ok(0);
    }
    let r = |field: &str, op: &str, value: &str| Rule { field: field.into(), op: op.into(), value: value.into() };
    let rules = |m: Vec<Rule>, limit: usize, order: &str| Rules { r#match: "all".into(), rules: m, limit, order: order.into() };
    let mut lists: Vec<(String, Rules)> = Vec::new();
    for d in [1950, 1960, 1970, 1980, 1990, 2000, 2010, 2020] {
        let name = if d < 2000 { format!("{}s Music", d % 100) } else { format!("{d}s Music") };
        lists.push((name, rules(vec![r("year", "between", &format!("{d}-{}", d + 9))], 0, "year")));
    }
    lists.push(("Classical Music".into(), rules(vec![r("genre", "contains", "classical")], 0, "artist")));
    lists.push(("Music Videos".into(), rules(vec![r("video", "is", "1")], 0, "artist")));
    lists.push(("My Top Rated".into(), rules(vec![r("rating", "gt", "3")], 0, "rating")));
    lists.push(("Recently Played".into(), rules(vec![r("played_days", "lt", "14")], 50, "played")));
    lists.push(("Top 25 Most Played".into(), rules(vec![r("plays", "gt", "0")], 25, "plays")));
    lists.push(("Never Played".into(), rules(vec![r("plays", "is", "0")], 0, "added")));
    lists.push(("Loved but Forgotten".into(), rules(vec![r("rating", "gt", "3"), r("played_days", "gt", "90")], 50, "random")));
    lists.push(("Short Songs".into(), rules(vec![r("length", "lt", "2.5")], 0, "artist")));
    lists.push(("Long Songs".into(), rules(vec![r("length", "gt", "8")], 0, "artist")));
    let have: Vec<String> = {
        let mut q = db.prepare("SELECT name FROM playlists")?;
        let names = q.query_map([], |r| r.get::<_, String>(0))?.flatten().collect();
        names
    };
    let mut made = 0;
    for (name, rl) in lists {
        if !have.iter().any(|h| h.eq_ignore_ascii_case(&name)) {
            create(db, &name, "smart", Some(&rl))?;
            made += 1;
        }
    }
    db.execute("INSERT OR REPLACE INTO gleam_meta (k, v) VALUES ('default_lists', '1')", [])?;
    Ok(made)
}

/// The ready-made smart playlists offered when making a new one.
pub fn templates() -> Vec<(String, Rules)> {
    templates_base()
}

fn templates_base() -> Vec<(String, Rules)> {
    let r = |field: &str, op: &str, value: &str| Rule {
        field: field.into(),
        op: op.into(),
        value: value.into(),
    };
    vec![
        (
            "Top 25 Most Played".into(),
            Rules {
                r#match: "all".into(),
                rules: vec![r("plays", "gt", "0")],
                limit: 25,
                order: "plays".into(),
            },
        ),
        (
            "Recently Added".into(),
            Rules {
                r#match: "all".into(),
                rules: vec![r("added_days", "lt", "30")],
                limit: 0,
                order: "added".into(),
            },
        ),
        (
            "Five Stars".into(),
            Rules {
                r#match: "all".into(),
                rules: vec![r("rating", "is", "5")],
                limit: 0,
                order: "artist".into(),
            },
        ),
        (
            "Not Played in a While".into(),
            Rules {
                r#match: "all".into(),
                rules: vec![r("plays", "gt", "2"), r("played_days", "gt", "60")],
                limit: 50,
                order: "random".into(),
            },
        ),
        (
            "Never Played".into(),
            Rules {
                r#match: "all".into(),
                rules: vec![r("plays", "is", "0")],
                limit: 100,
                order: "random".into(),
            },
        ),
        (
            "Workout (125+ BPM)".into(),
            Rules {
                r#match: "all".into(),
                rules: vec![r("bpm", "gt", "124"), r("energy", "gt", "55")],
                limit: 60,
                order: "random".into(),
            },
        ),
        (
            "Chill (under 100 BPM)".into(),
            Rules {
                r#match: "all".into(),
                rules: vec![r("bpm", "lt", "100"), r("energy", "lt", "50")],
                limit: 60,
                order: "random".into(),
            },
        ),
    ]
}

/// For Mix: everything needed to plan each transition in a playlist.
pub fn mix_queue(
    db: &Connection,
    id: i64,
    tracks: &[Track],
    analysis: &std::collections::HashMap<String, Analysis>,
) -> Vec<crate::player::QueueItem> {
    let ids = track_ids(db, id, tracks, analysis);
    let settings: Vec<PairSetting> = match row(db, id) {
        Some((_, kind, _)) if kind == "smart" => vec![PairSetting::default(); ids.len()],
        _ => items(db, id).into_iter().map(|i| i.mix).collect(),
    };
    let find = |tid: i64| tracks.iter().find(|t| t.id == tid);
    // the close readings made so far, for transitions on the phrase
    for tid in &ids {
        if let Some(t) = find(*tid) {
            let _ = crate::djgrid::load(db, &t.path);
        }
    }
    let mut out = Vec::new();
    for (k, tid) in ids.iter().enumerate() {
        let Some(t) = find(*tid) else { continue };
        let mix = if k == 0 {
            None
        } else {
            find(ids[k - 1]).map(|prev| {
                crate::mixplan::plan(
                    prev,
                    analysis.get(&prev.path),
                    t,
                    analysis.get(&t.path),
                    settings.get(k).unwrap_or(&PairSetting::default()),
                )
            })
        };
        out.push(crate::player::QueueItem {
            id: t.id,
            path: t.path.clone(),
            duration: t.duration,
            mix,
        });
    }
    out
}

pub fn get_analysis_map(
    db: &Connection,
    tracks: &[Track],
) -> std::collections::HashMap<String, Analysis> {
    tracks
        .iter()
        .filter_map(|t| {
            db::get_analysis(db, &t.path, (t.duration * 1000.0) as i64).map(|a| (t.path.clone(), a))
        })
        .collect()
}
