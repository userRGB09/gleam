//! Duplicate finder: songs that are in the library more than once.
//!
//! Two files count as the same song when they carry the same MusicBrainz
//! recording ID, or the same title and artist (version notes like "(Live)"
//! included) within two seconds of each other. When both were analysed for
//! DJ use, their audio fingerprints must agree too, so a remaster or a live
//! take with the same name isn't thrown away by mistake. Gleam suggests the
//! best copy to keep; the rest go to the Trash, never straight to deletion.

use crate::db::{Track, MISSING_ART};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize)]
pub struct DupeTrack {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: String,
    pub bitrate: i64,
    pub size: i64,
    pub duration: f64,
    pub plays: i64,
    pub rating: i64,
    pub has_art: bool,
    /// "Lossless", "320 kbps AAC"...
    pub quality: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct DupeGroup {
    /// why these count as one song
    pub reason: String,
    /// the copy Gleam suggests keeping
    pub keep: i64,
    pub tracks: Vec<DupeTrack>,
}

/// Title and artist for comparing, with version notes kept: "Song (Live)"
/// and "Song" are different songs.
fn key_text(s: &str) -> String {
    s.to_lowercase()
        .replace('&', " and ")
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .filter(|w| !matches!(*w, "the" | "a" | "feat" | "ft" | "featuring"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// How good a copy is: lossless first, then bitrate, then a cover, complete
/// tags, and the copy that has been played and rated.
fn quality_score(t: &Track) -> i64 {
    let mut s = 0;
    if crate::library::is_lossless(&t.format) {
        s += 100_000;
    }
    s += t.bitrate.min(5000) * 10;
    if t.missing & MISSING_ART == 0 {
        s += 500;
    }
    s -= (t.missing.count_ones() as i64) * 100;
    s += t.plays.min(200) + t.rating * 20;
    // equal copies: keep the one that isn't named like a copy
    let name = std::path::Path::new(&t.path).file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if name.ends_with(" copy") || name.contains(" copy ") || name.ends_with(" (1)") || name.ends_with(" (2)") || name.ends_with(" 2") || name.ends_with(" 1") {
        s -= 50;
    }
    s
}

fn quality_label(t: &Track) -> String {
    if crate::library::is_lossless(&t.format) {
        format!("Lossless {}", t.format)
    } else if t.bitrate > 0 {
        format!("{} kbps {}", t.bitrate, t.format)
    } else {
        t.format.clone()
    }
}

struct Sets(Vec<usize>);
impl Sets {
    fn find(&mut self, i: usize) -> usize {
        let p = self.0[i];
        if p == i {
            return i;
        }
        let r = self.find(p);
        self.0[i] = r;
        r
    }
    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0[rb] = ra;
        }
    }
}

pub fn find(tracks: &[Track], fps: &HashMap<String, Vec<u32>>) -> Vec<DupeGroup> {
    let n = tracks.len();
    let mut sets = Sets((0..n).collect());
    let mut why: HashMap<(usize, usize), &'static str> = HashMap::new();

    // Different audio (when both were fingerprinted) vetoes a match.
    let same_audio = |a: &Track, b: &Track| -> Option<bool> {
        let (fa, fb) = (fps.get(&a.path)?, fps.get(&b.path)?);
        Some(crate::dj::similarity(fa, fb) >= 0.6)
    };

    // 1. same MusicBrainz recording
    let mut by_rec: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        if !t.mb_recording.is_empty() {
            by_rec.entry(&t.mb_recording).or_default().push(i);
        }
    }
    for list in by_rec.values() {
        for w in list.windows(2) {
            if (tracks[w[0]].duration - tracks[w[1]].duration).abs() <= 3.0 {
                sets.join(w[0], w[1]);
                why.entry((w[0], w[1])).or_insert("Same recording on MusicBrainz");
            }
        }
    }

    // 2. same title and artist, about the same length
    let mut by_name: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        let title = key_text(&t.title);
        if title.is_empty() {
            continue;
        }
        by_name.entry((title, key_text(&t.artist))).or_default().push(i);
    }
    for list in by_name.values() {
        if list.len() < 2 {
            continue;
        }
        for x in 0..list.len() {
            for y in x + 1..list.len() {
                let (a, b) = (&tracks[list[x]], &tracks[list[y]]);
                if (a.duration - b.duration).abs() > 2.0 {
                    continue;
                }
                match same_audio(a, b) {
                    Some(false) => continue,
                    Some(true) => {
                        why.insert((list[x], list[y]), "Same song, same audio");
                    }
                    None => {
                        why.entry((list[x], list[y])).or_insert("Same title, artist and length");
                    }
                }
                sets.join(list[x], list[y]);
            }
        }
    }

