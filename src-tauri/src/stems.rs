//! Stems Pro: splits a song into its parts while it plays, and lets you turn
//! each one up, down or off.
//!
//! - vocals: Sing's AI vocal model (MDX-Net Kim Vocal 2), shared cache
//! - drums, bass: KUIELab MDX-Net models (from the Ultimate Vocal Remover
//!   model collection), run by ONNX Runtime like Sing
//! - the drum kit, from the drum part: kick, snare, toms, hi-hats, cymbals,
//!   split by sound (frequency and how each hit rings), not by AI
//! - everything else (guitars, keys, synths, strings): what's left, so the
//!   parts always add up to the song exactly

use crate::sing::{self, MdxParams, Separator};
use parking_lot::Mutex;
use rustfft::{num_complex::Complex, FftPlanner};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub const PARTS: [&str; 8] = ["vocals", "bass", "kick", "snare", "toms", "hihat", "cymbals", "other"];
pub const PART_NAMES: [&str; 8] = ["Vocals", "Bass", "Kick", "Snare", "Toms", "Hi-Hats", "Cymbals", "Everything Else"];

const MODEL_BASE: &str = "https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/";
const DRUMS: (&str, MdxParams) = ("kuielab_a_drums.onnx", MdxParams { n_fft: 4096, hop: 1024, dim_f: 2048, dim_t: 512, compensate: 1.035 });
const BASS: (&str, MdxParams) = ("kuielab_a_bass.onnx", MdxParams { n_fft: 16384, hop: 1024, dim_f: 2048, dim_t: 512, compensate: 1.035 });
const MODEL_BYTES: u64 = 29_703_204;

#[derive(serde::Serialize, Clone, Debug)]
pub struct StemsInfo {
    pub supported: bool,
    pub installed: bool,
    pub download_mb: u32,
    pub parts: Vec<(String, String)>,
}

fn dir() -> PathBuf {
    if let Ok(d) = std::env::var("GLEAM_STEMS_DIR") {
        return PathBuf::from(d);
    }
    let d = crate::settings::data_dir().join("stems");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn cache_dir() -> PathBuf {
    let d = dir().join("cache");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn info() -> StemsInfo {
    let s = sing::info();
    // a model only counts when it's whole (a cut-off download is smaller)
    let models = [DRUMS.0, BASS.0].iter().all(|f| model_ok(&dir().join(f)));
    StemsInfo {
        supported: s.supported,
        installed: s.supported && s.installed && models,
        download_mb: if s.installed { 60 } else { 140 },
        parts: PARTS.iter().zip(PART_NAMES).map(|(a, b)| (a.to_string(), b.to_string())).collect(),
    }
}

/// Downloads what Stems Pro needs: Sing's vocal model (if missing) and the
/// drum and bass models.
pub fn install(net: &crate::online::Net, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
    let total = MODEL_BYTES * 2 + if sing::info().installed { 0 } else { 80_000_000 };
    let mut done = 0u64;
    if !sing::info().installed {
        sing::install(net, &|d, _| progress(d.min(80_000_000), total))?;
        done = 80_000_000;
    }
    let _ = net;
    for (file, _) in [DRUMS, BASS] {
        let to = dir().join(file);
        if !model_ok(&to) {
            let _ = std::fs::remove_file(&to);
            let base = done;
            // up to three tries: a download that stops early is tried again
            let mut last = String::new();
            for _ in 0..3 {
                match download_model(&format!("{MODEL_BASE}{file}"), &to, &|n| progress(base + n.min(MODEL_BYTES), total)) {
                    Ok(()) => {
                        last.clear();
                        break;
                    }
                    Err(e) => last = e,
                }
            }
            if !last.is_empty() {
                return Err(format!("couldn't download the {file} model: {last}"));
            }
        }
        done += MODEL_BYTES;
        progress(done, total);
    }
    Ok(())
}

/// Whether a model file is all there.
fn model_ok(p: &Path) -> bool {
    std::fs::metadata(p).map(|m| m.len() == MODEL_BYTES).unwrap_or(false)
}

/// Streams a model to a .part file, checks it arrived whole, then puts it
/// in place (so a cut-off download never looks like a model).
fn download_model(url: &str, to: &Path, progress: &dyn Fn(u64)) -> Result<(), String> {
    use std::io::{Read, Write};
    let agent = ureq::AgentBuilder::new().timeout_connect(std::time::Duration::from_secs(20)).timeout_read(std::time::Duration::from_secs(60)).build();
    let r = agent.get(url).call().map_err(|e| e.to_string())?;
    let tmp = to.with_extension("part");
    let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut rd = r.into_reader();
    let mut buf = vec![0u8; 1 << 16];
    let mut n = 0u64;
    loop {
        let k = rd.read(&mut buf).map_err(|e| format!("the download stopped ({e})"))?;
        if k == 0 {
            break;
        }
        f.write_all(&buf[..k]).map_err(|e| e.to_string())?;
        n += k as u64;
        progress(n);
    }
    drop(f);
    if n != MODEL_BYTES {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("the download was incomplete ({:.1} of {:.1} MB)", n as f64 / 1e6, MODEL_BYTES as f64 / 1e6));
    }
    std::fs::rename(&tmp, to).map_err(|e| e.to_string())
}

// ------------------------------------------------------------ the cache

fn key(path: &str) -> String {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mtime = crate::library::mtime_of(Path::new(path));
    format!("{:08x}-{size}-{mtime}-t", crate::dj::enc_hash(path))
}

fn write_pcm(p: &Path, x: &[f32]) {
    let bytes: Vec<u8> = x.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let tmp = p.with_extension("part");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(tmp, p);
    }
}

