//! Encore DJ prep: tempo, first downbeat, key (Camelot), energy, intro and
//! outro cues for every song, the same analysis Gleam Prep (Encore's
//! desktop tool) makes with librosa, written to the iPod's analysis.txt.
//!
//! One decode of each file also gives its Chromaprint fingerprint, used by
//! AcoustID lookups and the duplicate finder.

use crate::db::Analysis;
use rustfft::{num_complex::Complex, FftPlanner};
use std::path::Path;

pub const SR: f32 = 22050.0;
pub(crate) const HOP: usize = 512;
pub(crate) const NFFT: usize = 2048;

// ------------------------------------------------------------------ decoding

/// Decodes a file to mono at 22.05 kHz.
pub fn decode_mono(path: &Path) -> Result<Vec<f32>, String> {
    use rodio::Source;
    let src = crate::decode::FileSource::open(path)?;
    let ch = src.channels() as usize;
    let rate = src.sample_rate() as f32;
    let mut mono = Vec::with_capacity((rate * 300.0) as usize);
    let mut acc = 0.0f32;
    let mut n = 0usize;
    for s in src {
        acc += s;
        n += 1;
        if n == ch {
            mono.push(acc / ch as f32);
            acc = 0.0;
            n = 0;
        }
        if mono.len() > (rate * 900.0) as usize {
            break; // 15 minutes is plenty to analyse a mix-length track
        }
    }
    Ok(resample(&mono, rate, SR))
}

fn resample(x: &[f32], from: f32, to: f32) -> Vec<f32> {
    if (from - to).abs() < 1.0 {
        return x.to_vec();
    }
    // Box-filter first when going down a lot, then interpolate.
    let factor = (from / to).floor().max(1.0) as usize;
    let pre: Vec<f32> = if factor > 1 {
        x.chunks(factor)
            .map(|c| c.iter().sum::<f32>() / c.len() as f32)
            .collect()
    } else {
        x.to_vec()
    };
    let rate = from / factor as f32;
    let n = (pre.len() as f64 * to as f64 / rate as f64) as usize;
    let step = rate as f64 / to as f64;
    (0..n)
        .map(|i| {
            let p = i as f64 * step;
            let k = p as usize;
            let f = (p - k as f64) as f32;
            let a = pre.get(k).copied().unwrap_or(0.0);
            let b = pre.get(k + 1).copied().unwrap_or(a);
            a + (b - a) * f
        })
        .collect()
}

// ------------------------------------------------------------- fingerprints

/// Chromaprint fingerprint of the first two minutes (the part AcoustID uses).
pub fn fingerprint(mono: &[f32]) -> Vec<u32> {
    use rusty_chromaprint::{Configuration, Fingerprinter};
    let cfg = Configuration::preset_test2();
    let mut fp = Fingerprinter::new(&cfg);
    if fp.start(SR as u32, 1).is_err() {
        return Vec::new();
    }
    let n = mono.len().min((SR * 120.0) as usize);
    let pcm: Vec<i16> = mono[..n]
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect();
    fp.consume(&pcm);
    fp.finish();
    fp.fingerprint().to_vec()
}

/// The compressed, base64 form AcoustID's lookup takes.
pub fn encode_fingerprint(raw: &[u32]) -> String {
    use base64::Engine;
    use rusty_chromaprint::{Configuration, FingerprintCompressor};
    let cfg = Configuration::preset_test2();
    let bytes = FingerprintCompressor::from(&cfg).compress(raw);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// How alike two fingerprints are, 0..1 (1 = the same recording). Tries
/// small offsets, since two rips rarely start on the same sample.
pub fn similarity(a: &[u32], b: &[u32]) -> f32 {
    if a.len() < 20 || b.len() < 20 {
        return 0.0;
    }
    let mut best = 0.0f32;
    for off in -12i32..=12 {
        let (mut bits, mut n) = (0u32, 0u32);
        for i in 0..a.len().min(b.len()) {
            let j = i as i32 + off;
            if j < 0 || j as usize >= b.len() {
                continue;
            }
            bits += (a[i] ^ b[j as usize]).count_ones();
            n += 1;
        }
        if n > 50 {
            best = best.max(1.0 - bits as f32 / (n as f32 * 32.0));
        }
    }
    // unrelated audio scores about 0.5 (half the bits agree by chance)
    ((best - 0.5) * 2.0).clamp(0.0, 1.0)
}

// ------------------------------------------------------------------ helpers

fn hann(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos())
        .collect()
}

