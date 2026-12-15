//! Encore DJ's close reading of a song, for mixing it accurately:
//!
//! - every beat (following a live drummer's drift, not just a fixed grid)
//! - bars and 8-bar phrases (where sections start)
//! - loudness, low end and singing, bar by bar
//! - cue points: good places to bring the song in (its intro, its drop) and
//!   to start taking it out (its outro, a break)
//!
//! Singing comes from Sing's separated vocals when they exist ("separated")
//! and is estimated from the centre of the stereo picture otherwise.

use crate::db::Analysis;
use crate::dj::{self, frames_per_sec, HOP, NFFT, SR};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Bump when the grid learns something new: grids are made again.
const VERSION: i64 = 2;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Cue {
    /// seconds
    pub at: f32,
    /// bar number
    pub bar: usize,
    /// "start", "intro", "drop", "phrase", "break", "outro"
    pub kind: String,
    /// how many bars after it have no singing
    pub clear: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Grid {
    pub bpm: f64,
    /// every beat, seconds
    pub beats: Vec<f32>,
    /// bar starts (downbeats), seconds
    pub bars: Vec<f32>,
    /// bar numbers where phrases (sections) start
    pub phrases: Vec<usize>,
    /// per bar, 0..1
    pub energy: Vec<f32>,
    pub bass: Vec<f32>,
    pub vocal: Vec<f32>,
    /// per bar, the mix's loudness (to re-read singing from separated vocals)
    pub rms: Vec<f32>,
    /// "separated" or "estimated"
    pub vocals_from: String,
    pub cue_in: Vec<Cue>,
    pub cue_out: Vec<Cue>,
}

impl Grid {
    pub fn bar_len(&self, bar: usize) -> f32 {
        match (self.bars.get(bar), self.bars.get(bar + 1)) {
            (Some(a), Some(b)) => b - a,
            _ => (240.0 / self.bpm.max(1.0)) as f32,
        }
    }

    /// The time of bar `i`, past the end too (extended at the last tempo).
    pub fn bar_time(&self, i: usize) -> f32 {
        if let Some(t) = self.bars.get(i) {
            return *t;
        }
        let last = self.bars.len().saturating_sub(1);
        self.bars.get(last).copied().unwrap_or(0.0) + (i - last) as f32 * self.bar_len(last.saturating_sub(1))
    }

    /// The bar a time falls in.
    pub fn bar_at(&self, t: f32) -> usize {
        match self.bars.iter().rposition(|b| *b <= t + 0.02) {
            Some(i) => i,
            None => 0,
        }
    }

    /// The nearest downbeat to a time.
    pub fn snap_bar(&self, t: f32) -> f32 {
        self.bars.iter().copied().min_by(|a, b| (a - t).abs().partial_cmp(&(b - t).abs()).unwrap()).unwrap_or(t)
    }

    /// The nearest beat to a time.
    pub fn snap_beat(&self, t: f32) -> f32 {
        self.beats.iter().copied().min_by(|a, b| (a - t).abs().partial_cmp(&(b - t).abs()).unwrap()).unwrap_or(t)
    }

    /// Average singing over bars [from, to).
    pub fn vocal_in(&self, from: usize, to: usize) -> f32 {
        let to = to.min(self.vocal.len());
        if from >= to {
            return 0.0;
        }
        self.vocal[from..to].iter().sum::<f32>() / (to - from) as f32
    }

    /// Bars in a row without singing from `from`.
    pub fn clear_from(&self, from: usize) -> usize {
        self.vocal.iter().skip(from).take_while(|v| **v < 0.4).count()
    }

    /// The last bar with singing in it.
    pub fn last_vocal_bar(&self) -> Option<usize> {
        self.vocal.iter().rposition(|v| *v >= 0.4)
    }
}

pub fn init(db: &Connection) -> anyhow::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS dj_grid (path TEXT PRIMARY KEY, version INTEGER NOT NULL, data TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS dj_pairs (a INTEGER NOT NULL, b INTEGER NOT NULL, style TEXT NOT NULL DEFAULT '',
            plays INTEGER NOT NULL DEFAULT 0, skips INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (a, b));",
    )?;
    Ok(())
}

