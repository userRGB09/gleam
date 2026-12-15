//! Playback engine.
//!
//! One audio thread renders a mix of up to two "decks" (the current song and
//! the next one), so songs can be crossfaded and, for Encore DJ, beatmatched
//! with a bass swap. Each deck can change speed and key on its own (Signalsmith
//! Stretch), and can turn the singer down for Sing: with separated vocals when
//! Gleam has made them, or with a mid/side filter until then. A voice track
//! (the DJ host) plays over the music with the music ducked under it.
//!
//! A control thread runs the queue: it opens files, preloads the next song,
//! and starts transitions at the right moment.

use crate::decode::FileSource;
use parking_lot::Mutex;
use rodio::{OutputStream, Sink, Source};
use serde::{Deserialize, Serialize};
use signalsmith_stretch::Stretch;
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

pub const OUT_RATE: u32 = 44100;
const BLOCK: usize = 512; // frames rendered per lock of the mixer

/// How the DJ wants the change into a song done.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct MixPlan {
    /// seconds into the outgoing song where the change starts
    pub out_at: f64,
    /// seconds into this song where it starts playing
    pub in_at: f64,
    /// length of the blend, seconds
    pub fade: f64,
    /// tempo of the outgoing and incoming songs (0 = unknown, no beatmatch)
    pub bpm_out: f64,
    pub bpm_in: f64,
    pub bass_swap: bool,
    /// how the blend sounds (volume, EQ and filter curves); None = Smooth
    /// when beatmatched, Fade otherwise
    #[serde(default)]
    pub transition: Option<crate::fx::Transition>,
    /// beats of the outgoing song around the blend and of the incoming one
    /// (seconds in each song): the player keeps them locked together
    #[serde(default)]
    pub beats_out: Vec<f32>,
    #[serde(default)]
    pub beats_in: Vec<f32>,
    /// seconds the new song takes to ease back to its own tempo afterwards
    #[serde(default)]
    pub ramp: f64,
    /// the kind of transition and why it was chosen, for the DJ's screen
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    pub why: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueueItem {
    pub id: i64,
    pub path: String,
    pub duration: f64,
    /// set by Encore DJ: how to mix into this song
    #[serde(default)]
    pub mix: Option<MixPlan>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Status {
    /// "stopped", "playing" or "paused"
    pub state: String,
    pub position: f64,
    pub duration: f64,
    pub track_id: Option<i64>,
    pub index: usize,
    pub queue_len: usize,
    pub volume: f32,
    pub sample_rate: u32,
    pub error: Option<String>,
    /// mixing into the next song right now
    pub mixing: bool,
    /// Sing controls in effect
    pub sing: SingSettings,
    /// separated vocals in use for the current song
    pub sing_stems: bool,
    pub voice: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct SingSettings {
    /// 0 = no singer, 1 = as recorded
    pub vocals: f32,
    /// key change in semitones
    pub key: f32,
    /// playback speed (1 = normal), key unchanged
    pub speed: f32,
}

impl Default for SingSettings {
    fn default() -> Self {
        SingSettings {
            vocals: 1.0,
            key: 0.0,
            speed: 1.0,
        }
    }
}

pub enum Cmd {
    SetQueue(Vec<QueueItem>, usize),
    /// add songs to the end of the queue (Encore DJ plans as it goes)
    Append(Vec<QueueItem>),
    Toggle,
    Play,
    Pause,
    Next,
    Prev,
    Seek(f64),
    Volume(f32),
    Stop,
    /// crossfade between songs outside DJ mode (0 = gapless)
    Crossfade(f32),
    Sing(SingSettings),
    /// separated vocals for a song: stereo, interleaved, at the file's rate
    Vocals(i64, Arc<Vec<f32>>),
    /// Stems Pro parts for a song (crate::stems::PARTS order, minus "other")
    Stems(i64, Arc<Vec<Vec<f32>>>),
    /// a voice clip to speak over the music (stereo, OUT_RATE)
    Voice(Arc<Vec<f32>>),
    /// blend into this song right now (seconds of blend); what was queued
    /// after the current song is replaced by it
    MixNow(QueueItem, f64),
    /// replace whatever is queued after the current song with this one
    /// (Encore DJ steering); ignored once the blend into the next song began
    ReplaceNext(QueueItem),
    /// a better plan for how to mix into queue item `index`
    SetMix(usize, MixPlan),
    /// effects on the music
    SongFx(crate::fx::FxSettings),
    /// play a stretch of one song into the next with its transition, to
    /// try it out (Mix editor): (outgoing, incoming), seconds of lead-in
    Preview(QueueItem, QueueItem, f64),
}

pub enum Event {
    TrackStarted(i64),
    TrackFinished(i64),
    /// the song now playing is this far in (for planners that look ahead)
    Tick(i64, f64),
}

pub type VizBuffer = Arc<Mutex<VecDeque<f32>>>;
pub const VIZ_LEN: usize = 4096;

// ------------------------------------------------------------------ deck

struct Deck {
    item: QueueItem,
    index: usize,
    src: FileSource,
    rate: u32,
    channels: usize,
    /// source frames read so far
    pos: u64,
    ended: bool,
    // plain path: linear resampling to OUT_RATE
    frac: f64,
    prev: [f32; 2],
    cur: [f32; 2],
    primed: bool,
    // speed / key
    stretch: Option<Stretch>,
    speed: f64,
    key: f32,
    in_acc: f64,
    in_buf: Vec<f32>,
    out_buf: Vec<f32>,
    // level, EQ and filters (moved by transitions)
    gain: f32,
    tone: crate::fx::DeckTone,
    filter: crate::fx::DeckFilter,
    // Sing
    vocal_level: f32,
    vocals: Option<Arc<Vec<f32>>>,
    kara_lp: [[f32; 2]; 2],
    // Stems Pro: the song's parts (crate::stems::PARTS order, "other" left
    // out: it's whatever the rest don't cover) and their levels
    stems: Option<Arc<Vec<Vec<f32>>>>,
    stem_ctl: StemCtl,
    /// source frames read ahead of what's heard (the time-stretch's latency)
    lat: f64,
    /// a transition's levels for the singer and for the rest (separated
    /// vocals only)
    tr_vox: f32,
    tr_inst: f32,
}

/// Stems Pro levels: one per part, in crate::stems::PARTS order.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct StemCtl {
    pub on: bool,
    pub gains: [f32; 8],
}

impl Default for StemCtl {
    fn default() -> Self {
        StemCtl { on: false, gains: [1.0; 8] }
    }
}

/// Recording what Gleam plays (before the volume control): blocks of
/// stereo frames at OUT_RATE go to this channel's writer.
pub static RECORDER: Mutex<Option<std::sync::mpsc::Sender<Vec<f32>>>> = Mutex::new(None);
pub const RECORD_RATE: u32 = OUT_RATE;

pub static STEM_CTL: Mutex<StemCtl> = Mutex::new(StemCtl { on: false, gains: [1.0; 8] });
static STEM_MAP: Mutex<Vec<(i64, Arc<Vec<Vec<f32>>>)>> = Mutex::new(Vec::new());

fn stems_for(id: i64) -> Option<Arc<Vec<Vec<f32>>>> {
    STEM_MAP.lock().iter().find(|x| x.0 == id).map(|x| x.1.clone())
}

/// One-pole low-pass coefficient for a corner frequency.
fn lp_coef(hz: f32, rate: f32) -> f32 {
    1.0 - (-2.0 * std::f32::consts::PI * hz / rate).exp()
}

impl Deck {
    fn open(item: QueueItem, index: usize) -> Result<Deck, String> {
        let path = std::path::Path::new(&item.path);
        let src = std::panic::catch_unwind(|| FileSource::open(path))
            .unwrap_or_else(|_| Err("decoder crashed".into()))?;
        let rate = src.sample_rate();
        let channels = src.channels() as usize;
        Ok(Deck {
            item,
            index,
            src,
            rate,
            channels,
            pos: 0,
            ended: false,
            frac: 0.0,
            prev: [0.0; 2],
            cur: [0.0; 2],
            primed: false,
            stretch: None,
            speed: 1.0,
            key: 0.0,
            in_acc: 0.0,
            in_buf: Vec::new(),
            out_buf: Vec::new(),
            gain: 1.0,
            tone: Default::default(),
            filter: Default::default(),
            vocal_level: 1.0,
            vocals: None,
            kara_lp: [[0.0; 2]; 2],
            stems: None,
            stem_ctl: StemCtl::default(),
            lat: 0.0,
            tr_vox: 1.0,
            tr_inst: 1.0,
        })
    }

    /// Where the song is, as heard (the stretch reads a little ahead).
    fn seconds(&self) -> f64 {
        (self.pos as f64 - self.lat).max(0.0) / self.rate as f64
    }

    /// Source frames read per output frame.
    fn step(&self) -> f64 {
        self.speed * self.rate as f64 / OUT_RATE as f64
    }

    /// Fills the time-stretch so its output starts exactly at the current
    /// position, instead of about 120 ms later: read ahead by its latency
    /// and hand that to it as pre-roll.
    fn prime(&mut self) {
        let step = self.step();
        let Some(s) = &mut self.stretch else { return };
        s.reset();
        let ahead = s.input_latency() as f64 + s.output_latency() as f64 * step;
        let n = ahead.round() as usize;
        let mut pre = Vec::with_capacity(n * 2);
        for _ in 0..n {
            match self.read_frame() {
                Some(f) => pre.extend_from_slice(&f),
                None => break,
            }
        }
        if let Some(s) = &mut self.stretch {
            if !pre.is_empty() {
                s.seek(&pre, step);
            }
        }
        self.lat = (pre.len() / 2) as f64;
        self.in_acc = 0.0;
    }

    fn seek(&mut self, secs: f64) {
        if self.src.try_seek(Duration::from_secs_f64(secs.max(0.0))).is_err() {
            // a file that can't jump: stay where it is rather than lose track
            return;
        }
        self.pos = (secs.max(0.0) * self.rate as f64).round() as u64;
        self.ended = false;
        self.primed = false;
        self.frac = 0.0;
        self.lat = 0.0;
        if self.stretch.is_some() {
            self.prime();
        }
    }

    /// One frame from the file, with the singer turned down if asked.
    fn read_frame(&mut self) -> Option<[f32; 2]> {
        let mut f = [0.0f32; 2];
        for c in 0..self.channels {
            let s = self.src.next()?;
            if c < 2 {
                f[c] = s;
            }
        }
        if self.channels == 1 {
            f[1] = f[0];
        }
        let idx = (self.pos * 2) as usize;
        self.pos += 1;
        if self.stem_ctl.on {
            if let Some(st) = &self.stems {
                if st.iter().all(|p| idx + 1 < p.len()) {
                    // mix + Σ (level - 1) × part, and "everything else" is the
                    // mix minus the parts; Sing's vocal level still applies
                    let g = &self.stem_ctl.gains;
                    let mut out = [0.0f32; 2];
                    let mut sum = [0.0f32; 2];
                    for (k, p) in st.iter().enumerate() {
                        let gk = if k == 0 { g[0] * self.vocal_level } else { g[k] };
                        for c in 0..2 {
                            sum[c] += p[idx + c];
                            out[c] += gk * p[idx + c];
                        }
                    }
                    for c in 0..2 {
                        out[c] += g[7] * (f[c] - sum[c]);
                    }
                    return Some(out);
                }
            }
        }
        let (tv, ti) = (self.tr_vox, self.tr_inst);
        if (tv - 1.0).abs() > 0.001 || (ti - 1.0).abs() > 0.001 {
            if let Some(v) = &self.vocals {
                if idx + 1 < v.len() {
                    // a transition moving the singer and the band apart:
                    // band = mix - vocals
                    let vl = self.vocal_level * tv;
                    for c in 0..2 {
                        f[c] = ti * (f[c] - v[idx + c]) + vl * v[idx + c];
                    }
                    return Some(f);
                }
            }
        }
        if (self.vocal_level - 1.0).abs() > 0.001 {
            let k = self.vocal_level - 1.0;
            match &self.vocals {
                Some(v) if idx + 1 < v.len() => {
                    // separated vocals: mix + (level - 1) * vocals
                    f[0] += k * v[idx];
                    f[1] += k * v[idx + 1];
                }
                _ => {
                    // no separated vocals yet: the singer usually sits in the
                    // middle, above the bass. Turn down the centre's mids and
                    // highs; keep the sides and the low end.
                    let a = lp_coef(180.0, self.rate as f32);
                    let mid = 0.5 * (f[0] + f[1]);
                    let side = 0.5 * (f[0] - f[1]);
                    self.kara_lp[0][0] += a * (mid - self.kara_lp[0][0]);
                    self.kara_lp[0][1] += a * (self.kara_lp[0][0] - self.kara_lp[0][1]);
                    let low = self.kara_lp[0][1];
                    let m2 = low + self.vocal_level * (mid - low);
                    f = [m2 + side, m2 - side];
                }
            }
        }
        Some(f)
    }

    fn wants_stretch(&self) -> bool {
        (self.speed - 1.0).abs() > 0.001 || self.key.abs() > 0.01
    }

    /// Renders `frames` frames at OUT_RATE and adds them to out with this
    /// deck's level. Returns false once the song has ended.
    fn render(&mut self, out: &mut [f32], frames: usize) -> bool {
        let alive = self.render_own(frames);
        let g = self.gain;
        for (o, v) in out.iter_mut().zip(&self.out_buf) {
            *o += v * g;
        }
        alive
    }

    /// Renders into self.out_buf (EQ and filters applied, level not).
    fn render_own(&mut self, frames: usize) -> bool {
        if self.ended {
            return false;
        }
        self.stem_ctl = *STEM_CTL.lock();
        let ratio = self.rate as f64 / OUT_RATE as f64;
        if self.stretch.is_none() && self.wants_stretch() {
            // carry on from exactly what's heard now: the plain path reads
            // one frame ahead (cur), so start the stretch from there
            if self.primed {
                self.pos = self.pos.saturating_sub(1);
                let _ = self.src.try_seek(Duration::from_secs_f64(self.pos as f64 / self.rate as f64));
            }
            self.stretch = Some(Stretch::preset_default(2, OUT_RATE));
            self.prime();
        }
        self.out_buf.resize(frames * 2, 0.0);
        if self.stretch.is_some() {
            // time-stretch: read speed x ratio input frames per output frame
            self.in_acc += frames as f64 * self.speed * ratio;
            let n_in = self.in_acc.floor() as usize;
            self.in_acc -= n_in as f64;
            self.in_buf.clear();
            for _ in 0..n_in {
                match self.read_frame() {
                    Some(f) => self.in_buf.extend_from_slice(&f),
                    None => {
                        self.ended = true;
                        break;
                    }
                }
            }
            let s = self.stretch.as_mut().unwrap();
            // keep the key: undo the rate change, then apply the key change
            s.set_transpose_factor((ratio as f32) * 2f32.powf(self.key / 12.0), None);
            if self.in_buf.len() / 2 < n_in {
                self.in_buf.resize(n_in * 2, 0.0);
            }
            s.process(&self.in_buf, &mut self.out_buf[..frames * 2]);
        } else {
            // linear resampling to OUT_RATE (a no-op at 44.1 kHz)
            for i in 0..frames {
                if !self.primed {
                    match self.read_frame() {
                        Some(f) => {
                            self.prev = f;
                            self.cur = f;
                        }
                        None => {
                            self.ended = true;
                        }
                    }
                    self.primed = true;
                }
                if self.ended {
                    self.out_buf[i * 2] = 0.0;
                    self.out_buf[i * 2 + 1] = 0.0;
                    continue;
                }
                let t = self.frac as f32;
                self.out_buf[i * 2] = self.prev[0] + (self.cur[0] - self.prev[0]) * t;
                self.out_buf[i * 2 + 1] = self.prev[1] + (self.cur[1] - self.prev[1]) * t;
                self.frac += ratio;
                while self.frac >= 1.0 {
                    self.frac -= 1.0;
                    self.prev = self.cur;
                    match self.read_frame() {
                        Some(f) => self.cur = f,
                        None => {
                            self.ended = true;
                            break;
                        }
                    }
                }
            }
        }
        let tone = self.tone;
        self.filter.process(tone, &mut self.out_buf[..frames * 2]);
        !self.ended
    }
}

// ----------------------------------------------------------------- mixer

struct Fade {
    done: u64,
    len: u64,
    tr: crate::fx::Transition,
    /// keep the incoming song's beats on the outgoing song's
    lock: Option<BeatLock>,
    /// seconds to ease the new song back to its own tempo afterwards
    ramp: f64,
}

/// Beats of both songs (seconds in each) and the incoming song's speed.
struct BeatLock {
    a: Vec<f32>,
    b: Vec<f32>,
    base: f64,
    /// the steady part of the correction (a tempo estimate a hair off)
    integ: f64,
}

/// Where a time falls among beats, in beats (2.5 = halfway from beat 2 to 3).
fn beat_phase(beats: &[f32], t: f64) -> Option<f64> {
    let t = t as f32;
    let i = beats.partition_point(|b| *b <= t);
    if i == 0 || i >= beats.len() {
        return None;
    }
    let (b0, b1) = (beats[i - 1], beats[i]);
    Some((i - 1) as f64 + ((t - b0) / (b1 - b0).max(1e-3)) as f64)
}

/// A blend waiting for the outgoing song to reach its point: the audio
/// thread starts it on that exact sample.
struct Pending {
    at: f64,
    len: f64,
    tr: crate::fx::Transition,
    rate: f64,
    lock: Option<(Vec<f32>, Vec<f32>)>,
    ramp: f64,
}

impl Fade {
    fn new(secs: f64, tr: crate::fx::Transition) -> Fade {
        Fade {
            done: 0,
            len: (secs.max(0.05) * OUT_RATE as f64) as u64,
            tr,
            lock: None,
            ramp: 0.0,
        }
    }
}

fn default_transition(beatmatched: bool) -> crate::fx::Transition {
    crate::fx::transition(if beatmatched { "Smooth" } else { "Fade" })
}

struct Voice {
    clip: Arc<Vec<f32>>,
    pos: usize,
}

#[derive(Default)]
struct Mixer {
    a: Option<Deck>,
    /// the next song: preloaded (silent) or fading in
    b: Option<Deck>,
    fade: Option<Fade>,
    paused: bool,
    volume: f32,
    voice: Option<Voice>,
    duck: f32,
    song_fx: crate::fx::Chain,
    /// echo tail of a song that echoed out
    echo: Option<(crate::fx::Chain, u64)>,
    scratch: Vec<f32>,
    /// songs whose decks ended or faded out (for play counts), and changes
    finished: Vec<i64>,
    started: Vec<i64>,
    /// the current song changed inside the audio thread (gapless move)
    advanced: bool,
    pending: Option<Pending>,
    /// a blend started inside the audio thread (this song is coming in)
    mix_began: Option<i64>,
    /// after a blend: (speed to reach, change per output frame)
    ramp: Option<(f64, f64)>,
    /// Sing's speed, the speed songs return to
    base_speed: f64,
}

impl Mixer {
    /// Renders a block, starting a waiting blend on its exact sample.
    fn render(&mut self, out: &mut [f32], viz: &VizBuffer) {
        if self.pending.is_some() && (self.b.is_none() || self.a.is_none() || self.fade.is_some()) {
            self.pending = None;
        }
        let frames = out.len() / 2;
        if !self.paused {
            if let (Some(p), Some(a)) = (&self.pending, &self.a) {
                let left = (p.at - a.seconds()) * OUT_RATE as f64 / a.speed.max(0.05);
                let k = if left <= 0.0 { 0 } else { left.ceil() as usize };
                if k < frames {
                    if k > 0 {
                        self.render_block(&mut out[..k * 2], viz);
                    }
                    self.start_pending();
                    self.render_block(&mut out[k * 2..], viz);
                    return;
                }
            }
        }
        self.render_block(out, viz);
    }

    fn start_pending(&mut self) {
        let Some(p) = self.pending.take() else { return };
        let Some(b) = &mut self.b else { return };
        b.gain = 0.0;
        // beatmatch: play the new song at the old one's tempo for the
        // blend, then ease back
        b.speed = p.rate * self.base_speed;
        let id = b.item.id;
        let mut f = Fade::new(p.len.max(0.05), p.tr);
        f.lock = p.lock.map(|(a, bb)| BeatLock { a, b: bb, base: p.rate * self.base_speed, integ: 0.0 });
        f.ramp = p.ramp;
        self.fade = Some(f);
        self.mix_began = Some(id);
    }

    fn render_block(&mut self, out: &mut [f32], viz: &VizBuffer) {
        let frames = out.len() / 2;
        out.iter_mut().for_each(|s| *s = 0.0);
        if self.paused {
            // music stopped, but a voice (a DJ line, a voice test) still plays
            if let Some(v) = &mut self.voice {
                for i in 0..frames {
                    if v.pos + 1 >= v.clip.len() {
                        break;
                    }
                    out[i * 2] = (v.clip[v.pos] * self.volume).clamp(-1.0, 1.0);
                    out[i * 2 + 1] = (v.clip[v.pos + 1] * self.volume).clamp(-1.0, 1.0);
                    v.pos += 2;
                }
                if v.pos + 1 >= v.clip.len() {
                    self.voice = None;
                }
            }
            return;
        }
        // the transition moves both decks' level, EQ and filters
        let mut echo_send = 0.0;
        if let Some(f) = &mut self.fade {
            let t = (f.done as f32 / f.len.max(1) as f32).clamp(0.0, 1.0);
            let (va, ta) = f.tr.out.at(t);
            let (vb, tb) = f.tr.inn.at(t);
            // level curves are shaped for equal loudness through the blend
            let shape = |v: f32| (v.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2).sin();
            if let Some(a) = &mut self.a {
                a.gain = shape(va);
                a.tone = ta;
                a.tr_vox = f.tr.out.vox.at(t);
                a.tr_inst = f.tr.out.inst.at(t);
            }
            if let Some(b) = &mut self.b {
                b.gain = shape(vb);
                b.tone = tb;
                b.tr_vox = f.tr.inn.vox.at(t);
                b.tr_inst = f.tr.inn.inst.at(t);
            }
            // keep the beats locked: nudge the new song's speed by how far
            // its beat is from the old song's (a little at a time)
            if let (Some(l), Some(a), Some(b)) = (&mut f.lock, &self.a, &mut self.b) {
                if let (Some(pa), Some(pb)) = (beat_phase(&l.a, a.seconds()), beat_phase(&l.b, b.seconds())) {
                    let mut e = (pb - pa).rem_euclid(1.0);
                    if e > 0.5 {
                        e -= 1.0;
                    }
                    let k = frames as f64 / BLOCK as f64;
                    l.integ = (l.integ + e * 0.003 * k).clamp(-0.02, 0.02);
                    b.speed = l.base * (1.0 - (e * 0.3 + l.integ).clamp(-0.025, 0.025));
                }
            }
            echo_send = f.tr.echo.at(t);
            f.done += frames as u64;
        }
        let mut a_alive = true;
        if let Some(a) = &mut self.a {
            a_alive = a.render_own(frames);
            let g = a.gain;
            for (o, v) in out.iter_mut().zip(&a.out_buf) {
                *o += v * g;
            }
            if echo_send > 0.0 {
                // feed the outgoing song into a ringing echo (half a beat)
                let bpm = a
                    .item
                    .mix
                    .as_ref()
                    .map(|m| m.bpm_out)
                    .filter(|b| *b > 0.0)
                    .unwrap_or(120.0);
                if self.echo.is_none() {
                    let s = crate::fx::FxSettings {
                        on: true,
                        echo_mix: 1.0,
                        echo_ms: (30000.0 / bpm) as f32,
                        echo_feedback: 0.6,
                        ..Default::default()
                    };
                    self.echo = Some((crate::fx::Chain::new(s), 0));
                }
                self.scratch.clear();
                self.scratch.extend(a.out_buf.iter().map(|v| v * echo_send));
            }
        }
        if self.fade.is_some() {
            if let Some(b) = &mut self.b {
                b.render(out, frames);
            }
        }
        // the echo tail rings on after the outgoing song has gone
        if let Some((chain, idle)) = &mut self.echo {
            if self.scratch.len() != frames * 2 {
                self.scratch.clear();
                self.scratch.resize(frames * 2, 0.0);
            }
            let fed = self.scratch.iter().any(|v| v.abs() > 1e-6);
            chain.process(&mut self.scratch);
            for (o, v) in out.iter_mut().zip(&self.scratch) {
                *o += v;
            }
            *idle = if fed { 0 } else { *idle + frames as u64 };
            if *idle > OUT_RATE as u64 * 5 {
                self.echo = None;
            }
        }
        self.scratch.clear();
        let fade_over = self.fade.as_ref().is_some_and(|f| f.done >= f.len);
        if fade_over || (self.fade.is_some() && !a_alive) {
            // the incoming song takes over
            if let Some(a) = self.a.take() {
                self.finished.push(a.item.id);
            }
            self.a = self.b.take();
            let ramp = self.fade.as_ref().map(|f| f.ramp).unwrap_or(0.0);
            if let Some(a) = &mut self.a {
                a.gain = 1.0;
                a.tone = Default::default();
                a.tr_vox = 1.0;
                a.tr_inst = 1.0;
                // ease back to its own tempo over a few bars
                let target = self.base_speed;
                if (a.speed - target).abs() > 0.0005 {
                    let secs = if ramp > 0.0 { ramp } else { 6.0 };
                    self.ramp = Some((target, (target - a.speed) / (secs * OUT_RATE as f64)));
                }
            }
            self.fade = None;
        } else if !a_alive && self.fade.is_none() {
            // gapless: the preloaded song starts right where this one ended
            if let Some(a) = self.a.take() {
                self.finished.push(a.item.id);
            }
            if let Some(mut b) = self.b.take() {
                b.gain = 1.0;
                b.tone = Default::default();
                self.started.push(b.item.id);
                self.advanced = true;
                self.a = Some(b);
            }
        }
        if let (Some((to, step)), Some(a)) = (self.ramp, &mut self.a) {
            let next = a.speed + step * frames as f64;
            if (step > 0.0 && next >= to) || (step < 0.0 && next <= to) || step == 0.0 {
                a.speed = to;
                self.ramp = None;
            } else {
                a.speed = next;
            }
        }
        self.song_fx.process(out);
        // the DJ's voice, with the music ducked under it
        let want = if self.voice.is_some() { 0.4 } else { 1.0 };
        let rec = RECORDER.lock().clone();
        let mut recbuf: Vec<f32> = if rec.is_some() { Vec::with_capacity(frames * 2) } else { Vec::new() };
        for i in 0..frames {
            self.duck += (want - self.duck) * 0.0008;
            let (mut l, mut r) = (out[i * 2] * self.duck, out[i * 2 + 1] * self.duck);
            if let Some(v) = &mut self.voice {
                if v.pos + 1 < v.clip.len() {
                    l += v.clip[v.pos];
                    r += v.clip[v.pos + 1];
                    v.pos += 2;
                }
            }
            if rec.is_some() {
                recbuf.push(l.clamp(-1.0, 1.0));
                recbuf.push(r.clamp(-1.0, 1.0));
            }
            out[i * 2] = (l * self.volume).clamp(-1.0, 1.0);
            out[i * 2 + 1] = (r * self.volume).clamp(-1.0, 1.0);
        }
        if let Some(tx) = rec {
            // while paused nothing is written, so a recording has no gaps
            if !self.paused {
                let _ = tx.send(recbuf);
            }
        }
        if self
            .voice
            .as_ref()
            .is_some_and(|v| v.pos + 1 >= v.clip.len())
        {
            self.voice = None;
        }
        // the visualizer's copy: never wait for it on the audio thread (a
        // missed block only makes the picture skip a frame, never the sound)
        if let Some(mut q) = viz.try_lock() {
            for i in 0..frames {
                q.push_back(0.5 * (out[i * 2] + out[i * 2 + 1]));
            }
            while q.len() > VIZ_LEN {
                q.pop_front();
            }
        }
    }
}

/// The endless source rodio plays: pulls blocks from the mixer.
struct EngineSource {
    mixer: Arc<Mutex<Mixer>>,
    viz: VizBuffer,
    buf: Vec<f32>,
    i: usize,
}

impl Iterator for EngineSource {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.i >= self.buf.len() {
            self.buf.resize(BLOCK * 2, 0.0);
            self.mixer.lock().render(&mut self.buf, &self.viz);
            self.i = 0;
        }
        let s = self.buf[self.i];
        self.i += 1;
        Some(s)
    }
}

