//! Finding music by how it sounds: each song's sound (energy, brightness,
//! major or minor, bass, noisiness, tempo) measured once from a 30-second
//! excerpt; search by words ("rainy night synth"), the Mood Map, and Gleam
//! Rewind's numbers.

use crate::db::Track;
use rusqlite::{params, Connection};
use rustfft::{num_complex::Complex, FftPlanner};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize, Clone, Copy, Debug, Default)]
pub struct Sound {
    /// 0..1 loudness and density
    pub energy: f32,
    /// 0..1 how much treble (spectral centroid)
    pub bright: f32,
    /// 0..1 minor (0) to major (1)
    pub major: f32,
    /// 0..1 share of the sound below 150 Hz
    pub bass: f32,
    /// 0..1 noise-like (drums, distortion) vs. tonal
    pub noise: f32,
    /// beats per minute (0 if unknown)
    pub bpm: f32,
}

pub fn init(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS sound (path TEXT PRIMARY KEY, energy REAL, bright REAL, major REAL, bass REAL, noise REAL, bpm REAL);
         CREATE TABLE IF NOT EXISTS play_log (track_id INTEGER NOT NULL, at INTEGER NOT NULL, secs REAL NOT NULL DEFAULT 0);
         CREATE INDEX IF NOT EXISTS play_log_at ON play_log(at);",
    )?;
    Ok(())
}

pub fn log_play(db: &Connection, id: i64, secs: f64) {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let _ = db.execute("INSERT INTO play_log (track_id, at, secs) VALUES (?1, ?2, ?3)", params![id, at, secs]);
}

pub fn all_sounds(db: &Connection) -> HashMap<String, Sound> {
    let mut m = HashMap::new();
    if let Ok(mut q) = db.prepare("SELECT path, energy, bright, major, bass, noise, bpm FROM sound") {
        let rows = q.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, Sound { energy: r.get(1)?, bright: r.get(2)?, major: r.get(3)?, bass: r.get(4)?, noise: r.get(5)?, bpm: r.get(6)? }))
        });
        if let Ok(rows) = rows {
            for (p, s) in rows.flatten() {
                m.insert(p, s);
            }
        }
    }
    m
}

pub fn put_sound(db: &Connection, path: &str, s: &Sound) {
    let _ = db.execute(
        "INSERT OR REPLACE INTO sound (path, energy, bright, major, bass, noise, bpm) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![path, s.energy, s.bright, s.major, s.bass, s.noise, s.bpm],
    );
}