fn read_pcm(p: &Path) -> Option<Vec<f32>> {
    let raw = std::fs::read(p).ok()?;
    Some(raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).collect())
}

/// Keeps the cache under 3 GB, dropping the songs used longest ago.
fn trim_cache() {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(cache_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.accessed().or_else(|_| m.modified()).ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, p) in files {
        if total < 3_000_000_000 {
            break;
        }
        let _ = std::fs::remove_file(p);
        total -= len;
    }
}

// ------------------------------------------------------------ the parts

/// A song's parts, stereo interleaved at the file's own rate, in PARTS order
/// except "other", which is whatever the rest don't cover.
pub struct StemSet {
    pub parts: Vec<Vec<f32>>,
}

/// Splits a song: from the cache when it was done before.
pub fn separate(path: &str, progress: &dyn Fn(f32, &str), cancel: &AtomicBool) -> Result<StemSet, String> {
    let k = key(path);
    let f = |n: &str| cache_dir().join(format!("{k}.{n}.pcm"));
    let (mix, _) = sing::decode_stereo(path)?;
    let vocals = match sing::cached(path) {
        Some(v) => v,
        None => {
            progress(0.0, "Finding the vocals");
            let mut s = Separator::load()?;
            let v = s.vocals(&mix, &|p| progress(p * 0.4, "Finding the vocals"), cancel)?;
            sing::store_public(path, &v);
            v
        }
    };
    let run = |name: &str, model: (&str, MdxParams), from: f32, what: &str| -> Result<Vec<f32>, String> {
        if let Some(x) = read_pcm(&f(name)) {
            return Ok(x);
        }
        progress(from, what);
        let path = dir().join(model.0);
        if !model_ok(&path) {
            // damaged or cut off: take it away so turning Stems Pro on gets it again
            let _ = std::fs::remove_file(&path);
            return Err(format!("The {what} model was damaged, so Gleam removed it. Turn Stems Pro off and on to download it again."));
        }
        let mut s = Separator::load_model(&path, model.1, what)?;
        let x = s.vocals(&mix, &|p| progress(from + p * 0.3, what), cancel)?;
        write_pcm(&f(name), &x);
        Ok(x)
    };
    let drums = run("drums", DRUMS, 0.4, "Finding the drums")?;
    let bass = run("bass", BASS, 0.7, "Finding the bass")?;
    trim_cache();
    progress(0.97, "Splitting the drum kit");
    let kit = split_kit(&drums);
    let mut parts = vec![vocals, bass];
    parts.extend(kit);
    Ok(StemSet { parts })
}

