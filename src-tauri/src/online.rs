//! Online lookups: MusicBrainz (song info), AcoustID (recognising songs by
//! their sound), Cover Art Archive (album covers) and LRCLIB (lyrics).
//!
//! Every request names Gleam and its home page, as MusicBrainz asks, and
//! MusicBrainz gets at most one request per second.

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::Value;
use std::time::{Duration, Instant};

pub const CONTACT: &str = "https://github.com/userRGB09/gleam";

/// The app key Seventh registered with AcoustID, set when Gleam is built.
pub const ACOUSTID_APP_KEY: Option<&str> = option_env!("ACOUSTID_KEY");

pub fn base(var: &str, default: &str) -> String {
    // tests point these at a local stand-in server
    std::env::var(var).unwrap_or_else(|_| default.to_string())
}

pub struct Net {
    agent: ureq::Agent,
    last_mb: Mutex<Instant>,
    last_acoustid: Mutex<Instant>,
    last_other: Mutex<Instant>,
}

impl Default for Net {
    fn default() -> Self {
        Self::new()
    }
}

impl Net {
    pub fn new() -> Net {
        let agent = ureq::AgentBuilder::new()
            .user_agent(&format!("GleamMediaPlayer/{} ( {CONTACT} )", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(30))
            .build();
        let long_ago = Instant::now() - Duration::from_secs(10);
        Net { agent, last_mb: Mutex::new(long_ago), last_acoustid: Mutex::new(long_ago), last_other: Mutex::new(long_ago) }
    }

    fn wait(slot: &Mutex<Instant>, gap: Duration) {
        let mut last = slot.lock();
        let since = last.elapsed();
        if since < gap {
            std::thread::sleep(gap - since);
        }
        *last = Instant::now();
    }

    /// GET a MusicBrainz JSON document (path like "release/ID?inc=...").
    pub fn mb(&self, path: &str) -> Result<Value, String> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let url = format!("{}/ws/2/{path}{sep}fmt=json", base("GLEAM_MB_URL", "https://musicbrainz.org"));
        for attempt in 0..4 {
            Self::wait(&self.last_mb, Duration::from_millis(1100));
            match self.agent.get(&url).call() {
                Ok(r) => return r.into_json::<Value>().map_err(|e| e.to_string()),
                Err(ureq::Error::Status(503, _)) | Err(ureq::Error::Status(429, _)) => {
                    // busy: back off and try again
                    std::thread::sleep(Duration::from_secs(2 << attempt));
                }
                Err(ureq::Error::Status(404, _)) => return Err("not found on MusicBrainz".into()),
                Err(e) => return Err(friendly(e)),
            }
        }
        Err("MusicBrainz is busy right now. Try again in a minute.".into())
    }

    pub fn bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        let r = self.agent.get(url).call().map_err(friendly)?;
        let mut out = Vec::new();
        use std::io::Read;
        r.into_reader().take(20 << 20).read_to_end(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    }

    /// GET any JSON document (Discogs, Genius, ...) at most about twice a
    /// second, with optional extra headers. 404 gives Ok(None).
    pub fn get_json(&self, url: &str, headers: &[(&str, &str)]) -> Result<Option<Value>, String> {
        Self::wait(&self.last_other, Duration::from_millis(600));
        let mut req = self.agent.get(url);
        for (k, v) in headers {
            req = req.set(k, v);
        }
        match req.call() {
            Ok(r) => r.into_json::<Value>().map(Some).map_err(|e| e.to_string()),
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(friendly(e)),
        }
    }

    /// GET a web page as text (at most 8 MB).
    pub fn get_text(&self, url: &str, headers: &[(&str, &str)]) -> Result<String, String> {
        Self::wait(&self.last_other, Duration::from_millis(600));
        let mut req = self.agent.get(url);
        for (k, v) in headers {
            req = req.set(k, v);
        }
        let r = req.call().map_err(friendly)?;
        let mut out = String::new();
        use std::io::Read;
        r.into_reader().take(8 << 20).read_to_string(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    }

    fn json(&self, url: &str) -> Result<Option<Value>, String> {
        match self.agent.get(url).call() {
            Ok(r) => r.into_json::<Value>().map(Some).map_err(|e| e.to_string()),
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(friendly(e)),
        }
    }
}

fn friendly(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("the service answered with error {code}"),
        ureq::Error::Transport(t) => format!("couldn't connect ({})", t.kind()),
    }
}