// Krumhansl key profiles, for major vs. minor
const MAJOR: [f32; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f32; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

fn corr(a: &[f32; 12], b: &[f32; 12], shift: usize) -> f32 {
    let ma = a.iter().sum::<f32>() / 12.0;
    let mb = b.iter().sum::<f32>() / 12.0;
    let (mut n, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        let x = a[(i + shift) % 12] - ma;
        let y = b[i] - mb;
        n += x * y;
        da += x * x;
        db += y * y;
    }
    n / (da * db).sqrt().max(1e-9)
}

/// Measures a song's sound from 30 seconds in its middle.
pub fn measure(path: &str, bpm: f32) -> Result<Sound, String> {
    let (st, _) = crate::sing::decode_stereo(path)?;
    let rate = crate::sing::RATE as f32;
    let n = st.len() / 2;
    let len = (30.0 * rate) as usize;
    let start = n.saturating_sub(len) / 2;
    let mono: Vec<f32> = (start..(start + len).min(n)).map(|i| 0.5 * (st[i * 2] + st[i * 2 + 1])).collect();
    if mono.len() < 8192 {
        return Err("too short".into());
    }
    let nf = 4096;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nf);
    let win: Vec<f32> = (0..nf).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / nf as f32).cos()).collect();
    let mut buf = vec![Complex::new(0.0f32, 0.0); nf];
    let (mut cen, mut low, mut tot, mut flat, mut frames) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut chroma = [0.0f32; 12];
    for s in (0..mono.len() - nf).step_by(nf) {
        for i in 0..nf {
            buf[i] = Complex::new(mono[s + i] * win[i], 0.0);
        }
        fft.process(&mut buf);
        let (mut e, mut c, mut lo, mut lg) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut cnt = 0.0f32;
        for (b, z) in buf.iter().enumerate().take(nf / 2).skip(1) {
            let f = b as f32 * rate / nf as f32;
            let p = z.norm_sqr();
            e += p;
            c += p * f;
            if f < 150.0 {
                lo += p;
            }
            if (100.0..8000.0).contains(&f) {
                lg += (p + 1e-12).ln();
                cnt += 1.0;
            }
            if (80.0..2000.0).contains(&f) {
                let note = (12.0 * (f / 440.0).log2() + 69.0).round() as i32;
                chroma[note.rem_euclid(12) as usize] += z.norm();
            }
        }
        if e > 1e-9 {
            cen += c / e;
            low += lo / e;
            // flatness: geometric over arithmetic mean
            let am = e / (nf / 2) as f32;
            flat += ((lg / cnt).exp() / am.max(1e-12)).min(1.0);
            frames += 1.0;
        }
        tot += e;
    }
    let frames = frames.max(1.0);
    let rms = (mono.iter().map(|v| v * v).sum::<f32>() / mono.len() as f32).sqrt();
    let peak = mono.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let _ = tot;
    // energy: loud and dense (little headroom) reads as energetic
    let db = 20.0 * rms.max(1e-6).log10();
    let crest = peak / rms.max(1e-6);
    let energy = (((db + 30.0) / 22.0).clamp(0.0, 1.0) * 0.6 + ((8.0 - crest) / 6.0).clamp(0.0, 1.0) * 0.25 + if bpm > 0.0 { ((bpm - 70.0) / 80.0).clamp(0.0, 1.0) * 0.15 } else { 0.07 }).clamp(0.0, 1.0);
    let bright = ((cen / frames - 800.0) / 3200.0).clamp(0.0, 1.0);
    let (mut bmaj, mut bmin) = (f32::MIN, f32::MIN);
    for k in 0..12 {
        bmaj = bmaj.max(corr(&chroma, &MAJOR, k));
        bmin = bmin.max(corr(&chroma, &MINOR, k));
    }
    let major = (0.5 + (bmaj - bmin) * 4.0).clamp(0.0, 1.0);
    Ok(Sound { energy, bright, major, bass: (low / frames * 2.5).clamp(0.0, 1.0), noise: (flat / frames * 3.0).clamp(0.0, 1.0), bpm })
}

// ------------------------------------------------------------ words → sound