    // 3. byte-identical copies under different names
    let mut by_size: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        if t.size > 0 {
            by_size.entry(t.size).or_default().push(i);
        }
    }
    for list in by_size.values() {
        for x in 0..list.len() {
            for y in x + 1..list.len() {
                let (a, b) = (&tracks[list[x]], &tracks[list[y]]);
                if (a.duration - b.duration).abs() < 0.05 && same_bytes(&a.path, &b.path) {
                    sets.join(list[x], list[y]);
                    why.insert((list[x], list[y]), "Identical files");
                }
            }
        }
    }

    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        let r = sets.find(i);
        groups.entry(r).or_default().push(i);
    }
    let mut out: Vec<DupeGroup> = groups
        .into_values()
        .filter(|g| g.len() > 1)
        .map(|g| {
            let reason = g
                .iter()
                .flat_map(|&a| g.iter().map(move |&b| (a, b)))
                .filter_map(|k| why.get(&k).copied())
                .min_by_key(|r| match *r {
                    "Identical files" => 0,
                    "Same recording on MusicBrainz" => 1,
                    "Same song, same audio" => 2,
                    _ => 3,
                })
                .unwrap_or("Same song")
                .to_string();
            let keep = g.iter().max_by_key(|&&i| quality_score(&tracks[i])).map(|&i| tracks[i].id).unwrap_or(0);
            let tracks: Vec<DupeTrack> = g
                .iter()
                .map(|&i| {
                    let t = &tracks[i];
                    DupeTrack {
                        id: t.id,
                        path: t.path.clone(),
                        title: t.title.clone(),
                        artist: t.artist.clone(),
                        album: t.album.clone(),
                        format: t.format.clone(),
                        bitrate: t.bitrate,
                        size: t.size,
                        duration: t.duration,
                        plays: t.plays,
                        rating: t.rating,
                        has_art: t.missing & MISSING_ART == 0,
                        quality: quality_label(t),
                    }
                })
                .collect();
            DupeGroup { reason, keep, tracks }
        })
        .collect();
    out.sort_by(|a, b| {
        a.tracks[0].artist.to_lowercase().cmp(&b.tracks[0].artist.to_lowercase()).then(a.tracks[0].title.to_lowercase().cmp(&b.tracks[0].title.to_lowercase()))
    });
    out
}

/// Compares the first and last 64 KB (the size is already equal).
fn same_bytes(a: &str, b: &str) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let chunk = |p: &str, from_end: bool| -> Option<Vec<u8>> {
        let mut f = std::fs::File::open(p).ok()?;
        if from_end {
            let len = f.metadata().ok()?.len();
            f.seek(SeekFrom::Start(len.saturating_sub(65536))).ok()?;
        }
        let mut buf = vec![0u8; 65536];
        let n = f.read(&mut buf).ok()?;
        buf.truncate(n);
        Some(buf)
    };
    chunk(a, false).is_some() && chunk(a, false) == chunk(b, false) && chunk(a, true) == chunk(b, true)
}

/// Moves files to the Trash / Recycle Bin, with their .lrc lyrics files.
pub fn trash_files(paths: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut ok, mut failed) = (Vec::new(), Vec::new());
    for p in paths {
        let path = std::path::Path::new(p);
        match trash::delete(path) {
            Ok(()) => {
                let lrc = path.with_extension("lrc");
                if lrc.exists() {
                    let _ = trash::delete(&lrc);
                }
                ok.push(p.clone());
            }
            Err(e) => failed.push(format!("{}: {e}", path.file_name().map(|f| f.to_string_lossy()).unwrap_or_default())),
        }
    }
    (ok, failed)
}