fn q(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

/// Escapes text for a MusicBrainz (Lucene) search inside quotes.
fn lucene(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "+-&|!(){}[]^\"~*?:\\/".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn credit(v: &Value) -> String {
    v.get("artist-credit")
        .and_then(|a| a.as_array())
        .map(|a| a.iter().map(|c| format!("{}{}", s(c, "name"), s(c, "joinphrase"))).collect::<String>())
        .unwrap_or_default()
}

// ------------------------------------------------------------ MusicBrainz

#[derive(Clone, Debug, Serialize, Default)]
pub struct ReleaseCandidate {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    pub country: String,
    pub format: String,
    pub track_count: i64,
    pub status: String,
    pub kind: String,
    /// 0..100, how well it fits the songs being looked up
    pub score: i64,
    /// how it was found: "search" or "acoustid"
    pub via: String,
}

fn candidate(r: &Value, via: &str) -> ReleaseCandidate {
    let media = r.get("media").and_then(|m| m.as_array()).cloned().unwrap_or_default();
    let mut formats: Vec<String> = media.iter().map(|m| s(m, "format")).filter(|f| !f.is_empty()).collect();
    formats.dedup();
    let track_count = r
        .get("track-count")
        .and_then(|v| v.as_i64())
        .unwrap_or_else(|| media.iter().map(|m| m.get("track-count").and_then(|v| v.as_i64()).unwrap_or(0)).sum());
    ReleaseCandidate {
        id: s(r, "id"),
        title: s(r, "title"),
        artist: credit(r),
        date: s(r, "date"),
        country: s(r, "country"),
        format: if formats.len() > 1 { format!("{}×{}", formats.len(), formats[0]) } else { formats.first().cloned().unwrap_or_default() },
        track_count,
        status: s(r, "status"),
        kind: r.get("release-group").map(|g| s(g, "primary-type")).unwrap_or_default(),
        score: r.get("score").and_then(|v| v.as_i64()).unwrap_or(0),
        via: via.into(),
    }
}

/// Rank: the search score, then matching track count, official albums and
/// CDs/digital over bootlegs and singles, earlier editions first.
fn rank(mut list: Vec<ReleaseCandidate>, tracks: usize) -> Vec<ReleaseCandidate> {
    for c in &mut list {
        let mut sc = c.score as f64;
        if tracks > 0 && c.track_count == tracks as i64 {
            sc += 15.0;
        } else if tracks > 0 && c.track_count < tracks as i64 {
            sc -= 25.0;
        } else if tracks > 0 {
            sc -= ((c.track_count - tracks as i64) as f64 * 3.0).min(20.0);
        }
        if c.status == "Official" {
            sc += 5.0;
        }
        if c.kind == "Album" || c.kind == "EP" {
            sc += 3.0;
        }
        if c.format.contains("Vinyl") || c.format.contains("Cassette") {
            sc -= 2.0;
        }
        c.score = sc.round().clamp(0.0, 100.0) as i64;
    }
    list.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| {
        let ad = if a.date.is_empty() { "9999" } else { &a.date };
        let bd = if b.date.is_empty() { "9999" } else { &b.date };
        ad.cmp(bd)
    }));
    list
}

/// Albums on MusicBrainz that match an album and artist name.
pub fn search_releases(net: &Net, album: &str, artist: &str, tracks: usize) -> Result<Vec<ReleaseCandidate>, String> {
    let mut query = format!("release:\"{}\"", lucene(album));
    if !artist.is_empty() && artist != "Unknown Artist" {
        query += &format!(" AND artist:\"{}\"", lucene(artist));
    }
    let v = net.mb(&format!("release?query={}&limit=10", q(&query)))?;
    let list = v.get("releases").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    Ok(rank(list.iter().map(|r| candidate(r, "search")).collect(), tracks))
}

