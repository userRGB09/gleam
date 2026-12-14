//! Lyrics for Now Playing: timed lines from Song.lrc next to the file (the
//! same file Encore's Sing reads), else the lyrics tag, else LRCLIB, saved
//! as Song.lrc for next time.

use crate::db::Track;
use crate::online::{self, Net};
use serde::Serialize;
use std::path::Path;

#[derive(Clone, Debug, Serialize)]
pub struct Line {
    /// start time in seconds (None for untimed lyrics)
    pub t: Option<f64>,
    pub text: String,
    /// word-by-word timing when the .lrc has it (<mm:ss.xx> marks)
    pub words: Vec<(f64, String)>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Lyrics {
    pub lines: Vec<Line>,
    pub timed: bool,
    pub instrumental: bool,
    /// "file", "tag", "lrclib" or "" (none found)
    pub source: String,
}

fn stamp(s: &str) -> Option<f64> {
    // mm:ss(.xx)
    let (m, rest) = s.split_once(':')?;
    let m: f64 = m.trim().parse().ok()?;
    let sec: f64 = rest.trim().parse().ok()?;
    Some(m * 60.0 + sec)
}

/// Parses LRC: several [mm:ss.xx] stamps per line, an [offset:ms] tag and
/// optional <mm:ss.xx> word timings.
pub fn parse_lrc(text: &str) -> (Vec<Line>, bool) {
    let mut offset = 0.0;
    let mut lines: Vec<Line> = Vec::new();
    let mut untimed: Vec<Line> = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else { break };
            let tag = &rest[1..end];
            if let Some(v) = tag.strip_prefix("offset:") {
                offset = v.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
            } else if let Some(t) = stamp(tag) {
                times.push(t);
            }
            rest = rest[end + 1..].trim_start();
        }
        // word timings
        let mut words = Vec::new();
        let mut plain = String::new();
        let mut s = rest;
        while let Some(start) = s.find('<') {
            plain.push_str(&s[..start]);
            let Some(end) = s[start..].find('>') else { break };
            let inner = &s[start + 1..start + end];
            let after = &s[start + end + 1..];
            let next = after.find('<').unwrap_or(after.len());
            if let Some(t) = stamp(inner) {
                let w = after[..next].to_string();
                if !w.trim().is_empty() {
                    words.push((t, w));
                }
            }
            s = after;
        }
        plain.push_str(s);
        let text = plain.trim().to_string();
        if times.is_empty() {
            if !text.is_empty() && !raw.trim_start().starts_with('[') {
                untimed.push(Line { t: None, text, words: Vec::new() });
            }
            continue;
        }
        for t in times {
            lines.push(Line { t: Some(t), text: text.clone(), words: words.clone() });
        }
    }
    if lines.is_empty() {
        return (untimed, false);
    }
    for l in &mut lines {
        l.t = l.t.map(|t| (t - offset).max(0.0));
        for w in &mut l.words {
            w.0 = (w.0 - offset).max(0.0);
        }
    }
    lines.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    (lines, true)
}

fn from_plain(text: &str) -> Vec<Line> {
    text.lines().map(|l| Line { t: None, text: l.trim().to_string(), words: Vec::new() }).collect()
}

/// Lyrics for a song. With `fetch`, asks LRCLIB when the song has none and
/// saves what it finds as Song.lrc.
pub fn for_track(net: &Net, t: &Track, fetch: bool, save: bool) -> Lyrics {
    let p = Path::new(&t.path);
    let lrc = p.with_extension("lrc");
    if let Ok(text) = std::fs::read_to_string(&lrc) {
        let (lines, timed) = parse_lrc(&text);
        if !lines.is_empty() {
            return Lyrics { lines, timed, instrumental: false, source: "file".into() };
        }
    }
    let tag = read_tag_lyrics(p);
    if !tag.trim().is_empty() {
        // some taggers store LRC text in the lyrics tag
        let (lines, timed) = parse_lrc(&tag);
        if timed {
            return Lyrics { lines, timed, instrumental: false, source: "tag".into() };
        }
    }
    if fetch {
        if let Some(l) = online::lyrics(net, &t.title, &t.artist, &t.album, t.duration) {
            if l.instrumental {
                return Lyrics { instrumental: true, source: "lrclib".into(), ..Default::default() };
            }
            if !l.synced.is_empty() {
                if save && !lrc.exists() {
                    let head = format!("[ar:{}]\n[al:{}]\n[ti:{}]\n", t.artist, t.album, t.title);
                    let _ = std::fs::write(&lrc, head + &l.synced);
                }
                let (lines, timed) = parse_lrc(&l.synced);
                return Lyrics { lines, timed, instrumental: false, source: "lrclib".into() };
            }
            if !l.plain.is_empty() {
                return Lyrics { lines: from_plain(&l.plain), timed: false, instrumental: false, source: "lrclib".into() };
            }
        }
    }
    if !tag.trim().is_empty() {
        return Lyrics { lines: from_plain(&tag), timed: false, instrumental: false, source: "tag".into() };
    }
    Lyrics::default()
}

pub fn read_tag_lyrics(p: &Path) -> String {
    use lofty::prelude::*;
    lofty::probe::Probe::open(p)
        .and_then(|x| x.read())
        .ok()
        .and_then(|f| f.primary_tag().or_else(|| f.first_tag()).and_then(|t| t.get_string(&lofty::tag::ItemKey::Lyrics).map(|s| s.to_string())))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_lrc() {
        let (l, timed) = parse_lrc("[ar:X]\n[offset:500]\n[00:01.00][00:20.50]Hello <00:01.20>big <00:01.60>world\n[00:05.00] Second\n");
        assert!(timed);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].text, "Hello big world");
        assert!((l[0].t.unwrap() - 0.5).abs() < 1e-9);
        assert_eq!(l[0].words.len(), 2);
        assert_eq!(l[1].text, "Second");
        assert!((l[2].t.unwrap() - 20.0).abs() < 1e-9);
        let (p, timed) = parse_lrc("Just words\nno times");
        assert!(!timed);
        assert_eq!(p.len(), 2);
    }
}