impl Source for EngineSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        OUT_RATE
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

// ---------------------------------------------------------------- player

#[derive(Clone)]
pub struct Player {
    tx: Sender<Cmd>,
    pub status: Arc<Mutex<Status>>,
    pub viz: VizBuffer,
    pub queue: Arc<Mutex<Vec<QueueItem>>>,
}

impl Player {
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    pub fn start(volume: f32, on_event: Arc<dyn Fn(Event) + Send + Sync>) -> Player {
        let (tx, rx) = channel::<Cmd>();
        let status = Arc::new(Mutex::new(Status {
            state: "stopped".into(),
            volume,
            sample_rate: OUT_RATE,
            ..Default::default()
        }));
        let viz: VizBuffer = Arc::new(Mutex::new(VecDeque::with_capacity(VIZ_LEN)));
        let queue: Arc<Mutex<Vec<QueueItem>>> = Arc::new(Mutex::new(vec![]));
        let p = Player {
            tx,
            status: status.clone(),
            viz: viz.clone(),
            queue: queue.clone(),
        };

        std::thread::Builder::new()
            .name("gleam-audio".into())
            .spawn(move || {
                let mixer = Arc::new(Mutex::new(Mixer {
                    volume,
                    duck: 1.0,
                    paused: true,
                    base_speed: 1.0,
                    ..Default::default()
                }));
                // The output stream must stay alive (and on this thread).
                let out = OutputStream::try_default();
                let _sink = match &out {
                    Ok((_s, h)) => match Sink::try_new(h) {
                        Ok(sink) => {
                            sink.append(EngineSource {
                                mixer: mixer.clone(),
                                viz: viz.clone(),
                                buf: Vec::new(),
                                i: 0,
                            });
                            Some(sink)
                        }
                        Err(e) => {
                            status.lock().error = Some(format!("No audio output: {e}"));
                            None
                        }
                    },
                    Err(e) => {
                        status.lock().error = Some(format!("No audio output: {e}"));
                        None
                    }
                };
                let mut crossfade = 0.0f32;
                let mut sing = SingSettings::default();
                let mut vocals: HashMap<i64, Arc<Vec<f32>>> = HashMap::new();

                let prepare =
                    |d: &mut Deck, sing: &SingSettings, vocals: &HashMap<i64, Arc<Vec<f32>>>| {
                        d.vocal_level = sing.vocals;
                        d.key = sing.key;
                        d.speed = sing.speed as f64;
                        d.vocals = vocals.get(&d.item.id).cloned();
                        d.stems = stems_for(d.item.id);
                    };
                // opens queue[i] (skipping songs that can't be read); Some(deck)
                let open_from = |mut i: usize, status: &Mutex<Status>| -> Option<Deck> {
                    loop {
                        let item = queue.lock().get(i).cloned()?;
                        match Deck::open(item.clone(), i) {
                            Ok(d) => return Some(d),
                            Err(e) => {
                                status.lock().error =
                                    Some(format!("Can't play {}: {e}", item.path));
                                i += 1;
                            }
                        }
                    }
                };
                let start_now = |d: Deck, m: &mut Mixer, status: &Mutex<Status>| {
                    let id = d.item.id;
                    let mut st = status.lock();
                    st.track_id = Some(id);
                    st.index = d.index;
                    st.duration = d.item.duration;
                    st.position = 0.0;
                    st.state = "playing".into();
                    st.mixing = false;
                    st.sing_stems = d.vocals.is_some();
                    drop(st);
                    m.b = None;
                    m.fade = None;
                    m.a = Some(d);
                    m.paused = false;
                    on_event(Event::TrackStarted(id));
                };

                loop {
                    match rx.recv_timeout(Duration::from_millis(40)) {
                        Ok(cmd) => match cmd {
                            Cmd::SetQueue(items, start) => {
                                *queue.lock() = items;
                                status.lock().queue_len = queue.lock().len();
                                if let Some(mut d) = open_from(start, &status) {
                                    prepare(&mut d, &sing, &vocals);
                                    if let Some(mix) = d.item.mix.clone() {
                                        d.seek(mix.in_at);
                                    }
                                    let mut m = mixer.lock();
                                    if let Some(a) = m.a.take() {
                                        m.finished.push(a.item.id);
                                    }
                                    start_now(d, &mut m, &status);
                                }
                            }
                            Cmd::ReplaceNext(item) => {
                                let mut m = mixer.lock();
                                if m.fade.is_none() {
                                    m.b = None;
                                    drop(m);
                                    let i = status.lock().index;
                                    let mut q = queue.lock();
                                    q.truncate(i + 1);
                                    q.push(item);
                                    status.lock().queue_len = q.len();
                                }
                            }
                            Cmd::SetMix(index, plan) => {
                                let mut m = mixer.lock();
                                if m.fade.is_none() && m.pending.is_none() {
                                    if let Some(it) = queue.lock().get_mut(index) {
                                        it.mix = Some(plan);
                                    }
                                    // a song already loaded for it is loaded again at the new point
                                    if m.b.as_ref().is_some_and(|b| b.index == index) {
                                        m.b = None;
                                    }
                                }
                            }
                            Cmd::Append(items) => {
                                let mut q = queue.lock();
                                q.extend(items);
                                status.lock().queue_len = q.len();
                            }
                            Cmd::Toggle | Cmd::Play | Cmd::Pause => {
                                let mut m = mixer.lock();
                                if m.a.is_none() {
                                    drop(m);
                                    let i = status.lock().index;
                                    if let Some(mut d) = open_from(i, &status) {
                                        prepare(&mut d, &sing, &vocals);
                                        start_now(d, &mut mixer.lock(), &status);
                                    }
                                    continue;
                                }
                                m.paused = match cmd {
                                    Cmd::Play => false,
                                    Cmd::Pause => true,
                                    _ => !m.paused,
                                };
                                status.lock().state =
                                    if m.paused { "paused" } else { "playing" }.into();
                            }
                            Cmd::Next => {
                                let next = status.lock().index + 1;
                                if let Some(mut d) = open_from(next, &status) {
                                    prepare(&mut d, &sing, &vocals);
                                    let dj = d.item.mix.is_some();
                                    let mut m = mixer.lock();
                                    if dj && m.a.is_some() && !m.paused {
                                        // in DJ mode a skip is a quick blend, not a cut
                                        if let Some(mix) = &d.item.mix {
                                            d.seek(mix.in_at);
                                        }
                                        d.gain = 0.0;
                                        let id = d.item.id;
                                        {
                                            let mut st = status.lock();
                                            st.track_id = Some(id);
                                            st.index = d.index;
                                            st.duration = d.item.duration;
                                            st.mixing = true;
                                        }
                                        m.b = Some(d);
                                        m.fade =
                                            Some(Fade::new(2.5, crate::fx::transition("Smooth")));
                                        drop(m);
                                        on_event(Event::TrackStarted(id));
                                    } else {
                                        let paused = m.paused;
                                        if let Some(a) = m.a.take() {
                                            m.finished.push(a.item.id);
                                        }
                                        start_now(d, &mut m, &status);
                                        m.paused = paused;
                                        if paused {
                                            status.lock().state = "paused".into();
                                        }
                                    }
                                }
                            }
                            Cmd::Prev => {
                                let (pos, idx) = {
                                    let st = status.lock();
                                    (st.position, st.index)
                                };
                                if pos > 3.0 || idx == 0 {
                                    if let Some(a) = &mut mixer.lock().a {
                                        a.seek(0.0);
                                    }
                                } else if let Some(mut d) = open_from(idx - 1, &status) {
                                    prepare(&mut d, &sing, &vocals);
                                    let mut m = mixer.lock();
                                    let paused = m.paused;
                                    start_now(d, &mut m, &status);
                                    m.paused = paused;
                                }
                            }
                            Cmd::Seek(secs) => {
                                let mut m = mixer.lock();
                                m.pending = None;
                                m.ramp = None;
                                // finish any blend first, then jump
                                if m.fade.is_some() {
                                    if let Some(b) = m.b.take() {
                                        m.a = Some(b);
                                    }
                                    m.fade = None;
                                }
                                m.b = None;
                                if let Some(a) = &mut m.a {
                                    a.gain = 1.0;
                                    a.tone = Default::default();
                                    a.seek(secs);
                                }
                                viz.lock().clear();
                            }
                            Cmd::Volume(v) => {
                                let v = v.clamp(0.0, 1.0);
                                mixer.lock().volume = v;
                                status.lock().volume = v;
                            }
                            Cmd::Stop => {
                                let mut m = mixer.lock();
                                m.a = None;
                                m.b = None;
                                m.fade = None;
                                m.paused = true;
                                let mut st = status.lock();
                                st.state = "stopped".into();
                                st.position = 0.0;
                            }
                            Cmd::Crossfade(s) => crossfade = s.clamp(0.0, 12.0),
                            Cmd::Sing(s) => {
                                sing = s;
                                let mut m = mixer.lock();
                                m.base_speed = sing.speed as f64;
                                let mm = &mut *m;
                                for d in [&mut mm.a, &mut mm.b].into_iter().flatten() {
                                    prepare(d, &sing, &vocals);
                                }
                                let mut st = status.lock();
                                st.sing = s;
                                st.sing_stems = m.a.as_ref().is_some_and(|a| a.vocals.is_some());
                            }
                            Cmd::Vocals(id, data) => {
                                vocals.insert(id, data.clone());
                                // keep only a few songs' vocals in memory
                                if vocals.len() > 4 {
                                    let current = status.lock().track_id;
                                    let drop_id = vocals
                                        .keys()
                                        .copied()
                                        .find(|k| Some(*k) != current && *k != id);
                                    if let Some(k) = drop_id {
                                        vocals.remove(&k);
                                    }
                                }
                                let mut m = mixer.lock();
                                let mm = &mut *m;
                                for d in [&mut mm.a, &mut mm.b].into_iter().flatten() {
                                    if d.item.id == id {
                                        d.vocals = Some(data.clone());
                                    }
                                }
                                status.lock().sing_stems =
                                    m.a.as_ref().is_some_and(|a| a.vocals.is_some());
                            }
                            Cmd::Stems(id, data) => {
                                {
                                    let mut mp = STEM_MAP.lock();
                                    mp.retain(|x| x.0 != id);
                                    mp.push((id, data.clone()));
                                    let current = status.lock().track_id;
                                    while mp.len() > 3 {
                                        if let Some(i) = mp.iter().position(|x| Some(x.0) != current && x.0 != id) {
                                            mp.remove(i);
                                        } else {
                                            break;
                                        }
                                    }
                                }
                                let mut m = mixer.lock();
                                let mm = &mut *m;
                                for d in [&mut mm.a, &mut mm.b].into_iter().flatten() {
                                    if d.item.id == id {
                                        d.stems = Some(data.clone());
                                    }
                                }
                            }
                            Cmd::SongFx(s) => mixer.lock().song_fx.set(s),
                            Cmd::Preview(out_item, in_item, lead) => {
                                // queue the pair, start a little before the blend
                                let mix = in_item.mix.clone().unwrap_or_default();
                                *queue.lock() = vec![out_item.clone(), in_item];
                                status.lock().queue_len = 2;
                                if let Ok(mut d) = Deck::open(out_item, 0) {
                                    prepare(&mut d, &sing, &vocals);
                                    d.seek((mix.out_at - lead).max(0.0));
                                    let mut m = mixer.lock();
                                    if let Some(a) = m.a.take() {
                                        m.finished.push(a.item.id);
                                    }
                                    start_now(d, &mut m, &status);
                                }
                            }
                            Cmd::Voice(clip) => {
                                mixer.lock().voice = Some(Voice { clip, pos: 0 });
                            }
                            Cmd::MixNow(item, secs) => {
                                let mut m = mixer.lock();
                                // finish a blend that's already under way
                                if m.fade.is_some() {
                                    if let Some(mut b) = m.b.take() {
                                        if let Some(a) = m.a.take() {
                                            m.finished.push(a.item.id);
                                        }
                                        b.gain = 1.0;
                                        b.tone = Default::default();
                                        m.a = Some(b);
                                    }
                                    m.fade = None;
                                }
                                m.b = None;
                                let at = m.a.as_ref().map(|a| a.index + 1).unwrap_or(0);
                                {
                                    let mut q = queue.lock();
                                    q.truncate(at);
                                    q.push(item.clone());
                                    status.lock().queue_len = q.len();
                                }
                                drop(m);
                                let Ok(mut d) = Deck::open(item.clone(), at) else {
                                    continue;
                                };
                                prepare(&mut d, &sing, &vocals);
                                if let Some(mix) = &item.mix {
                                    d.seek(mix.in_at);
                                }
                                let mut m = mixer.lock();
                                if m.a.is_none() || m.paused {
                                    if let Some(a) = m.a.take() {
                                        m.finished.push(a.item.id);
                                    }
                                    start_now(d, &mut m, &status);
                                } else {
                                    d.gain = 0.0;
                                    let id = d.item.id;
                                    {
                                        let mut st = status.lock();
                                        st.track_id = Some(id);
                                        st.index = at;
                                        st.duration = d.item.duration;
                                        st.mixing = true;
                                    }
                                    let tr = item
                                        .mix
                                        .as_ref()
                                        .and_then(|x| x.transition.clone())
                                        .unwrap_or_else(|| crate::fx::transition("Smooth"));
                                    m.b = Some(d);
                                    m.fade = Some(Fade::new(secs, tr));
                                    drop(m);
                                    on_event(Event::TrackStarted(id));
                                }
                            }
                        },
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }

                    // ---- housekeeping
                    let mut m = mixer.lock();
                    for id in m.finished.drain(..).collect::<Vec<_>>() {
                        on_event(Event::TrackFinished(id));
                    }
                    if m.advanced {
                        m.advanced = false;
                        if let Some(a) = &m.a {
                            let mut st = status.lock();
                            st.track_id = Some(a.item.id);
                            st.index = a.index;
                            st.duration = a.item.duration;
                            st.sing_stems = a.vocals.is_some();
                        }
                    }
                    for id in m.started.drain(..).collect::<Vec<_>>() {
                        on_event(Event::TrackStarted(id));
                    }
                    if let Some(id) = m.mix_began.take() {
                        if let Some(b) = &m.b {
                            let (idx, dur) = (b.index, b.item.duration);
                            {
                                let mut st = status.lock();
                                st.track_id = Some(id);
                                st.index = idx;
                                st.duration = dur;
                                st.mixing = true;
                            }
                            drop(m);
                            on_event(Event::TrackStarted(id));
                            continue;
                        }
                    }
                    let Some(a) = &m.a else {
                        if !m.paused {
                            m.paused = true;
                            let mut st = status.lock();
                            st.state = "stopped".into();
                            st.position = 0.0;
                            st.mixing = false;
                        }
                        continue;
                    };
                    let pos = a.seconds();
                    let a_id = a.item.id;
                    let a_index = a.index;
                    let a_len = if a.item.duration > 0.0 {
                        a.item.duration
                    } else {
                        f64::MAX
                    };
                    {
                        let mut st = status.lock();
                        if m.fade.is_none() {
                            st.position = pos;
                            st.mixing = false;
                        } else if let Some(b) = &m.b {
                            st.position = b.seconds();
                            st.mixing = true;
                        }
                        st.voice = m.voice.is_some();
                    }
                    on_event(Event::Tick(a_id, pos));
                    if m.fade.is_some() || m.paused {
                        continue;
                    }
                    // preload the next song a little before this one ends
                    let next_mix = queue.lock().get(a_index + 1).and_then(|it| it.mix.clone());
                    let start_mix_at = next_mix
                        .as_ref()
                        .map(|x| x.out_at)
                        .unwrap_or(a_len - crossfade as f64);
                    if m.b.is_none() && pos > start_mix_at - 20.0 {
                        drop(m);
                        let nd = open_from(a_index + 1, &status);
                        m = mixer.lock();
                        if let Some(mut d) = nd {
                            prepare(&mut d, &sing, &vocals);
                            if let Some(mix) = &d.item.mix {
                                d.seek(mix.in_at);
                            }
                            m.b = Some(d);
                        }
                    }
                    // the blend into it: handed to the audio thread a moment
                    // early, which starts it on the exact sample
                    let blend = next_mix.is_some() || crossfade > 0.0;
                    if blend && m.b.is_some() && m.pending.is_none() && pos >= start_mix_at - 1.0 {
                        let (len, tr, rate, lock, ramp) = match &next_mix {
                            Some(x) => {
                                let r = if x.bpm_out > 0.0 && x.bpm_in > 0.0 { x.bpm_out / x.bpm_in } else { 1.0 };
                                let r = if (r - 1.0).abs() <= 0.08 { r } else { 1.0 };
                                let tr = x.transition.clone().unwrap_or_else(|| default_transition(x.bass_swap));
                                // a cut doesn't overlap: the new song keeps its own tempo
                                let cut = matches!(tr.preset.as_str(), "Cut" | "Drop Swap" | "Echo Out");
                                let r = if cut { 1.0 } else { r };
                                let lock = if !cut && x.beats_out.len() >= 4 && x.beats_in.len() >= 4 { Some((x.beats_out.clone(), x.beats_in.clone())) } else { None };
                                (x.fade, tr, r, lock, x.ramp)
                            }
                            None => (crossfade as f64, crate::fx::transition("Fade"), 1.0, None, 0.0),
                        };
                        let uses_vocals = tr.out.uses_vocals() || tr.inn.uses_vocals();
                        if uses_vocals {
                            // the singer and the band apart need Sing's vocals
                            let load = |d: &Deck| if d.rate == crate::sing::RATE && d.vocals.is_none() { crate::sing::cached(&d.item.path).map(Arc::new) } else { None };
                            let (va, vb) = (m.a.as_ref().and_then(load), m.b.as_ref().and_then(load));
                            if let (Some(v), Some(a)) = (va, &mut m.a) {
                                a.vocals = Some(v);
                            }
                            if let (Some(v), Some(b)) = (vb, &mut m.b) {
                                b.vocals = Some(v);
                            }
                        }
                        m.base_speed = sing.speed as f64;
                        m.pending = Some(Pending { at: start_mix_at, len, tr, rate, lock, ramp });
                    }
                    // a change of practice speed: ease to it
                    let busy = m.ramp.is_some() || m.fade.is_some();
                    if let (false, Some(a)) = (busy, &mut m.a) {
                        let target = sing.speed as f64;
                        if (a.speed - target).abs() > 0.0005 {
                            a.speed += (target - a.speed).clamp(-0.0004, 0.0004);
                        }
                    }
                }
            })
            .expect("audio thread");
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str) -> QueueItem {
        QueueItem {
            id: 1,
            path: path.into(),
            duration: 0.0,
            mix: None,
        }
    }

