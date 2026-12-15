//! Audio effects: the song effects chain (EQ, echo, reverb, chorus,
//! flanger, robot, telephone, lo-fi, drive, width), the same chain for the
//! DJ's voice, and the per-deck EQ and filters that transitions automate.
//!
//! Everything is plain DSP: RBJ biquads, Freeverb, modulated delay lines.

use serde::{Deserialize, Serialize};
use std::f32::consts::PI;

pub const RATE: f32 = 44100.0;

// ------------------------------------------------------------------ biquad

#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z: [[f32; 2]; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    LowPass,
    HighPass,
    BandPass,
    Peak(f32),
    LowShelf(f32),
    HighShelf(f32),
}

impl Biquad {
    pub fn new(kind: Kind, freq: f32, q: f32) -> Biquad {
        let mut b = Biquad::default();
        b.set(kind, freq, q);
        b
    }

    /// RBJ cookbook coefficients. Gains in dB for peak and shelves.
    pub fn set(&mut self, kind: Kind, freq: f32, q: f32) {
        let f = freq.clamp(10.0, RATE * 0.45);
        let w = 2.0 * PI * f / RATE;
        let (sn, cs) = (w.sin(), w.cos());
        let alpha = sn / (2.0 * q.max(0.05));
        let (b0, b1, b2, a0, a1, a2) = match kind {
            Kind::LowPass => (
                (1.0 - cs) / 2.0,
                1.0 - cs,
                (1.0 - cs) / 2.0,
                1.0 + alpha,
                -2.0 * cs,
                1.0 - alpha,
            ),
            Kind::HighPass => (
                (1.0 + cs) / 2.0,
                -(1.0 + cs),
                (1.0 + cs) / 2.0,
                1.0 + alpha,
                -2.0 * cs,
                1.0 - alpha,
            ),
            Kind::BandPass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cs, 1.0 - alpha),
            Kind::Peak(db) => {
                let a = 10f32.powf(db / 40.0);
                (
                    1.0 + alpha * a,
                    -2.0 * cs,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cs,
                    1.0 - alpha / a,
                )
            }
            Kind::LowShelf(db) | Kind::HighShelf(db) => {
                let a = 10f32.powf(db / 40.0);
                let sq = 2.0 * a.sqrt() * alpha;
                if matches!(kind, Kind::LowShelf(_)) {
                    (
                        a * ((a + 1.0) - (a - 1.0) * cs + sq),
                        2.0 * a * ((a - 1.0) - (a + 1.0) * cs),
                        a * ((a + 1.0) - (a - 1.0) * cs - sq),
                        (a + 1.0) + (a - 1.0) * cs + sq,
                        -2.0 * ((a - 1.0) + (a + 1.0) * cs),
                        (a + 1.0) + (a - 1.0) * cs - sq,
                    )
                } else {
                    (
                        a * ((a + 1.0) + (a - 1.0) * cs + sq),
                        -2.0 * a * ((a - 1.0) + (a + 1.0) * cs),
                        a * ((a + 1.0) + (a - 1.0) * cs - sq),
                        (a + 1.0) - (a - 1.0) * cs + sq,
                        2.0 * ((a - 1.0) - (a + 1.0) * cs),
                        (a + 1.0) - (a - 1.0) * cs - sq,
                    )
                }
            }
        };
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = a1 / a0;
        self.a2 = a2 / a0;
    }

    #[inline]
    pub fn run(&mut self, c: usize, x: f32) -> f32 {
        // transposed direct form II
        let z = &mut self.z[c];
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

// -------------------------------------------------------- deck EQ/filter

/// What a transition can do to one deck: 3-band EQ (dB) and sweeping
/// low-pass / high-pass filters (Hz). Neutral = 0 dB, LP 20 kHz, HP 20 Hz.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeckTone {
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub lp: f32,
    pub hp: f32,
}

