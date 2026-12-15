//! The microphone, for spoken Encore DJ requests: records from the default
//! input until stopped (at most 12 seconds) and hands back mono 16 kHz audio.

use parking_lot::Mutex;
use rodio::cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const MAX_SECS: usize = 12;

struct Take {
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
    stop: Arc<AtomicBool>,
    level: Arc<Mutex<f32>>,
    thread: std::thread::JoinHandle<()>,
}

static TAKE: Mutex<Option<Take>> = Mutex::new(None);
/// set while the microphone is being opened (and macOS may be asking you),
/// so a second press waits for the first instead of asking again
static OPENING: AtomicBool = AtomicBool::new(false);

/// macOS's answer for the microphone: 0 not asked yet, 1 restricted,
/// 2 denied, 3 allowed. Other systems always say 3.
pub fn permission() -> i64 {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject};
        #[link(name = "AVFoundation", kind = "framework")]
        extern "C" {}
        let (Some(dev), Some(nss)) = (AnyClass::get(c"AVCaptureDevice"), AnyClass::get(c"NSString")) else { return 3 };
        // AVMediaTypeAudio is the string "soun"
        let ty: *mut AnyObject = msg_send![nss, stringWithUTF8String: c"soun".as_ptr()];
        let status: isize = msg_send![dev, authorizationStatusForMediaType: ty];
        status as i64
    }
    #[cfg(not(target_os = "macos"))]
    3
}

pub const DENIED: &str = "Gleam isn't allowed to use the microphone. Turn on Gleam Media Player in System Settings → Privacy & Security → Microphone, then try again.";

pub fn start() -> Result<(), String> {
    start_mode(false)
}

/// Listens until stopped, keeping the last second (karaoke scoring).
pub fn start_stream() -> Result<(), String> {
    start_mode(true)
}

/// The last `secs` seconds heard (stream mode), mono, and the rate.
pub fn latest(secs: f32) -> Option<(Vec<f32>, u32)> {
    let g = TAKE.lock();
    let t = g.as_ref()?;
    let s = t.samples.lock();
    let n = ((t.rate as f32 * secs) as usize).min(s.len());
    Some((s[s.len() - n..].to_vec(), t.rate))
}

fn start_mode(ring: bool) -> Result<(), String> {
    if TAKE.lock().is_some() {
        return Ok(());
    }
    if matches!(permission(), 1 | 2) {
        return Err(DENIED.into());
    }
    if OPENING.swap(true, Ordering::SeqCst) {
        return Err("Waiting for the microphone. If your Mac is asking, choose Allow.".into());
    }
    let r = open(ring);
    OPENING.store(false, Ordering::SeqCst);
    r
}

fn open(ring: bool) -> Result<(), String> {
    let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let level = Arc::new(Mutex::new(0.0f32));
    let (tx, rx) = std::sync::mpsc::channel::<Result<u32, String>>();
    let (s2, st2, l2) = (samples.clone(), stop.clone(), level.clone());
    // the stream lives on its own thread (it can't move between threads)
    let thread = std::thread::spawn(move || {
        let host = rodio::cpal::default_host();
        let Some(dev) = host.default_input_device() else {
            let _ = tx.send(Err("No microphone found. Check your sound settings.".into()));
            return;
        };
        let cfg = match dev.default_input_config() {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(Err(format!("The microphone isn't available: {e}")));
                return;
            }
        };
        let rate = cfg.sample_rate().0;
        let ch = cfg.channels() as usize;
        let max = rate as usize * MAX_SECS;
        let keep = rate as usize;
        let push = move |data: &[f32]| {
            let mut s = s2.lock();
            let mut peak = 0.0f32;
            if ring && s.len() > keep * 2 {
                let cut = s.len() - keep;
                s.drain(..cut);
            }
            for f in data.chunks(ch) {
                if !ring && s.len() >= max {
                    break;
                }
                let v = f.iter().sum::<f32>() / ch as f32;
                peak = peak.max(v.abs());
                s.push(v);
            }
            let mut l = l2.lock();
            *l = (*l * 0.6).max(peak);
        };
        let err = |e| eprintln!("microphone: {e}");
        let stream = match cfg.sample_format() {
            rodio::cpal::SampleFormat::F32 => {
                dev.build_input_stream(&cfg.into(), move |d: &[f32], _| push(d), err, None)
            }
            rodio::cpal::SampleFormat::I16 => dev.build_input_stream(
                &cfg.into(),
                move |d: &[i16], _| {
                    push(&d.iter().map(|v| *v as f32 / 32768.0).collect::<Vec<_>>())
                },
                err,
                None,
            ),
            rodio::cpal::SampleFormat::U16 => dev.build_input_stream(
                &cfg.into(),
                move |d: &[u16], _| {
                    push(
                        &d.iter()
                            .map(|v| (*v as f32 - 32768.0) / 32768.0)
                            .collect::<Vec<_>>(),
                    )
                },
                err,
                None,
            ),
            rodio::cpal::SampleFormat::I32 => dev.build_input_stream(
                &cfg.into(),
                move |d: &[i32], _| {
                    push(
                        &d.iter()
                            .map(|v| *v as f32 / 2147483648.0)
                            .collect::<Vec<_>>(),
                    )
                },
                err,
                None,
            ),
            f => {
                let _ = tx.send(Err(format!(
                    "The microphone uses a format Gleam can't read ({f:?})."
                )));
                return;
            }
        };
        let stream = match stream {
            Ok(s) => s,
            Err(e) => {
                let _ = tx.send(Err(format!("Couldn't open the microphone: {e}. On a Mac, allow Gleam under System Settings → Privacy & Security → Microphone.")));
                return;
            }
        };
        if let Err(e) = stream.play() {
            let _ = tx.send(Err(format!("Couldn't start the microphone: {e}")));
            return;
        }
        let _ = tx.send(Ok(rate));
        let t0 = std::time::Instant::now();
        while !st2.load(Ordering::SeqCst) && (ring || t0.elapsed().as_secs() < MAX_SECS as u64 + 1) {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        drop(stream);
    });
    // the first time, macOS asks you before the microphone opens: wait for that
    let rate = match rx.recv_timeout(std::time::Duration::from_secs(90)) {
        Ok(r) => r?,
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            return Err(if permission() == 3 { "The microphone didn't respond.".into() } else { DENIED.into() });
        }
    };
    if permission() == 2 {
        stop.store(true, Ordering::SeqCst);
        return Err(DENIED.into());
    }
    *TAKE.lock() = Some(Take {
        samples,
        rate,
        stop,
        level,
        thread,
    });
    Ok(())
}

/// Current input level (0..1) and seconds recorded, for the meter.
pub fn level() -> (f32, f32) {
    match &*TAKE.lock() {
        Some(t) => (
            *t.level.lock(),
            t.samples.lock().len() as f32 / t.rate as f32,
        ),
        None => (0.0, 0.0),
    }
}

/// Stops recording; mono audio at 16 kHz.
pub fn stop() -> Vec<f32> {
    let Some(t) = TAKE.lock().take() else {
        return Vec::new();
    };
    t.stop.store(true, Ordering::SeqCst);
    let _ = t.thread.join();
    let s = std::mem::take(&mut *t.samples.lock());
    crate::stt::resample_mono(&s, t.rate, crate::stt::RATE)
}

pub fn cancel() {
    let _ = stop();
}
