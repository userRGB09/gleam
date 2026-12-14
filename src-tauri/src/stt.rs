//! Voice requests for Encore DJ: speech to text on this computer, with
//! OpenAI's Whisper (tiny, English) in ONNX form from the sherpa-onnx project.
//! The microphone audio never leaves the computer.
//!
//! The model (about 100 MB) and ONNX Runtime (shared with Sing) are
//! downloaded the first time.

use rustfft::{num_complex::Complex, FftPlanner};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

const MODEL_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-tiny.en.tar.bz2";
const MODEL_BYTES: u64 = 118_071_777;
const ENCODER: &str = "tiny.en-encoder.int8.onnx";
const DECODER: &str = "tiny.en-decoder.int8.onnx";
const TOKENS: &str = "tiny.en-tokens.txt";

pub const RATE: u32 = 16000;
const N_FFT: usize = 400;
const HOP: usize = 160;
const N_MELS: usize = 80;
const FRAMES: usize = 3000;

const SOT: i64 = 50257;
const EOT: i64 = 50256;
const NO_TIMESTAMPS: i64 = 50362;
const LAYERS: usize = 4;
const CTX: usize = 448;
const STATE: usize = 384;

#[derive(serde::Serialize, Clone, Debug)]
pub struct SttInfo {
    pub supported: bool,
    pub installed: bool,
    pub download_mb: u32,
}

fn dir() -> PathBuf {
    if let Ok(d) = std::env::var("GLEAM_STT_DIR") {
        return PathBuf::from(d);
    }
    let d = crate::settings::data_dir().join("voice");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn ort_lib() -> Option<PathBuf> {
    std::env::var("GLEAM_ORT_LIB")
        .map(PathBuf::from)
        .ok()
        .or_else(crate::sing::lib_path)
}

pub fn info() -> SttInfo {
    let supported = crate::sing::ort_package().is_some() || std::env::var("GLEAM_ORT_LIB").is_ok();
    let installed = supported
        && ort_lib().is_some_and(|p| p.exists())
        && [ENCODER, DECODER, TOKENS]
            .iter()
            .all(|f| dir().join(f).exists());
    SttInfo {
        supported,
        installed,
        download_mb: 125,
    }
}

/// Downloads ONNX Runtime (if Sing hasn't) and the speech model.
pub fn install(net: &crate::online::Net, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
    use std::io::Read;
    let total = MODEL_BYTES + 12_000_000;
    if let Some(lib) = ort_lib() {
        if !lib.exists() {
            let (url, _) = crate::sing::ort_package()
                .ok_or("voice requests aren't available on this kind of computer")?;
            let data = net
                .bytes(&url)
                .map_err(|e| format!("couldn't download ONNX Runtime: {e}"))?;
            std::fs::create_dir_all(lib.parent().unwrap()).map_err(|e| e.to_string())?;
            crate::sing::extract_library(&data, url.ends_with(".zip"), &lib)?;
        }
    }
    progress(12_000_000, total);
    if [ENCODER, DECODER, TOKENS]
        .iter()
        .all(|f| dir().join(f).exists())
    {
        progress(total, total);
        return Ok(());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(20))
        .build();
    let r = agent
        .get(MODEL_URL)
        .call()
        .map_err(|e| format!("couldn't download the speech model: {e}"))?;
    // count bytes as they arrive, and unpack while downloading
    struct Counting<'a, R: Read> {
        r: R,
        n: u64,
        f: &'a dyn Fn(u64),
    }
    impl<R: Read> Read for Counting<'_, R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let k = self.r.read(buf)?;
            self.n += k as u64;
            (self.f)(self.n);
            Ok(k)
        }
    }
    let report = |n: u64| progress(12_000_000 + n.min(MODEL_BYTES), total);
    let rd = Counting {
        r: r.into_reader(),
        n: 0,
        f: &report,
    };
    let mut t = tar::Archive::new(bzip2::read::BzDecoder::new(rd));
    let mut got = 0;
    for e in t.entries().map_err(|e| e.to_string())? {
        let mut e = e.map_err(|e| e.to_string())?;
        let name = e
            .path()
            .map_err(|e| e.to_string())?
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if [ENCODER, DECODER, TOKENS].contains(&name.as_str()) {
            let to = dir().join(&name);
            let tmp = to.with_extension("part");
            e.unpack(&tmp).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
            got += 1;
            if got == 3 {
                break;
            }
        }
    }
    if got < 3 {
        return Err("the speech model download was incomplete".into());
    }
    progress(total, total);
    Ok(())
}

