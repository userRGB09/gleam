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
        let mut s = FileSource { format, decoder, track_id, rate, channels, total, buf: Vec::new(), pos: 0 };
        s.refill();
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
            match self.decoder.decode(&packet) {
                Ok(audio) => {
                    let spec = *audio.spec();
                    let frames = audio.capacity() as u64;
                    let mut sb = SampleBuffer::<f32>::new(frames, spec);
                    sb.copy_interleaved_ref(audio);
                    let ch = spec.channels.count() as u16;
                    self.buf.clear();
                    if ch == self.channels {
                        self.buf.extend_from_slice(sb.samples());
                    } else {
                        // Keep the channel count fixed for the output stream.
                        for f in sb.samples().chunks(ch as usize) {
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
        let res = self.format.seek(SeekMode::Coarse, SeekTo::Time { time, track_id: Some(self.track_id) });
        self.decoder.reset();
        self.buf.clear();
        self.pos = 0;
        match res {
            Ok(_) => {
                self.refill();
                Ok(())
            }
            Err(_) => {
                // Past the end, or a file that can't seek: stop instead of failing.
                Ok(())
            }
        }
    }
}
