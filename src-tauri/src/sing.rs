//! Sing on the computer: separates the singer from the music with an AI
//! model (MDX-Net "Kim Vocal 2" from the Ultimate Vocal Remover project),
//! run by ONNX Runtime: on Apple silicon through Core ML (Neural Engine and
//! GPU), elsewhere on the CPU. The separated vocals are cached, and the
//! player mixes them back in at whatever level Sing asks for.
//!
//! ONNX Runtime and the model are downloaded once, the first time someone
//! turns on Sing's AI vocals (about 80 MB).

use parking_lot::Mutex;
use rustfft::{num_complex::Complex, FftPlanner};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const ORT_VERSION: &str = "1.31.1";
const MODEL_URL: &str =
    "https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/Kim_Vocal_2.onnx";
const MODEL_FILE: &str = "Kim_Vocal_2.onnx";
const MODEL_BYTES: u64 = 66_759_214;

const N_FFT: usize = 7680;
const HOP: usize = 1024;
const DIM_F: usize = 3072;
const DIM_T: usize = 256;
pub const RATE: u32 = 44100;

#[derive(Clone, Debug, Serialize)]
pub struct SingInfo {
    /// this computer can run the model
    pub supported: bool,
    pub installed: bool,
    /// what does the work: "the Neural Engine (Core ML)" or "the CPU"
    pub engine: String,
    pub download_mb: u32,
    pub message: String,
}

fn dir() -> PathBuf {
    let d = crate::settings::data_dir().join("sing");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn cache_dir() -> PathBuf {
    let d = dir().join("cache");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// The ONNX Runtime download for this computer, and the library inside it.
pub(crate) fn ort_package() -> Option<(String, &'static str)> {
    let base = format!(
        "https://github.com/microsoft/onnxruntime/releases/download/v{ORT_VERSION}/onnxruntime"
    );
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some((
            format!("{base}-osx-arm64-{ORT_VERSION}.tgz"),
            "libonnxruntime.dylib",
        ))
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some((
            format!("{base}-linux-x64-{ORT_VERSION}.tgz"),
            "libonnxruntime.so",
        ))
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some((
            format!("{base}-win-x64-{ORT_VERSION}.zip"),
            "onnxruntime.dll",
        ))
    } else {
        None
    }
}

pub(crate) fn lib_path() -> Option<PathBuf> {
    let (_, name) = ort_package()?;
    Some(dir().join("runtime").join(name))
}

fn model_path() -> PathBuf {
    std::env::var("GLEAM_SING_MODEL")
        .map(PathBuf::from)
        .unwrap_or_else(|_| dir().join(MODEL_FILE))
}

pub fn engine_name() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "the Neural Engine (Core ML)"
    } else {
        "the CPU"
    }
}

pub fn info() -> SingInfo {
    let supported = ort_package().is_some() || std::env::var("GLEAM_ORT_LIB").is_ok();
    let lib_ok = std::env::var("GLEAM_ORT_LIB")
        .map(|p| Path::new(&p).exists())
        .unwrap_or(false)
        || lib_path().is_some_and(|p| p.exists());
    let installed = supported && lib_ok && model_path().exists();
    SingInfo {
        supported,
        installed,
        engine: engine_name().into(),
        download_mb: 80,
        message: if supported {
            String::new()
        } else if cfg!(target_os = "macos") {
            "AI vocal removal needs a Mac with Apple silicon (M1 or later). Sing uses the simpler filter on this Mac.".into()
        } else {
            "AI vocal removal isn't available on this kind of computer yet. Sing uses the simpler filter.".into()
        },
    }
}