impl Default for DeckTone {
    fn default() -> Self {
        DeckTone {
            low: 0.0,
            mid: 0.0,
            high: 0.0,
            lp: 20000.0,
            hp: 20.0,
        }
    }
}

impl DeckTone {
    pub fn neutral(&self) -> bool {
        self.low.abs() < 0.05
            && self.mid.abs() < 0.05
            && self.high.abs() < 0.05
            && self.lp >= 19500.0
            && self.hp <= 21.0
    }
}

#[derive(Clone, Default)]
pub struct DeckFilter {
    tone: DeckTone,
    bands: [Biquad; 3],
    lp: Biquad,
    hp: Biquad,
    set: bool,
}

impl DeckFilter {
    pub fn process(&mut self, tone: DeckTone, buf: &mut [f32]) {
        if tone.neutral() && (!self.set || self.tone.neutral()) {
            self.tone = tone;
            return;
        }
        if !self.set || tone != self.tone {
            self.bands[0].set(Kind::LowShelf(tone.low.max(-40.0)), 250.0, 0.7);
            self.bands[1].set(Kind::Peak(tone.mid.max(-40.0)), 1000.0, 0.7);
            self.bands[2].set(Kind::HighShelf(tone.high.max(-40.0)), 4000.0, 0.7);
            self.lp.set(Kind::LowPass, tone.lp, 0.9);
            self.hp.set(Kind::HighPass, tone.hp, 0.9);
            self.tone = tone;
            self.set = true;
        }
        for f in buf.chunks_exact_mut(2) {
            for c in 0..2 {
                let mut x = f[c];
                for b in &mut self.bands {
                    x = b.run(c, x);
                }
                if tone.lp < 19500.0 {
                    x = self.lp.run(c, x);
                }
                if tone.hp > 21.0 {
                    x = self.hp.run(c, x);
                }
                f[c] = x;
            }
        }
    }
}

// -------------------------------------------------------- effect settings

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FxSettings {
    pub on: bool,
    /// 5-band EQ in dB: 60 Hz, 250 Hz, 1 kHz, 4 kHz, 12 kHz
    pub eq: [f32; 5],
    pub echo_mix: f32,
    pub echo_ms: f32,
    pub echo_feedback: f32,
    pub reverb_mix: f32,
    pub reverb_size: f32,
    pub reverb_damp: f32,
    pub chorus_mix: f32,
    pub chorus_rate: f32,
    pub chorus_depth: f32,
    pub flanger_mix: f32,
    pub flanger_rate: f32,
    pub flanger_feedback: f32,
    pub robot_mix: f32,
    pub robot_hz: f32,
    pub telephone: f32,
    pub lofi_mix: f32,
    pub lofi_bits: f32,
    pub lofi_rate: f32,
    pub drive: f32,
    /// stereo width: 0 = mono, 1 = as is, 2 = wide
    pub width: f32,
    /// voice only: pitch in semitones (applied when the voice is made)
    pub pitch: f32,
    pub preset: String,
}

impl Default for FxSettings {
    fn default() -> Self {
        FxSettings {
            on: false,
            eq: [0.0; 5],
            echo_mix: 0.0,
            echo_ms: 350.0,
            echo_feedback: 0.35,
            reverb_mix: 0.0,
            reverb_size: 0.7,
            reverb_damp: 0.4,
            chorus_mix: 0.0,
            chorus_rate: 0.8,
            chorus_depth: 0.5,
            flanger_mix: 0.0,
            flanger_rate: 0.25,
            flanger_feedback: 0.5,
            robot_mix: 0.0,
            robot_hz: 50.0,
            telephone: 0.0,
            lofi_mix: 0.0,
            lofi_bits: 8.0,
            lofi_rate: 4.0,
            drive: 0.0,
            width: 1.0,
            pitch: 0.0,
            preset: "Off".into(),
        }
    }
}

