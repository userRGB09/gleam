//! Finding a song's music video on YouTube: the official one when there is
//! one (the artist's channel or VEVO, "Official Video"), otherwise the
//! best-liked, most-watched real music video, never a cover, reaction,
//! lyric or audio-only upload if a real video exists.
//!
//! Gleam offers three to choose from, with the channel, title, views, date,
//! likes and thumbnail, and links the one you pick (YouTube's own player
//! plays it; Gleam doesn't download YouTube videos).
//!
//! Numbers come from YouTube's own pages; likes from YouTube's watch page
//! or, when it hides them, the Return YouTube Dislike API's copy.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub title: String,
    pub channel: String,
    /// the channel is the artist's own (YouTube's music-note badge, or VEVO)
    pub official: bool,
    pub views: u64,
    /// "2009-10-25", or YouTube's "14 years ago" when the date isn't known
    pub date: String,
    pub likes: Option<u64>,
    /// "4:12"
    pub length: String,
    pub thumb: String,
    #[serde(default)]
    pub score: f32,
}

pub fn init(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS video_suggest (track_id INTEGER PRIMARY KEY, data TEXT NOT NULL, state TEXT NOT NULL, at INTEGER NOT NULL);",
    )?;
    Ok(())
}

/// "new" (waiting for you), "chosen", "none" (no video, or you said none).
pub fn store(db: &Connection, track: i64, c: &[Candidate], state: &str) {
    let _ = db.execute(
        "INSERT INTO video_suggest (track_id, data, state, at) VALUES (?1, ?2, ?3, strftime('%s','now'))
         ON CONFLICT(track_id) DO UPDATE SET data = excluded.data, state = excluded.state, at = excluded.at",
        params![track, serde_json::to_string(c).unwrap_or_default(), state],
    );
}

pub fn set_state(db: &Connection, track: i64, state: &str) {
    let _ = db.execute("UPDATE video_suggest SET state = ?2 WHERE track_id = ?1", params![track, state]);
}

pub fn waiting(db: &Connection) -> Vec<(i64, Vec<Candidate>)> {
    let Ok(mut q) = db.prepare("SELECT track_id, data FROM video_suggest WHERE state = 'new' ORDER BY at") else { return vec![] };
    q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map(|rows| rows.flatten().map(|(id, d)| (id, serde_json::from_str(&d).unwrap_or_default())).collect())
        .unwrap_or_default()
}

/// Songs to look for: added since `since`, no video linked, not looked for.
pub fn todo(db: &Connection, since: i64, limit: usize) -> Vec<i64> {
    let Ok(mut q) = db.prepare(
        "SELECT id FROM tracks WHERE added >= ?1 AND id NOT IN (SELECT track_id FROM song_youtube) AND id NOT IN (SELECT track_id FROM video_suggest) ORDER BY added DESC LIMIT ?2",
    ) else {
        return vec![];
    };
    q.query_map(params![since, limit as i64], |r| r.get(0)).map(|r| r.flatten().collect()).unwrap_or_default()
}

