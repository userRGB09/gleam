//! Song credits: who sang and played each instrument, who wrote, produced,
//! mixed and mastered it.
//!
//! Every credit comes from a music database that people edit by hand from the
//! records' liner notes, never from guesses, and each one keeps a link to the
//! page it came from:
//!
//! 1. MusicBrainz: the recording, the song (work) and the album (release).
//! 2. Discogs: the release's liner-note credits, found through MusicBrainz's
//!    link to it (no account needed), or by search with a Discogs token.
//! 3. Genius: song credits, with a free Genius token in Settings.
//!
//! Edits are kept and win over what's found online.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::online::Net;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Credit {
    /// "Vocals", "Guitar", "Drums", "Producer", "Songwriter", ...
    pub role: String,
    pub name: String,
    /// "MusicBrainz", "Discogs", "Genius" or "" (typed in)
    #[serde(default)]
    pub source: String,
    /// the page the credit is on
    #[serde(default)]
    pub url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Source {
    pub name: String,
    pub url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Credits {
    pub credits: Vec<Credit>,
    /// "auto" (looked up), "edited" or "" (none yet); "musicbrainz" is from
    /// before 1.0.4141 and gets looked up again
    pub source: String,
    #[serde(default)]
    pub sources: Vec<Source>,
}

pub fn init(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS credits (track_id INTEGER PRIMARY KEY, data TEXT NOT NULL, source TEXT NOT NULL)")?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Stored {
    credits: Vec<Credit>,
    #[serde(default)]
    sources: Vec<Source>,
}

pub fn get(db: &Connection, id: i64) -> Option<Credits> {
    db.query_row("SELECT data, source FROM credits WHERE track_id = ?1", params![id], |r| {
        let d: String = r.get(0)?;
        let s: String = r.get(1)?;
        // older rows hold just the list
        let (credits, sources) = match serde_json::from_str::<Stored>(&d) {
            Ok(st) => (st.credits, st.sources),
            Err(_) => (serde_json::from_str(&d).unwrap_or_default(), Vec::new()),
        };
        Ok(Credits { credits, source: s, sources })
    })
    .ok()
}

pub fn put(db: &Connection, id: i64, c: &Credits) -> anyhow::Result<()> {
    let data = serde_json::to_string(&Stored { credits: c.credits.clone(), sources: c.sources.clone() })?;
    db.execute(
        "INSERT INTO credits (track_id, data, source) VALUES (?1, ?2, ?3) ON CONFLICT(track_id) DO UPDATE SET data = excluded.data, source = excluded.source",
        params![id, data, c.source],
    )?;
    Ok(())
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One name for each kind of credit, whichever site it came from.
pub fn normal_role(raw: &str) -> String {
    let r = raw.trim();
    // MusicBrainz: "drums (drum set)", "guitar (electric)": the instrument
    if let Some(i) = r.find(" (") {
        if r.ends_with(')') && !r.contains('[') {
            return normal_role(&r[..i]);
        }
    }
    let low = r.to_lowercase();
    let low = low.trim_end_matches(" by").trim();
    let mapped = match low {
        "written-by" | "written" | "writer" | "songwriter" | "words and music" | "words & music" => "Songwriter",
        "lyrics" | "lyricist" | "words" | "lyrics by" => "Lyricist",
        "music" | "composed" | "composer" | "composed by" => "Composer",
        "producer" | "produced" | "co-producer" => "Producer",
        "executive-producer" | "executive producer" => "Executive Producer",
        "mixed" | "mix" | "mixing" | "mixing engineer" | "mixed by" => "Mixing",
        "mastered" | "mastering" | "mastering engineer" | "lacquer cut" => "Mastering",
        "recorded" | "recording" | "recording engineer" | "engineer" | "audio" | "sound" | "engineer [recording]" => "Engineer",
        "vocals" | "vocal" | "voice" | "lead vocals" | "lead vocal" => "Vocals",
        "backing vocals" | "background vocals" | "background vocal" | "backing vocal" | "chorus" => "Backing Vocals",
        "bass" | "bass guitar" | "electric bass" | "bass [electric]" => "Bass",
        "drums" | "drum set" | "drum kit" | "drums [kit]" => "Drums",
        "guitar" | "electric guitar" | "guitars" => "Guitar",
        "keyboards" | "keyboard" | "keys" => "Keyboards",
        "programmed" | "programming" | "programmer" | "drum programming" => "Programming",
        "arranged" | "arranger" | "arrangement" => "Arranger",
        "remix" | "remixer" | "remixed" => "Remixer",
        "performer" | "featuring" => "Performer",
        _ => "",
    };
    if !mapped.is_empty() {
        return mapped.to_string();
    }
    // Discogs: "Guitar [Lead]" -> "Lead Guitar", "Engineer [Assistant]" -> "Assistant Engineer"
    if let (Some(a), Some(b)) = (r.find('['), r.find(']')) {
        if a < b {
            let base = r[..a].trim();
            let q = r[a + 1..b].trim();
            if q.split_whitespace().count() <= 2 {
                return title_case(&format!("{q} {base}"));
            }
            return title_case(base);
        }
    }
    title_case(r)
}

/// "Brian May (2)" -> "Brian May"; Discogs adds numbers to tell people apart.
fn clean_name(n: &str) -> String {
    let n = n.trim();
    if let Some(i) = n.rfind(" (") {
        if n.ends_with(')') && n[i + 2..n.len() - 1].chars().all(|c| c.is_ascii_digit()) {
            return n[..i].to_string();
        }
    }
    n.to_string()
}

/// Splits Discogs' "Guitar [Lead], Vocals" without breaking "[Lead, Rhythm]".
fn split_roles(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(cur.trim().to_string());
                cur.clear();
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Text in a form two titles can be compared in.
pub fn simple(s: &str) -> String {
    let mut t = s.to_lowercase();
    for cut in [" (feat", " [feat", " feat.", " ft.", " (with ", " - remaster", " (remaster", " - live", " (live"] {
        if let Some(i) = t.find(cut) {
            t.truncate(i);
        }
    }
    t.chars().filter(|c| c.is_alphanumeric()).collect()
}

#[derive(Default)]
struct List {
    out: Vec<Credit>,
}

impl List {
    fn add(&mut self, role: &str, name: &str, source: &str, url: &str) {
        let name = clean_name(name);
        let role = normal_role(role);
        if name.is_empty() || role.is_empty() {
            return;
        }
        let key = (role.to_lowercase(), simple(&name));
        if self.out.iter().any(|c| (c.role.to_lowercase(), simple(&c.name)) == key) {
            return;
        }
        self.out.push(Credit { role, name, source: source.into(), url: url.into() });
    }
}

fn arr(v: &Value, k: &str) -> Vec<Value> {
    v[k].as_array().cloned().unwrap_or_default()
}

fn st(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

/// Reads MusicBrainz artist relationships (on a recording or a release).
fn mb_rels(list: &mut List, rels: &[Value], url: &str) {
    for rel in rels {
        let ty = rel["type"].as_str().unwrap_or("");
        let attrs: Vec<String> = rel["attributes"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        let who = rel["artist"]["name"].as_str().unwrap_or("");
        if who.is_empty() {
            continue;
        }
        match ty {
            "instrument" => {
                let parts: Vec<&String> = attrs.iter().filter(|a| !matches!(a.as_str(), "additional" | "guest" | "solo" | "co")).collect();
                if parts.is_empty() {
                    list.add("Instruments", who, "MusicBrainz", url);
                }
                for a in parts {
                    list.add(a, who, "MusicBrainz", url);
                }
            }
            "vocal" => {
                let kind = attrs.iter().find(|a| a.contains("vocal")).cloned().unwrap_or_else(|| "Vocals".into());
                list.add(&kind, who, "MusicBrainz", url);
            }
            "performer" | "performing orchestra" => list.add("Performer", who, "MusicBrainz", url),
            "producer" => {
                let exec = attrs.iter().any(|a| a == "executive");
                list.add(if exec { "Executive Producer" } else { "Producer" }, who, "MusicBrainz", url)
            }
            "mix" | "mix-DJ" => list.add("Mixing", who, "MusicBrainz", url),
            "recording" | "engineer" | "audio" | "sound" | "balance" => list.add("Engineer", who, "MusicBrainz", url),
            "mastering" => list.add("Mastering", who, "MusicBrainz", url),
            "programming" => list.add("Programming", who, "MusicBrainz", url),
            "arranger" | "instrument arranger" | "vocal arranger" | "orchestrator" => list.add("Arranger", who, "MusicBrainz", url),
            "conductor" => list.add("Conductor", who, "MusicBrainz", url),
            "remixer" => list.add("Remixer", who, "MusicBrainz", url),
            "composer" | "lyricist" | "writer" | "librettist" => list.add(ty, who, "MusicBrainz", url),
            _ => {}
        }
    }
}

/// Everything MusicBrainz knows about a recording, its song and its album.
/// Gives the album's Discogs link too, when MusicBrainz has one.
fn musicbrainz(net: &Net, mbid: &str, list: &mut List, sources: &mut Vec<Source>) -> Result<Option<(String, String)>, String> {
    let r = net.mb(&format!("recording/{mbid}?inc=artist-credits+artist-rels+work-rels+work-level-rels+releases+release-groups"))?;
    let rec_url = format!("https://musicbrainz.org/recording/{mbid}");
    let before = list.out.len();
    mb_rels(list, &arr(&r, "relations"), &rec_url);
    for rel in arr(&r, "relations") {
        if rel["type"] == "performance" {
            let wid = rel["work"]["id"].as_str().unwrap_or("");
            let wurl = format!("https://musicbrainz.org/work/{wid}");
            mb_rels(list, &arr(&rel["work"], "relations"), &wurl);
        }
    }
    if list.out.len() > before {
        sources.push(Source { name: "MusicBrainz recording".into(), url: rec_url.clone() });
    }
    // the album: an official album release, the oldest first
    let mut releases = arr(&r, "releases");
    releases.retain(|x| x["status"].as_str().map(|s| s == "Official").unwrap_or(true));
    releases.sort_by_key(|x| {
        let album = x["release-group"]["primary-type"].as_str() == Some("Album");
        let comp = arr(&x["release-group"], "secondary-types").iter().any(|t| t == "Compilation");
        let date = st(x, "date");
        (if album && !comp { 0 } else { 1 }, if date.is_empty() { "9999".to_string() } else { date })
    });
    let mut discogs = None;
    for rel in releases.iter().take(2) {
        let rid = st(rel, "id");
        let Ok(full) = net.mb(&format!("release/{rid}?inc=artist-rels+url-rels+recordings+release-groups")) else { continue };
        let url = format!("https://musicbrainz.org/release/{rid}");
        let before = list.out.len();
        mb_rels(list, &arr(&full, "relations"), &url);
        if list.out.len() > before {
            sources.push(Source { name: format!("MusicBrainz album: {}", st(&full, "title")), url });
        }
        // where the song sits on the album, for matching Discogs' track list
        let mut position = String::new();
        let mut number = 0usize;
        let mut n = 0usize;
        for m in arr(&full, "media") {
            for t in arr(&m, "tracks") {
                n += 1;
                if t["recording"]["id"].as_str() == Some(mbid) {
                    position = st(&t, "number");
                    number = n;
                }
            }
        }
        let title = st(&r, "title");
        let link = arr(&full, "relations").into_iter().find(|x| x["type"] == "discogs").map(|x| st(&x["url"], "resource"));
        if discogs.is_none() {
            if let Some(l) = link {
                discogs = Some((l, format!("{position}|{number}|{title}")));
            }
        }
    }
    // the album's master on Discogs, if the release itself isn't linked
    if discogs.is_none() {
        if let Some(rg) = releases.first().and_then(|x| x["release-group"]["id"].as_str().map(String::from)) {
            if let Ok(g) = net.mb(&format!("release-group/{rg}?inc=url-rels")) {
                if let Some(l) = arr(&g, "relations").into_iter().find(|x| x["type"] == "discogs").map(|x| st(&x["url"], "resource")) {
                    discogs = Some((l, format!("||{}", st(&r, "title"))));
                }
            }
        }
    }
    // the main artist, if nothing else names them
    if list.out.is_empty() {
        for x in arr(&r, "artist-credit") {
            list.add("Artist", x["name"].as_str().unwrap_or(""), "MusicBrainz", &rec_url);
        }
        sources.push(Source { name: "MusicBrainz recording".into(), url: rec_url });
    }
    Ok(discogs)
}

fn discogs_base() -> String {
    crate::online::base("GLEAM_DISCOGS_URL", "https://api.discogs.com")
}

/// Does a Discogs "tracks" field ("A1, B2", "1 to 4", "") include this track?
fn on_track(tracks: &str, position: &str, number: usize) -> bool {
    let tracks = tracks.trim();
    if tracks.is_empty() {
        return true;
    }
    for part in tracks.split(',') {
        let part = part.trim();
        if let Some((a, b)) = part.split_once(" to ") {
            let (a, b) = (a.trim(), b.trim());
            if let (Ok(x), Ok(y)) = (a.parse::<usize>(), b.parse::<usize>()) {
                if number >= x && number <= y {
                    return true;
                }
            } else if position >= a && position <= b && position.len() == a.len() {
                return true;
            }
        } else if part.eq_ignore_ascii_case(position) || part.parse::<usize>().ok() == Some(number) && number > 0 {
            return true;
        }
    }
    false
}

/// Liner-note credits for one song from a Discogs release (or master) page.
fn discogs(net: &Net, page: &str, hint: &str, token: &str, list: &mut List, sources: &mut Vec<Source>) -> Result<(), String> {
    let auth = format!("Discogs token={token}");
    let headers: Vec<(&str, &str)> = if token.is_empty() { vec![] } else { vec![("Authorization", auth.as_str())] };
    let id_of = |kind: &str| page.split(&format!("/{kind}/")).nth(1).map(|x| x.split(|c: char| !c.is_ascii_digit()).next().unwrap_or("").to_string()).filter(|x| !x.is_empty());
    let release_id = match (id_of("release"), id_of("master")) {
        (Some(r), _) => r,
        (None, Some(m)) => {
            let Some(master) = net.get_json(&format!("{}/masters/{m}", discogs_base()), &headers)? else { return Ok(()) };
            master["main_release"].as_i64().map(|x| x.to_string()).ok_or("no main release")?
        }
        _ => return Ok(()),
    };
    let Some(rel) = net.get_json(&format!("{}/releases/{release_id}", discogs_base()), &headers)? else { return Ok(()) };
    let mut parts = hint.splitn(3, '|');
    let mut position = parts.next().unwrap_or("").to_string();
    let mut number: usize = parts.next().unwrap_or("").parse().unwrap_or(0);
    let title = simple(parts.next().unwrap_or(""));
    let url = rel["uri"].as_str().map(String::from).unwrap_or_else(|| format!("https://www.discogs.com/release/{release_id}"));
    // find the song in Discogs' track list by its title
    let mut n = 0;
    let mut track = Value::Null;
    for t in arr(&rel, "tracklist") {
        if t["type_"].as_str().unwrap_or("track") != "track" {
            continue;
        }
        n += 1;
        if !title.is_empty() && simple(&st(&t, "title")) == title {
            position = st(&t, "position");
            number = n;
            track = t;
            break;
        }
    }
    if track.is_null() && title.is_empty() {
        return Ok(());
    }
    if track.is_null() {
        // not on this release after all: only the whole-album credits are safe
        position = "\u{0}".into();
        number = 0;
    }
    let before = list.out.len();
    let mut take = |people: Vec<Value>, whole: bool| {
        for p in people {
            if !whole && !on_track(&st(&p, "tracks"), &position, number) {
                continue;
            }
            let name = if st(&p, "anv").is_empty() { st(&p, "name") } else { st(&p, "anv") };
            for role in split_roles(&st(&p, "role")) {
                list.add(&role, &name, "Discogs", &url);
            }
        }
    };
    take(arr(&track, "extraartists"), true);
    take(arr(&rel, "extraartists"), false);
    if list.out.len() > before {
        sources.push(Source { name: format!("Discogs: {}", st(&rel, "title")), url });
    }
    Ok(())
}

/// Searches Discogs for the album (needs a Discogs token).
fn discogs_search(net: &Net, title: &str, artist: &str, album: &str, token: &str) -> Result<Option<String>, String> {
    let q = if album.is_empty() { format!("track={}&artist={}", urlencoding::encode(title), urlencoding::encode(artist)) } else { format!("release_title={}&artist={}", urlencoding::encode(album), urlencoding::encode(artist)) };
    let auth = format!("Discogs token={token}");
    let Some(r) = net.get_json(&format!("{}/database/search?{q}&type=release&per_page=5", discogs_base()), &[("Authorization", auth.as_str())])? else { return Ok(None) };
    Ok(arr(&r, "results").first().and_then(|x| x["id"].as_i64()).map(|id| format!("https://www.discogs.com/release/{id}")))
}

/// Song credits from Genius (needs a free Genius API token).
fn genius(net: &Net, title: &str, artist: &str, token: &str, list: &mut List, sources: &mut Vec<Source>) -> Result<(), String> {
    let base = crate::online::base("GLEAM_GENIUS_URL", "https://api.genius.com");
    let auth = format!("Bearer {token}");
    let h = [("Authorization", auth.as_str())];
    let q = urlencoding::encode(&format!("{title} {artist}")).into_owned();
    let Some(r) = net.get_json(&format!("{base}/search?q={q}"), &h)? else { return Ok(()) };
    let (t, a) = (simple(title), simple(artist));
    let hit = arr(&r["response"], "hits").into_iter().map(|h| h["result"].clone()).find(|x| simple(&st(x, "title")) == t && (simple(&st(&x["primary_artist"], "name")).contains(&a) || a.contains(&simple(&st(&x["primary_artist"], "name")))));
    let Some(hit) = hit else { return Ok(()) };
    let id = hit["id"].as_i64().unwrap_or(0);
    let Some(song) = net.get_json(&format!("{base}/songs/{id}?text_format=plain"), &h)? else { return Ok(()) };
    let s = &song["response"]["song"];
    let url = st(s, "url");
    let before = list.out.len();
    for p in arr(s, "producer_artists") {
        list.add("Producer", &st(&p, "name"), "Genius", &url);
    }
    for p in arr(s, "writer_artists") {
        list.add("Songwriter", &st(&p, "name"), "Genius", &url);
    }
    for perf in arr(s, "custom_performances") {
        let label = st(&perf, "label");
        for p in arr(&perf, "artists") {
            list.add(&label, &st(&p, "name"), "Genius", &url);
        }
    }
    if list.out.len() > before {
        sources.push(Source { name: format!("Genius: {}", st(s, "full_title")), url });
    }
    Ok(())
}

/// Finds the song on MusicBrainz by title and artist (and length), trying a
/// strict search first and a looser one after.
pub fn find_recording(net: &Net, title: &str, artist: &str, secs: f64) -> Result<Option<String>, String> {
    let clean = |s: &str| s.replace(['"', '\\'], "");
    let bare_title = {
        let mut t = title.to_string();
        for cut in [" (feat", " [feat", " feat.", " ft.", " - Remaster", " (Remaster"] {
            if let Some(i) = t.find(cut) {
                t.truncate(i);
            }
        }
        t
    };
    let first_artist = artist.split([',', '&']).next().unwrap_or(artist).split(" feat").next().unwrap_or(artist).trim().to_string();
    let queries = [
        format!("recording:\"{}\" AND artist:\"{}\"", clean(title), clean(artist)),
        format!("recording:\"{}\" AND artist:\"{}\"", clean(&bare_title), clean(&first_artist)),
    ];
    let want = simple(&bare_title);
    for q in queries {
        let r = net.mb(&format!("recording?query={}&limit=25", urlencoding::encode(&q)))?;
        let best = arr(&r, "recordings")
            .into_iter()
            .filter(|x| x["score"].as_i64().unwrap_or(0) >= 70 && simple(&st(x, "title")) == want)
            .min_by_key(|x| {
                let len = x["length"].as_f64().unwrap_or(0.0) / 1000.0;
                let off = if len > 0.0 && secs > 0.0 { ((len - secs).abs() * 10.0) as i64 } else { 300 };
                // songs with credits on them win ties
                off - (arr(x, "releases").len() as i64).min(20)
            })
            .and_then(|x| x["id"].as_str().map(String::from));
        if best.is_some() {
            return Ok(best);
        }
    }
    Ok(None)
}

pub struct Lookup<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub secs: f64,
    pub mbid: Option<String>,
    pub discogs_token: &'a str,
    pub genius_token: &'a str,
}

/// Every credit the music databases have for a song.
pub fn lookup(net: &Net, l: Lookup) -> Result<Credits, String> {
    let mut list = List::default();
    let mut sources = Vec::new();
    let mut errors = Vec::new();
    let mbid = match l.mbid {
        Some(m) => Some(m),
        None => find_recording(net, l.title, l.artist, l.secs).unwrap_or_else(|e| {
            errors.push(e);
            None
        }),
    };
    let mut dc = None;
    if let Some(m) = &mbid {
        match musicbrainz(net, m, &mut list, &mut sources) {
            Ok(d) => dc = d,
            Err(e) => errors.push(e),
        }
    }
    if dc.is_none() && !l.discogs_token.is_empty() {
        if let Ok(Some(page)) = discogs_search(net, l.title, l.artist, l.album, l.discogs_token) {
            dc = Some((page, format!("||{}", l.title)));
        }
    }
    if let Some((page, hint)) = dc {
        let hint = if hint.ends_with('|') { format!("{hint}{}", l.title) } else { hint };
        if let Err(e) = discogs(net, &page, &hint, l.discogs_token, &mut list, &mut sources) {
            errors.push(format!("Discogs: {e}"));
        }
    }
    if !l.genius_token.is_empty() {
        if let Err(e) = genius(net, l.title, l.artist, l.genius_token, &mut list, &mut sources) {
            errors.push(format!("Genius: {e}"));
        }
    }
    if list.out.is_empty() && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    let mut out = list.out;
    // only the bare artist name: say nothing rather than a non-credit
    if out.iter().all(|c| c.role == "Artist") && sources.len() <= 1 {
        out.retain(|c| c.role == "Artist");
    }
    // performers first, then writers, then the people behind the glass
    let rank = |role: &str| match role {
        "Vocals" | "Lead Vocals" | "Artist" | "Performer" => 0,
        "Backing Vocals" | "Other Vocals" => 1,
        "Songwriter" | "Composer" | "Lyricist" => 4,
        "Producer" | "Executive Producer" => 5,
        "Mixing" | "Engineer" | "Mastering" | "Assistant Engineer" => 6,
        _ => 2,
    };
    out.sort_by_key(|c| rank(&c.role));
    Ok(Credits { credits: out, source: "auto".into(), sources })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_and_names_read_cleanly() {
        assert_eq!(normal_role("Written-By"), "Songwriter");
        assert_eq!(normal_role("Guitar [Lead]"), "Lead Guitar");
        assert_eq!(normal_role("Mixed By"), "Mixing");
        assert_eq!(normal_role("bass guitar"), "Bass");
        assert_eq!(normal_role("drums (drum set)"), "Drums");
        assert_eq!(normal_role("Lead vocals"), "Vocals");
        assert_eq!(clean_name("Brian May (2)"), "Brian May");
        assert_eq!(clean_name("Sly & Robbie (Band)"), "Sly & Robbie (Band)");
        assert_eq!(split_roles("Guitar [Lead, Rhythm], Vocals"), vec!["Guitar [Lead, Rhythm]", "Vocals"]);
        assert!(on_track("A1, B2", "B2", 7));
        assert!(on_track("A1 to A4", "A3", 3));
        assert!(on_track("1 to 4", "", 3));
        assert!(!on_track("1 to 4", "", 6));
        assert!(on_track("", "", 0));
        assert_eq!(simple("Bohemian Rhapsody - Remastered 2011"), "bohemianrhapsody");
        assert_eq!(simple("Yellow (feat. X)"), "yellow");
    }
}

#[cfg(test)]
mod live {
    /// Runs against /tmp/credmock/srv.py when GLEAM_CREDITS_MOCK is set.
    #[test]
    fn finds_credits_from_every_source() {
        if std::env::var("GLEAM_CREDITS_MOCK").is_err() {
            return;
        }
        std::env::set_var("GLEAM_MB_URL", "http://127.0.0.1:8765");
        std::env::set_var("GLEAM_DISCOGS_URL", "http://127.0.0.1:8765");
        let net = crate::online::Net::new();
        let c = super::lookup(&net, super::Lookup { title: "Night Drive", artist: "The Lanterns", album: "", secs: 201.0, mbid: None, discogs_token: "", genius_token: "" }).unwrap();
        let got: Vec<String> = c.credits.iter().map(|x| format!("{}={}@{}", x.role, x.name, x.source)).collect();
        eprintln!("{got:#?}\n{:#?}", c.sources);
        for want in ["Vocals=Mia Lo@MusicBrainz", "Bass=Ana Ruiz@MusicBrainz", "Composer=Mia Lo@MusicBrainz", "Lyricist=Sam Hart@MusicBrainz", "Producer=Dee Park@MusicBrainz", "Drums=Rob Gale@Discogs", "Percussion=Rob Gale@Discogs", "Mixing=Lee Fox@Discogs", "Backing Vocals=Pia Kay@Discogs"] {
            assert!(got.contains(&want.to_string()), "missing {want}");
        }
        assert!(!got.iter().any(|g| g.contains("Kit Wu") || g.contains("Joy Tam")), "credits from other tracks leaked in");
    }
}