pub fn get(db: &Connection, path: &str) -> Option<Grid> {
    db.query_row("SELECT data FROM dj_grid WHERE path = ?1 AND version = ?2", params![path, VERSION], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

pub fn put(db: &Connection, path: &str, g: &Grid) -> anyhow::Result<()> {
    db.execute(
        "INSERT INTO dj_grid (path, version, data) VALUES (?1, ?2, ?3) ON CONFLICT(path) DO UPDATE SET version = excluded.version, data = excluded.data",
        params![path, VERSION, serde_json::to_string(g)?],
    )?;
    Ok(())
}

// ------------------------------------------------------------ telemetry

/// A transition was played.
pub fn note_play(db: &Connection, a: i64, b: i64, style: &str) {
    let _ = db.execute(
        "INSERT INTO dj_pairs (a, b, style, plays) VALUES (?1, ?2, ?3, 1) ON CONFLICT(a, b) DO UPDATE SET plays = plays + 1, style = excluded.style",
        params![a, b, style],
    );
}

/// The song after a transition was skipped soon after it: that pairing (or
/// its cue points) didn't work.
pub fn note_skip(db: &Connection, a: i64, b: i64) {
    let _ = db.execute("UPDATE dj_pairs SET skips = skips + 1 WHERE a = ?1 AND b = ?2", params![a, b]);
}

/// Extra cost for a pairing from how often it was skipped (0 = fine).
pub fn pair_penalties(db: &Connection) -> std::collections::HashMap<(i64, i64), f64> {
    let mut out = std::collections::HashMap::new();
    if let Ok(mut q) = db.prepare("SELECT a, b, plays, skips FROM dj_pairs WHERE skips > 0") {
        let rows = q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)));
        if let Ok(rows) = rows {
            for (a, b, plays, skips) in rows.flatten() {
                out.insert((a, b), 3.0 * skips as f64 / plays.max(1) as f64);
            }
        }
    }
    out
}

// ------------------------------------------------------------ analysis

/// Decodes to mid (mono) and side at 22.05 kHz.
fn decode_mid_side(path: &Path) -> Result<(Vec<f32>, Vec<f32>), String> {
    use rodio::Source;
    let src = crate::decode::FileSource::open(path)?;
    let ch = src.channels() as usize;
    let rate = src.sample_rate();
    let mut st = Vec::new();
    let mut frame = [0.0f32; 2];
    for (i, s) in src.enumerate() {
        let c = i % ch;
        if c < 2 {
            frame[c] = s;
        }
        if c == ch - 1 {
            if ch == 1 {
                frame[1] = frame[0];
            }
            st.extend_from_slice(&frame);
        }
    }
    let st = crate::sing::resample_stereo(&st, rate, SR as u32);
    let mid = st.chunks(2).map(|f| 0.5 * (f[0] + f[1])).collect();
    let side = st.chunks(2).map(|f| 0.5 * (f[0] - f[1])).collect();
    Ok((mid, side))
}

fn pct(v: &[f32], p: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[((s.len() - 1) as f32 * p) as usize]
}