fn simple(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// "1,234,567 views" / "1.2M views" / "No views" -> 1234567
pub fn parse_count(s: &str) -> u64 {
    let t = s.to_lowercase().replace(',', "");
    let num: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let v: f64 = num.parse().unwrap_or(0.0);
    let rest = t[num.len()..].trim_start();
    let mul = if rest.starts_with('k') {
        1e3
    } else if rest.starts_with('m') {
        1e6
    } else if rest.starts_with('b') {
        1e9
    } else {
        1.0
    };
    (v * mul) as u64
}

fn text(v: &Value) -> String {
    if let Some(s) = v["simpleText"].as_str() {
        return s.to_string();
    }
    v["runs"].as_array().map(|r| r.iter().filter_map(|x| x["text"].as_str()).collect::<String>()).unwrap_or_default()
}

/// The JSON a YouTube page carries in `var ytInitialData = {...};`.
pub fn initial_data(html: &str) -> Option<Value> {
    for key in ["var ytInitialData = ", "window[\"ytInitialData\"] = ", "ytInitialData = "] {
        if let Some(i) = html.find(key) {
            let rest = &html[i + key.len()..];
            // the object ends where the script statement does
            let end = rest.find(";</script>").or_else(|| rest.find("};\n").map(|e| e + 1))?;
            if let Ok(v) = serde_json::from_str::<Value>(rest[..end].trim_end_matches(';')) {
                return Some(v);
            }
        }
    }
    None
}

fn walk<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            if let Some(r) = m.get("videoRenderer") {
                out.push(r);
            }
            for x in m.values() {
                walk(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        _ => {}
    }
}

/// The videos on a search results page.
pub fn results(data: &Value) -> Vec<Candidate> {
    let mut found = Vec::new();
    walk(data, &mut found);
    found
        .into_iter()
        .filter_map(|r| {
            let id = r["videoId"].as_str()?.to_string();
            let badges = r["ownerBadges"].to_string();
            Some(Candidate {
                title: text(&r["title"]),
                channel: text(&r["ownerText"]),
                official: badges.contains("VERIFIED_ARTIST") || badges.contains("Official Artist Channel"),
                views: parse_count(&text(&r["viewCountText"])),
                date: text(&r["publishedTimeText"]),
                likes: None,
                length: text(&r["lengthText"]),
                thumb: format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
                id,
                score: 0.0,
            })
        })
        .collect()
}

fn secs_of(len: &str) -> f64 {
    len.split(':').fold(0.0, |a, p| a * 60.0 + p.trim().parse::<f64>().unwrap_or(0.0))
}

/// How likely a result is the song's real music video.
pub fn score(c: &Candidate, title: &str, artist: &str, secs: f64) -> f32 {
    let t = c.title.to_lowercase();
    let st = simple(&c.title);
    let want = simple(title);
    let a = simple(artist.split([',', '&']).next().unwrap_or(artist).split(" feat").next().unwrap_or(artist));
    let ch = simple(&c.channel).replace("vevo", "").replace("official", "").replace("topic", "");
    let mut s = 0.0f32;
    if !want.is_empty() && st.contains(&want) {
        s += 3.0;
    } else {
        s -= 6.0;
    }
    if !a.is_empty() && (st.contains(&a) || (!ch.is_empty() && (ch.contains(&a) || a.contains(&ch)))) {
        s += 1.5;
    }
    let artist_channel = !ch.is_empty() && !a.is_empty() && (ch == a || ch.contains(&a) || a.contains(&ch));
    if c.official || artist_channel {
        s += 3.0;
    }
    if c.channel.to_lowercase().contains("vevo") {
        s += 2.5;
    }
    if t.contains("official video") || t.contains("official music video") || t.contains("(official)") {
        s += 3.0;
    } else if t.contains("music video") || t.contains(" mv") {
        s += 1.0;
    }
    let own = |w: &str| title.to_lowercase().contains(w);
    for (w, pen) in [("lyric", 3.0), ("visualizer", 2.0), ("audio", 2.0), ("cover", 5.0), ("reaction", 8.0), ("karaoke", 6.0), ("instrumental", 4.0), ("8d", 4.0), ("slowed", 5.0), ("sped up", 5.0), ("nightcore", 6.0), ("1 hour", 6.0), ("full album", 8.0), ("tutorial", 6.0), ("lesson", 6.0), ("live", 2.5), ("remix", 2.5), ("acoustic", 2.0), ("teaser", 4.0), ("trailer", 4.0)] {
        if t.contains(w) && !own(w) {
            s -= pen;
        }
    }
    if c.channel.to_lowercase().ends_with("- topic") {
        s -= 2.0; // auto-generated audio
    }
    let len = secs_of(&c.length);
    if secs > 0.0 && len > 0.0 {
        let d = len - secs;
        if d.abs() < 25.0 {
            s += 1.0;
        } else if !(-30.0..=240.0).contains(&d) {
            s -= 2.5;
        }
    }
    s + (c.views.max(1) as f32).log10() * 0.45
}

/// The best three, distinct, best first.
pub fn best(mut c: Vec<Candidate>, title: &str, artist: &str, secs: f64) -> Vec<Candidate> {
    for x in c.iter_mut() {
        x.score = score(x, title, artist, secs);
    }
    c.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap());
    let mut seen = std::collections::HashSet::new();
    c.retain(|x| seen.insert(x.id.clone()));
    c.truncate(3);
    c
}

fn base() -> String {
    crate::online::base("GLEAM_YOUTUBE_URL", "https://www.youtube.com")
}