// ------------------------------------------------------------ features

fn hz_to_mel(f: f64) -> f64 {
    // Slaney's mel scale (librosa's default, as Whisper uses)
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let step = (6.4f64).ln() / 27.0;
    if f >= min_log_hz {
        min_log_mel + (f / min_log_hz).ln() / step
    } else {
        f / f_sp
    }
}

fn mel_to_hz(m: f64) -> f64 {
    let (f_sp, min_log_hz) = (200.0 / 3.0, 1000.0);
    let min_log_mel = min_log_hz / f_sp;
    let step = (6.4f64).ln() / 27.0;
    if m >= min_log_mel {
        min_log_hz * (step * (m - min_log_mel)).exp()
    } else {
        f_sp * m
    }
}

/// librosa.filters.mel(sr=16000, n_fft=400, n_mels=80), row-major [80][201]
pub fn mel_filters() -> Vec<f32> {
    let bins = N_FFT / 2 + 1;
    let (lo, hi) = (hz_to_mel(0.0), hz_to_mel(RATE as f64 / 2.0));
    let pts: Vec<f64> = (0..N_MELS + 2)
        .map(|i| mel_to_hz(lo + (hi - lo) * i as f64 / (N_MELS + 1) as f64))
        .collect();
    let mut w = vec![0.0f32; N_MELS * bins];
    for m in 0..N_MELS {
        let enorm = 2.0 / (pts[m + 2] - pts[m]);
        for k in 0..bins {
            let f = k as f64 * RATE as f64 / N_FFT as f64;
            let lower = (f - pts[m]) / (pts[m + 1] - pts[m]);
            let upper = (pts[m + 2] - f) / (pts[m + 2] - pts[m + 1]);
            w[m * bins + k] = (lower.min(upper).max(0.0) * enorm) as f32;
        }
    }
    w
}

/// Whisper's log-mel features, [80][3000].
pub fn log_mel(x: &[f32]) -> Vec<f32> {
    let bins = N_FFT / 2 + 1;
    let pad = N_FFT / 2;
    let n = x.len();
    let get = |i: isize| -> f32 {
        // reflect padding
        if n == 0 {
            return 0.0;
        }
        let mut j = i;
        if j < 0 {
            j = -j;
        }
        if j as usize >= n {
            j = 2 * (n as isize - 1) - j;
        }
        x[j.clamp(0, n as isize - 1) as usize]
    };
    let padded = n + 2 * pad;
    let frames = if padded >= N_FFT {
        (padded - N_FFT) / HOP + 1
    } else {
        1
    };
    let frames = frames.saturating_sub(1).max(1);
    let win: Vec<f32> = (0..N_FFT)
        .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / N_FFT as f64).cos()) as f32)
        .collect();
    let fb = mel_filters();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N_FFT);
    let mut buf = vec![Complex::new(0.0f32, 0.0); N_FFT];
    let mut power = vec![0.0f32; bins];
    let mut mel = vec![0.0f32; frames * N_MELS]; // [frame][mel]
    for t in 0..frames {
        for i in 0..N_FFT {
            buf[i] = Complex::new(get((t * HOP + i) as isize - pad as isize) * win[i], 0.0);
        }
        fft.process(&mut buf);
        for k in 0..bins {
            power[k] = buf[k].norm_sqr();
        }
        for m in 0..N_MELS {
            let row = &fb[m * bins..(m + 1) * bins];
            mel[t * N_MELS + m] = row.iter().zip(&power).map(|(a, b)| a * b).sum();
        }
    }
    let mut frames_used = frames;
    if frames > FRAMES {
        frames_used = FRAMES - 50;
        mel.truncate(frames_used * N_MELS);
        mel.extend(std::iter::repeat_n(0.0, 50 * N_MELS));
        frames_used = FRAMES;
    }
    let mut ls: Vec<f32> = mel.iter().map(|v| v.max(1e-10).log10()).collect();
    let max = ls.iter().cloned().fold(f32::MIN, f32::max);
    for v in ls.iter_mut() {
        *v = (v.max(max - 8.0) + 4.0) / 4.0;
    }
    // transpose to [mel][3000], zero padded
    let mut out = vec![0.0f32; N_MELS * FRAMES];
    for t in 0..frames_used.min(FRAMES) {
        for m in 0..N_MELS {
            out[m * FRAMES + t] = ls[t * N_MELS + m];
        }
    }
    out
}

