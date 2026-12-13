//! Playback: one audio thread owns the output device and a play queue.
//! Every sample also passes through a tap that feeds the visualizers.

use parking_lot::Mutex;
use rodio::source::SeekError;
use rodio::{Decoder, OutputStream, Sink, Source};
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::File;
use std::io::BufReader;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, Serialize)]
pub struct QueueItem {
    pub id: i64,
    pub path: String,
    pub duration: f64,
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
}

pub enum Cmd {
    SetQueue(Vec<QueueItem>, usize),
    Toggle,
    Play,
    Pause,
    Next,
    Prev,
    Seek(f64),
    Volume(f32),
    Stop,
}

pub enum Event {
    TrackStarted(i64),
    TrackFinished(i64),
}

pub type VizBuffer = Arc<Mutex<VecDeque<f32>>>;
pub const VIZ_LEN: usize = 4096;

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
        let status = Arc::new(Mutex::new(Status { state: "stopped".into(), volume, ..Default::default() }));
        let viz: VizBuffer = Arc::new(Mutex::new(VecDeque::with_capacity(VIZ_LEN)));
        let queue: Arc<Mutex<Vec<QueueItem>>> = Arc::new(Mutex::new(vec![]));
        let p = Player { tx, status: status.clone(), viz: viz.clone(), queue: queue.clone() };

        std::thread::Builder::new()
            .name("gleam-audio".into())
            .spawn(move || {
                // The output stream must stay alive (and on this thread).
                let out = OutputStream::try_default();
                let handle = match &out {
                    Ok((_s, h)) => Some(h.clone()),
                    Err(e) => {
                        status.lock().error = Some(format!("No audio output: {e}"));
                        None
                    }
                };
                let mut sink: Option<Sink> = None;
                let mut index = 0usize;
                let mut volume = volume;

                let load = |i: usize, sink: &mut Option<Sink>, volume: f32, paused: bool| -> bool {
                    let item = match queue.lock().get(i).cloned() {
                        Some(it) => it,
                        None => return false,
                    };
                    if let Some(s) = sink.take() {
                        s.stop();
                    }
                    let Some(h) = &handle else { return false };
                    let file = match File::open(&item.path) {
                        Ok(f) => f,
                        Err(e) => {
                            status.lock().error = Some(format!("Can't open {}: {e}", item.path));
                            return false;
                        }
                    };
                    let dec = match Decoder::new(BufReader::new(file)) {
                        Ok(d) => d,
                        Err(e) => {
                            status.lock().error = Some(format!("Can't play {}: {e}", item.path));
                            return false;
                        }
                    };
                    let rate = dec.sample_rate();
                    let s = match Sink::try_new(h) {
                        Ok(s) => s,
                        Err(_) => return false,
                    };
                    s.set_volume(volume);
                    s.append(Tap::new(dec.convert_samples::<f32>(), viz.clone()));
                    if paused {
                        s.pause();
                    }
                    viz.lock().clear();
                    let mut st = status.lock();
                    st.state = if paused { "paused" } else { "playing" }.into();
                    st.track_id = Some(item.id);
                    st.duration = item.duration;
                    st.position = 0.0;
                    st.index = i;
                    st.sample_rate = rate;
                    st.error = None;
                    drop(st);
                    *sink = Some(s);
                    on_event(Event::TrackStarted(item.id));
                    true
                };

                loop {
                    match rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(cmd) => match cmd {
                            Cmd::SetQueue(items, start) => {
                                *queue.lock() = items;
                                index = start;
                                status.lock().queue_len = queue.lock().len();
                                if !load(index, &mut sink, volume, false) {
                                    // skip unplayable files
                                    let n = queue.lock().len();
                                    while index + 1 < n {
                                        index += 1;
                                        if load(index, &mut sink, volume, false) {
                                            break;
                                        }
                                    }
                                }
                            }
                            Cmd::Toggle => {
                                if let Some(s) = &sink {
                                    if s.is_paused() {
                                        s.play();
                                        status.lock().state = "playing".into();
                                    } else {
                                        s.pause();
                                        status.lock().state = "paused".into();
                                    }
                                } else if !queue.lock().is_empty() {
                                    load(index, &mut sink, volume, false);
                                }
                            }
                            Cmd::Play => {
                                if let Some(s) = &sink {
                                    s.play();
                                    status.lock().state = "playing".into();
                                }
                            }
                            Cmd::Pause => {
                                if let Some(s) = &sink {
                                    s.pause();
                                    status.lock().state = "paused".into();
                                }
                            }
                            Cmd::Next => {
                                let paused = sink.as_ref().map(|s| s.is_paused()).unwrap_or(false);
                                if index + 1 < queue.lock().len() {
                                    index += 1;
                                    load(index, &mut sink, volume, paused);
                                }
                            }
                            Cmd::Prev => {
                                let pos = sink.as_ref().map(|s| s.get_pos().as_secs_f64()).unwrap_or(0.0);
                                let paused = sink.as_ref().map(|s| s.is_paused()).unwrap_or(false);
                                if pos > 3.0 || index == 0 {
                                    if let Some(s) = &sink {
                                        let _ = s.try_seek(Duration::ZERO);
                                    }
                                } else {
                                    index -= 1;
                                    load(index, &mut sink, volume, paused);
                                }
                            }
                            Cmd::Seek(secs) => {
                                if let Some(s) = &sink {
                                    let _ = s.try_seek(Duration::from_secs_f64(secs.max(0.0)));
                                    viz.lock().clear();
                                }
                            }
                            Cmd::Volume(v) => {
                                volume = v.clamp(0.0, 1.0);
                                status.lock().volume = volume;
                                if let Some(s) = &sink {
                                    s.set_volume(volume);
                                }
                            }
                            Cmd::Stop => {
                                if let Some(s) = sink.take() {
                                    s.stop();
                                }
                                let mut st = status.lock();
                                st.state = "stopped".into();
                                st.position = 0.0;
                            }
                        },
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }

                    // keep the position fresh and move on when a song ends
                    let finished = match &sink {
                        Some(s) => {
                            status.lock().position = s.get_pos().as_secs_f64();
                            s.empty()
                        }
                        None => false,
                    };
                    if finished {
                        let id = status.lock().track_id;
                        if let Some(id) = id {
                            on_event(Event::TrackFinished(id));
                        }
                        sink = None;
                        let n = queue.lock().len();
                        let mut started = false;
                        while index + 1 < n {
                            index += 1;
                            if load(index, &mut sink, volume, false) {
                                started = true;
                                break;
                            }
                        }
                        if !started {
                            let mut st = status.lock();
                            st.state = "stopped".into();
                            st.position = 0.0;
                        }
                    }
                }
            })
            .expect("audio thread");
        p
    }
}

/// Passes audio through unchanged and copies a mono mix to the visualizer buffer.
struct Tap<S> {
    inner: S,
    shared: VizBuffer,
    local: Vec<f32>,
    channels: u16,
    acc: f32,
    n: u16,
}

impl<S: Source<Item = f32>> Tap<S> {
    fn new(inner: S, shared: VizBuffer) -> Self {
        let channels = inner.channels().max(1);
        Tap { inner, shared, local: Vec::with_capacity(512), channels, acc: 0.0, n: 0 }
    }
}

impl<S: Source<Item = f32>> Iterator for Tap<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let s = self.inner.next()?;
        self.acc += s;
        self.n += 1;
        if self.n >= self.channels {
            self.local.push(self.acc / self.channels as f32);
            self.acc = 0.0;
            self.n = 0;
            if self.local.len() >= 512 {
                let mut q = self.shared.lock();
                q.extend(self.local.drain(..));
                while q.len() > VIZ_LEN {
                    q.pop_front();
                }
            }
        }
        Some(s)
    }
}

impl<S: Source<Item = f32>> Source for Tap<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.inner.try_seek(pos)
    }
}