/// Magnitude spectrogram, frames centred like librosa (reflect padding).
pub(crate) fn stft(y: &[f32], nfft: usize, hop: usize) -> Vec<Vec<f32>> {
    let pad = nfft / 2;
    let get = |i: isize| -> f32 {
        let n = y.len() as isize;
        if n == 0 {
            return 0.0;
        }
        let mut k = i;
        if k < 0 {
            k = -k;
        }
        if k >= n {
            k = 2 * (n - 1) - k;
        }
        y[k.clamp(0, n - 1) as usize]
    };
    let frames = 1 + y.len() / hop;
    let win = hann(nfft);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nfft);
    let mut out = Vec::with_capacity(frames);
    let mut buf = vec![Complex::new(0.0f32, 0.0); nfft];
    for f in 0..frames {
        let start = (f * hop) as isize - pad as isize;
        for i in 0..nfft {
            buf[i] = Complex::new(get(start + i as isize) * win[i], 0.0);
        }
        fft.process(&mut buf);
        out.push(buf[..nfft / 2 + 1].iter().map(|c| c.norm()).collect());
    }
    out
}

fn hz_to_mel(f: f32) -> f32 {
    2595.0 * (1.0 + f / 700.0).log10()
}
fn mel_to_hz(m: f32) -> f32 {
    700.0 * (10f32.powf(m / 2595.0) - 1.0)
}

/// Triangular mel filters: (first bin, weights) for each band.
fn mel_bank(bands: usize, nfft: usize) -> Vec<(usize, Vec<f32>)> {
    let bins = nfft / 2 + 1;
    let fmax = SR / 2.0;
    let (lo, hi) = (hz_to_mel(0.0), hz_to_mel(fmax));
    let pts: Vec<f32> = (0..bands + 2)
        .map(|i| mel_to_hz(lo + (hi - lo) * i as f32 / (bands + 1) as f32))
        .collect();
    let bin_hz = SR / nfft as f32;
    (0..bands)
        .map(|b| {
            let (l, c, r) = (pts[b], pts[b + 1], pts[b + 2]);
            let first = (l / bin_hz).floor() as usize;
            let last = ((r / bin_hz).ceil() as usize).min(bins - 1);
            let w = (first..=last)
                .map(|k| {
                    let f = k as f32 * bin_hz;
                    if f <= l || f >= r {
                        0.0
                    } else if f <= c {
                        (f - l) / (c - l)
                    } else {
                        (r - f) / (r - c)
                    }
                })
                .collect();
            (first, w)
        })
        .collect()
}

