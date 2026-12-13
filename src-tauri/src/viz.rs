//! Visualizer data: a log-spaced spectrum and a short waveform.

use rustfft::{num_complex::Complex, FftPlanner};
use serde::Serialize;

#[derive(Serialize, Default)]
pub struct VizFrame {
    /// 0..1 per band, low to high frequency
    pub bands: Vec<f32>,
    /// -1..1 samples for the waveform view
    pub wave: Vec<f32>,
    /// overall loudness 0..1 (for beat-pulse effects)
    pub level: f32,
}

const N: usize = 2048;

pub fn frame(samples: &[f32], sample_rate: u32, nbands: usize) -> VizFrame {
    if samples.len() < N {
        return VizFrame { bands: vec![0.0; nbands], wave: vec![0.0; 256], level: 0.0 };
    }
    let tail = &samples[samples.len() - N..];
    let mut buf: Vec<Complex<f32>> = tail
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (N as f32 - 1.0)).cos();
            Complex { re: s * w, im: 0.0 }
        })
        .collect();
    FftPlanner::<f32>::new().plan_fft_forward(N).process(&mut buf);

    let rate = if sample_rate == 0 { 44100.0 } else { sample_rate as f32 };
    let bin_hz = rate / N as f32;
    let (lo, hi) = (35.0f32, 16000.0f32.min(rate / 2.0));
    let mut bands = Vec::with_capacity(nbands);
    for b in 0..nbands {
        let f0 = lo * (hi / lo).powf(b as f32 / nbands as f32);
        let f1 = lo * (hi / lo).powf((b + 1) as f32 / nbands as f32);
        let i0 = ((f0 / bin_hz) as usize).max(1);
        let i1 = ((f1 / bin_hz) as usize).max(i0 + 1).min(N / 2);
        let mut peak = 0.0f32;
        for c in &buf[i0..i1] {
            peak = peak.max(c.norm());
        }
        let db = 20.0 * (peak / (N as f32 / 4.0) + 1e-9).log10();
        bands.push(((db + 70.0) / 70.0).clamp(0.0, 1.0));
    }

    let step = tail.len() / 256;
    let wave: Vec<f32> = (0..256).map(|i| tail[i * step]).collect();
    let rms = (tail.iter().map(|s| s * s).sum::<f32>() / N as f32).sqrt();
    VizFrame { bands, wave, level: (rms * 3.0).min(1.0) }
}