/// Albums containing a recording that matches a song title, artist and length.
pub fn search_by_song(net: &Net, title: &str, artist: &str, secs: f64) -> Result<Vec<ReleaseCandidate>, String> {
    let mut query = format!("recording:\"{}\"", lucene(title));
    if !artist.is_empty() && artist != "Unknown Artist" {
        query += &format!(" AND artist:\"{}\"", lucene(artist));
    }
    if secs > 0.0 {
        let ms = (secs * 1000.0) as i64;
        query += &format!(" AND dur:[{} TO {}]", ms - 4000, ms + 4000);
    }
    let v = net.mb(&format!("recording?query={}&limit=10", q(&query)))?;
    let mut out = Vec::new();
    for rec in v.get("recordings").and_then(|r| r.as_array()).cloned().unwrap_or_default() {
        let rec_score = rec.get("score").and_then(|v| v.as_i64()).unwrap_or(0);
        for r in rec.get("releases").and_then(|r| r.as_array()).cloned().unwrap_or_default() {
            let mut c = candidate(&r, "search");
            if c.artist.is_empty() {
                c.artist = credit(&rec);
            }
            c.score = rec_score;
            if !out.iter().any(|o: &ReleaseCandidate| o.id == c.id) {
                out.push(c);
            }
        }
    }
    Ok(rank(out, 0))
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ReleaseTrack {
    pub disc: i64,
    pub number: i64,
    pub disc_tracks: i64,
    pub title: String,
    pub artist: String,
    pub recording_id: String,
    pub track_id: String,
    pub length: f64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ReleaseInfo {
    pub id: String,
    pub group_id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: String,
    pub year: i64,
    pub date: String,
    pub genre: String,
    pub discs: i64,
    pub tracks: Vec<ReleaseTrack>,
}

fn top_genre(v: &Value) -> String {
    let mut g: Vec<(i64, String)> = v
        .get("genres")
        .and_then(|g| g.as_array())
        .map(|a| a.iter().map(|x| (x.get("count").and_then(|c| c.as_i64()).unwrap_or(0), s(x, "name"))).collect())
        .unwrap_or_default();
    g.sort_by(|a, b| b.0.cmp(&a.0));
    g.first().map(|x| title_case(&x.1)).unwrap_or_default()
}

/// MusicBrainz genres are lower case ("hip hop"); tags read better as "Hip Hop".
fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) if w.len() > 2 || f.is_ascii_digit() => f.to_uppercase().collect::<String>() + c.as_str(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .replace("R&b", "R&B")
}

/// Everything about one album edition: its songs, year and genre.
pub fn release_info(net: &Net, id: &str) -> Result<ReleaseInfo, String> {
    let v = net.mb(&format!("release/{id}?inc=recordings+artist-credits+release-groups+genres"))?;
    let rg = v.get("release-group").cloned().unwrap_or(Value::Null);
    let date = {
        let first = s(&rg, "first-release-date");
        if first.is_empty() { s(&v, "date") } else { first }
    };
    let mut info = ReleaseInfo {
        id: s(&v, "id"),
        group_id: s(&rg, "id"),
        title: s(&v, "title"),
        artist: credit(&v),
        artist_id: v
            .get("artist-credit")
            .and_then(|a| a.get(0))
            .and_then(|c| c.get("artist"))
            .map(|a| s(a, "id"))
            .unwrap_or_default(),
        year: date.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0),
        date,
        genre: top_genre(&v),
        ..Default::default()
    };
    if info.genre.is_empty() && !info.group_id.is_empty() {
        if let Ok(g) = net.mb(&format!("release-group/{}?inc=genres", info.group_id)) {
            info.genre = top_genre(&g);
        }
    }
    let media = v.get("media").and_then(|m| m.as_array()).cloned().unwrap_or_default();
    info.discs = media.len() as i64;
    for m in &media {
        let disc = m.get("position").and_then(|p| p.as_i64()).unwrap_or(1);
        let tracks = m.get("tracks").and_then(|t| t.as_array()).cloned().unwrap_or_default();
        let n = tracks.len() as i64;
        for t in &tracks {
            let rec = t.get("recording").cloned().unwrap_or(Value::Null);
            let artist = {
                let a = credit(t);
                if a.is_empty() { credit(&rec) } else { a }
            };
            info.tracks.push(ReleaseTrack {
                disc,
                number: t.get("position").and_then(|p| p.as_i64()).unwrap_or(0),
                disc_tracks: n,
                title: s(t, "title"),
                artist: if artist.is_empty() { info.artist.clone() } else { artist },
                recording_id: s(&rec, "id"),
                track_id: s(t, "id"),
                length: t.get("length").and_then(|l| l.as_f64()).unwrap_or(0.0) / 1000.0,
            });
        }
    }
    Ok(info)
}

