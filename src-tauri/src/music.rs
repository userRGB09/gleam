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
    // about 1.3 Hz per bin at 11 kHz, so low notes land on the right semitone
    let n_fft = ((rate as usize * 3) / 4).next_power_of_two().max(2048);
    let hop = n_fft / 4;
    if mono.len() < n_fft {
        return Vec::new();
    }
    // centred frames: pad half a window at each end so frame t is about t * hop
    let mut padded = vec![0.0f32; n_fft / 2];
    padded.extend_from_slice(mono);
    padded.extend(std::iter::repeat(0.0).take(n_fft / 2 + hop));
    let mono = &padded[..];
    let frames = (mono.len() - n_fft) / hop;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n_fft);
    let win: Vec<f32> = (0..n_fft).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n_fft as f32).cos()).collect();
    let bin_hz = rate as f32 / n_fft as f32;
    let (b_lo, b_hi) = ((38.0 / bin_hz) as usize, ((1800.0 / bin_hz) as usize).min(n_fft / 2 - 1));
    let nb = b_hi - b_lo;
    // magnitudes of the bins we use, frame by frame
    let mut mag = vec![0.0f32; frames * nb];
    let mut buf = vec![Complex::new(0.0f32, 0.0); n_fft];
    let mut energy = vec![0.0f32; frames];
    for t in 0..frames {
        for i in 0..n_fft {
            buf[i] = Complex::new(mono[t * hop + i] * win[i], 0.0);
        }
        fft.process(&mut buf);
        for k in 0..nb {
            let m = buf[b_lo + k].norm();
            mag[t * nb + k] = m;
            energy[t] += m * m;
        }
    }
    // keep the held notes and drop the drums: a median over time per bin
    // (sustained tones survive it, hits don't)
    let half = 4;
    let mut harm = vec![0.0f32; frames * nb];
    let mut win9 = Vec::with_capacity(2 * half + 1);
    for k in 0..nb {
        for t in 0..frames {
            win9.clear();
            for u in t.saturating_sub(half)..(t + half + 1).min(frames) {
                win9.push(mag[u * nb + k]);
            }
            win9.sort_by(|a, b| a.partial_cmp(b).unwrap());
            harm[t * nb + k] = win9[win9.len() / 2];
        }
    }
    // pitch classes: treble (notes from 110 Hz) and bass (to 220 Hz, for the root)
    let pc: Vec<Option<(usize, f32, bool, bool)>> = (0..nb)
        .map(|k| {
            let f = (b_lo + k) as f32 * bin_hz;
            let midi = 12.0 * (f / 440.0).log2() + 69.0;
            let near = (midi - midi.round()).abs();
            if near > 0.35 {
                return None; // between two notes
            }
            Some(((midi.round() as i32).rem_euclid(12) as usize, 1.0 - near, f >= 110.0, f < 220.0))
        })
        .collect();
    let mut treble = vec![[0.0f32; 12]; frames];
    let mut bass = vec![[0.0f32; 12]; frames];
    for t in 0..frames {
        let row = &harm[t * nb..(t + 1) * nb];
        for (k, m) in pc.iter().enumerate() {
            let Some((c, w, tr, ba)) = *m else { continue };
            let v = row[k] * w;
            if tr {
                treble[t][c] += v;
            }
            if ba {
                bass[t][c] += v;
            }
        }
    }
    // smooth a little (about half a second) and normalise
    let norm = |c: &mut [f32; 12]| {
        let l = c.iter().map(|v| v * v).sum::<f32>().sqrt();
        if l > 0.0 {
            c.iter_mut().for_each(|v| *v /= l);
        }
    };
    let smooth = |src: &Vec<[f32; 12]>| -> Vec<[f32; 12]> {
        (0..frames)
            .map(|t| {
                let mut a = [0.0f32; 12];
                for c in src.iter().take((t + 2).min(frames)).skip(t.saturating_sub(1)) {
                    for k in 0..12 {
                        a[k] += c[k];
                    }
                }
                norm(&mut a);
                a
            })
            .collect()
    };
    let treble = smooth(&treble);
    let bass = smooth(&bass);
    // 24 chords plus "no chord"; templates weigh the root highest
    let mut names: Vec<String> = Vec::new();
    let mut temps: Vec<[f32; 12]> = Vec::new();
    for root in 0..12 {
        for (minor, third) in [(false, 4usize), (true, 3usize)] {
            let mut tpl = [0.0f32; 12];
            tpl[root] = 1.0;
            tpl[(root + third) % 12] = 0.8;
            tpl[(root + 7) % 12] = 0.8;
            norm(&mut tpl);
            temps.push(tpl);
            names.push(format!("{}{}", NOTES[root], if minor { "m" } else { "" }));
        }
    }
    let loud = {
        let mut e = energy.clone();
        e.sort_by(|a, b| a.partial_cmp(b).unwrap());
        e[e.len() * 9 / 10].max(1e-9)
    };
    let nc = names.len(); // index of "no chord"
    let score = |t: usize, j: usize| -> f32 {
        if j == nc {
            // quiet parts and plain noise have no chord
            return if energy[t] < loud * 0.003 { 1.0 } else { 0.55 };
        }
        let cos: f32 = (0..12).map(|k| treble[t][k] * temps[j][k]).sum();
        let root = j / 2;
        cos + 0.25 * bass[t][root] + 0.1 * bass[t][(root + 7) % 12]
    };
    // Viterbi: change chord only when the music clearly does
    let change = 0.18f32;
    let states = nc + 1;
    let mut best = vec![0.0f32; states];
    let mut back = vec![0u8; frames * states];
    for j in 0..states {
        best[j] = score(0, j);
    }
    for t in 1..frames {
        let (mut top, mut top_j) = (f32::MIN, 0usize);
        for (j, &v) in best.iter().enumerate() {
            if v > top {
                top = v;
                top_j = j;
            }
        }
        let mut next = vec![0.0f32; states];
        for j in 0..states {
            let (from, v) = if best[j] >= top - change { (j, best[j]) } else { (top_j, top - change) };
            back[t * states + j] = from as u8;
            next[j] = v + score(t, j);
        }
        best = next;
    }
    let mut path = vec![0usize; frames];
    path[frames - 1] = (0..states).max_by(|a, b| best[*a].partial_cmp(&best[*b]).unwrap()).unwrap_or(0);
    for t in (1..frames).rev() {
        path[t - 1] = back[t * states + path[t]] as usize;
    }
    let secs = hop as f64 / rate as f64;
    let mut out: Vec<Chord> = Vec::new();
    for (t, &j) in path.iter().enumerate() {
        let name = if j == nc { "N".to_string() } else { names[j].clone() };
        let start = if t == 0 { 0.0 } else { (t as f64 - 0.5) * secs };
        match out.last_mut() {
            Some(last) if last.name == name => last.end = start + secs,
            _ => {
                if let Some(l) = out.last_mut() {
                    l.end = start;
                }
                out.push(Chord { start, end: start + secs, name })
            }
        }
    }
    // fold away blips shorter than 0.4 s into the chord before
    let mut clean: Vec<Chord> = Vec::new();
    for c in out {
        if c.end - c.start < 0.4 {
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
        // like a band: chords with overtones, a bass note, and drums, at 11 kHz
        let r = 11025u32;
        let mut seed = 7u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        };
        let prog: [(f32, [f32; 3]); 4] = [(98.0, [196.0, 246.9, 293.7]), (82.4, [164.8, 196.0, 246.9]), (65.4, [261.6, 329.6, 392.0]), (73.4, [293.7, 370.0, 440.0])];
        let mut band = Vec::new();
        for _ in 0..2 {
            for (b, fs) in prog {
                for i in 0..(r as usize * 2) {
                    let t = i as f32 / r as f32;
                    let mut v = 0.0;
                    for f in fs {
                        for h in 1..5 {
                            v += (2.0 * std::f32::consts::PI * f * h as f32 * t).sin() * 0.15 / h as f32;
                        }
                    }
                    v += (2.0 * std::f32::consts::PI * b * t).sin() * 0.3;
                    // a drum hit every quarter second
                    let beat = (t * 4.0).fract();
                    if beat < 0.04 {
                        v += noise() * 1.2;
                    }
                    band.push(v);
                }
            }
        }
        let c = chords(&band, r);
        let at = |sec: f64| c.iter().find(|x| sec >= x.start && sec < x.end).map(|x| x.name.clone()).unwrap_or_default();
        let got: Vec<String> = [1.0, 3.0, 5.0, 7.0, 9.0, 11.0, 13.0, 15.0].iter().map(|s| at(*s)).collect();
        assert_eq!(got, ["G", "Em", "C", "D", "G", "Em", "C", "D"], "{c:?}");
    }
}
