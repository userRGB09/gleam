//! The converter, in the spirit of XLD and fre:ac: any song Gleam can play
//! to WAV, AIFF, FLAC or MP3 on every computer, plus AAC and Apple Lossless
//! on a Mac (with macOS's own encoder, afconvert). Tags and artwork come
//! along.

use std::path::{Path, PathBuf};

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Target {
    /// "mp3", "flac", "wav", "aiff", "aac", "alac"
    pub format: String,
    /// MP3/AAC kbps (128..320)
    pub kbps: u32,
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct FormatInfo {
    pub id: String,
    pub name: String,
    pub lossless: bool,
}

pub fn formats() -> Vec<FormatInfo> {
    let mut v = vec![
        ("mp3", "MP3", false),
        ("flac", "FLAC", true),
        ("wav", "WAV", true),
        ("aiff", "AIFF", true),
    ];
    if cfg!(target_os = "macos") {
        v.insert(1, ("aac", "AAC (iTunes Plus)", false));
        v.insert(3, ("alac", "Apple Lossless", true));
    }
    v.into_iter().map(|(a, b, c)| FormatInfo { id: a.into(), name: b.into(), lossless: c }).collect()
}

fn ext(format: &str) -> &'static str {
    match format {
        "mp3" => "mp3",
        "flac" => "flac",
        "aiff" => "aiff",
        "aac" | "alac" => "m4a",
        _ => "wav",
    }
}

/// Decodes a whole file: interleaved f32, rate, channels (1 or 2).
fn decode(path: &Path) -> Result<(Vec<f32>, u32, u16), String> {
    use rodio::Source;
    let src = crate::decode::FileSource::open(path)?;
    let ch = src.channels();
    let rate = src.sample_rate();
    let mut x: Vec<f32> = src.collect();
    let ch = if ch == 0 { 2 } else { ch };
    if ch > 2 {
        // fold down to stereo
        let c = ch as usize;
        x = x.chunks(c).flat_map(|f| [f[0], f[1]]).collect();
        return Ok((x, rate, 2));
    }
    Ok((x, rate, ch))
}

fn to_i16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