    /// strongest frequency of a mono signal, by zero crossings
    fn freq(x: &[f32], rate: f32) -> f32 {
        let z = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        z as f32 * rate / x.len() as f32
    }

    #[test]
    fn speed_keeps_key_and_key_keeps_speed() {
        // 440 Hz sine, 10 s
        let p = "/tmp/eng_sine.wav";
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=f=440:d=10",
                "-ac",
                "2",
                p,
            ])
            .status()
            .unwrap();
        assert!(st.success());
        let mut d = Deck::open(item(p), 0).unwrap();
        d.speed = 1.25;
        let mut out = vec![0.0f32; 44100 * 2];
        for _ in 0..4 {
            d.render(&mut out[..], 44100 / 4);
        }
        out.iter_mut().for_each(|s| *s = 0.0);
        d.render(&mut out, 44100);
        let mono: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        let f = freq(&mono, 44100.0);
        println!(
            "speed 1.25: pos {:.2}s after 2s, pitch {f:.0} Hz",
            d.seconds()
        );
        assert!((d.seconds() - 2.5).abs() < 0.1);
        assert!((f - 440.0).abs() < 8.0);

        let mut d = Deck::open(item(p), 0).unwrap();
        d.key = 12.0;
        let mut out = vec![0.0f32; 44100 * 2];
        d.render(&mut out, 44100);
        out.iter_mut().for_each(|s| *s = 0.0);
        d.render(&mut out, 44100);
        let mono: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        let f = freq(&mono, 44100.0);
        println!("key +12: pos {:.2}s after 2s, pitch {f:.0} Hz", d.seconds());
        assert!((d.seconds() - 2.0).abs() < 0.1);
        assert!((f - 880.0).abs() < 15.0);
    }

    #[test]
    fn karaoke_filter_cuts_the_centre() {
        // centre: 1 kHz voice-like tone; sides: 500 Hz only on the left
        let p = "/tmp/eng_kara.wav";
        let st = std::process::Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=f=1000:d=4",
                "-f",
                "lavfi",
                "-i",
                "sine=f=500:d=4",
                "-filter_complex",
                "[0][1]amerge=inputs=2,pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0",
                p,
            ])
            .status()
            .unwrap();
        assert!(st.success());
        let rms = |level: f32| {
            let mut d = Deck::open(item(p), 0).unwrap();
            d.vocal_level = level;
            let mut out = vec![0.0f32; 44100 * 2];
            d.render(&mut out, 44100);
            let mid: f32 = out
                .chunks(2)
                .map(|f| (0.5 * (f[0] + f[1])).powi(2))
                .sum::<f32>();
            let side: f32 = out
                .chunks(2)
                .map(|f| (0.5 * (f[0] - f[1])).powi(2))
                .sum::<f32>();
            (mid.sqrt(), side.sqrt())
        };
        let (m1, s1) = rms(1.0);
        let (m0, s0) = rms(0.0);
        println!("centre {m1:.1} -> {m0:.1}, sides {s1:.1} -> {s0:.1}");
        assert!(m0 < m1 * 0.3);
        assert!((s0 - s1).abs() < s1 * 0.05);
    }

    #[test]
    fn crossfade_hands_over() {
        let a = "/tmp/eng_a.wav";
        let b = "/tmp/eng_b.wav";
        for (p, f) in [(a, 300), (b, 600)] {
            std::process::Command::new("ffmpeg")
                .args([
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=f={f}:d=6"),
                    "-ac",
                    "2",
                    p,
                ])
                .status()
                .unwrap();
        }
        let viz: VizBuffer = Default::default();
        let mut m = Mixer {
            volume: 1.0,
            duck: 1.0,
            base_speed: 1.0,
            ..Default::default()
        };
        m.a = Some(Deck::open(QueueItem { id: 1, ..item(a) }, 0).unwrap());
        let mut nb = Deck::open(QueueItem { id: 2, ..item(b) }, 1).unwrap();
        nb.gain = 0.0;
        m.b = Some(nb);
        m.fade = Some(Fade::new(2.0, crate::fx::transition("Smooth")));
        let mut out = vec![0.0f32; BLOCK * 2];
        for _ in 0..(44100 * 3 / BLOCK) {
            m.render(&mut out, &viz);
        }
        assert!(m.fade.is_none());
        assert_eq!(m.a.as_ref().unwrap().item.id, 2);
        assert_eq!(m.finished, vec![1]);
        let mono: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        println!("after the blend: {:.0} Hz", freq(&mono, 44100.0));
    }
}