/// Downloads ONNX Runtime and the vocal model. `progress(done, total)`.
pub fn install(net: &crate::online::Net, progress: &dyn Fn(u64, u64)) -> Result<(), String> {
    let (url, libname) = ort_package().ok_or("this computer can't run the vocal model")?;
    let total = MODEL_BYTES + 12_000_000;
    let lib = dir().join("runtime").join(libname);
    if !lib.exists() {
        let data = net
            .bytes(&url)
            .map_err(|e| format!("couldn't download ONNX Runtime: {e}"))?;
        progress(12_000_000, total);
        std::fs::create_dir_all(lib.parent().unwrap()).map_err(|e| e.to_string())?;
        extract_library(&data, url.ends_with(".zip"), &lib)?;
    }
    let model = model_path();
    if !model.exists() {
        let tmp = model.with_extension("part");
        download_to(net, MODEL_URL, &tmp, &|n| progress(12_000_000 + n, total))?;
        std::fs::rename(&tmp, &model).map_err(|e| e.to_string())?;
    }
    progress(total, total);
    Ok(())
}

fn download_to(
    _net: &crate::online::Net,
    url: &str,
    to: &Path,
    progress: &dyn Fn(u64),
) -> Result<(), String> {
    use std::io::{Read, Write};
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(20))
        .build();
    let r = agent
        .get(url)
        .call()
        .map_err(|e| format!("couldn't download the vocal model: {e}"))?;
    let mut rd = r.into_reader();
    let mut f = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1 << 16];
    let mut n = 0u64;
    loop {
        let k = rd.read(&mut buf).map_err(|e| e.to_string())?;
        if k == 0 {
            break;
        }
        f.write_all(&buf[..k]).map_err(|e| e.to_string())?;
        n += k as u64;
        progress(n);
    }
    Ok(())
}

/// Pulls the main runtime library out of the release archive.
pub(crate) fn extract_library(data: &[u8], zip: bool, to: &Path) -> Result<(), String> {
    let want = |name: &str| {
        let base = name.rsplit('/').next().unwrap_or("");
        name.contains("/lib/")
            && (base == "onnxruntime.dll"
                || base.starts_with("libonnxruntime.so.") && base.matches('.').count() == 4
                || base.starts_with("libonnxruntime.")
                    && base.ends_with(".dylib")
                    && base.matches('.').count() == 4)
    };
    if zip {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
        for i in 0..z.len() {
            let mut f = z.by_index(i).map_err(|e| e.to_string())?;
            if want(f.name()) {
                let mut out = std::fs::File::create(to).map_err(|e| e.to_string())?;
                std::io::copy(&mut f, &mut out).map_err(|e| e.to_string())?;
                return Ok(());
            }
        }
    } else {
        let mut t = tar::Archive::new(flate2::read::GzDecoder::new(data));
        for e in t.entries().map_err(|e| e.to_string())? {
            let mut e = e.map_err(|e| e.to_string())?;
            let name = e
                .path()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned();
            if want(&name) && e.header().entry_type().is_file() {
                e.unpack(to).map_err(|e| e.to_string())?;
                return Ok(());
            }
        }
    }
    Err("the ONNX Runtime download didn't contain the library".into())
}

// ------------------------------------------------------------- the model

pub struct Separator {
    session: ort::session::Session,
    _env: ort::environment::Environment,
    p: MdxParams,
}

pub(crate) static ORT_LOADED: AtomicBool = AtomicBool::new(false);
static ENV: std::sync::Mutex<Option<ort::environment::Environment>> = std::sync::Mutex::new(None);

/// ONNX Runtime allows one environment per process: Sing, Stems Pro and voice
/// requests all share this one, made the first time any of them needs it.
pub(crate) fn shared_env(lib: &Path) -> Result<ort::environment::Environment, String> {
    let mut g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = g.as_ref() {
        return Ok(e.clone());
    }
    let builder = if ORT_LOADED.swap(true, Ordering::SeqCst) {
        ort::init()
    } else {
        ort::init_from(lib).map_err(|e| format!("couldn't load ONNX Runtime: {e}"))?
    };
    let env = builder.with_name("gleam").build().map_err(|e| e.to_string())?;
    *g = Some(env.clone());
    Ok(env)
}