fn write_wav(path: &Path, x: &[f32], rate: u32, ch: u16) -> Result<(), String> {
    let data = (x.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&ch.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes());
    b.extend_from_slice(&(ch * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for v in x {
        b.extend_from_slice(&to_i16(*v).to_le_bytes());
    }
    std::fs::write(path, b).map_err(|e| e.to_string())
}

/// 80-bit IEEE extended, for AIFF's sample rate
fn ext80(rate: u32) -> [u8; 10] {
    let mut out = [0u8; 10];
    let mut e: u16 = 16383 + 31;
    let mut m = rate as u64;
    while m & 0x8000_0000 == 0 && m != 0 {
        m <<= 1;
        e -= 1;
    }
    out[0..2].copy_from_slice(&e.to_be_bytes());
    out[2..6].copy_from_slice(&(m as u32).to_be_bytes());
    out
}

fn write_aiff(path: &Path, x: &[f32], rate: u32, ch: u16) -> Result<(), String> {
    let frames = (x.len() / ch as usize) as u32;
    let ssnd = 8 + x.len() as u32 * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"FORM");
    b.extend_from_slice(&(4 + 26 + 8 + ssnd).to_be_bytes());
    b.extend_from_slice(b"AIFFCOMM");
    b.extend_from_slice(&18u32.to_be_bytes());
    b.extend_from_slice(&ch.to_be_bytes());
    b.extend_from_slice(&frames.to_be_bytes());
    b.extend_from_slice(&16u16.to_be_bytes());
    b.extend_from_slice(&ext80(rate));
    b.extend_from_slice(b"SSND");
    b.extend_from_slice(&ssnd.to_be_bytes());
    b.extend_from_slice(&[0u8; 8]);
    for v in x {
        b.extend_from_slice(&to_i16(*v).to_be_bytes());
    }
    std::fs::write(path, b).map_err(|e| e.to_string())
}

fn write_flac(path: &Path, x: &[f32], rate: u32, ch: u16) -> Result<(), String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    let samples: Vec<i32> = x.iter().map(|v| to_i16(*v) as i32).collect();
    let config = flacenc::config::Encoder::default().into_verified().map_err(|e| format!("{e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(&samples, ch as usize, 16, rate as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).map_err(|e| format!("{e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("{e:?}"))?;
    std::fs::write(path, sink.as_slice()).map_err(|e| e.to_string())
}

fn write_mp3(path: &Path, x: &[f32], rate: u32, ch: u16, kbps: u32) -> Result<(), String> {
    use mp3lame_encoder::{Bitrate, Builder, DualPcm, FlushNoGap, Quality};
    let br = match kbps {
        0..=143 => Bitrate::Kbps128,
        144..=175 => Bitrate::Kbps160,
        176..=207 => Bitrate::Kbps192,
        208..=239 => Bitrate::Kbps224,
        240..=287 => Bitrate::Kbps256,
        _ => Bitrate::Kbps320,
    };
    let mut b = Builder::new().ok_or("the MP3 encoder didn't start")?;
    b.set_num_channels(2).map_err(|e| format!("{e:?}"))?;
    b.set_sample_rate(rate).map_err(|e| format!("{e:?}"))?;
    b.set_brate(br).map_err(|e| format!("{e:?}"))?;
    b.set_quality(Quality::Best).map_err(|e| format!("{e:?}"))?;
    let mut enc = b.build().map_err(|e| format!("{e:?}"))?;
    let (l, r): (Vec<i16>, Vec<i16>) = if ch == 1 {
        let m: Vec<i16> = x.iter().map(|v| to_i16(*v)).collect();
        (m.clone(), m)
    } else {
        (x.iter().step_by(2).map(|v| to_i16(*v)).collect(), x.iter().skip(1).step_by(2).map(|v| to_i16(*v)).collect())
    };
    let mut out: Vec<u8> = Vec::new();
    for (lc, rc) in l.chunks(1152 * 64).zip(r.chunks(1152 * 64)) {
        out.reserve(mp3lame_encoder::max_required_buffer_size(lc.len()));
        enc.encode_to_vec(DualPcm { left: lc, right: rc }, &mut out).map_err(|e| format!("{e:?}"))?;
    }
    out.reserve(7200);
    enc.flush_to_vec::<FlushNoGap>(&mut out).map_err(|e| format!("{e:?}"))?;
    std::fs::write(path, out).map_err(|e| e.to_string())
}

/// Copies the tags and artwork from one file to another.
fn copy_tags(from: &Path, to: &Path) {
    use lofty::prelude::*;
    // our FLAC encoder leaves no room for tags
    let _ = crate::tagedit::flac_make_room(to);
    let Ok(src) = lofty::read_from_path(from) else { return };
    let Some(tag) = src.primary_tag().or_else(|| src.first_tag()) else { return };
    let Ok(mut dst) = lofty::read_from_path(to) else { return };
    let tt = dst.primary_tag_type();
    let mut new = lofty::tag::Tag::new(tt);
    for item in tag.items() {
        new.insert(item.clone());
    }
    for p in tag.pictures() {
        new.push_picture(p.clone());
    }
    dst.insert_tag(new);
    let _ = dst.save_to_path(to, lofty::config::WriteOptions::default());
}

/// Converts one song into `out_dir`. Returns the new file.
pub fn convert(src: &Path, out_dir: &Path, t: &Target) -> Result<PathBuf, String> {
    let stem = src.file_stem().ok_or("bad file name")?.to_string_lossy().into_owned();
    let mut to = out_dir.join(format!("{stem}.{}", ext(&t.format)));
    if to == src {
        to = out_dir.join(format!("{stem} (converted).{}", ext(&t.format)));
    }
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    match t.format.as_str() {
        "aac" | "alac" if cfg!(target_os = "macos") => {
            // macOS's own encoders, via a WAV in between
            let (x, rate, ch) = decode(src)?;
            let tmp = std::env::temp_dir().join(format!("gleam-convert-{}.wav", std::process::id()));
            write_wav(&tmp, &x, rate, ch)?;
            let mut cmd = std::process::Command::new("/usr/bin/afconvert");
            cmd.arg(&tmp).arg(&to).args(["-f", "m4af"]);
            if t.format == "alac" {
                cmd.args(["-d", "alac"]);
            } else {
                cmd.args(["-d", "aac", "-b", &(t.kbps.clamp(96, 320) * 1000).to_string(), "-q", "127", "-s", "0"]);
            }
            let st = cmd.status().map_err(|e| e.to_string());
            let _ = std::fs::remove_file(&tmp);
            if !st?.success() {
                return Err("macOS's encoder couldn't convert this song".into());
            }
        }
        "aac" | "alac" => return Err("AAC and Apple Lossless are made with macOS's own encoder, so they're only on a Mac.".into()),
        f => {
            let (x, rate, ch) = decode(src)?;
            match f {
                "mp3" => write_mp3(&to, &x, rate, ch, t.kbps)?,
                "flac" => write_flac(&to, &x, rate, ch)?,
                "aiff" => write_aiff(&to, &x, rate, ch)?,
                _ => write_wav(&to, &x, rate, ch)?,
            }
        }
    }
    if t.format != "wav" {
        copy_tags(src, &to);
    }
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn makes_every_format() {
        let dir = std::env::temp_dir().join("gleam-convert-test");
        let _ = std::fs::create_dir_all(&dir);
        let src = dir.join("tone.wav");
        let rate = 44100;
        let x: Vec<f32> = (0..rate * 2).flat_map(|i| { let v = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin() * 0.3; [v, v] }).collect();
        write_wav(&src, &x, rate, 2).unwrap();
        for f in ["mp3", "flac", "aiff", "wav"] {
            let out = convert(&src, &dir.join("out"), &Target { format: f.into(), kbps: 256 }).unwrap();
            let (y, r, c) = decode(&out).unwrap();
            assert_eq!((r, c), (rate, 2), "{f}");
            assert!(y.len() > x.len() * 9 / 10, "{f}: {} vs {}", y.len(), x.len());
        }
    }
}

/// A 30-second MP3 preview from the middle of a song, faded in and out
/// (for the Marketplace).
pub fn preview_mp3(src: &Path) -> Result<Vec<u8>, String> {
    let (x, rate, ch) = decode(src)?;
    let c = ch as usize;
    let n = x.len() / c;
    let len = (rate as usize * 30).min(n);
    let start = (n.saturating_sub(len)) * 2 / 5;
    let fade = rate as usize * 2;
    let mut y: Vec<f32> = Vec::with_capacity(len * 2);
    for i in 0..len {
        let g = (i.min(len - i) as f32 / fade as f32).min(1.0);
        let f = (start + i) * c;
        let (l, r) = if c == 1 { (x[f], x[f]) } else { (x[f], x[f + 1]) };
        y.push(l * g);
        y.push(r * g);
    }
    let tmp = std::env::temp_dir().join(format!("gleam-preview-{}.mp3", std::process::id()));
    write_mp3(&tmp, &y, rate, 2, 128)?;
    let b = std::fs::read(&tmp).map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&tmp);
    b
}

#[cfg(test)]
mod seek_tests {
    use super::*;
    use rodio::Source;

    /// Jumping to a time must land on exactly the sample that playing from
    /// the start reaches (Sing and stems depend on it).
    #[test]
    fn seeking_is_exact() {
        let dir = std::env::temp_dir().join("gleam-seek-test");
        let _ = std::fs::create_dir_all(&dir);
        let src = dir.join("ramp.wav");
        let rate = 44100;
        let mut bad = false;
        // a rising, wobbling tone: every sample differs from its neighbours' times
        // filtered noise: no two stretches alike, so a wrong position shows
        let mut seed = 12345u32;
        let mut lp = 0.0f32;
        let x: Vec<f32> = (0..rate * 8).flat_map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); let n = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5; lp = lp * 0.8 + n * 0.2; let v = lp * 1.5; [v, -v] }).collect();
        write_wav(&src, &x, rate, 2).unwrap();
        let mut files: Vec<(String, std::path::PathBuf)> = vec![("wav".into(), src.clone())];
        for f in ["flac", "mp3"] {
            files.push((f.into(), convert(&src, &dir.join("out"), &Target { format: f.into(), kbps: 320 }).unwrap()));
        }
        // made by other encoders, when there's one here to make them
        for extra in ["ff.mp3", "ff.m4a"] {
            if dir.join(extra).exists() {
                files.push((extra.into(), dir.join(extra)));
            }
        }
        for (f, file) in files {
            let whole: Vec<f32> = crate::decode::FileSource::open(&file).unwrap().collect();
            eprintln!("{f}: {} frames decoded", whole.len() / 2);
            for secs in [1.2345f64, 4.0, 6.789] {
                let mut s = crate::decode::FileSource::open(&file).unwrap();
                // (seeks straight after opening, like a DJ cue)
                s.try_seek(std::time::Duration::from_secs_f64(secs)).unwrap();
                let got: Vec<f32> = s.by_ref().take(2000).collect();
                let at = (secs * rate as f64).round() as usize * 2;
                let want = &whole[at..at + 2000];
                let err: f32 = got.iter().zip(want).map(|(a, b)| (a - b).abs()).sum::<f32>() / 2000.0;
                let lossy = f != "wav" && f != "flac";
                if err >= if lossy { 0.08 } else { 0.01 } {
                    let lag = (-4000i64..4000).max_by_key(|l| { let a = (at as i64 + l * 2) as usize; (got.iter().zip(&whole[a..a + 2000]).map(|(x, y)| x * y).sum::<f32>() * 1e4) as i64 }).unwrap();
                    eprintln!("{f} at {secs}s is off (mean diff {err}), by {lag} frames");
                    bad = true;
                }
            }
        }
        assert!(!bad);
    }
}

/// For other modules' tests: writes a float WAV.
#[cfg(test)]
pub fn write_wav_for_tests(path: &Path, x: &[f32], rate: u32, ch: u16) -> Result<(), String> {
    write_wav(path, x, rate, ch)
}

/// CD audio for burning: 16-bit, 44.1 kHz stereo WAV.
pub fn to_cd_wav(src: &Path, dst: &Path) -> Result<(), String> {
    use std::io::Write;
    let (x, rate, ch) = decode(src)?;
    let st: Vec<f32> = if ch == 1 { x.iter().flat_map(|v| [*v, *v]).collect() } else { x };
    let st = if rate == 44100 { st } else { crate::sing::resample_stereo(&st, rate, 44100) };
    let data_len = (st.len() * 2) as u32;
    let mut f = std::io::BufWriter::new(std::fs::File::create(dst).map_err(|e| e.to_string())?);
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data_len).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&44100u32.to_le_bytes());
    h.extend_from_slice(&(44100u32 * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_len.to_le_bytes());
    f.write_all(&h).map_err(|e| e.to_string())?;
    for v in st {
        let s = (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        f.write_all(&s.to_le_bytes()).map_err(|e| e.to_string())?;
    }
    f.flush().map_err(|e| e.to_string())
}