// ------------------------------------------------------------ model

static LOADED: parking_lot::Mutex<Option<Recognizer>> = parking_lot::Mutex::new(None);

/// Text for mono 16 kHz audio (the model is loaded once, then kept).
pub fn recognize(audio: &[f32]) -> Result<String, String> {
    let mut g = LOADED.lock();
    if g.is_none() {
        *g = Some(Recognizer::load()?);
    }
    g.as_mut().unwrap().transcribe(audio)
}

pub struct Recognizer {
    encoder: ort::session::Session,
    decoder: ort::session::Session,
    tokens: Vec<Vec<u8>>,
    _env: ort::environment::Environment,
}

impl Recognizer {
    pub fn load() -> Result<Recognizer, String> {
        let lib = ort_lib().ok_or("voice requests aren't available on this kind of computer")?;
        let builder = if crate::sing::ORT_LOADED.swap(true, Ordering::SeqCst) {
            ort::init()
        } else {
            ort::init_from(&lib).map_err(|e| format!("couldn't load ONNX Runtime: {e}"))?
        };
        let env = builder
            .with_name("gleam-voice")
            .build()
            .map_err(|e| e.to_string())?;
        let open = |f: &str| -> Result<ort::session::Session, String> {
            let threads = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(2)
                .clamp(1, 4);
            ort::session::Session::builder(&env)
                .map_err(|e| e.to_string())?
                .with_intra_threads(threads)
                .map_err(|e| e.to_string())?
                .commit_from_file(dir().join(f))
                .map_err(|e| format!("couldn't open the speech model: {e}"))
        };
        let encoder = open(ENCODER)?;
        let decoder = open(DECODER)?;
        let tokens = load_tokens(&dir().join(TOKENS))?;
        Ok(Recognizer {
            encoder,
            decoder,
            tokens,
            _env: env,
        })
    }