/// What a word asks for: (feature, target) pairs, and tempo bounds.
fn word_targets(w: &str) -> Vec<(&'static str, f32)> {
    match w {
        "chill" | "calm" | "relax" | "relaxing" | "soft" | "sleep" | "sleepy" | "mellow" | "quiet" | "gentle" | "peaceful" | "lazy" | "cozy" | "study" | "focus" => vec![("energy", 0.2)],
        "hype" | "party" | "energetic" | "loud" | "pump" | "workout" | "gym" | "intense" | "banger" | "bangers" | "rage" | "hard" | "aggressive" | "fire" => vec![("energy", 0.9)],
        "dark" | "night" | "midnight" | "rainy" | "rain" | "moody" | "sad" | "melancholy" | "gloomy" | "lonely" | "haunting" | "eerie" | "emo" | "heartbreak" | "crying" => vec![("major", 0.15), ("bright", 0.3)],
        "happy" | "sunny" | "bright" | "summer" | "upbeat" | "cheerful" | "joyful" | "fun" | "feelgood" | "sunshine" | "beach" => vec![("major", 0.9), ("bright", 0.7)],
        "bass" | "heavy" | "boomy" | "bassy" | "808" | "subby" | "thump" => vec![("bass", 0.9)],
        "acoustic" | "organic" | "folk" | "unplugged" | "guitar" | "piano" => vec![("noise", 0.15), ("bass", 0.25)],
        "synth" | "electronic" | "neon" | "retro" | "synthwave" | "techno" | "edm" | "futuristic" | "cyber" => vec![("bright", 0.65), ("noise", 0.45)],
        "lofi" | "lo-fi" | "warm" | "vintage" | "dusty" | "hazy" | "dreamy" => vec![("bright", 0.2), ("energy", 0.35)],
        "noisy" | "distorted" | "gritty" | "rock" | "punk" | "metal" | "grunge" => vec![("noise", 0.8), ("energy", 0.75)],
        "smooth" | "silky" | "jazzy" | "rnb" | "soul" => vec![("noise", 0.2), ("energy", 0.4)],
        "driving" | "roadtrip" | "cruise" | "cruising" => vec![("energy", 0.65), ("major", 0.6)],
        "romantic" | "love" | "slowjam" => vec![("energy", 0.3), ("major", 0.55)],
        _ => vec![],
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct SoundHit {
    pub id: i64,
    pub score: f32,
    pub why: String,
}

/// Ranks songs for a description in words. Words it knows steer the sound;
/// other words match genres, titles and artists.
pub fn search(tracks: &[Track], sounds: &HashMap<String, Sound>, text: &str) -> Vec<SoundHit> {
    let words: Vec<String> = text.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '-').filter(|w| w.len() > 1).map(String::from).collect();
    let mut targets: Vec<(&str, f32)> = Vec::new();
    let mut plain: Vec<&str> = Vec::new();
    let (mut fast, mut slow) = (false, false);
    for w in &words {
        match w.as_str() {
            "fast" | "quick" | "uptempo" | "dance" | "dancing" | "running" | "run" => fast = true,
            "slow" | "slowed" | "downtempo" | "ballad" => slow = true,
            _ => {}
        }
        let t = word_targets(w);
        if t.is_empty() && !matches!(w.as_str(), "songs" | "music" | "something" | "some" | "with" | "and" | "the" | "for" | "vibes" | "vibe" | "like" | "that" | "sounds" | "sound" | "me" | "my" | "fast" | "slow") {
            plain.push(w.as_str());
        }
        targets.extend(t);
    }
    let mut hits: Vec<SoundHit> = Vec::new();
    for t in tracks {
        let Some(s) = sounds.get(&t.path) else { continue };
        let mut d = 0.0f32;
        let mut reasons: Vec<&str> = Vec::new();
        for (f, v) in &targets {
            let x = match *f {
                "energy" => s.energy,
                "bright" => s.bright,
                "major" => s.major,
                "bass" => s.bass,
                _ => s.noise,
            };
            d += (x - v).powi(2);
            if (x - v).abs() < 0.2 {
                reasons.push(match *f {
                    "energy" if *v < 0.5 => "calm",
                    "energy" => "high energy",
                    "major" if *v < 0.5 => "minor key",
                    "major" => "major key",
                    "bright" if *v < 0.5 => "warm",
                    "bright" => "bright",
                    "bass" => "heavy bass",
                    _ if *v < 0.5 => "clean",
                    _ => "gritty",
                });
            }
        }
        let bpm = if s.bpm > 0.0 { s.bpm } else { t.bpm as f32 };
        if fast && bpm > 0.0 {
            d += ((128.0 - bpm).max(0.0) / 40.0).powi(2);
        }
        if slow && bpm > 0.0 {
            d += ((bpm - 95.0).max(0.0) / 40.0).powi(2);
        }
        let hay = format!("{} {} {} {}", t.genre, t.title, t.artist, t.album).to_lowercase();
        let matched = plain.iter().filter(|w| hay.contains(*w)).count();
        if !plain.is_empty() && targets.is_empty() && matched == 0 {
            continue;
        }
        let score = 1.0 / (1.0 + d * 4.0) + matched as f32 * 0.35;
        reasons.dedup();
        hits.push(SoundHit { id: t.id, score, why: reasons.join(", ") });
    }
    hits.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    hits.truncate(60);
    hits
}

// ------------------------------------------------------------ Rewind

#[derive(Serialize, Clone, Debug, Default)]
pub struct Rewind {
    pub year: i64,
    pub minutes: i64,
    pub plays: i64,
    pub songs: i64,
    pub top_songs: Vec<(i64, i64)>,
    pub top_artists: Vec<(String, i64)>,
    pub top_genres: Vec<(String, i64)>,
    pub months: Vec<i64>,
    pub new_finds: i64,
    /// a song you loved before this year that came back
    pub comeback: Option<i64>,
    /// how it was counted: "log" (this year's plays) or "totals"
    pub basis: String,
    /// your sound this year: average of the songs played
    pub sound: Sound,
}

pub fn rewind(db: &Connection, tracks: &[Track], sounds: &HashMap<String, Sound>, year: i64) -> Rewind {
    let by_id: HashMap<i64, &Track> = tracks.iter().map(|t| (t.id, t)).collect();
    // start/end of the year in Unix time (UTC), by days from 1970
    let days = |y: i64| -> i64 {
        let y1 = y - 1;
        365 * (y - 1970) + (y1 / 4 - 1969 / 4) - (y1 / 100 - 1969 / 100) + (y1 / 400 - 1969 / 400)
    };
    let (a, b) = (days(year) * 86400, days(year + 1) * 86400);
    let mut log: Vec<(i64, i64)> = Vec::new();
    if let Ok(mut q) = db.prepare("SELECT track_id, at FROM play_log WHERE at >= ?1 AND at < ?2") {
        if let Ok(rows) = q.query_map(params![a, b], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))) {
            log = rows.flatten().collect();
        }
    }
    let mut counts: HashMap<i64, i64> = HashMap::new();
    let mut months = vec![0i64; 12];
    let basis;
    if log.len() >= 10 {
        basis = "log";
        for (id, at) in &log {
            *counts.entry(*id).or_default() += 1;
            let m = (((at - a) as f64 / (b - a) as f64) * 12.0).clamp(0.0, 11.0) as usize;
            months[m] += 1;
        }
    } else {
        // not enough history yet: all-time play counts
        basis = "totals";
        for t in tracks {
            if t.plays > 0 {
                counts.insert(t.id, t.plays);
            }
        }
    }
    let mut r = Rewind { year, basis: basis.into(), months, ..Default::default() };
    let mut arts: HashMap<String, i64> = HashMap::new();
    let mut gens: HashMap<String, i64> = HashMap::new();
    let mut acc = Sound::default();
    let mut w = 0.0f32;
    for (id, n) in &counts {
        let Some(t) = by_id.get(id) else { continue };
        r.plays += n;
        r.minutes += (t.duration * *n as f64 / 60.0) as i64;
        *arts.entry(t.artist.clone()).or_default() += n;
        if !t.genre.is_empty() {
            *gens.entry(t.genre.clone()).or_default() += n;
        }
        if t.added >= a && t.added < b {
            r.new_finds += 1;
        }
        if let Some(s) = sounds.get(&t.path) {
            let k = *n as f32;
            acc.energy += s.energy * k;
            acc.bright += s.bright * k;
            acc.major += s.major * k;
            acc.bass += s.bass * k;
            acc.noise += s.noise * k;
            w += k;
        }
    }
    if w > 0.0 {
        acc.energy /= w;
        acc.bright /= w;
        acc.major /= w;
        acc.bass /= w;
        acc.noise /= w;
    }
    r.sound = acc;
    r.songs = counts.len() as i64;
    let mut ts: Vec<(i64, i64)> = counts.iter().map(|(a, b)| (*a, *b)).collect();
    ts.sort_by(|x, y| y.1.cmp(&x.1));
    r.top_songs = ts.iter().take(10).cloned().collect();
    let mut av: Vec<(String, i64)> = arts.into_iter().collect();
    av.sort_by(|x, y| y.1.cmp(&x.1));
    r.top_artists = av.into_iter().take(5).collect();
    let mut gv: Vec<(String, i64)> = gens.into_iter().collect();
    gv.sort_by(|x, y| y.1.cmp(&x.1));
    r.top_genres = gv.into_iter().take(5).collect();
    // a comeback: played a lot this year, added well before it
    r.comeback = ts.iter().map(|x| x.0).find(|id| by_id.get(id).is_some_and(|t| t.added < a - 180 * 86400));
    r
}