/// An MDX-Net model's spectrogram settings.
#[derive(Clone, Copy, Debug)]
pub struct MdxParams {
    pub n_fft: usize,
    pub hop: usize,
    pub dim_f: usize,
    pub dim_t: usize,
    pub compensate: f32,
}

pub const KIM_VOCAL: MdxParams = MdxParams { n_fft: N_FFT, hop: HOP, dim_f: DIM_F, dim_t: DIM_T, compensate: 1.0 };

impl Separator {
    pub fn load() -> Result<Separator, String> {
        Self::load_model(&model_path(), KIM_VOCAL, "the vocal model")
    }

    /// Any MDX-Net model (Sing's vocal model, or the Stems Pro models).
    pub fn load_model(path: &Path, p: MdxParams, what: &str) -> Result<Separator, String> {
        let lib = std::env::var("GLEAM_ORT_LIB")
            .map(PathBuf::from)
            .ok()
            .or_else(lib_path)
            .ok_or("not supported here")?;
        let env = shared_env(&lib)?;
        let mut b = ort::session::Session::builder(&env).map_err(|e| e.to_string())?;
        if cfg!(target_os = "macos") {
            use ort::ep::coreml::{ComputeUnits, ModelFormat};
            let ep = ort::ep::CoreML::default()
                .with_compute_units(ComputeUnits::All)
                .with_model_format(ModelFormat::MLProgram)
                .with_static_input_shapes(true)
                .build();
            b = b
                .with_execution_providers([ep])
                .map_err(|e| e.to_string())?;
        }
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .saturating_sub(1)
            .max(1);
        b = b.with_intra_threads(threads).map_err(|e| e.to_string())?;
        let session = b
            .commit_from_file(path)
            .map_err(|e| format!("couldn't open {what}: {e}"))?;
        Ok(Separator { session, _env: env, p })
    }