    /// Mono audio at 16 kHz → text.
    pub fn transcribe(&mut self, audio: &[f32]) -> Result<String, String> {
        use ort::value::TensorRef;
        let audio = &audio[..audio.len().min(RATE as usize * 30)];
        // quiet recordings: bring the level up
        let peak = audio.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if peak < 0.003 {
            return Ok(String::new());
        }
        let gain = if peak < 0.5 { 0.5 / peak } else { 1.0 };
        let x: Vec<f32> = audio.iter().map(|v| v * gain).collect();
        let mel = log_mel(&x);
        let mel_t = TensorRef::from_array_view(([1usize, N_MELS, FRAMES], &*mel))
            .map_err(|e| e.to_string())?;
        let out = self
            .encoder
            .run(ort::inputs![mel_t])
            .map_err(|e| format!("speech model failed: {e}"))?;
        let (ks, k) = out[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let (_, v) = out[1]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let cross_shape: Vec<usize> = ks.iter().map(|d| *d as usize).collect();
        let (k, v) = (k.to_vec(), v.to_vec());
        let mut self_k = vec![0.0f32; LAYERS * CTX * STATE];
        let mut self_v = vec![0.0f32; LAYERS * CTX * STATE];
        let mut toks: Vec<i64> = vec![SOT, NO_TIMESTAMPS];
        let mut offset = 0i64;
        let mut text: Vec<i64> = Vec::new();
        for _ in 0..96 {
            let tk = TensorRef::from_array_view(([1usize, toks.len()], &*toks))
                .map_err(|e| e.to_string())?;
            let sk = TensorRef::from_array_view(([LAYERS, 1, CTX, STATE], &*self_k))
                .map_err(|e| e.to_string())?;
            let sv = TensorRef::from_array_view(([LAYERS, 1, CTX, STATE], &*self_v))
                .map_err(|e| e.to_string())?;
            let ck = TensorRef::from_array_view((cross_shape.clone(), &*k))
                .map_err(|e| e.to_string())?;
            let cv = TensorRef::from_array_view((cross_shape.clone(), &*v))
                .map_err(|e| e.to_string())?;
            let off = [offset];
            let ot = TensorRef::from_array_view(([1usize], &off[..])).map_err(|e| e.to_string())?;
            let o = self
                .decoder
                .run(ort::inputs![tk, sk, sv, ck, cv, ot])
                .map_err(|e| format!("speech model failed: {e}"))?;
            let (ls, logits) = o[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            let vocab = *ls.last().unwrap() as usize;
            let last = &logits[logits.len() - vocab..];
            let best = last
                .iter()
                .enumerate()
                .fold(
                    (0usize, f32::MIN),
                    |b, (i, &x)| if x > b.1 { (i, x) } else { b },
                )
                .0 as i64;
            let (_, nk) = o[1]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            let (_, nv) = o[2]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            self_k.copy_from_slice(nk);
            self_v.copy_from_slice(nv);
            offset += toks.len() as i64;
            if best == EOT {
                break;
            }
            text.push(best);
            toks = vec![best];
        }
        let bytes: Vec<u8> = text
            .iter()
            .filter(|t| (**t as usize) < self.tokens.len())
            .flat_map(|t| self.tokens[*t as usize].clone())
            .collect();
        Ok(String::from_utf8_lossy(&bytes).trim().to_string())
    }
}

fn load_tokens(p: &Path) -> Result<Vec<Vec<u8>>, String> {
    use base64::Engine;
    let s = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
    let mut v: Vec<Vec<u8>> = Vec::new();
    for line in s.lines() {
        let mut it = line.split_whitespace();
        let (Some(a), Some(b)) = (it.next(), it.next()) else {
            continue;
        };
        let id: usize = b.parse().map_err(|_| "bad tokens file")?;
        if v.len() <= id {
            v.resize(id + 1, Vec::new());
        }
        v[id] = base64::engine::general_purpose::STANDARD
            .decode(a)
            .unwrap_or_default();
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mel_scale_round_trip() {
        for f in [0.0, 440.0, 1000.0, 4000.0, 8000.0] {
            assert!((mel_to_hz(hz_to_mel(f)) - f).abs() < 1e-6);
        }
        let fb = mel_filters();
        assert_eq!(fb.len(), 80 * 201);
        assert!(fb.iter().all(|v| v.is_finite() && *v >= 0.0));
    }

    /// Runs only with GLEAM_STT_DIR and GLEAM_ORT_LIB set (the model files).
    #[test]
    fn transcribes_test_clip() {
        let (Ok(d), Ok(_)) = (
            std::env::var("GLEAM_STT_DIR"),
            std::env::var("GLEAM_ORT_LIB"),
        ) else {
            return;
        };
        let wav = Path::new(&d).join("test_wavs/0.wav");
        if !wav.exists() {
            return;
        }
        let (st, _) = crate::sing::decode_stereo(wav.to_str().unwrap()).unwrap();
        let rate = crate::sing::RATE; // decode_stereo resamples to this
        let mono: Vec<f32> = st.chunks(2).map(|c| (c[0] + c[1]) / 2.0).collect();
        let x = resample_mono(&mono, rate, RATE);
        let mut r = Recognizer::load().unwrap();
        let t = std::time::Instant::now();
        let text = r.transcribe(&x).unwrap();
        eprintln!("{text:?} in {:?}", t.elapsed());
        assert!(text.to_lowercase().contains("yellow lamps"));
    }
}

pub fn resample_mono(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let n = (x.len() as f64 * to as f64 / from as f64) as usize;
    let step = from as f64 / to as f64;
    // a light low-pass by averaging the span each output sample covers
    (0..n)
        .map(|i| {
            let a = i as f64 * step;
            let b = ((i + 1) as f64 * step).min(x.len() as f64);
            let (lo, hi) = (
                a as usize,
                (b.ceil() as usize).max(a as usize + 1).min(x.len()),
            );
            x[lo..hi].iter().sum::<f32>() / (hi - lo) as f32
        })
        .collect()
}
