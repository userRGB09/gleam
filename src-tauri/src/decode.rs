//! Audio file decoder built straight on symphonia.
//! rodio's own wrapper panics on many .m4a files (it opens them without a
//! known length), and its feature set leaves out Apple Lossless.
use std::{fs::File, path::Path, time::Duration};

use rodio::{source::SeekError, Source};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL},
    errors::Error,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::MediaSourceStream,
    meta::MetadataOptions,
    probe::Hint,
    units::Time,
};

pub struct FileSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    rate: u32,
    channels: u16,
    total: Option<Duration>,
    buf: Vec<f32>,
    pos: usize,
    /// the track's time base, for turning seek timestamps into frames
    tb: Option<symphonia::core::units::TimeBase>,
    /// after a seek: the frame to start at; earlier frames are dropped
    target: Option<u64>,
    /// frame number = timestamp (in frames) + off; learned from the first
    /// packets, since encoders' padding shifts timestamps a little
    off: f64,
    /// frames handed out since the start (until the first seek)
    made: u64,
    seen: u32,
}

impl FileSource {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        // File implements MediaSource with its real length, so the
        // MP4 reader can seek to the index at the end of the file.
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions { enable_gapless: true, ..Default::default() },
                &MetadataOptions::default(),
            )
            .map_err(|e| format!("unsupported file ({e})"))?;
        let format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or("no audio in this file")?;
        let params = track.codec_params.clone();
        let track_id = track.id;
        let decoder = symphonia::default::get_codecs()
            .make(&params, &DecoderOptions::default())
            .map_err(|e| format!("can't decode this kind of audio ({e})"))?;
        let rate = params.sample_rate.unwrap_or(44100);
        let channels = params.channels.map(|c| c.count() as u16).unwrap_or(2).max(1);
        let total = match (params.time_base, params.n_frames) {
            (Some(tb), Some(n)) => {
                let t = tb.calc_time(n);
                Some(Duration::from_secs_f64(t.seconds as f64 + t.frac))
            }
            _ => None,
        };
        let tb = params.time_base;
        let mut s = FileSource { format, decoder, track_id, rate, channels, total, buf: Vec::new(), pos: 0, tb, target: None, off: 0.0, made: 0, seen: 0 };
        s.refill();
        // decode the second packet now too, so seeking right away (a DJ cue)
        // already knows how timestamps map to frames
        let first = std::mem::take(&mut s.buf);
        if s.refill() {
            let mut both = first;
            both.extend_from_slice(&s.buf);
            s.buf = both;
        } else {
            s.buf = first;
        }
        s.pos = 0;
        Ok(s)
    }

    /// Decodes the next packet into buf. Returns false at the end of the file.
    fn refill(&mut self) -> bool {
        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(Error::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(_) => return false, // end of stream or unreadable
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let (trim_start, trim_end) = (packet.trim_start as usize, packet.trim_end as usize);
            match self.decoder.decode(&packet) {
                Ok(audio) => {
                    let spec = *audio.spec();
                    let frames = audio.capacity() as u64;
                    let mut sb = SampleBuffer::<f32>::new(frames, spec);
                    sb.copy_interleaved_ref(audio);
                    let ch = spec.channels.count() as u16;
                    self.buf.clear();
                    // gapless: drop the encoder's padding at the start and end,
                    // so time 0 is the first real sample (and seeks line up)
                    let all = sb.samples();
                    let n = all.len() / ch as usize;
                    let (a, b) = (trim_start.min(n), n.saturating_sub(trim_end).max(trim_start.min(n)));
                    let mut a = a;
                    let per = self.frames_per_ts();
                    let start = packet.ts() as f64 * per;
                    if self.seen < 3 {
                        // learn how timestamps map to frames, from the second
                        // packet on (the first carries the encoder's padding)
                        if self.seen >= 1 {
                            self.off = self.made as f64 - start;
                        }
                        self.seen += 1;
                        self.made += (b - a) as u64;
                    }
                    if let Some(want) = self.target {
                        // before the seek point: skip ahead
                        let first = (start + self.off).round() as i64;
                        let skip = (want as i64 - first).max(0) as usize;
                        if skip >= b - a {
                            continue;
                        }
                        a += skip;
                        self.target = None;
                    }
                    let all = &all[a * ch as usize..b * ch as usize];
                    if ch == self.channels {
                        self.buf.extend_from_slice(all);
                    } else {
                        // Keep the channel count fixed for the output stream.
                        for f in all.chunks(ch as usize) {
                            for c in 0..self.channels as usize {
                                self.buf.push(f[c.min(f.len() - 1)]);
                            }
                        }
                    }
                    self.pos = 0;
                    if !self.buf.is_empty() {
                        return true;
                    }
                }
                Err(Error::DecodeError(_)) => continue, // skip a bad packet
                Err(_) => return false,
            }
        }
    }
}

impl FileSource {
    /// Frames of audio per timestamp unit (1 when timestamps count frames).
    fn frames_per_ts(&self) -> f64 {
        match self.tb {
            Some(tb) => tb.numer as f64 / tb.denom as f64 * self.rate as f64,
            None => 1.0,
        }
    }
}

impl Iterator for FileSource {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.pos >= self.buf.len() && !self.refill() {
            return None;
        }
        let v = self.buf[self.pos];
        self.pos += 1;
        Some(v)
    }
}

impl Source for FileSource {
    fn current_frame_len(&self) -> Option<usize> {
        Some(self.buf.len().saturating_sub(self.pos)).filter(|n| *n > 0)
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        self.total
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let time = Time::new(pos.as_secs(), pos.subsec_nanos() as f64 / 1e9);
        // Accurate: land on the packet before the time, then drop the frames
        // up to it, so the song is exactly where Gleam thinks it is (Sing,
        // stems and DJ cues line up with it sample for sample)
        let frame = (pos.as_secs_f64() * self.rate as f64).round() as u64;
        self.seen = 3; // the mapping is learned by now
        // ask for a little before, by the learned offset, then drop up to it
        let ts_frames = (frame as f64 - self.off.max(0.0) - 64.0).max(0.0);
        let to = match self.tb {
            Some(tb) if tb.numer == 1 && tb.denom == self.rate => SeekTo::TimeStamp { ts: ts_frames as u64, track_id: self.track_id },
            _ => {
                let t = ts_frames / self.rate as f64;
                let _ = time;
                SeekTo::Time { time: Time::new(t as u64, t.fract()), track_id: Some(self.track_id) }
            }
        };
        let res = self.format.seek(SeekMode::Accurate, to);
        self.decoder.reset();
        self.buf.clear();
        self.pos = 0;
        match res {
            Ok(to) => {
                let _ = to;
                self.target = Some(frame);
                self.refill();
                Ok(())
            }
            Err(_) => Err(SeekError::NotSupported { underlying_source: "this file" }),
        }
    }
}