    /// Separates the vocals from a stereo mix (interleaved, 44.1 kHz).
    pub fn vocals(
        &mut self,
        mix: &[f32],
        progress: &dyn Fn(f32),
        cancel: &AtomicBool,
    ) -> Result<Vec<f32>, String> {
        let MdxParams { n_fft, hop, dim_f, dim_t, compensate } = self.p;
        let n = mix.len() / 2;
        let chans: [Vec<f32>; 2] = [
            mix.iter().step_by(2).copied().collect(),
            mix.iter().skip(1).step_by(2).copied().collect(),
        ];
        // keep the level in range for the model, and put it back after
        let peak = mix.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
        let gain = if peak > 0.9 { 0.9 / peak } else { 1.0 };

        let chunk = hop * (dim_t - 1);
        let trim = n_fft / 2;
        let gen = chunk - 2 * trim;
        let pad = gen + trim - n % gen;
        let total = n + pad;
        let padded = |c: usize, i: usize| -> f32 {
            // [trim zeros][mix][pad zeros]
            if i < trim || i - trim >= n {
                0.0
            } else {
                chans[c][i - trim] * gain
            }
        };
        let win: Vec<f32> = (0..n_fft)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n_fft as f32).cos())
            .collect();
        let mut planner = FftPlanner::<f32>::new();
        let fwd = planner.plan_fft_forward(n_fft);
        let inv = planner.plan_fft_inverse(n_fft);
        let bins = n_fft / 2 + 1;
        let mut out = vec![0.0f32; n * 2];
        let mut input = vec![0.0f32; 4 * dim_f * dim_t];
        let mut buf = vec![Complex::new(0.0f32, 0.0); n_fft];
        let steps = n.div_ceil(gen);
        let mut seg = vec![0.0f32; chunk];
        for (k, start) in (0..total).step_by(gen).enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err("stopped".into());
            }
            if start >= n {
                break; // everything is covered
            }
            // STFT of each channel (centred frames, reflect padding)
            for c in 0..2 {
                for (i, s) in seg.iter_mut().enumerate() {
                    *s = padded(c, start + i);
                }
                for t in 0..dim_t {
                    for i in 0..n_fft {
                        let mut j = (t * hop + i) as isize - (n_fft / 2) as isize;
                        if j < 0 {
                            j = -j;
                        }
                        if j as usize >= chunk {
                            j = 2 * (chunk as isize - 1) - j;
                        }
                        buf[i] = Complex::new(
                            seg[j.clamp(0, chunk as isize - 1) as usize] * win[i],
                            0.0,
                        );
                    }
                    fwd.process(&mut buf);
                    for f in 0..dim_f {
                        input[((2 * c) * dim_f + f) * dim_t + t] = buf[f].re;
                        input[((2 * c + 1) * dim_f + f) * dim_t + t] = buf[f].im;
                    }
                }
            }
            let tensor =
                ort::value::TensorRef::from_array_view(([1usize, 4, dim_f, dim_t], &*input))
                    .map_err(|e| e.to_string())?;
            let outputs = self
                .session
                .run(ort::inputs![tensor])
                .map_err(|e| format!("the vocal model failed: {e}"))?;
            let (_, y) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            // inverse STFT of the vocal spectrum, overlap-add
            for c in 0..2 {
                let mut acc = vec![0.0f32; n_fft + hop * (dim_t - 1)];
                let mut wsum = vec![0.0f32; acc.len()];
                for t in 0..dim_t {
                    for b in buf.iter_mut() {
                        *b = Complex::new(0.0, 0.0);
                    }
                    for f in 0..dim_f {
                        let re = y[((2 * c) * dim_f + f) * dim_t + t];
                        let im = y[((2 * c + 1) * dim_f + f) * dim_t + t];
                        buf[f] = Complex::new(re, im);
                        if f > 0 && f < bins - 1 {
                            buf[n_fft - f] = Complex::new(re, -im);
                        }
                    }
                    inv.process(&mut buf);
                    for i in 0..n_fft {
                        let w = win[i];
                        acc[t * hop + i] += buf[i].re / n_fft as f32 * w;
                        wsum[t * hop + i] += w * w;
                    }
                }
                // centre=True: drop n_fft/2 at the front; keep the middle of
                // the chunk (trim each side), which lands at start + i
                for i in 0..gen {
                    let src = n_fft / 2 + trim + i;
                    let dst = start + i; // position in the unpadded song
                    if dst >= n {
                        break;
                    }
                    let v = acc[src] / wsum[src].max(1e-8);
                    out[dst * 2 + c] = v / gain * compensate;
                }
            }
            progress(((k + 1) as f32 / steps as f32).min(1.0));
        }
        Ok(out)
    }
}

// ------------------------------------------------------------- the cache

fn cache_key(path: &str) -> String {
    let meta = std::fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = crate::library::mtime_of(Path::new(path));
    format!("{:08x}-{size}-{mtime}-t", crate::dj::enc_hash(path))
}

/// Separated vocals from the cache (stereo, 44.1 kHz), if made before.
pub fn cached(path: &str) -> Option<Vec<f32>> {
    let raw = std::fs::read(cache_dir().join(cache_key(path) + ".pcm")).ok()?;
    Some(
        raw.chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0)
            .collect(),
    )
}

/// For Stems Pro, which shares Sing's vocals.
pub fn store_public(path: &str, vocals: &[f32]) {
    store(path, vocals)
}

fn store(path: &str, vocals: &[f32]) {
    let bytes: Vec<u8> = vocals
        .iter()
        .flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    let _ = std::fs::write(cache_dir().join(cache_key(path) + ".pcm"), bytes);
    // keep the cache under 4 GB: oldest first out
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(cache_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, len, p) in files {
        if total < 4 << 30 {
            break;
        }
        let _ = std::fs::remove_file(p);
        total -= len;
    }
}

/// The whole file as stereo at 44.1 kHz (what the model wants), and the
/// file's own rate.
pub fn decode_stereo(path: &str) -> Result<(Vec<f32>, u32), String> {
    use rodio::Source;
    let src = crate::decode::FileSource::open(Path::new(path))?;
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
    Ok((resample_stereo(&st, rate, RATE), rate))
}