/// Ready-made settings. Song presets and voice presets share the names list.
pub fn preset(name: &str) -> FxSettings {
    let mut s = FxSettings {
        on: true,
        preset: name.into(),
        ..Default::default()
    };
    match name {
        "Concert Hall" => {
            s.reverb_mix = 0.32;
            s.reverb_size = 0.85;
            s.reverb_damp = 0.3;
        }
        "Stadium" => {
            s.reverb_mix = 0.38;
            s.reverb_size = 0.95;
            s.echo_mix = 0.18;
            s.echo_ms = 420.0;
            s.echo_feedback = 0.3;
        }
        "Small Room" => {
            s.reverb_mix = 0.22;
            s.reverb_size = 0.4;
            s.reverb_damp = 0.6;
        }
        "Echo Canyon" => {
            s.echo_mix = 0.45;
            s.echo_ms = 520.0;
            s.echo_feedback = 0.55;
            s.reverb_mix = 0.12;
        }
        "Radio" => {
            s.eq = [-12.0, -2.0, 4.0, 3.0, -8.0];
            s.drive = 0.25;
            s.width = 0.6;
        }
        "Telephone" => {
            s.telephone = 1.0;
            s.drive = 0.3;
            s.width = 0.0;
        }
        "Megaphone" => {
            s.telephone = 0.8;
            s.drive = 0.7;
            s.width = 0.0;
            s.eq = [0.0, 0.0, 6.0, 4.0, 0.0];
        }
        "Lo-Fi Tape" => {
            s.lofi_mix = 0.6;
            s.lofi_bits = 10.0;
            s.lofi_rate = 2.0;
            s.eq = [2.0, 1.0, 0.0, -3.0, -10.0];
            s.chorus_mix = 0.15;
            s.chorus_rate = 0.3;
            s.chorus_depth = 0.3;
        }
        "8-Bit" => {
            s.lofi_mix = 1.0;
            s.lofi_bits = 5.0;
            s.lofi_rate = 6.0;
        }
        "Robot" => {
            s.robot_mix = 0.9;
            s.robot_hz = 55.0;
            s.drive = 0.15;
        }
        "Chorus Shimmer" => {
            s.chorus_mix = 0.5;
            s.chorus_rate = 0.9;
            s.chorus_depth = 0.6;
            s.reverb_mix = 0.12;
            s.width = 1.4;
        }
        "Flanger Jet" => {
            s.flanger_mix = 0.6;
            s.flanger_rate = 0.18;
            s.flanger_feedback = 0.7;
        }
        "Underwater" => {
            s.eq = [4.0, 3.0, -12.0, -24.0, -30.0];
            s.chorus_mix = 0.35;
            s.chorus_rate = 0.4;
            s.reverb_mix = 0.2;
        }
        "Bass Boost" => s.eq = [8.0, 4.0, 0.0, 0.0, 1.0],
        "Vocal Boost" => s.eq = [-2.0, -1.0, 3.5, 3.0, 0.0],
        "Treble Boost" => s.eq = [0.0, 0.0, 0.0, 3.0, 7.0],
        "Wide Stereo" => s.width = 1.8,
        "Deep Voice" => {
            s.pitch = -4.0;
            s.eq = [3.0, 2.0, 0.0, 0.0, 0.0];
        }
        "Chipmunk" => s.pitch = 6.0,
        "Announcer" => {
            s.reverb_mix = 0.3;
            s.reverb_size = 0.9;
            s.echo_mix = 0.15;
            s.echo_ms = 300.0;
            s.eq = [0.0, 2.0, 3.0, 2.0, 0.0];
        }
        _ => {
            s.on = false;
            s.preset = "Off".into();
        }
    }
    s
}

pub const SONG_PRESETS: &[&str] = &[
    "Off",
    "Concert Hall",
    "Stadium",
    "Small Room",
    "Echo Canyon",
    "Radio",
    "Telephone",
    "Megaphone",
    "Lo-Fi Tape",
    "8-Bit",
    "Robot",
    "Chorus Shimmer",
    "Flanger Jet",
    "Underwater",
    "Bass Boost",
    "Vocal Boost",
    "Treble Boost",
    "Wide Stereo",
];
pub const VOICE_PRESETS: &[&str] = &[
    "Off",
    "Announcer",
    "Radio",
    "Telephone",
    "Megaphone",
    "Robot",
    "Deep Voice",
    "Chipmunk",
    "Echo Canyon",
    "Small Room",
    "Underwater",
];