pub(crate) fn median(v: &[f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    s[s.len() / 2]
}

fn corr(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len() as f32;
    let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..a.len() {
        num += (a[i] - ma) * (b[i] - mb);
        da += (a[i] - ma).powi(2);
        db += (b[i] - mb).powi(2);
    }
    if da == 0.0 || db == 0.0 {
        return 0.0;
    }
    num / (da.sqrt() * db.sqrt())
}

// ----------------------------------------------------------------- tempo

/// librosa-style onset strength: positive change in log-mel energy.
pub(crate) fn onset_strength(spec: &[Vec<f32>]) -> Vec<f32> {
    let bank = mel_bank(64, NFFT);
    let mel: Vec<Vec<f32>> = spec
        .iter()
        .map(|fr| {
            bank.iter()
                .map(|(first, w)| {
                    w.iter()
                        .enumerate()
                        .map(|(i, wi)| wi * fr[first + i] * fr[first + i])
                        .sum::<f32>()
                })
                .collect()
        })
        .collect();
    let top = mel
        .iter()
        .flat_map(|r| r.iter())
        .cloned()
        .fold(1e-10f32, f32::max);
    let db: Vec<Vec<f32>> = mel
        .iter()
        .map(|r| {
            r.iter()
                .map(|v| (10.0 * (v.max(1e-10) / top).log10()).max(-80.0))
                .collect()
        })
        .collect();
    let mut on = vec![0.0f32; db.len()];
    for t in 1..db.len() {
        let s: f32 = db[t]
            .iter()
            .zip(&db[t - 1])
            .map(|(a, b)| (a - b).max(0.0))
            .sum();
        on[t] = s / 64.0;
    }
    on
}

pub(crate) fn frames_per_sec() -> f32 {
    SR / HOP as f32
}

/// Global tempo from the onset autocorrelation, weighted toward 120 BPM the
/// way librosa's prior does (one octave either side).
pub(crate) fn estimate_period(on: &[f32]) -> f32 {
    let fps = frames_per_sec();
    let n = on.len();
    let mean = on.iter().sum::<f32>() / n.max(1) as f32;
    let x: Vec<f32> = on.iter().map(|v| v - mean).collect();
    let min_lag = (fps * 60.0 / 240.0) as usize;
    let max_lag = ((fps * 60.0 / 40.0) as usize).min(n / 2);
    let mut ac = vec![0.0f32; max_lag + 2];
    for (lag, slot) in ac
        .iter_mut()
        .enumerate()
        .take(max_lag + 2)
        .skip(min_lag.max(1))
    {
        let mut s = 0.0;
        for i in 0..n - lag {
            s += x[i] * x[i + lag];
        }
        *slot = s / (n - lag) as f32;
    }
    // A true beat period also lines up at 2x and 4x its length, a wrong one
    // (like 3 eighth notes) mostly doesn't: score each candidate with its
    // multiples, at quarter-frame steps since beats rarely fit whole frames.
    let at = |l: f32| -> f32 {
        let k = l.floor() as usize;
        if k + 1 >= ac.len() {
            return 0.0;
        }
        let f = l - k as f32;
        ac[k] * (1.0 - f) + ac[k + 1] * f
    };
    let max_l = (ac.len() - 2) as f32;
    let mut best = (f32::MIN, min_lag as f32);
    let mut l = min_lag.max(2) as f32;
    while l <= max_l {
        let mut score = at(l);
        if 2.0 * l <= max_l {
            score += 0.5 * at(2.0 * l);
        }
        if 4.0 * l <= max_l {
            score += 0.25 * at(4.0 * l);
        }
        let bpm = 60.0 * fps / l;
        let prior = (-0.5 * ((bpm / 120.0).log2()).powi(2)).exp();
        if score * prior > best.0 {
            best = (score * prior, l);
        }
        l += 0.25;
    }
    best.1
}

/// Ellis dynamic-programming beat tracker (what librosa.beat.beat_track uses).
pub(crate) fn track_beats(on: &[f32], period: f32) -> Vec<usize> {
    let n = on.len();
    if n < 4 || period < 1.0 {
        return Vec::new();
    }
    let sd = {
        let m = on.iter().sum::<f32>() / n as f32;
        (on.iter().map(|v| (v - m).powi(2)).sum::<f32>() / n as f32)
            .sqrt()
            .max(1e-9)
    };
    let norm: Vec<f32> = on.iter().map(|v| v / sd).collect();
    let p = period.round() as isize;
    let win: Vec<f32> = (-p..=p)
        .map(|i| (-0.5 * (i as f32 * 32.0 / period).powi(2)).exp())
        .collect();
    let local: Vec<f32> = (0..n as isize)
        .map(|i| {
            let mut s = 0.0;
            for (k, w) in win.iter().enumerate() {
                let j = i + k as isize - p;
                if j >= 0 && (j as usize) < n {
                    s += w * norm[j as usize];
                }
            }
            s
        })
        .collect();
    let tight = 100.0f32;
    let mut cum = vec![0.0f32; n];
    let mut back = vec![-1isize; n];
    let lo = (period * 2.0).round() as isize;
    let hi = (period / 2.0).round() as isize;
    let mut first = true;
    for i in 0..n as isize {
        let mut best = (f32::MIN, -1isize);
        let mut j = i - lo;
        while j <= i - hi {
            if j >= 0 {
                let txn = -tight * (((i - j) as f32 / period).ln()).powi(2);
                let s = cum[j as usize] + txn;
                if s > best.0 {
                    best = (s, j);
                }
            }
            j += 1;
        }
        let i_u = i as usize;
        if best.1 >= 0 && !(first && local[i_u] < 0.01 * local.iter().cloned().fold(0.0, f32::max))
        {
            cum[i_u] = local[i_u] + best.0;
            back[i_u] = best.1;
        } else {
            cum[i_u] = local[i_u];
        }
        if local[i_u] > 0.0 {
            first = false;
        }
    }
    // last beat: the final strong local maximum of the cumulative score
    let maxima: Vec<usize> = (1..n.saturating_sub(1))
        .filter(|&i| cum[i] > cum[i - 1] && cum[i] >= cum[i + 1])
        .collect();
    if maxima.is_empty() {
        return Vec::new();
    }
    let med = median(&maxima.iter().map(|&i| cum[i]).collect::<Vec<_>>());
    let mut last = *maxima
        .iter()
        .rev()
        .find(|&&i| cum[i] >= 0.5 * med)
        .unwrap_or(&maxima[maxima.len() - 1]);
    let mut beats = vec![last];
    while back[last] >= 0 {
        last = back[last] as usize;
        beats.push(last);
    }
    beats.reverse();
    // trim weak beats at both ends (quiet intro/outro)
    let strength: Vec<f32> = beats.iter().map(|&b| local[b]).collect();
    let thr = 0.5 * (strength.iter().map(|v| v * v).sum::<f32>() / strength.len() as f32).sqrt();
    let s = strength.iter().position(|&v| v >= thr).unwrap_or(0);
    let e = strength
        .iter()
        .rposition(|&v| v >= thr)
        .unwrap_or(beats.len() - 1);
    beats[s..=e].to_vec()
}

// ------------------------------------------------------------------- key

// Krumhansl-Schmuckler profiles and the Camelot wheel, as in gleam_prep.py
const MAJOR: [f32; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR: [f32; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];
const CAMELOT_MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
const CAMELOT_MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
pub const PITCHES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Chroma of the harmonic part only (C2..C7), so drums don't colour the key.
fn chroma(y: &[f32]) -> [f32; 12] {
    let nfft = 8192;
    let hop = 2048;
    let spec = stft(y, nfft, hop);
    let bin_hz = SR / nfft as f32;
    let (lo, hi) = (
        (65.4 / bin_hz) as usize,
        ((2093.0 / bin_hz) as usize).min(nfft / 2),
    );
    let frames = spec.len();
    // harmonic/percussive split by median filtering (time for harmonic,
    // frequency for percussive), then a soft mask
    let k = 8usize;
    let mut out = [0.0f32; 12];
    let mut col = Vec::with_capacity(2 * k + 1);
    for t in 0..frames {
        for b in lo..hi {
            col.clear();
            for tt in t.saturating_sub(k)..(t + k + 1).min(frames) {
                col.push(spec[tt][b]);
            }
            let h = median(&col);
            col.clear();
            for bb in b.saturating_sub(k)..(b + k + 1).min(nfft / 2 + 1) {
                col.push(spec[t][bb]);
            }
            let p = median(&col);
            let mask = if h + p > 0.0 {
                h * h / (h * h + p * p)
            } else {
                0.0
            };
            let m = spec[t][b] * mask;
            if m <= 0.0 {
                continue;
            }
            let f = b as f32 * bin_hz;
            let midi = 69.0 + 12.0 * (f / 440.0).log2();
            let near = midi.round();
            let w = (1.0 - (midi - near).abs() * 2.0).max(0.0);
            let pc = (near as i32).rem_euclid(12) as usize;
            out[pc] += m * w;
        }
    }
    out
}

fn detect_key(ch: &[f32; 12]) -> (u8, char, String) {
    let mut best = (-2.0f32, 0usize, false);
    for i in 0..12 {
        for (minor, prof) in [(false, &MAJOR), (true, &MINOR)] {
            let rolled: Vec<f32> = (0..12).map(|k| prof[(k + 12 - i) % 12]).collect();
            let r = corr(ch, &rolled);
            if r > best.0 {
                best = (r, i, minor);
            }
        }
    }
    let (_, pc, minor) = best;
    let num = if minor {
        CAMELOT_MINOR[pc]
    } else {
        CAMELOT_MAJOR[pc]
    };
    (
        num,
        if minor { 'A' } else { 'B' },
        format!("{}{}", PITCHES[pc], if minor { "m" } else { "" }),
    )
}

// --------------------------------------------------------------- analysis

pub fn analyze(y: &[f32]) -> Result<Analysis, String> {
    let length_ms = (y.len() as f32 * 1000.0 / SR) as i64;
    if (y.len() as f32) < SR * 5.0 {
        return Err("too short".into());
    }
    let fps = frames_per_sec();
    let spec = stft(y, NFFT, HOP);
    let on = onset_strength(&spec);
    let period = estimate_period(&on);
    let beats = track_beats(&on, period);

    // Low end (< 150 Hz) onsets: kicks and bass, which land on the beat.
    let bin_hz = SR / NFFT as f32;
    let low_bins = (150.0 / bin_hz) as usize;
    let low: Vec<f32> = spec.iter().map(|fr| fr[..low_bins].iter().sum()).collect();
    let low_on: Vec<f32> = (0..low.len())
        .map(|i| {
            if i == 0 {
                0.0
            } else {
                (low[i] - low[i - 1]).max(0.0)
            }
        })
        .collect();
    let beat_t: Vec<f32> = beats.iter().map(|&b| b as f32 / fps).collect();

    // One steady beat grid for the whole song (Encore stores only the tempo
    // and the first downbeat, so it treats every song as a fixed grid).
    // Search tempos near the estimate and every phase for the grid that
    // lands on the most onset energy; kicks and bass count double, since
    // they land on the beat while hi-hats often sit between.
    let norm = |v: &[f32]| -> Vec<f32> {
        let m = v.iter().cloned().fold(1e-9f32, f32::max);
        v.iter().map(|x| x / m).collect()
    };
    let (on_n, low_n) = (norm(&on), norm(&low_on));
    let env: Vec<f32> = on_n.iter().zip(&low_n).map(|(a, b)| a + 2.0 * b).collect();
    let total = y.len() as f32 / SR;
    let at = |t: f32| -> f32 {
        let f = t * fps;
        let k = f.floor() as usize;
        if k + 1 >= env.len() {
            return 0.0;
        }
        // a little tolerance: the strongest frame within +-1
        let lo = k.saturating_sub(1);
        env[lo..=(k + 1).min(env.len() - 1)]
            .iter()
            .cloned()
            .fold(0.0, f32::max)
    };
    let est_bpm = if beat_t.len() >= 8 {
        let d: Vec<f32> = beat_t.windows(2).map(|w| w[1] - w[0]).collect();
        60.0 / median(&d)
    } else {
        60.0 * fps / period
    };
    let mut best = (f32::MIN, est_bpm, 0.0f32);
    let mut cand = est_bpm * 0.97;
    while cand <= est_bpm * 1.03 {
        let beat_s = 60.0 / cand;
        for ph in 0..48 {
            let phase = beat_s * ph as f32 / 48.0;
            let mut sc = 0.0;
            let mut t = phase;
            while t < total {
                sc += at(t);
                t += beat_s;
            }
            if sc > best.0 {
                best = (sc, cand, phase);
            }
        }
        cand += 0.01;
    }
    // refine the phase to a few milliseconds
    let (mut bpm, mut anchor) = (best.1, best.2);
    {
        let beat_s = 60.0 / bpm;
        let mut fine = (f32::MIN, anchor);
        let mut d = -beat_s / 48.0;
        while d <= beat_s / 48.0 {
            let mut sc = 0.0;
            let mut t = (anchor + d).rem_euclid(beat_s);
            while t < total {
                sc += at(t);
                t += beat_s;
            }
            if sc > fine.0 {
                fine = (sc, anchor + d);
            }
            d += 0.002;
        }
        anchor = fine.1.rem_euclid(beat_s);
    }
    bpm = (bpm * 100.0).round() / 100.0;
    let mut grid_s = 60.0 / bpm;
    while bpm < 70.0 {
        bpm *= 2.0;
    }
    while bpm > 180.0 {
        bpm /= 2.0;
        grid_s *= 2.0;
    }
    if (60.0 / bpm) < grid_s - 1e-4 {
        grid_s = 60.0 / bpm; // doubled tempo: every half of the old beat
    }

    let near = |t: f32| -> f32 {
        let f = (t * fps).round() as isize;
        (f - 2..=f + 2)
            .filter(|&k| k >= 0 && (k as usize) < low_on.len())
            .map(|k| low_on[k as usize])
            .fold(0.0, f32::max)
    };
    let grid = |a: f32| {
        (0..)
            .map(move |k| a + k as f32 * grid_s)
            .take_while(move |&t| t < total)
    };
    // kicks and bass land on the beat: if they sit halfway between the grid
    // lines, the grid is half a beat off
    let on_grid: f32 = grid(anchor).map(near).sum();
    let off_grid: f32 = grid(anchor + grid_s / 2.0).map(near).sum();
    if off_grid > on_grid * 1.3 {
        anchor = (anchor + grid_s / 2.0).rem_euclid(grid_s);
    }
    // bar phase: of the 4 beats in a bar, the one with the most low end
    let mut bar = (f32::MIN, 0usize);
    for p in 0..4 {
        let sc: f32 = grid(anchor).skip(p).step_by(4).map(near).sum();
        if sc > bar.0 {
            bar = (sc, p);
        }
    }
    // the first downbeat once the music has started
    let start = beat_t
        .first()
        .map(|t| (t - grid_s * 0.5).max(0.0))
        .unwrap_or(0.0);
    let mut k = bar.1;
    while anchor + (k as f32) * grid_s < start {
        k += 4;
    }
    let downbeat_ms = ((anchor + k as f32 * grid_s) * 1000.0).round() as i64;

    let (num, letter, _name) = detect_key(&chroma(y));

    // Energy 0..100 from loudness, onset density and brightness
    let rms: Vec<f32> = (0..spec.len())
        .map(|f| {
            let s = (f * HOP).saturating_sub(NFFT / 2);
            let e = (s + NFFT).min(y.len());
            if e <= s {
                return 0.0;
            }
            (y[s..e].iter().map(|v| v * v).sum::<f32>() / (e - s) as f32).sqrt()
        })
        .collect();
    let rms_db = 20.0 * (median(&rms) + 1e-9).log10();
    let on_med = median(&on);
    let min_gap = ((0.1 * fps) as usize).max(1);
    let mut peaks = 0usize;
    let mut last_peak: Option<usize> = None;
    for i in 1..on.len().saturating_sub(1) {
        if on[i] > on_med * 1.5
            && on[i] > on[i - 1]
            && on[i] >= on[i + 1]
            && last_peak.is_none_or(|lp| i - lp >= min_gap)
        {
            peaks += 1;
            last_peak = Some(i);
        }
    }
    let onset_rate = peaks as f32 / (length_ms as f32 / 1000.0);
    let centroids: Vec<f32> = spec
        .iter()
        .map(|fr| {
            let tot: f32 = fr.iter().sum();
            if tot <= 0.0 {
                0.0
            } else {
                fr.iter()
                    .enumerate()
                    .map(|(k, m)| k as f32 * bin_hz * m)
                    .sum::<f32>()
                    / tot
            }
        })
        .collect();
    let centroid = median(&centroids);
    let c = |v: f32| v.clamp(0.0, 1.0);
    let e = c((rms_db + 32.0) / 24.0) * 0.45
        + c(onset_rate / 5.0) * 0.30
        + c(centroid / 3500.0) * 0.15
        + c((bpm - 70.0) / 80.0) * 0.10;
    let energy = (e * 100.0).round() as i64;

    // Intro end / outro start from the loudness envelope, snapped to bars
    let win = ((fps * 2.0) as usize).max(1);
    let smooth: Vec<f32> = (0..rms.len())
        .map(|i| {
            let s = i.saturating_sub(win / 2);
            let e = (i + win / 2 + 1).min(rms.len());
            rms[s..e].iter().sum::<f32>() / win as f32
        })
        .collect();
    let level = median(&smooth) * 0.8;
    let t = |f: usize| (f as f32 * HOP as f32 * 1000.0 / SR) as i64;
    let first_above = smooth.iter().position(|&v| v > level);
    let last_above = smooth.iter().rposition(|&v| v > level);
    let bar_ms = 4.0 * 60000.0 / bpm;
    let snap = |ms: i64| -> i64 {
        let k = ((ms - downbeat_ms) as f32 / bar_ms).round();
        (downbeat_ms as f32 + k.max(0.0) * bar_ms) as i64
    };
    let intro_ms = snap(first_above.map(t).unwrap_or(0));
    let mut outro_ms =
        snap(last_above.map(t).unwrap_or(length_ms)).min(snap(length_ms - (4.0 * bar_ms) as i64));
    outro_ms = outro_ms.max((length_ms as f32 * 0.5) as i64);

    Ok(Analysis {
        bpm: (bpm * 10.0).round() as f64 / 10.0,
        key: format!("{num}{letter}"),
        energy,
        downbeat: downbeat_ms,
        intro: intro_ms,
        outro: outro_ms,
        length: length_ms,
    })
}

/// Analysis and fingerprint of one file, from one decode.
pub fn analyze_file(path: &Path) -> Result<(Analysis, Vec<u32>), String> {
    let y = decode_mono(path)?;
    let fp = fingerprint(&y);
    let a = analyze(&y)?;
    Ok((a, fp))
}

/// Camelot code ("8A") to a key name ("Am").
pub fn key_name(camelot: &str) -> String {
    let (num, letter) = camelot.split_at(camelot.len().saturating_sub(1));
    let Ok(n) = num.parse::<u8>() else {
        return String::new();
    };
    let table = if letter == "A" {
        &CAMELOT_MINOR
    } else {
        &CAMELOT_MAJOR
    };
    table
        .iter()
        .position(|&x| x == n)
        .map(|pc| format!("{}{}", PITCHES[pc], if letter == "A" { "m" } else { "" }))
        .unwrap_or_default()
}

// ------------------------------------------------------------- Encore file

/// FNV-1a over the UTF-8 bytes with ASCII letters lower-cased: the hash
/// Encore's analysis.c uses to find a song.
pub fn enc_hash(text: &str) -> u32 {
    let mut h: u32 = 0x811C9DC5;
    for mut b in text.bytes() {
        if b.is_ascii_uppercase() {
            b += 32;
        }
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

/// One line of analysis.txt (Gleam Prep v1 format).
pub fn analysis_line(device_path: &str, a: &Analysis) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        device_path,
        (a.bpm * 10.0).round() as i64,
        a.key,
        a.energy,
        a.downbeat,
        a.intro,
        a.outro,
        a.length
    )
}

pub const ANALYSIS_HEADER: &str =
    "# Gleam Prep analysis v1: path|bpm*10|camelot|energy|downbeat_ms|intro_ms|outro_ms|length_ms";

// --------------------------------------------------------------- waveforms

#[derive(serde::Serialize, Default)]
pub struct Waveform {
    pub from: f64,
    pub to: f64,
    /// loudest sample in each slice, 0..1
    pub peaks: Vec<f32>,
    /// share of bass in each slice, 0..1 (for colouring kicks)
    pub lows: Vec<f32>,
}

/// A stretch of a song as `points` slices, for the Mix editor.
pub fn waveform(path: &Path, from: f64, to: f64, points: usize) -> Result<Waveform, String> {
    use rodio::Source;
    let mut src = crate::decode::FileSource::open(path)?;
    let rate = src.sample_rate() as f64;
    let ch = src.channels() as usize;
    let from = from.max(0.0);
    if from > 0.0 {
        let _ = src.try_seek(std::time::Duration::from_secs_f64(from));
    }
    let frames = ((to - from).max(0.1) * rate) as usize;
    let points = points.clamp(16, 4000);
    let per = (frames / points).max(1);
    let a = 1.0 - (-2.0 * std::f32::consts::PI * 150.0 / rate as f32).exp();
    let mut lp = 0.0f32;
    let mut w = Waveform {
        from,
        to,
        ..Default::default()
    };
    let (mut peak, mut lo, mut all, mut n) = (0.0f32, 0.0f32, 0.0f32, 0usize);
    let mut frame_sum = 0.0f32;
    for (i, s) in src.enumerate() {
        frame_sum += s;
        if (i + 1) % ch != 0 {
            continue;
        }
        let m = frame_sum / ch as f32;
        frame_sum = 0.0;
        lp += a * (m - lp);
        peak = peak.max(m.abs());
        lo += lp * lp;
        all += m * m;
        n += 1;
        if n == per {
            w.peaks.push(peak.min(1.0));
            w.lows.push(if all > 0.0 {
                (lo / all).sqrt().min(1.0)
            } else {
                0.0
            });
            peak = 0.0;
            lo = 0.0;
            all = 0.0;
            n = 0;
            if w.peaks.len() >= points {
                break;
            }
        }
    }
    Ok(w)
}