#[cfg(test)]
mod beatmatch_tests {
    use super::*;

    /// Clicks on every beat, on one side only (left for the outgoing song,
    /// right for the incoming one), so the two can be told apart.
    fn clicks(path: &std::path::Path, bpm: f32, secs: f32, left: bool) {
        let rate = 44100usize;
        let n = (secs * rate as f32) as usize;
        let mut x = vec![0.0f32; n * 2];
        let beat = 60.0 / bpm;
        let mut t = 0.0f32;
        while t < secs {
            let s = (t * rate as f32).round() as usize;
            for k in 0..60 {
                if s + k < n {
                    let v = (1.0 - k as f32 / 60.0) * if k % 2 == 0 { 0.9 } else { -0.9 };
                    x[(s + k) * 2 + if left { 0 } else { 1 }] = v;
                }
            }
            t += beat;
        }
        crate::convert::write_wav_for_tests(path, &x, rate as u32, 2).unwrap();
    }

    fn onsets(ch: &[f32]) -> Vec<f64> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < ch.len() {
            if ch[i].abs() > 0.3 {
                out.push(i as f64 / OUT_RATE as f64);
                i += 2000;
            } else {
                i += 1;
            }
        }
        out
    }

    /// A blend from a 120 BPM song into a 124 BPM one: the new song comes in
    /// on the exact sample, its beats sit on the old song's beats all the
    /// way through (time-stretched to 120), then it eases back to 124.
    #[test]
    fn blends_on_the_beat() {
        let dir = std::env::temp_dir().join("gleam-beatmatch");
        let _ = std::fs::create_dir_all(&dir);
        let (pa, pb) = (dir.join("a.wav"), dir.join("b.wav"));
        clicks(&pa, 120.0, 60.0, true);
        clicks(&pb, 124.0, 60.0, false);
        let beats = |bpm: f32| (0..200).map(|k| k as f32 * 60.0 / bpm).collect::<Vec<f32>>();
        let viz: VizBuffer = Default::default();
        let mut m = Mixer { volume: 1.0, duck: 1.0, base_speed: 1.0, ..Default::default() };
        let mut a = Deck::open(QueueItem { id: 1, path: pa.to_string_lossy().into(), duration: 60.0, mix: None }, 0).unwrap();
        a.seek(29.0);
        m.a = Some(a);
        // B comes in at its bar 4 (16 beats in)
        let in_at = 16.0 * 60.0 / 124.0;
        let mut b = Deck::open(QueueItem { id: 2, path: pb.to_string_lossy().into(), duration: 60.0, mix: None }, 1).unwrap();
        b.seek(in_at as f64);
        b.gain = 0.0;
        m.b = Some(b);
        let mut tr = crate::fx::transition("Fade");
        tr.out.vol = crate::fx::Curve::hold(1.0);
        tr.inn.vol = crate::fx::Curve::hold(1.0);
        m.pending = Some(Pending { at: 30.0, len: 16.0, tr, rate: 124.0 / 120.0 * 120.0 / 124.0 * (120.0 / 124.0), lock: Some((beats(120.0), beats(124.0))), ramp: 4.0 });
        // let the lock settle from a slightly wrong tempo guess
        if let Some(p) = &mut m.pending {
            p.rate = 120.0 / 124.0 * 1.003;
        }
        let mut out = Vec::new();
        let mut buf = vec![0.0f32; BLOCK * 2];
        for _ in 0..(OUT_RATE as usize * 24 / BLOCK) {
            m.render(&mut buf, &viz);
            out.extend_from_slice(&buf);
        }
        let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
        let right: Vec<f32> = out.chunks(2).map(|f| f[1]).collect();
        let (oa, ob) = (onsets(&left), onsets(&right));
        // B starts exactly when A reaches 30.0 s (1 s in): its first beat is
        // there (the stretch fades its very first sound in, so check the
        // next one, a beat of A later)
        assert!((ob[0] - 1.5).abs() < 0.003, "first incoming beat at {:.4} s", ob[0]);
        // during the blend (A's beats every 0.5 s) B's beats stay on them
        let mut worst = 0.0f64;
        for t in ob.iter().filter(|t| **t > 1.0 && **t < 16.5) {
            let d = oa.iter().map(|x| (x - t).abs()).fold(f64::MAX, f64::min);
            worst = worst.max(d);
        }
        assert!(worst < 0.004, "beats drifted apart by {:.1} ms", worst * 1000.0);
        // afterwards it eases back to its own 124 BPM
        let late: Vec<f64> = ob.iter().copied().filter(|t| *t > 21.0).collect();
        let gap = (late[late.len() - 1] - late[0]) / (late.len() - 1) as f64;
        assert!((gap - 60.0 / 124.0).abs() < 0.002, "beat every {gap:.4} s after the blend");
    }
}