// ------------------------------------------------------------- the chain

struct Comb {
    buf: Vec<f32>,
    i: usize,
    store: f32,
}
struct AllPass {
    buf: Vec<f32>,
    i: usize,
}

/// Freeverb (Jezar at Dreampoint, public domain).
struct Reverb {
    combs: [Vec<Comb>; 2],
    alls: [Vec<AllPass>; 2],
}

impl Reverb {
    fn new() -> Reverb {
        let combs_len = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
        let all_len = [556, 441, 341, 225];
        let make = |spread: usize| {
            (
                combs_len
                    .iter()
                    .map(|&n| Comb {
                        buf: vec![0.0; n + spread],
                        i: 0,
                        store: 0.0,
                    })
                    .collect::<Vec<_>>(),
                all_len
                    .iter()
                    .map(|&n| AllPass {
                        buf: vec![0.0; n + spread],
                        i: 0,
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let (cl, al) = make(0);
        let (cr, ar) = make(23);
        Reverb {
            combs: [cl, cr],
            alls: [al, ar],
        }
    }

    fn run(&mut self, c: usize, x: f32, room: f32, damp: f32) -> f32 {
        let input = x * 0.015;
        let mut out = 0.0;
        for comb in &mut self.combs[c] {
            let y = comb.buf[comb.i];
            comb.store = y * (1.0 - damp) + comb.store * damp;
            comb.buf[comb.i] = input + comb.store * room;
            comb.i = (comb.i + 1) % comb.buf.len();
            out += y;
        }
        for ap in &mut self.alls[c] {
            let b = ap.buf[ap.i];
            ap.buf[ap.i] = out + b * 0.5;
            ap.i = (ap.i + 1) % ap.buf.len();
            out = b - out;
        }
        out
    }
}

struct Delay {
    buf: Vec<[f32; 2]>,
    w: usize,
}

impl Delay {
    fn new(secs: f32) -> Delay {
        Delay {
            buf: vec![[0.0; 2]; (secs * RATE) as usize + 4],
            w: 0,
        }
    }
    fn read(&self, back: f32, c: usize) -> f32 {
        // fractional read, `back` samples behind the write head
        let n = self.buf.len();
        let p = self.w as f32 - back.clamp(1.0, (n - 3) as f32);
        let p = if p < 0.0 { p + n as f32 } else { p };
        let i = p as usize % n;
        let f = p - p.floor();
        self.buf[i][c] * (1.0 - f) + self.buf[(i + 1) % n][c] * f
    }
    fn write(&mut self, v: [f32; 2]) {
        self.buf[self.w] = v;
        self.w = (self.w + 1) % self.buf.len();
    }
}

pub struct Chain {
    pub s: FxSettings,
    eq: [Biquad; 5],
    tel: [Biquad; 2],
    eq_for: Option<[f32; 5]>,
    echo: Delay,
    reverb: Reverb,
    chorus: Delay,
    flanger: Delay,
    phase: [f32; 3],
    hold: [f32; 2],
    hold_n: f32,
}

impl Default for Chain {
    fn default() -> Self {
        Chain::new(FxSettings::default())
    }
}

impl Chain {
    pub fn new(s: FxSettings) -> Chain {
        Chain {
            s,
            eq: [Biquad::default(); 5],
            tel: [
                Biquad::new(Kind::HighPass, 320.0, 0.8),
                Biquad::new(Kind::LowPass, 3300.0, 0.8),
            ],
            eq_for: None,
            echo: Delay::new(2.1),
            reverb: Reverb::new(),
            chorus: Delay::new(0.06),
            flanger: Delay::new(0.02),
            phase: [0.0; 3],
            hold: [0.0; 2],
            hold_n: 0.0,
        }
    }

    pub fn set(&mut self, s: FxSettings) {
        self.s = s;
    }

    /// Processes stereo interleaved samples in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        if !self.s.on {
            return;
        }
        let s = self.s.clone();
        if self.eq_for != Some(s.eq) {
            let f = [60.0, 250.0, 1000.0, 4000.0, 12000.0];
            for i in 0..5 {
                let kind = match i {
                    0 => Kind::LowShelf(s.eq[0]),
                    4 => Kind::HighShelf(s.eq[4]),
                    _ => Kind::Peak(s.eq[i]),
                };
                self.eq[i].set(kind, f[i], 0.8);
            }
            self.eq_for = Some(s.eq);
        }
        let eq_on = s.eq.iter().any(|g| g.abs() > 0.05);
        let room = 0.7 + 0.28 * s.reverb_size.clamp(0.0, 1.0);
        let damp = s.reverb_damp.clamp(0.0, 1.0) * 0.4;
        let echo_len = s.echo_ms.clamp(20.0, 2000.0) / 1000.0 * RATE;
        for f in buf.chunks_exact_mut(2) {
            let mut x = [f[0], f[1]];
            for (c, v) in x.iter_mut().enumerate() {
                if eq_on {
                    for b in &mut self.eq {
                        *v = b.run(c, *v);
                    }
                }
                if s.telephone > 0.0 {
                    let hp = self.tel[0].run(c, *v);
                    let t = self.tel[1].run(c, hp);
                    *v = *v * (1.0 - s.telephone) + t * s.telephone * 1.6;
                }
                if s.drive > 0.0 {
                    let k = 1.0 + s.drive * 8.0;
                    *v = (*v * k).tanh() / k.tanh();
                }
            }
            if s.robot_mix > 0.0 {
                self.phase[0] = (self.phase[0] + s.robot_hz / RATE).fract();
                let m = (2.0 * PI * self.phase[0]).sin();
                for v in &mut x {
                    *v = *v * (1.0 - s.robot_mix) + *v * m * s.robot_mix * 1.4;
                }
            }
            if s.lofi_mix > 0.0 {
                self.hold_n += 1.0;
                if self.hold_n >= s.lofi_rate.max(1.0) {
                    self.hold_n = 0.0;
                    let q = 2f32.powf(s.lofi_bits.clamp(2.0, 16.0) - 1.0);
                    self.hold = [(x[0] * q).round() / q, (x[1] * q).round() / q];
                }
                for c in 0..2 {
                    x[c] = x[c] * (1.0 - s.lofi_mix) + self.hold[c] * s.lofi_mix;
                }
            }
            if s.chorus_mix > 0.0 {
                self.phase[1] = (self.phase[1] + s.chorus_rate / RATE).fract();
                let base = 0.018 * RATE;
                let depth = 0.008 * RATE * s.chorus_depth;
                self.chorus.write(x);
                for c in 0..2 {
                    let ph = self.phase[1] + c as f32 * 0.25;
                    let d = base + depth * (2.0 * PI * ph).sin();
                    x[c] =
                        x[c] * (1.0 - s.chorus_mix * 0.5) + self.chorus.read(d, c) * s.chorus_mix;
                }
            }
            if s.flanger_mix > 0.0 {
                self.phase[2] = (self.phase[2] + s.flanger_rate / RATE).fract();
                let d =
                    0.001 * RATE + 0.004 * RATE * (0.5 + 0.5 * (2.0 * PI * self.phase[2]).sin());
                let fb = s.flanger_feedback.clamp(0.0, 0.92);
                let mut w = [0.0; 2];
                let mut y = [0.0; 2];
                for c in 0..2 {
                    y[c] = self.flanger.read(d, c);
                    w[c] = x[c] + y[c] * fb;
                }
                self.flanger.write(w);
                for c in 0..2 {
                    x[c] = x[c] * (1.0 - s.flanger_mix * 0.5) + y[c] * s.flanger_mix;
                }
            }
            if s.echo_mix > 0.0 {
                let fb = s.echo_feedback.clamp(0.0, 0.9);
                let y = [self.echo.read(echo_len, 1), self.echo.read(echo_len, 0)]; // ping-pong
                self.echo.write([x[0] + y[0] * fb, x[1] + y[1] * fb]);
                for c in 0..2 {
                    x[c] += y[c] * s.echo_mix;
                }
            }
            if s.reverb_mix > 0.0 {
                let mono = 0.5 * (x[0] + x[1]);
                let wet = [
                    self.reverb.run(0, mono, room, damp),
                    self.reverb.run(1, mono, room, damp),
                ];
                for c in 0..2 {
                    x[c] = x[c] * (1.0 - s.reverb_mix * 0.5) + wet[c] * s.reverb_mix * 3.0;
                }
            }
            if (s.width - 1.0).abs() > 0.01 {
                let mid = 0.5 * (x[0] + x[1]);
                let side = 0.5 * (x[0] - x[1]) * s.width;
                x = [mid + side, mid - side];
            }
            f[0] = x[0];
            f[1] = x[1];
        }
    }
}

/// Runs a whole clip through effects (for the DJ's voice), including a
/// pitch change and a tail so echoes and reverb can ring out.
pub fn process_clip(clip: &[f32], s: &FxSettings) -> Vec<f32> {
    if !s.on {
        return clip.to_vec();
    }
    let mut v = clip.to_vec();
    if s.pitch.abs() > 0.05 {
        let mut st = signalsmith_stretch::Stretch::preset_default(2, RATE as u32);
        st.set_transpose_factor_semitones(s.pitch, None);
        let n = v.len() / 2;
        let mut out = vec![0.0f32; v.len()];
        st.process(&v, &mut out);
        // flush the stretcher's latency so the end isn't cut off
        let lat = st.output_latency() + st.input_latency();
        let mut tail = vec![0.0f32; lat * 2];
        st.process(&vec![0.0f32; lat * 2], &mut tail);
        out.extend_from_slice(&tail);
        v = out[(st.output_latency() * 2).min(out.len())..].to_vec();
        v.truncate(n * 2);
    }
    let ring = if s.echo_mix > 0.0 || s.reverb_mix > 0.0 {
        (RATE * 2.0) as usize * 2
    } else {
        0
    };
    v.extend(std::iter::repeat_n(0.0, ring));
    let mut c = Chain::new(s.clone());
    c.process(&mut v);
    // keep the level in range
    let peak = v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if peak > 0.98 {
        v.iter_mut().for_each(|x| *x *= 0.98 / peak);
    }
    v
}

// ----------------------------------------------------------- transitions

/// A value moving from `from` to `to` between t = start and t = end (0..1
/// of the transition), holding before and after.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Curve {
    pub from: f32,
    pub to: f32,
    pub start: f32,
    pub end: f32,
}

impl Curve {
    pub const fn hold(v: f32) -> Curve {
        Curve {
            from: v,
            to: v,
            start: 0.0,
            end: 1.0,
        }
    }
    pub const fn go(from: f32, to: f32, start: f32, end: f32) -> Curve {
        Curve {
            from,
            to,
            start,
            end,
        }
    }
    pub fn at(&self, t: f32) -> f32 {
        if t <= self.start {
            return self.from;
        }
        if t >= self.end || self.end <= self.start {
            return self.to;
        }
        let k = (t - self.start) / (self.end - self.start);
        self.from + (self.to - self.from) * k
    }
    /// For frequencies: moves evenly in pitch, not in Hz.
    pub fn at_log(&self, t: f32) -> f32 {
        let c = Curve {
            from: self.from.max(10.0).ln(),
            to: self.to.max(10.0).ln(),
            ..*self
        };
        c.at(t).exp()
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct DeckCurves {
    /// level 0..1 (shaped for equal loudness when both move)
    pub vol: Curve,
    pub low: Curve,
    pub mid: Curve,
    pub high: Curve,
    pub lp: Curve,
    pub hp: Curve,
    /// the singer and everything else, apart (0..1); works when the song's
    /// vocals have been separated (Sing), and is ignored otherwise
    #[serde(default = "full")]
    pub vox: Curve,
    #[serde(default = "full")]
    pub inst: Curve,
}

fn full() -> Curve {
    Curve::hold(1.0)
}

impl DeckCurves {
    /// Plain curves: this level, flat EQ, filters open.
    pub fn flat(vol: Curve) -> DeckCurves {
        DeckCurves { vol, low: Curve::hold(0.0), mid: Curve::hold(0.0), high: Curve::hold(0.0), lp: Curve::hold(20000.0), hp: Curve::hold(20.0), vox: full(), inst: full() }
    }

    /// Whether it moves the singer apart from the band.
    pub fn uses_vocals(&self) -> bool {
        self.vox != full() || self.inst != full()
    }

    pub fn at(&self, t: f32) -> (f32, DeckTone) {
        (
            self.vol.at(t).clamp(0.0, 1.5),
            DeckTone {
                low: self.low.at(t),
                mid: self.mid.at(t),
                high: self.high.at(t),
                lp: self.lp.at_log(t),
                hp: self.hp.at_log(t),
            },
        )
    }
}

/// Everything about one transition: how the outgoing song leaves, how the
/// incoming one arrives, and whether the outgoing song echoes out.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Transition {
    pub preset: String,
    pub out: DeckCurves,
    #[serde(rename = "in")]
    pub inn: DeckCurves,
    /// send the outgoing song into an echo that rings on (0..1)
    pub echo: Curve,
}

const KILL: f32 = -30.0;

pub const TRANSITIONS: &[&str] = &[
    "Smooth",
    "Bass Swap",
    "Vocal Blend",
    "Drop Swap",
    "Cut",
    "Echo Out",
    "Filter",
    "Rise",
    "Fade",
];

pub fn transition(name: &str) -> Transition {
    let flat = DeckCurves::flat;
    let none = Curve::hold(0.0);
    match name {
        "Fade" => Transition {
            preset: name.into(),
            out: flat(Curve::go(1.0, 0.0, 0.0, 1.0)),
            inn: flat(Curve::go(0.0, 1.0, 0.0, 1.0)),
            echo: none,
        },
        "Rise" => {
            // the new song builds up through a high-pass that opens up
            let mut inn = flat(Curve::go(0.25, 1.0, 0.0, 0.6));
            inn.hp = Curve::go(1800.0, 20.0, 0.0, 0.95);
            let mut out = flat(Curve::go(1.0, 0.0, 0.55, 1.0));
            out.hp = Curve::go(20.0, 900.0, 0.4, 1.0);
            Transition {
                preset: name.into(),
                out,
                inn,
                echo: none,
            }
        }
        "Filter" => {
            let mut out = flat(Curve::go(1.0, 0.0, 0.5, 1.0));
            out.lp = Curve::go(20000.0, 250.0, 0.0, 0.9);
            let inn = flat(Curve::go(0.0, 1.0, 0.3, 0.7));
            Transition {
                preset: name.into(),
                out,
                inn,
                echo: none,
            }
        }
        "Echo Out" => {
            let out = flat(Curve::go(1.0, 0.0, 0.2, 0.3));
            let inn = flat(Curve::go(0.0, 1.0, 0.25, 0.45));
            Transition {
                preset: name.into(),
                out,
                inn,
                echo: Curve::go(0.0, 1.0, 0.0, 0.2),
            }
        }
        "Bass Swap" => {
            let mut out = flat(Curve::go(1.0, 0.0, 0.6, 1.0));
            out.low = Curve::go(0.0, KILL, 0.48, 0.52);
            let mut inn = flat(Curve::go(0.0, 1.0, 0.0, 0.4));
            inn.low = Curve::go(KILL, 0.0, 0.48, 0.52);
            Transition {
                preset: name.into(),
                out,
                inn,
                echo: none,
            }
        }
        "Cut" => Transition {
            preset: name.into(),
            out: flat(Curve::go(1.0, 0.0, 0.49, 0.51)),
            inn: flat(Curve::go(0.0, 1.0, 0.49, 0.51)),
            echo: none,
        },
        _ => {
            // Smooth: a long blend with the bass handed over halfway and the
            // highs of the new song eased in
            let mut out = flat(Curve::go(1.0, 0.0, 0.5, 1.0));
            out.low = Curve::go(0.0, KILL, 0.45, 0.55);
            let mut inn = flat(Curve::go(0.0, 1.0, 0.0, 0.5));
            inn.low = Curve::go(KILL, 0.0, 0.45, 0.55);
            inn.high = Curve::go(-12.0, 0.0, 0.0, 0.6);
            Transition {
                preset: "Smooth".into(),
                out,
                inn,
                echo: none,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, secs: f32) -> Vec<f32> {
        (0..(secs * RATE) as usize)
            .flat_map(|i| {
                let v = (2.0 * PI * freq * i as f32 / RATE).sin() * 0.5;
                [v, v]
            })
            .collect()
    }
    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn filters_and_eq() {
        let mut lo = tone(100.0, 1.0);
        let mut hi = tone(5000.0, 1.0);
        let mut f = DeckFilter::default();
        let t = DeckTone {
            lp: 1000.0,
            ..Default::default()
        };
        f.process(t, &mut lo);
        let mut f2 = DeckFilter::default();
        f2.process(t, &mut hi);
        assert!(rms(&lo[22050..]) > 0.3);
        assert!(rms(&hi[22050..]) < 0.05);
        // bass kill
        let mut b = tone(60.0, 1.0);
        let mut f3 = DeckFilter::default();
        f3.process(
            DeckTone {
                low: -30.0,
                ..Default::default()
            },
            &mut b,
        );
        assert!(rms(&b[22050..]) < 0.06);
    }

    #[test]
    fn effects_run_and_stay_in_range() {
        for name in SONG_PRESETS.iter().chain(VOICE_PRESETS) {
            let mut x = tone(440.0, 0.5);
            let mut c = Chain::new(preset(name));
            c.process(&mut x);
            assert!(x.iter().all(|v| v.is_finite()), "{name}");
            let y = process_clip(&tone(440.0, 0.5), &preset(name));
            assert!(y.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "{name}");
        }
        // echo really repeats: sound after the input stopped
        let mut s = FxSettings {
            on: true,
            echo_mix: 0.6,
            echo_ms: 200.0,
            ..Default::default()
        };
        s.echo_feedback = 0.5;
        let mut x = tone(440.0, 0.1);
        x.extend(vec![0.0; (RATE * 0.5) as usize * 2]);
        Chain::new(s).process(&mut x);
        let after = &x[(RATE * 0.25) as usize * 2..(RATE * 0.35) as usize * 2];
        assert!(rms(after) > 0.05);
    }

    #[test]
    fn curves() {
        let c = Curve::go(0.0, 1.0, 0.25, 0.75);
        assert_eq!(c.at(0.0), 0.0);
        assert!((c.at(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(c.at(1.0), 1.0);
        let f = Curve::go(20.0, 2000.0, 0.0, 1.0);
        assert!((f.at_log(0.5) - 200.0).abs() < 1.0);
        for n in TRANSITIONS {
            let t = transition(n);
            assert!((t.out.at(0.0).0 - 1.0).abs() < 1e-6 || n == &"Rise");
            assert!(t.inn.at(1.0).0 > 0.99, "{n}");
            assert!(t.out.at(1.0).0 < 0.01, "{n}");
        }
    }
}