/// Splits a drum part into kick, snare, toms, hi-hats and cymbals with soft
/// masks over its spectrogram. The masks add up to one, so the five pieces
/// add up to the drum part exactly. Works through the song in blocks, so a
/// long song needs little memory.
pub fn split_kit(drums: &[f32]) -> Vec<Vec<f32>> {
    const N: usize = 2048;
    const H: usize = 512;
    const BLOCK: usize = 256;
    const MARGIN: usize = 8;
    let rate = sing::RATE as f32;
    let n = drums.len() / 2;
    let bins = N / 2 + 1;
    let hz = |b: usize| b as f32 * rate / N as f32;
    let win: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos()).collect();
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(N);
    let inv = planner.plan_fft_inverse(N);
    let frames = n / H + 2;
    let mut out = vec![vec![0.0f32; drums.len()]; 5];
    let mut buf = vec![Complex::new(0.0f32, 0.0); N];
    let smooth = |x: f32, lo: f32, hi: f32| ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    // per-bin weights that don't change: where each piece lives in frequency
    let low: Vec<f32> = (0..bins).map(|b| 1.0 - smooth(hz(b), 90.0, 160.0)).collect();
    let lowmid: Vec<f32> = (0..bins).map(|b| smooth(hz(b), 70.0, 130.0) * (1.0 - smooth(hz(b), 450.0, 900.0))).collect();
    let mid: Vec<f32> = (0..bins).map(|b| smooth(hz(b), 400.0, 900.0) * (1.0 - smooth(hz(b), 5000.0, 8000.0))).collect();
    let high: Vec<f32> = (0..bins).map(|b| smooth(hz(b), 4000.0, 7000.0)).collect();
    let noise_band: Vec<usize> = (0..bins).filter(|&b| hz(b) >= 1500.0 && hz(b) < 6000.0).collect();
    let body_band: Vec<usize> = (0..bins).filter(|&b| hz(b) >= 120.0 && hz(b) < 500.0).collect();

    let mut start = 0;
    while start < frames {
        let end = (start + BLOCK).min(frames);
        let f0 = start.saturating_sub(MARGIN);
        let f1 = (end + MARGIN).min(frames);
        let nf = f1 - f0;
        // spectra of both channels, and the mono magnitude for the decisions
        let mut spec = vec![vec![Complex::new(0.0f32, 0.0); bins * nf]; 2];
        let mut mag = vec![0.0f32; bins * nf];
        for c in 0..2 {
            for t in 0..nf {
                for i in 0..N {
                    let j = ((f0 + t) * H + i) as isize - (N / 2) as isize;
                    let v = if j >= 0 && (j as usize) < n { drums[j as usize * 2 + c] } else { 0.0 };
                    buf[i] = Complex::new(v * win[i], 0.0);
                }
                fwd.process(&mut buf);
                for b in 0..bins {
                    spec[c][t * bins + b] = buf[b];
                    mag[t * bins + b] += buf[b].norm() * 0.5;
                }
            }
        }
        // a snare hit lights up the noisy 1.5-6 kHz band at the same moment
        // as its 150-300 Hz body; toms ring lower and longer without it
        let noise: Vec<f32> = (0..nf).map(|t| noise_band.iter().map(|&b| mag[t * bins + b]).sum()).collect();
        let body: Vec<f32> = (0..nf).map(|t| body_band.iter().map(|&b| mag[t * bins + b]).sum()).collect();
        let on: Vec<f32> = (0..nf)
            .map(|t| {
                let prev = if t > 1 { noise[t - 2] } else { noise[t] };
                let rise = (noise[t] - prev).max(0.0) / (noise[t] + 1e-6);
                let ratio = noise[t] / (body[t] + 1e-6);
                (rise * 1.5 + (ratio * 0.6).min(1.0)).clamp(0.0, 1.0)
            })
            .collect();
        let mut w = [0.0f32; 5];
        let mut med = [0.0f32; 9];
        for t in (start - f0)..(end - f0) {
            // spread each snare decision over the ~80 ms a hit lasts
            let mut s = 0.0f32;
            for k in 0..7 {
                if t >= k {
                    s = s.max(on[t - k] * (1.0 - k as f32 / 8.0));
                }
            }
            let mut masks = vec![[0.0f32; 5]; bins];
            for b in 0..bins {
                // percussive vs. ringing: this frame against the median of its
                // neighbours tells a hi-hat tick from a cymbal wash
                for (k, x) in med.iter_mut().enumerate() {
                    let tt = (t + k).saturating_sub(4).min(nf - 1);
                    *x = mag[tt * bins + b];
                }
                med.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let m = mag[t * bins + b] + 1e-9;
                let perc = ((m - med[4]).max(0.0) / m).clamp(0.0, 1.0);
                w[0] = low[b] * (1.0 - 0.6 * s);
                w[1] = lowmid[b] * s + mid[b] * (0.3 + 0.7 * s) + low[b] * 0.6 * s;
                w[2] = lowmid[b] * (1.0 - s);
                w[3] = high[b] * (0.15 + 0.85 * perc) + mid[b] * (1.0 - s) * 0.35;
                w[4] = high[b] * (1.0 - perc) * 0.85 + mid[b] * (1.0 - s) * 0.35;
                let sum: f32 = w.iter().sum::<f32>() + 1e-9;
                for p in 0..5 {
                    masks[b][p] = w[p] / sum;
                }
            }
            // synthesis: inverse STFT of mask × spectrum, overlap-add with the
            // same window (Hann at 75% overlap sums to a constant 1.5)
            for p in 0..5 {
                for c in 0..2 {
                    for b in 0..bins {
                        let v = spec[c][t * bins + b] * masks[b][p];
                        buf[b] = v;
                        if b > 0 && b < bins - 1 {
                            buf[N - b] = v.conj();
                        }
                    }
                    inv.process(&mut buf);
                    for i in 0..N {
                        let j = ((f0 + t) * H + i) as isize - (N / 2) as isize;
                        if j >= 0 && (j as usize) < n {
                            out[p][j as usize * 2 + c] += buf[i].re / N as f32 * win[i] / 1.5;
                        }
                    }
                }
            }
        }
        start = end;
    }
    out
}