/// Searches YouTube for a song's music video: three choices with their
/// exact dates and likes.
pub fn find(net: &crate::online::Net, title: &str, artist: &str, secs: f64) -> Result<Vec<Candidate>, String> {
    let headers = [("Accept-Language", "en-US,en;q=0.9"), ("Cookie", "CONSENT=YES+cb; SOCS=CAI")];
    let mut all = Vec::new();
    for q in [format!("{artist} {title} official music video"), format!("{artist} {title}")] {
        let url = format!("{}/results?search_query={}&hl=en&gl=US", base(), urlencoding::encode(&q));
        let html = net.get_text(&url, &headers)?;
        let data = initial_data(&html).ok_or("YouTube's page has changed; Gleam couldn't read it")?;
        all.extend(results(&data));
        let top = best(all.clone(), title, artist, secs);
        if top.first().map(|c| c.score >= 7.0).unwrap_or(false) && top.len() >= 3 {
            break;
        }
    }
    let mut top = best(all, title, artist, secs);
    // the exact date and the likes, from each video's page
    for c in top.iter_mut() {
        if let Ok(html) = net.get_text(&format!("{}/watch?v={}&hl=en&gl=US", base(), c.id), &headers) {
            if let Some(d) = grab(&html, "\"publishDate\":\"", '"').or_else(|| grab(&html, "\"uploadDate\":\"", '"')) {
                c.date = d.chars().take(10).collect();
            }
            if let Some(v) = grab(&html, "\"viewCount\":\"", '"').and_then(|v| v.parse().ok()) {
                c.views = v;
            }
            c.likes = grab(&html, "along with ", ' ').map(|x| parse_count(&x)).filter(|x| *x > 0).or_else(|| grab(&html, "\"likeCount\":\"", '"').and_then(|x| x.parse().ok()));
        }
        if c.likes.is_none() {
            let ryd = crate::online::base("GLEAM_RYD_URL", "https://returnyoutubedislikeapi.com");
            if let Ok(Some(v)) = net.get_json(&format!("{ryd}/votes?videoId={}", c.id), &[]) {
                c.likes = v["likes"].as_u64();
                if c.views == 0 {
                    c.views = v["viewCount"].as_u64().unwrap_or(0);
                }
            }
        }
    }
    Ok(top)
}

fn grab(html: &str, after: &str, until: char) -> Option<String> {
    let i = html.find(after)? + after.len();
    let rest = &html[i..];
    let e = rest.find(until)?;
    Some(rest[..e].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(id: &str, title: &str, ch: &str, official: bool, views: &str, len: &str) -> Value {
        serde_json::json!({ "videoRenderer": {
            "videoId": id, "title": { "runs": [{ "text": title }] }, "ownerText": { "runs": [{ "text": ch }] },
            "ownerBadges": if official { serde_json::json!([{ "metadataBadgeRenderer": { "style": "BADGE_STYLE_TYPE_VERIFIED_ARTIST", "tooltip": "Official Artist Channel" } }]) } else { serde_json::json!([]) },
            "viewCountText": { "simpleText": views }, "publishedTimeText": { "simpleText": "14 years ago" }, "lengthText": { "simpleText": len } } })
    }

    #[test]
    fn picks_the_real_video() {
        let data = serde_json::json!({ "contents": { "twoColumnSearchResultsRenderer": { "primaryContents": { "sectionListRenderer": { "contents": [{ "itemSectionRenderer": { "contents": [
            r("aaaaaaaaaaa", "Night Drive (Lyrics)", "LyricLand", false, "40,000,000 views", "3:41"),
            r("bbbbbbbbbbb", "The Lanterns - Night Drive (Official Music Video)", "TheLanternsVEVO", false, "120,345,678 views", "4:02"),
            r("ccccccccccc", "Night Drive - cover by Sam", "Sam Sings", false, "2,000,000 views", "3:40"),
            r("ddddddddddd", "The Lanterns - Night Drive (Live at the Roxy)", "The Lanterns", true, "3,100,000 views", "4:40"),
            r("eeeeeeeeeee", "REACTING to Night Drive", "Reacts", false, "900,000 views", "12:00"),
            r("fffffffffff", "Night Drive", "The Lanterns - Topic", false, "8,000,000 views", "3:40"),
        ] } }] } } } } });
        let html = format!("<html><script>var ytInitialData = {};</script></html>", data);
        let v = initial_data(&html).unwrap();
        let c = results(&v);
        assert_eq!(c.len(), 6);
        assert_eq!(c[1].views, 120_345_678);
        assert!(c[3].official);
        let top = best(c, "Night Drive", "The Lanterns", 221.0);
        assert_eq!(top.len(), 3);
        assert_eq!(top[0].id, "bbbbbbbbbbb", "{top:#?}");
        assert!(!top.iter().any(|x| x.id == "eeeeeeeeeee" || x.id == "ccccccccccc"), "{top:#?}");
        assert_eq!(parse_count("1.2M views"), 1_200_000);
        assert_eq!(parse_count("8,312,456"), 8_312_456);
    }
}