/// Every beat: the steady grid from the analysis, pulled onto the beats the
/// tracker heard when they're close (so a drummer's drift is followed).
fn beats(mid: &[f32], a: &Analysis, total: f32) -> Vec<f32> {
    let spec = dj::stft(mid, NFFT, HOP);
    let on = dj::onset_strength(&spec);
    let fps = frames_per_sec();
    let period = dj::estimate_period(&on);
    let heard: Vec<f32> = dj::track_beats(&on, period).iter().map(|&f| f as f32 / fps).collect();
    let beat = (60.0 / a.bpm.max(40.0)) as f32;
    let near = |t: f32| -> Option<f32> {
        let i = heard.partition_point(|h| *h < t);
        [i.checked_sub(1), Some(i)].into_iter().flatten().filter_map(|k| heard.get(k)).copied().filter(|h| (h - t).abs() < beat * 0.12).min_by(|x, y| (x - t).abs().partial_cmp(&(y - t).abs()).unwrap())
    };
    // the steady grid from the analysis (accurate to a few milliseconds)
    let first = a.downbeat as f32 / 1000.0;
    let k_back = (first / beat).floor() as i64;
    let grid: Vec<f32> = (-k_back..).map(|k| first + k as f32 * beat).take_while(|t| *t < total).filter(|t| *t >= 0.0).collect();
    // how far the heard beats sit from it, smoothed over 32 beats (the
    // tracker's frames are 23 ms apart, so single beats are rough)
    let off: Vec<Option<f32>> = grid.iter().map(|t| near(*t).map(|h| h - t)).collect();
    let smooth: Vec<f32> = (0..grid.len())
        .map(|k| {
            let mut v: Vec<f32> = off[k.saturating_sub(16)..(k + 17).min(grid.len())].iter().flatten().copied().collect();
            if v.len() < 6 {
                return 0.0;
            }
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let cut = v.len() / 5;
            let mid = &v[cut..v.len() - cut];
            mid.iter().sum::<f32>() / mid.len() as f32
        })
        .collect();
    // a steady song (a drum machine) keeps the exact grid; a drifting one
    // (a live drummer) follows the drift
    let mean = smooth.iter().sum::<f32>() / smooth.len().max(1) as f32;
    let spread = (smooth.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / smooth.len().max(1) as f32).sqrt();
    if spread < 0.012 {
        return grid;
    }
    grid.iter().zip(&smooth).map(|(t, o)| t + o).collect()
}