// ------------------------------------------------------------ the worker

#[derive(serde::Serialize, Clone, Debug, Default)]
pub struct StemJob {
    pub track_id: i64,
    /// "working", "ready", "error", "unavailable"
    pub state: String,
    pub progress: f32,
    pub message: String,
}

pub struct Worker {
    tx: std::sync::mpsc::Sender<(i64, String)>,
    pub cancel: Arc<AtomicBool>,
    pub last: Arc<Mutex<StemJob>>,
}

impl Worker {
    /// `deliver(id, parts at the file's own rate)` hands the parts to the player.
    pub fn start(deliver: Arc<dyn Fn(i64, Arc<Vec<Vec<f32>>>) + Send + Sync>, report: Arc<dyn Fn(StemJob) + Send + Sync>) -> Worker {
        let (tx, rx) = std::sync::mpsc::channel::<(i64, String)>();
        let cancel = Arc::new(AtomicBool::new(false));
        let last = Arc::new(Mutex::new(StemJob::default()));
        let (c2, l2) = (cancel.clone(), last.clone());
        std::thread::Builder::new()
            .name("gleam-stems".into())
            .spawn(move || {
                let mut done: Vec<i64> = Vec::new();
                while let Ok((id, path)) = rx.recv() {
                    if done.contains(&id) {
                        continue;
                    }
                    c2.store(false, Ordering::SeqCst);
                    let rep = |j: StemJob| {
                        *l2.lock() = j.clone();
                        report(j);
                    };
                    if !info().installed {
                        rep(StemJob { track_id: id, state: "unavailable".into(), progress: 0.0, message: "Download Stems Pro first.".into() });
                        continue;
                    }
                    let rate = crate::decode::FileSource::open(Path::new(&path)).map(|s| rodio::Source::sample_rate(&s)).unwrap_or(sing::RATE);
                    let r2 = &rep;
                    let res = separate(&path, &|p, what| r2(StemJob { track_id: id, state: "working".into(), progress: p, message: what.into() }), &c2);
                    match res {
                        Ok(set) => {
                            let parts: Vec<Vec<f32>> = set.parts.iter().map(|x| sing::resample_stereo(x, sing::RATE, rate)).collect();
                            deliver(id, Arc::new(parts));
                            done.push(id);
                            if done.len() > 6 {
                                done.remove(0);
                            }
                            rep(StemJob { track_id: id, state: "ready".into(), progress: 1.0, message: String::new() });
                        }
                        Err(e) => rep(StemJob { track_id: id, state: if e == "stopped" { "stopped".into() } else { "error".into() }, progress: 0.0, message: e }),
                    }
                }
            })
            .expect("stems thread");
        Worker { tx, cancel, last }
    }