pub fn resample_stereo(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return x.to_vec();
    }
    let n = x.len() / 2;
    let m = (n as f64 * to as f64 / from as f64) as usize;
    let step = from as f64 / to as f64;
    let mut out = Vec::with_capacity(m * 2);
    for i in 0..m {
        let p = i as f64 * step;
        let k = p as usize;
        let f = (p - k as f64) as f32;
        for c in 0..2 {
            let a = x.get(k * 2 + c).copied().unwrap_or(0.0);
            let b = x.get((k + 1) * 2 + c).copied().unwrap_or(a);
            out.push(a + (b - a) * f);
        }
    }
    out
}

// ---------------------------------------------------------- the worker

#[derive(Clone, Debug, Serialize, Default)]
pub struct JobStatus {
    pub track_id: i64,
    /// "working", "ready", "error", "unavailable"
    pub state: String,
    pub progress: f32,
    pub engine: String,
    pub message: String,
}

pub struct Worker {
    tx: std::sync::mpsc::Sender<(i64, String)>,
    pub cancel: Arc<AtomicBool>,
}

impl Worker {
    /// `deliver(id, vocals at the file's own rate)` hands vocals to the player.
    pub fn start(
        deliver: Arc<dyn Fn(i64, Arc<Vec<f32>>) + Send + Sync>,
        report: Arc<dyn Fn(JobStatus) + Send + Sync>,
    ) -> Worker {
        let (tx, rx) = std::sync::mpsc::channel::<(i64, String)>();
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        std::thread::Builder::new()
            .name("gleam-sing".into())
            .spawn(move || {
                let sep: Mutex<Option<Separator>> = Mutex::new(None);
                let mut done: Vec<i64> = Vec::new();
                while let Ok((id, path)) = rx.recv() {
                    if done.contains(&id) {
                        continue;
                    }
                    c2.store(false, Ordering::SeqCst);
                    let st = |state: &str, progress: f32, message: String| JobStatus {
                        track_id: id,
                        state: state.into(),
                        progress,
                        engine: engine_name().into(),
                        message,
                    };
                    let rate = crate::decode::FileSource::open(Path::new(&path)).map(|s| rodio::Source::sample_rate(&s)).unwrap_or(RATE);
                    let vocals = if let Some(v) = cached(&path) {
                        v
                    } else {
                        if !info().installed {
                            report(st("unavailable", 0.0, "Sing uses the simpler filter until the AI vocal model is downloaded.".into()));
                            continue;
                        }
                        report(st("working", 0.0, String::new()));
                        let mut guard = sep.lock();
                        if guard.is_none() {
                            match Separator::load() {
                                Ok(s) => *guard = Some(s),
                                Err(e) => {
                                    report(st("error", 0.0, e));
                                    continue;
                                }
                            }
                        }
                        let (mix, _) = match decode_stereo(&path) {
                            Ok(x) => x,
                            Err(e) => {
                                report(st("error", 0.0, e));
                                continue;
                            }
                        };
                        let rep = report.clone();
                        let res = guard.as_mut().unwrap().vocals(&mix, &move |p| rep(JobStatus { track_id: id, state: "working".into(), progress: p, engine: engine_name().into(), message: String::new() }), &c2);
                        match res {
                            Ok(v) => {
                                store(&path, &v);
                                v
                            }
                            Err(e) => {
                                report(st("error", 0.0, e));
                                continue;
                            }
                        }
                    };
                    // the player reads the file at its own rate
                    let v = resample_stereo(&vocals, RATE, rate);
                    deliver(id, Arc::new(v));
                    done.push(id);
                    if done.len() > 8 {
                        done.remove(0);
                    }
                    report(st("ready", 1.0, String::new()));
                }
            })
            .expect("sing thread");
        Worker { tx, cancel }
    }

    pub fn request(&self, id: i64, path: String) {
        let _ = self.tx.send((id, path));
    }
}