/// Songs that sound like `seed`: close in sound, kin in genre and artist,
/// easy to mix into (tempo). Best first; `skip` leaves songs out.
pub fn similar(tracks: &[Track], sounds: &HashMap<String, Sound>, seed: &Track, skip: &std::collections::HashSet<i64>, n: usize) -> Vec<i64> {
    let s0 = sounds.get(&seed.path).copied();
    let mut scored: Vec<(f32, i64)> = tracks
        .iter()
        .filter(|t| t.id != seed.id && !skip.contains(&t.id) && t.duration >= 60.0)
        .map(|t| {
            let mut d = 1.0f32;
            if let (Some(a), Some(b)) = (s0, sounds.get(&t.path)) {
                d = (a.energy - b.energy).powi(2) * 2.0 + (a.bright - b.bright).powi(2) + (a.major - b.major).powi(2) * 0.6 + (a.bass - b.bass).powi(2) * 0.6 + (a.noise - b.noise).powi(2);
            }
            if !seed.genre.is_empty() && t.genre.eq_ignore_ascii_case(&seed.genre) {
                d *= 0.55;
            }
            if t.artist == seed.artist {
                d *= 0.8;
            }
            if seed.bpm > 0.0 && t.bpm > 0.0 {
                let r = (t.bpm / seed.bpm).max(seed.bpm / t.bpm);
                let r = if r > 1.6 { r / 2.0 } else { r };
                d += ((r - 1.0).abs() as f32) * 0.8;
            }
            d += (t.rating as f32 * -0.02).max(-0.1);
            (d, t.id)
        })
        .collect();
    scored.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(n).map(|x| x.1).collect()
}