// ---------------------------------------------------------------- AcoustID

/// Releases containing the recordings AcoustID recognises in these
/// fingerprints, voted on across all the songs looked up. Also returns, for
/// each song, the MusicBrainz recordings it was recognised as.
pub fn acoustid_releases(
    net: &Net,
    user_key: &str,
    songs: &[(String, f64)], // (encoded fingerprint, seconds)
) -> Result<(Vec<ReleaseCandidate>, Vec<Vec<String>>), String> {
    let Some(app) = ACOUSTID_APP_KEY.filter(|k| !k.is_empty()) else {
        return Err("this copy of Gleam was built without an AcoustID key".into());
    };
    let url = format!("{}/v2/lookup", base("GLEAM_ACOUSTID_URL", "https://api.acoustid.org"));
    let mut votes: std::collections::HashMap<String, (ReleaseCandidate, f64)> = Default::default();
    let mut per_song: Vec<Vec<String>> = Vec::new();
    for (fp, secs) in songs {
        let mut recs_here: Vec<String> = Vec::new();
        Net::wait(&net.last_acoustid, Duration::from_millis(350));
        let mut req = net.agent.post(&url).set("Acoustid-App-Key", app);
        if !user_key.is_empty() {
            req = req.set("Acoustid-User-Key", user_key);
        }
        let dur = format!("{}", secs.round() as i64);
        let mut form: Vec<(&str, &str)> = vec![
            ("client", app),
            ("duration", &dur),
            ("fingerprint", fp),
            ("meta", "recordings releases releasegroups"),
        ];
        if !user_key.is_empty() {
            form.push(("user", user_key));
        }
        let v: Value = match req.send_form(&form) {
            Ok(r) => r.into_json().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(code, r)) => {
                let body: Value = r.into_json().unwrap_or(Value::Null);
                let msg = body.get("error").map(|e| s(e, "message")).unwrap_or_default();
                return Err(if msg.is_empty() { format!("AcoustID answered with error {code}") } else { format!("AcoustID: {msg}") });
            }
            Err(e) => return Err(friendly(e)),
        };
        for res in v.get("results").and_then(|r| r.as_array()).cloned().unwrap_or_default() {
            let score = res.get("score").and_then(|s| s.as_f64()).unwrap_or(0.0);
            if score < 0.5 {
                continue;
            }
            for rec in res.get("recordings").and_then(|r| r.as_array()).cloned().unwrap_or_default() {
                let rid = s(&rec, "id");
                if !rid.is_empty() {
                    recs_here.push(rid);
                }
                let artist = rec
                    .get("artists")
                    .and_then(|a| a.as_array())
                    .map(|a| a.iter().map(|x| s(x, "name")).collect::<Vec<_>>().join(", "))
                    .unwrap_or_default();
                // releases may sit on the recording or inside its release groups
                let mut rels: Vec<(Value, String)> = rec
                    .get("releases")
                    .and_then(|r| r.as_array())
                    .map(|a| a.iter().map(|r| (r.clone(), String::new())).collect())
                    .unwrap_or_default();
                for g in rec.get("releasegroups").and_then(|g| g.as_array()).cloned().unwrap_or_default() {
                    for r in g.get("releases").and_then(|r| r.as_array()).cloned().unwrap_or_default() {
                        rels.push((r, s(&g, "type")));
                    }
                }
                for (r, kind) in rels {
                    let id = s(&r, "id");
                    if id.is_empty() {
                        continue;
                    }
                    let e = votes.entry(id.clone()).or_insert_with(|| {
                        let date = r
                            .get("date")
                            .map(|d| {
                                let y = d.get("year").and_then(|y| y.as_i64()).unwrap_or(0);
                                if y > 0 { y.to_string() } else { String::new() }
                            })
                            .unwrap_or_default();
                        (
                            ReleaseCandidate {
                                id,
                                title: s(&r, "title"),
                                artist: artist.clone(),
                                date,
                                country: s(&r, "country"),
                                track_count: r.get("track_count").and_then(|t| t.as_i64()).unwrap_or(0),
                                kind,
                                via: "acoustid".into(),
                                ..Default::default()
                            },
                            0.0,
                        )
                    });
                    e.1 += score;
                }
            }
        }
        per_song.push(recs_here);
    }
    let n = songs.len().max(1) as f64;
    let list: Vec<ReleaseCandidate> = votes
        .into_values()
        .map(|(mut c, v)| {
            c.score = ((v / n) * 100.0).round().min(100.0) as i64;
            c
        })
        .collect();
    Ok((rank(list, songs.len()), per_song))
}