/// Reads a song closely. `vocals`: Sing's separated vocals (stereo 44.1 kHz).
pub fn compute(path: &Path, a: &Analysis, vocals: Option<&[f32]>) -> Result<Grid, String> {
    let (mid, side) = decode_mid_side(path)?;
    let total = mid.len() as f32 / SR;
    if total < 10.0 {
        return Err("too short to mix".into());
    }
    let beats = beats(&mid, a, total);
    // the downbeat is beat number k where beats[k] is the analysis downbeat
    let db = a.downbeat as f32 / 1000.0;
    let mut k0 = beats.iter().position(|b| (b - db).abs() < 0.05).unwrap_or(0);
    // sections start on a downbeat: if the music changes most often on
    // another beat of the bar, that one is beat 1
    {
        let at = |t: f32| ((t * SR) as usize).min(mid.len());
        let per_beat: Vec<(f32, f32)> = beats
            .windows(2)
            .map(|w| {
                let x = &mid[at(w[0])..at(w[1])];
                let e = (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt();
                // low end: a crude low-pass
                let mut lp = 0.0f32;
                let lo = (x.iter().map(|v| { lp += 0.02 * (v - lp); lp * lp }).sum::<f32>() / x.len().max(1) as f32).sqrt();
                (e, lo)
            })
            .collect();
        let n = per_beat.len();
        let change = |k: usize| -> f32 {
            if k < 8 || k + 8 > n {
                return 0.0;
            }
            let m = |a: usize, b: usize, f: &dyn Fn(&(f32, f32)) -> f32| per_beat[a..b].iter().map(f).sum::<f32>() / (b - a) as f32;
            (m(k, k + 8, &|x| x.0) - m(k - 8, k, &|x| x.0)).abs() + (m(k, k + 8, &|x| x.1) - m(k - 8, k, &|x| x.1)).abs() * 2.0
        };
        let ch: Vec<f32> = (0..n).map(change).collect();
        let top = pct(&ch, 0.97).max(1e-9);
        // only the peaks: the exact beat where something changes
        let peak = |k: usize| k > 0 && k + 1 < n && ch[k] >= ch[k - 1] && ch[k] > ch[k + 1] && ch[k] > top * 0.4;
        let score = |p: usize| -> f32 { (0..n).filter(|k| (*k as isize - p as isize).rem_euclid(4) == 0 && peak(*k)).map(|k| ch[k]).sum() };
        let now = score(k0 % 4);
        let (bp, bs) = (0..4).map(|p| (p, score(p))).max_by(|a, b| a.1.partial_cmp(&b.1).unwrap()).unwrap();
        if bp != k0 % 4 && bs > now * 1.5 && bs > 0.0 {
            k0 = k0 - k0 % 4 + bp;
        }
    }
    let bars: Vec<f32> = beats.iter().enumerate().filter(|(i, _)| (*i as isize - k0 as isize).rem_euclid(4) == 0).map(|(_, t)| *t).collect();
    let nb = bars.len();
    let span = |i: usize| -> (usize, usize) {
        let s = (bars[i] * SR) as usize;
        let e = bars.get(i + 1).map(|t| (*t * SR) as usize).unwrap_or(mid.len()).min(mid.len());
        (s.min(mid.len()), e)
    };
    // loudness, low end, and a coarse spectrum per bar (for section changes)
    let spec = dj::stft(&mid, NFFT, HOP);
    let sspec = dj::stft(&side, NFFT, HOP);
    let fps = frames_per_sec();
    let bin_hz = SR / NFFT as f32;
    let band = |lo: f32, hi: f32| ((lo / bin_hz) as usize, ((hi / bin_hz) as usize).min(NFFT / 2));
    let (l0, l1) = band(20.0, 150.0);
    let (v0, v1) = band(250.0, 3500.0);
    let mut rms = Vec::with_capacity(nb);
    let mut bass = Vec::with_capacity(nb);
    let mut vocal_est = Vec::with_capacity(nb);
    let mut prof: Vec<[f32; 24]> = Vec::with_capacity(nb);
    for i in 0..nb {
        let (s, e) = span(i);
        let x = &mid[s..e.max(s)];
        rms.push(if x.is_empty() { 0.0 } else { (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt() });
        let (f0, f1) = (((s as f32 / SR) * fps) as usize, (((e as f32 / SR) * fps) as usize).min(spec.len()));
        let mut lo = 0.0;
        let mut vm = 0.0;
        let mut vs = 0.0;
        let mut all = 0.0;
        let mut p = [0.0f32; 24];
        for f in f0..f1.max(f0) {
            let fr = &spec[f];
            lo += fr[l0..l1].iter().map(|v| v * v).sum::<f32>();
            vm += fr[v0..v1].iter().map(|v| v * v).sum::<f32>();
            vs += sspec[f][v0..v1].iter().map(|v| v * v).sum::<f32>();
            all += fr.iter().map(|v| v * v).sum::<f32>();
            for (k, v) in fr.iter().enumerate().skip(1) {
                // 24 bands spaced evenly in pitch
                let hz = k as f32 * bin_hz;
                let b = ((hz / 40.0).max(1.0).log2() * 4.0) as usize;
                p[b.min(23)] += v;
            }
        }
        let n = (f1.max(f0 + 1) - f0) as f32;
        bass.push((lo / n).sqrt());
        // centre-panned voice band, above what the sides carry
        vocal_est.push(((vm - 1.6 * vs).max(0.0) / all.max(1e-9)).sqrt());
        let l = p.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        p.iter_mut().for_each(|v| *v /= l);
        prof.push(p);
    }
    let norm = |v: &[f32]| -> Vec<f32> {
        let top = pct(v, 0.95).max(1e-9);
        v.iter().map(|x| (x / top).min(1.0)).collect()
    };
    let energy = norm(&rms);
    let bass = norm(&bass);
    // singing per bar
    let (vocal, vocals_from) = match vocals {
        Some(v) => (vocal_from_separated(v, &bars, &rms, total), "separated".to_string()),
        None => {
            let lo = pct(&vocal_est, 0.25);
            let hi = pct(&vocal_est, 0.9).max(lo + 1e-6);
            // only clearly sung bars count: an estimate is easily fooled by
            // a lead synth in the middle of the mix
            let est: Vec<f32> = vocal_est.iter().zip(&energy).map(|(v, e)| if *e < 0.15 { 0.0 } else { (((v - lo) / (hi - lo)).clamp(0.0, 1.0) - 0.3).max(0.0) / 0.7 }).collect();
            (est, "estimated".to_string())
        }
    };
    // where sections change: the sound of the 4 bars after vs the 4 before
    let novelty: Vec<f32> = (0..nb)
        .map(|i| {
            if i < 2 || i + 2 > nb {
                return 0.0;
            }
            let avg = |from: usize, to: usize| -> [f32; 24] {
                let mut a = [0.0f32; 24];
                for p in &prof[from..to] {
                    for k in 0..24 {
                        a[k] += p[k];
                    }
                }
                a
            };
            let (x, y) = (avg(i.saturating_sub(4), i), avg(i, (i + 4).min(nb)));
            let dot: f32 = (0..24).map(|k| x[k] * y[k]).sum();
            let nx = x.iter().map(|v| v * v).sum::<f32>().sqrt();
            let ny = y.iter().map(|v| v * v).sum::<f32>().sqrt();
            let timbre = 1.0 - dot / (nx * ny).max(1e-9);
            let loud = (energy[i..(i + 4).min(nb)].iter().sum::<f32>() / 4.0 - energy[i.saturating_sub(4)..i].iter().sum::<f32>() / 4.0).abs();
            let voice = (vocal[i..(i + 2).min(nb)].iter().sum::<f32>() / 2.0 - vocal[i.saturating_sub(2)..i].iter().sum::<f32>() / 2.0).abs();
            timbre * 4.0 + loud + 0.5 * voice
        })
        .collect();
    // 8-bar phrases: the phase that lands on the most section changes
    let mut best = (f32::MIN, 0usize);
    for p in 0..8 {
        let s: f32 = novelty.iter().enumerate().filter(|(i, _)| i % 8 == p).map(|(_, v)| *v).sum();
        if s > best.0 {
            best = (s, p);
        }
    }
    let ph = best.1;
    let strong = pct(&novelty, 0.9).max(1e-6);
    let mut phrases: Vec<usize> = (0..nb).filter(|i| i % 8 == ph || (i % 4 == ph % 4 && novelty[*i] >= strong)).collect();
    if phrases.first() != Some(&0) && ph > 0 && ph < 8 {
        // a pickup before the first full phrase
        phrases.insert(0, 0);
    }
    let mut g = Grid { bpm: a.bpm, beats, bars, phrases, energy, bass, vocal, rms, vocals_from, cue_in: vec![], cue_out: vec![] };
    find_cues(&mut g);
    Ok(g)
}

fn vocal_from_separated(v: &[f32], bars: &[f32], rms: &[f32], total: f32) -> Vec<f32> {
    let r = crate::sing::RATE as f32;
    (0..bars.len())
        .map(|i| {
            let s = ((bars[i] * r) as usize * 2).min(v.len());
            let e = ((bars.get(i + 1).copied().unwrap_or(total) * r) as usize * 2).min(v.len());
            if e <= s {
                return 0.0;
            }
            let vr = (v[s..e].iter().map(|x| x * x).sum::<f32>() / (e - s) as f32).sqrt();
            // singing that's a real part of the bar (not a breath or bleed)
            let rel = vr / rms[i].max(1e-6);
            ((rel - 0.08) / 0.17).clamp(0.0, 1.0) * if vr > 0.004 { 1.0 } else { 0.0 }
        })
        .collect()
}

/// Updates the singing from Sing's separated vocals, without decoding again.
pub fn with_vocals(mut g: Grid, v: &[f32]) -> Grid {
    let total = g.bars.last().copied().unwrap_or(0.0) + g.bar_len(g.bars.len().saturating_sub(2));
    g.vocal = vocal_from_separated(v, &g.bars, &g.rms, total);
    g.vocals_from = "separated".into();
    find_cues(&mut g);
    g
}

pub fn find_cues(g: &mut Grid) {
    let nb = g.bars.len();
    g.cue_in.clear();
    g.cue_out.clear();
    if nb < 8 {
        return;
    }
    let mean = |v: &[f32], a: usize, b: usize| -> f32 {
        let b = b.min(v.len());
        if a >= b {
            0.0
        } else {
            v[a..b].iter().sum::<f32>() / (b - a) as f32
        }
    };
    // where the music really starts
    let start = g.energy.iter().position(|e| *e > 0.2).unwrap_or(0);
    // the drop: the biggest rise in loudness and low end at a phrase start,
    // in the first two thirds
    let drop = g
        .phrases
        .iter()
        .copied()
        .filter(|&i| i >= 4 && i < nb * 2 / 3)
        .max_by(|&x, &y| {
            let rise = |i: usize| (mean(&g.energy, i, i + 4) - mean(&g.energy, i - 4, i)) + 0.7 * (mean(&g.bass, i, i + 4) - mean(&g.bass, i - 4, i));
            rise(x).partial_cmp(&rise(y)).unwrap()
        })
        .filter(|&i| mean(&g.energy, i, i + 4) - mean(&g.energy, i.saturating_sub(4), i) > 0.12);
    let first_vocal = g.vocal.iter().position(|v| *v >= 0.4).unwrap_or(nb);
    let snap_start = g.phrases.iter().copied().filter(|p| *p <= start).last().unwrap_or(start);
    g.cue_in.push(Cue { at: g.bars[snap_start], bar: snap_start, kind: "start".into(), clear: g.clear_from(snap_start) });
    for &p in &g.phrases {
        if p <= snap_start || p > nb / 2 {
            continue;
        }
        let kind = if Some(p) == drop {
            "drop"
        } else if p < first_vocal {
            "intro"
        } else {
            "phrase"
        };
        g.cue_in.push(Cue { at: g.bars[p], bar: p, kind: kind.into(), clear: g.clear_from(p) });
    }
    // ways out: phrase starts in the second half
    let last_v = g.last_vocal_bar().unwrap_or(0);
    let end = g.energy.iter().rposition(|e| *e > 0.2).unwrap_or(nb - 1);
    for &p in &g.phrases {
        if p < nb / 2 || p + 2 > end {
            continue;
        }
        let dip = mean(&g.energy, p, p + 4) < mean(&g.energy, p.saturating_sub(8), p) - 0.15;
        let kind = if p > last_v {
            "outro"
        } else if dip {
            "break"
        } else {
            "phrase"
        };
        let clear = g.clear_from(p).min(end.saturating_sub(p));
        g.cue_out.push(Cue { at: g.bars[p], bar: p, kind: kind.into(), clear });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up song: 8 bars of drums, 16 with a "voice" in the middle and
    /// bass, 8 of drums and bass only. The grid should find its bars, its
    /// phrases, where the voice is, and cue points around it.
    #[test]
    fn reads_a_song() {
        let rate = 44100usize;
        let bpm = 120.0f32;
        let beat = 60.0 / bpm;
        let bars = 40;
        let n = (bars as f32 * 4.0 * beat * rate as f32) as usize;
        let mut st = vec![0.0f32; n * 2];
        let mut seed = 1u32;
        for i in 0..n {
            let t = i as f32 / rate as f32;
            let bar = (t / (4.0 * beat)) as usize;
            let b = (t / beat).fract() * beat;
            // kick on every beat
            let mut l = if b < 0.08 { (2.0 * std::f32::consts::PI * 55.0 * b).sin() * (1.0 - b / 0.08) * 0.8 } else { 0.0 };
            // hats panned wide on the off-beats
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            let off = ((t / beat) + 0.5).fract() * beat;
            let hat = if off < 0.02 { noise * 0.3 } else { 0.0 };
            let mut r = l;
            l += hat;
            r -= hat;
            if (8..32).contains(&bar) {
                // bass
                let bs = (2.0 * std::f32::consts::PI * 82.4 * t).sin() * 0.25;
                l += bs;
                r += bs;
            }
            if (8..24).contains(&bar) {
                // a voice in the centre, wobbling in pitch
                let f = 330.0 * (1.0 + 0.02 * (2.0 * std::f32::consts::PI * 5.0 * t).sin());
                let v = ((2.0 * std::f32::consts::PI * f * t).sin() + 0.5 * (4.0 * std::f32::consts::PI * f * t).sin()) * 0.2;
                l += v;
                r += v;
            }
            st[i * 2] = l;
            st[i * 2 + 1] = r;
        }
        let dir = std::env::temp_dir().join("gleam-grid-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("song.wav");
        crate::convert::write_wav_for_tests(&path, &st, rate as u32, 2).unwrap();
        let y = dj::decode_mono(&path).unwrap();
        let a = dj::analyze(&y).unwrap();
        assert!((a.bpm - 120.0).abs() < 1.0, "bpm {}", a.bpm);
        let g = compute(&path, &a, None).unwrap();
        // bars two seconds apart, starting on a bar line
        assert!((g.bars.len() as i32 - bars as i32).abs() <= 1, "{} bars", g.bars.len());
        for w in g.bars.windows(2) {
            assert!((w[1] - w[0] - 2.0).abs() < 0.03, "bar {:?}", w);
        }
        assert!(g.bars.iter().all(|b| ((b + 0.02) % 2.0) < 0.06), "bars off the grid: {:?}", &g.bars[..4]);
        // phrases every 8 bars from bar 0
        for p in [8usize, 16, 24, 32] {
            assert!(g.phrases.contains(&p), "phrase {p} missing: {:?}", g.phrases);
        }
        // the voice: bars 8..24
        let sung: Vec<usize> = g.vocal.iter().enumerate().filter(|(_, v)| **v >= 0.4).map(|(i, _)| i).collect();
        assert!(sung.iter().all(|i| (7..25).contains(i)) && sung.len() >= 12, "singing in bars {sung:?}");
        // a way out after the singing, a way in before it
        assert!(g.cue_out.iter().any(|c| c.kind == "outro" && c.bar >= 24), "{:?}", g.cue_out);
        assert!(g.cue_in.first().map(|c| c.bar == 0).unwrap_or(false), "{:?}", g.cue_in);
    }
}

// ------------------------------------------------------------ cache

use parking_lot::Mutex as PMutex;
use std::collections::HashMap;
use std::sync::Arc;

static CACHE: PMutex<Option<HashMap<String, Arc<Grid>>>> = PMutex::new(None);

/// A grid already read into memory.
pub fn cached(path: &str) -> Option<Arc<Grid>> {
    CACHE.lock().as_ref().and_then(|c| c.get(path).cloned())
}

fn remember(path: &str, g: Grid) -> Arc<Grid> {
    let g = Arc::new(g);
    let mut c = CACHE.lock();
    let map = c.get_or_insert_with(HashMap::new);
    if map.len() > 400 {
        map.clear();
    }
    map.insert(path.to_string(), g.clone());
    g
}

/// The grid from memory or the library database (doesn't analyse).
pub fn load(db: &Connection, path: &str) -> Option<Arc<Grid>> {
    if let Some(g) = cached(path) {
        return Some(g);
    }
    get(db, path).map(|g| remember(path, g))
}

/// The grid, analysing the song if needed (slow: run it off the UI). Uses
/// Sing's separated vocals when they exist, and upgrades a grid that only
/// estimated the singing once they do.
pub fn ensure(db: &PMutex<Connection>, path: &str, a: &Analysis) -> Option<Arc<Grid>> {
    let have = load(&db.lock(), path);
    if let Some(g) = &have {
        if g.vocals_from == "separated" {
            return have;
        }
        match crate::sing::cached(path) {
            Some(v) => {
                let g2 = with_vocals((**g).clone(), &v);
                let _ = put(&db.lock(), path, &g2);
                return Some(remember(path, g2));
            }
            None => return have,
        }
    }
    let v = crate::sing::cached(path);
    let g = compute(Path::new(path), a, v.as_deref()).ok()?;
    let _ = put(&db.lock(), path, &g);
    Some(remember(path, g))
}

/// Puts a grid in memory (tests).
#[cfg(test)]
pub fn insert_for_tests(path: &str, g: Grid) {
    remember(path, g);
}