    pub fn request(&self, id: i64, path: String) {
        let _ = self.tx.send((id, path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kit_pieces_add_up_to_the_drums() {
        // a fake beat: a low thump, a noisy crack, a high tick
        let rate = sing::RATE as f32;
        let n = (rate * 2.0) as usize;
        let mut x = vec![0.0f32; n * 2];
        let mut seed = 1u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 9) as f32 / (1u32 << 23) as f32 - 1.0
        };
        for i in 0..n {
            let t = i as f32 / rate;
            let ph = t % 0.5;
            let kick = (2.0 * std::f32::consts::PI * 55.0 * ph).sin() * (-ph * 18.0).exp();
            let sp = (t + 0.25) % 0.5;
            let snare = rnd() * (-sp * 30.0).exp() * 0.5;
            let hp = t % 0.125;
            let hat = rnd() * (-hp * 200.0).exp() * 0.2;
            let v = kick + snare + hat;
            x[i * 2] = v * 0.5;
            x[i * 2 + 1] = v * 0.5;
        }
        let parts = split_kit(&x);
        assert_eq!(parts.len(), 5);
        // the pieces add back to the input (away from the edges)
        let mut err = 0.0f32;
        let mut pow = 0.0f32;
        for i in 4096..(n * 2 - 4096) {
            let s: f32 = parts.iter().map(|p| p[i]).sum();
            err += (s - x[i]).powi(2);
            pow += x[i].powi(2);
        }
        assert!(err / pow < 1e-3, "reconstruction error {}", err / pow);
        // the kick piece holds most of the low thump
        let e = |p: &Vec<f32>| p.iter().map(|v| v * v).sum::<f32>();
        assert!(e(&parts[0]) > e(&parts[3]));
    }
}

#[cfg(test)]
mod real {
    /// Runs only with GLEAM_STEMS_TEST=<audio file> (and the models set up).
    #[test]
    fn separates_a_song() {
        let Ok(p) = std::env::var("GLEAM_STEMS_TEST") else { return };
        let t = std::time::Instant::now();
        let set = super::separate(&p, &|_, _| {}, &std::sync::atomic::AtomicBool::new(false)).unwrap();
        let (mix, _) = crate::sing::decode_stereo(&p).unwrap();
        let e = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32;
        eprintln!("took {:?}; mix {:.5}", t.elapsed(), e(&mix));
        for (n, x) in ["vocals", "bass", "kick", "snare", "toms", "hihat", "cymbals"].iter().zip(&set.parts) {
            eprintln!("{n}: {:.5}", e(x));
        }
    }
}
