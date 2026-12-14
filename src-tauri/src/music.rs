//! Musician tools: pitch tracking (karaoke scoring), chords (practice mode),
//! and recording what Gleam plays (mixes).

use rustfft::{num_complex::Complex, FftPlanner};

/// The pitch of a short mono stretch in Hz (YIN), or 0 when there's no
/// clear note (silence, noise, drums).
pub fn pitch(x: &[f32], rate: u32) -> f32 {
    let w = (rate as usize / 25).min(x.len() / 2); // 40 ms window
    if w < 64 {
        return 0.0;
    }
    let rms = (x[..2 * w].iter().map(|v| v * v).sum::<f32>() / (2 * w) as f32).sqrt();
    if rms < 0.01 {
        return 0.0;
    }
    let (lo, hi) = (rate as usize / 1000, (rate as usize / 70).min(w - 1)); // 70 Hz - 1 kHz
    let mut d = vec![0.0f32; hi + 2];
    for tau in 1..=hi + 1 {
        let mut s = 0.0;
        for i in 0..w {
            let e = x[i] - x[i + tau];
            s += e * e;
        }
        d[tau] = s;
    }
    // cumulative mean normalised difference
    let mut run = 0.0;
    let mut cm = vec![1.0f32; hi + 2];
    for tau in 1..=hi + 1 {
        run += d[tau];
        cm[tau] = if run > 0.0 { d[tau] * tau as f32 / run } else { 1.0 };
    }
    let mut tau = lo.max(2);
    while tau < hi {
        if cm[tau] < 0.15 {
            while tau + 1 < hi && cm[tau + 1] < cm[tau] {
                tau += 1;
            }
            // parabolic refinement
            let (a, b, c) = (cm[tau - 1], cm[tau], cm[tau + 1]);
            let den = a - 2.0 * b + c;
            let t = if den.abs() > 1e-9 { tau as f32 + 0.5 * (a - c) / den } else { tau as f32 };
            return rate as f32 / t;
        }
        tau += 1;
    }
    0.0
}

/// A melody line: the pitch every 20 ms (0 where nothing is sung).
pub fn pitch_track(mono: &[f32], rate: u32) -> Vec<f32> {
    let hop = rate as usize / 50;
    let w = rate as usize / 12;
    (0..mono.len() / hop).map(|k| {
        let a = k * hop;
        if a + w > mono.len() {
            0.0
        } else {
            pitch(&mono[a..a + w], rate)
        }
    })
    .collect()
}

/// How far apart two notes are in semitones, ignoring octaves (0..6).
pub fn semis_apart(a: f32, b: f32) -> f32 {
    let d = 12.0 * (a / b).log2();
    let m = d.rem_euclid(12.0);
    m.min(12.0 - m)
}

// ------------------------------------------------------------ chords

#[derive(serde::Serialize, Clone, Debug)]
pub struct Chord {
    pub start: f64,
    pub end: f64,
    pub name: String,
}

const NOTES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