// ------------------------------------------------------------- Cover Art

/// The front cover of an album edition (or of any edition of the album).
pub fn front_cover(net: &Net, release_id: &str, group_id: &str) -> Option<Vec<u8>> {
    let b = base("GLEAM_CAA_URL", "https://coverartarchive.org");
    for url in [
        format!("{b}/release/{release_id}/front-500"),
        format!("{b}/release-group/{group_id}/front-500"),
    ] {
        if url.contains("//front") || url.ends_with("/release-group//front-500") {
            continue;
        }
        if let Ok(data) = net.bytes(&url) {
            if data.len() > 1000 {
                return Some(data);
            }
        }
    }
    None
}

// ----------------------------------------------------------------- LRCLIB

#[derive(Clone, Debug, Serialize, Default)]
pub struct Lyrics {
    /// timed lines ("[00:12.34] ...") when LRCLIB has them
    pub synced: String,
    pub plain: String,
    pub instrumental: bool,
}

pub fn lyrics(net: &Net, title: &str, artist: &str, album: &str, secs: f64) -> Option<Lyrics> {
    let b = base("GLEAM_LRCLIB_URL", "https://lrclib.net");
    let parse = |v: &Value| Lyrics {
        synced: s(v, "syncedLyrics"),
        plain: s(v, "plainLyrics"),
        instrumental: v.get("instrumental").and_then(|i| i.as_bool()).unwrap_or(false),
    };
    let exact = format!(
        "{b}/api/get?track_name={}&artist_name={}&album_name={}&duration={}",
        q(title),
        q(artist),
        q(album),
        secs.round() as i64
    );
    if let Ok(Some(v)) = net.json(&exact) {
        let l = parse(&v);
        if !l.synced.is_empty() || !l.plain.is_empty() || l.instrumental {
            return Some(l);
        }
    }
    // no exact match: search, and take the closest length within 5 seconds
    let url = format!("{b}/api/search?track_name={}&artist_name={}", q(title), q(artist));
    let list = net.json(&url).ok().flatten()?;
    let mut best: Option<(f64, Lyrics)> = None;
    for v in list.as_array().cloned().unwrap_or_default() {
        let d = (v.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0) - secs).abs();
        if d <= 5.0 && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, parse(&v)));
        }
    }
    best.map(|b| b.1)
}