/// The chords of a song (major and minor triads, "N" for none), from its
/// chroma: how much of each of the 12 notes sounds, frame by frame.
pub fn chords(mono: &[f32], rate: u32) -> Vec<Chord> {
    let n_fft = 8192;
    let hop = 4096;
    let frames = mono.len().saturating_sub(n_fft) / hop;
    if frames == 0 {
        return Vec::new();
    }
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n_fft);
    let win: Vec<f32> = (0..n_fft).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n_fft as f32).cos()).collect();
    let mut buf = vec![Complex::new(0.0f32, 0.0); n_fft];
    let mut chroma = vec![[0.0f32; 12]; frames];
    for t in 0..frames {
        for i in 0..n_fft {
            buf[i] = Complex::new(mono[t * hop + i] * win[i], 0.0);
        }
        fft.process(&mut buf);
        for b in 1..n_fft / 2 {
            let f = b as f32 * rate as f32 / n_fft as f32;
            if !(65.0..2100.0).contains(&f) {
                continue;
            }
            let note = (12.0 * (f / 440.0).log2() + 69.0).round() as i32;
            chroma[t][note.rem_euclid(12) as usize] += buf[b].norm().sqrt();
        }
        let m = chroma[t].iter().cloned().fold(0.0f32, f32::max);
        if m > 0.0 {
            for v in chroma[t].iter_mut() {
                *v /= m;
            }
        }
    }
    // smooth over about a second, then match triad templates
    let sm: Vec<[f32; 12]> = (0..frames)
        .map(|t| {
            let mut a = [0.0f32; 12];
            let (lo, hi) = (t.saturating_sub(5), (t + 6).min(frames));
            for c in chroma.iter().take(hi).skip(lo) {
                for k in 0..12 {
                    a[k] += c[k];
                }
            }
            a
        })
        .collect();
    let label = |c: &[f32; 12]| -> String {
        let total: f32 = c.iter().sum();
        if total < 1e-3 {
            return "N".into();
        }
        let mut best = (0.0f32, String::from("N"));
        for root in 0..12 {
            for (minor, third) in [(false, 4), (true, 3)] {
                let s = c[root] + c[(root + third) % 12] + c[(root + 7) % 12] - 0.3 * (c[(root + 1) % 12] + c[(root + 6) % 12]);
                if s > best.0 {
                    best = (s, format!("{}{}", NOTES[root], if minor { "m" } else { "" }));
                }
            }
        }
        if best.0 / total < 0.3 {
            "N".into()
        } else {
            best.1
        }
    };
    let secs = hop as f64 / rate as f64;
    let mut out: Vec<Chord> = Vec::new();
    for (t, c) in sm.iter().enumerate() {
        let name = label(c);
        let start = (t as f64 * secs + n_fft as f64 / 2.0 / rate as f64).max(0.0);
        match out.last_mut() {
            Some(last) if last.name == name => last.end = start + secs,
            _ => out.push(Chord { start, end: start + secs, name }),
        }
    }
    // fold away blips shorter than half a second
    let mut clean: Vec<Chord> = Vec::new();
    for c in out {
        if c.end - c.start < 0.5 {
            if let Some(l) = clean.last_mut() {
                l.end = c.end;
                continue;
            }
        }
        match clean.last_mut() {
            Some(l) if l.name == c.name => l.end = c.end,
            _ => clean.push(c),
        }
    }
    clean
}

// ------------------------------------------------------------ recording

/// Writes 32-bit float stereo WAV as blocks arrive.
pub struct WavWriter {
    f: std::io::BufWriter<std::fs::File>,
    frames: u64,
    rate: u32,
}

impl WavWriter {
    pub fn create(path: &std::path::Path, rate: u32) -> std::io::Result<WavWriter> {
        use std::io::Write;
        let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
        f.write_all(&[0u8; 44])?;
        Ok(WavWriter { f, frames: 0, rate })
    }

    pub fn write(&mut self, block: &[f32]) -> std::io::Result<()> {
        use std::io::Write;
        for v in block {
            self.f.write_all(&v.to_le_bytes())?;
        }
        self.frames += block.len() as u64 / 2;
        Ok(())
    }

    pub fn finish(mut self) -> std::io::Result<f64> {
        use std::io::{Seek, SeekFrom, Write};
        let data = self.frames * 8;
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&((36 + data) as u32).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&self.rate.to_le_bytes());
        h.extend_from_slice(&(self.rate * 8).to_le_bytes());
        h.extend_from_slice(&8u16.to_le_bytes());
        h.extend_from_slice(&32u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&(data as u32).to_le_bytes());
        self.f.seek(SeekFrom::Start(0))?;
        self.f.write_all(&h)?;
        self.f.flush()?;
        Ok(self.frames as f64 / self.rate as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_a_note_and_a_chord() {
        let rate = 44100;
        let tone = |f: f32, n: usize| -> Vec<f32> { (0..n).map(|i| (2.0 * std::f32::consts::PI * f * i as f32 / rate as f32).sin() * 0.5).collect() };
        let a = tone(220.0, 4096);
        let p = pitch(&a, rate);
        assert!((p - 220.0).abs() < 2.0, "{p}");
        assert!(semis_apart(440.0, 220.0) < 0.01);
        // C major for 3 s, then A minor for 3 s
        let mk = |fs: [f32; 3]| -> Vec<f32> {
            let n = rate as usize * 3;
            (0..n).map(|i| fs.iter().map(|f| (2.0 * std::f32::consts::PI * f * i as f32 / rate as f32).sin()).sum::<f32>() * 0.2).collect()
        };
        let mut x = mk([261.6, 329.6, 392.0]);
        x.extend(mk([220.0, 261.6, 329.6]));
        let c = chords(&x, rate);
        let names: Vec<&str> = c.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"C") && names.contains(&"Am"), "{names:?}");
    }
}
