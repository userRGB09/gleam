//! Sync: copies songs, covers, lyrics and playlists to an Encore iPod or any
//! USB music player, into Music/Artist/Album folders. A manifest on the
//! device remembers what Gleam put there, so later syncs copy only what's
//! new or changed, and take off only what Gleam added (never your own files).
//!
//! Songs can be converted on the way (like iTunes' "Convert higher bit rate
//! songs"): lossless files stay lossless on the computer and go to the
//! device as AAC or MP3, and formats a player can't play are converted to
//! one it can.

use crate::db::Track;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Entry {
    /// where the song came from, and its size and date then
    source: String,
    size: u64,
    mtime: i64,
    /// what it was converted to ("" = copied as it is)
    #[serde(default)]
    conv: String,
}

/// Where a device keeps things and what it plays.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub root: PathBuf,
    /// "encore" or "usb"
    pub kind: String,
    /// "keep", "aac256", "aac128", "mp3_320", "mp3_256", "mp3_192", "alac"
    pub convert: String,
    /// file kinds it plays (lowercase extensions); empty = anything
    pub plays: Vec<String>,
}

impl Device {
    pub fn encore(root: PathBuf, convert: &str) -> Device {
        Device { root, kind: "encore".into(), convert: convert.into(), plays: vec![] }
    }
    fn manifest(&self) -> PathBuf {
        if self.kind == "encore" {
            self.root.join(".rockbox").join("encore").join("gleam_sync.json")
        } else {
            self.root.join(".gleam").join("sync.json")
        }
    }
}

fn is_lossless(t: &Track) -> bool {
    let f = t.format.to_uppercase();
    let e = ext_of(&t.path);
    f.contains("FLAC") || f.contains("ALAC") || f.contains("LOSSLESS") || f.contains("WAV") || f.contains("AIFF") || matches!(e.as_str(), "flac" | "wav" | "aiff" | "aif" | "ape" | "wv")
}

fn ext_of(p: &str) -> String {
    Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// What a song becomes on the device: None = copied as it is.
pub fn target_for(t: &Track, d: &Device) -> Option<crate::convert::Target> {
    use crate::convert::Target;
    let mk = |f: &str, k: u32| Some(Target { format: f.into(), kbps: k });
    let (fmt, kbps) = match d.convert.as_str() {
        "aac256" => ("aac", 256),
        "aac128" => ("aac", 128),
        "mp3_320" => ("mp3", 320),
        "mp3_256" => ("mp3", 256),
        "mp3_192" => ("mp3", 192),
        "alac" => ("alac", 0),
        _ => ("", 0),
    };
    // AAC and Apple Lossless need macOS's encoder; elsewhere MP3 stands in
    let (fmt, kbps) = if matches!(fmt, "aac" | "alac") && !cfg!(target_os = "macos") { ("mp3", kbps.max(256)) } else { (fmt, kbps) };
    let ext = ext_of(&t.path);
    let playable = d.plays.is_empty() || d.plays.iter().any(|p| *p == ext);
    let lossless = is_lossless(t);
    match fmt {
        "" => {
            if playable {
                None
            } else {
                mk("mp3", 256) // the player can't play it as it is
            }
        }
        "alac" => {
            if lossless && !t.format.to_uppercase().contains("ALAC") {
                mk("alac", 0)
            } else if playable {
                None
            } else {
                mk("mp3", 256)
            }
        }
        _ => {
            // convert lossless songs, and lossy ones well above the target
            let higher = t.bitrate > 0 && t.bitrate as u32 > kbps + 40;
            if lossless || higher || !playable {
                mk(fmt, kbps)
            } else {
                None
            }
        }
    }
}

fn conv_id(t: &Option<crate::convert::Target>) -> String {
    t.as_ref().map(|x| format!("{}{}", x.format, x.kbps)).unwrap_or_default()
}

#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    /// path on the iPod (relative, "/" separators) → where it came from
    files: BTreeMap<String, Entry>,
}

fn load(d: &Device) -> Manifest {
    std::fs::read(d.manifest()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(d: &Device, m: &Manifest) -> Result<(), String> {
    let p = d.manifest();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let tmp = p.with_extension("part");
    std::fs::write(&tmp, serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

/// A name that's safe on the iPod's FAT32 disk.
fn safe(s: &str, fallback: &str) -> String {
    let t: String = s.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).collect();
    let t = t.trim().trim_end_matches(['.', ' ']).to_string();
    let t: String = t.chars().take(80).collect();
    if t.is_empty() { fallback.into() } else { t }
}

fn dest_for(t: &Track, target: &Option<crate::convert::Target>) -> String {
    let primary = crate::library::primary_artist(&t.artist);
    let artist = if !t.album_artist.is_empty() { &t.album_artist } else { &primary };
    let ext = match target {
        Some(x) if x.format == "mp3" => "mp3".to_string(),
        Some(x) if x.format == "aac" || x.format == "alac" => "m4a".to_string(),
        Some(x) => x.format.clone(),
        None => {
            let e = ext_of(&t.path);
            if e.is_empty() { "mp3".into() } else { e }
        }
    };
    let num = if t.track > 0 { format!("{:02} ", t.track) } else { String::new() };
    let disc = if t.disc > 1 { format!("{}-", t.disc) } else { String::new() };
    format!("Music/{}/{}/{disc}{num}{}.{ext}", safe(artist, "Unknown Artist"), safe(&t.album, "Unknown Album"), safe(&t.title, "Untitled"))
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Plan {
    pub add: usize,
    pub update: usize,
    pub remove: usize,
    pub keep: usize,
    pub bytes_add: u64,
    pub free: u64,
    pub total: u64,
    pub fits: bool,
    /// how many songs are converted on the way
    pub converts: usize,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub current: String,
    pub finished: bool,
    pub error: Option<String>,
    pub copied: usize,
    pub removed: usize,
}

fn stamp(p: &Path) -> (u64, i64) {
    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    (size, crate::library::mtime_of(p))
}

type Want = (String, Track, bool, Option<crate::convert::Target>);

fn work(dev: &Device, songs: &[Track]) -> (Manifest, Vec<Want>, Vec<String>, usize) {
    let root = &dev.root;
    let m = load(dev);
    let mut want: Vec<Want> = Vec::new();
    let mut keep = 0;
    let mut wanted: HashSet<String> = HashSet::new();
    for t in songs {
        let target = target_for(t, dev);
        let d = dest_for(t, &target);
        if !wanted.insert(d.clone()) {
            continue;
        }
        let (size, mtime) = stamp(Path::new(&t.path));
        match m.files.get(&d) {
            Some(e) if e.source == t.path && e.size == size && e.mtime == mtime && e.conv == conv_id(&target) && root.join(&d).exists() => keep += 1,
            Some(_) => want.push((d, t.clone(), true, target)),
            None => want.push((d, t.clone(), false, target)),
        }
    }
    let remove: Vec<String> = m.files.keys().filter(|k| !wanted.contains(*k)).cloned().collect();
    (m, want, remove, keep)
}

/// The size a song will take on the device.
fn est_bytes(t: &Track, target: &Option<crate::convert::Target>) -> u64 {
    match target {
        Some(x) if x.kbps > 0 => (t.duration * x.kbps as f64 * 1000.0 / 8.0) as u64 + 64_000,
        // Apple Lossless: about 55% of a CD-quality WAV
        Some(_) => (t.duration * 44100.0 * 4.0 * 0.55) as u64,
        None => stamp(Path::new(&t.path)).0,
    }
}

pub fn plan(dev: &Device, songs: &[Track]) -> Plan {
    let root = &dev.root;
    let (_, want, remove, keep) = work(dev, songs);
    let bytes_add: u64 = want.iter().map(|w| est_bytes(&w.1, &w.3)).sum();
    let converts = want.iter().filter(|w| w.3.is_some()).count();
    let free = fs2::available_space(root).unwrap_or(0);
    let total = fs2::total_space(root).unwrap_or(0);
    Plan {
        add: want.iter().filter(|w| !w.2).count(),
        update: want.iter().filter(|w| w.2).count(),
        remove: remove.len(),
        keep,
        bytes_add,
        free,
        total,
        fits: bytes_add < free.saturating_sub(50_000_000),
        converts,
    }
}

/// Copies and removes, reporting as it goes. Covers go in as cover.jpg in
/// each album folder (Encore's own covers come from there or the song), and
/// lyrics as Song.lrc beside each song.
pub fn run(dev: &Device, songs: &[Track], playlists: &[(String, Vec<i64>)], stop: &AtomicBool, report: &dyn Fn(&Progress)) -> Result<Progress, String> {
    let root = &dev.root;
    let (mut m, want, remove, _) = work(dev, songs);
    let mut p = Progress { total: want.len() + remove.len(), ..Default::default() };
    for d in &remove {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let f = root.join(d);
        let _ = std::fs::remove_file(&f);
        let _ = std::fs::remove_file(f.with_extension("lrc"));
        // tidy empty album and artist folders (and a lone cover.jpg)
        if let Some(dir) = f.parent() {
            let only_cover = std::fs::read_dir(dir).map(|r| r.flatten().all(|e| e.file_name() == "cover.jpg")).unwrap_or(false);
            if only_cover {
                let _ = std::fs::remove_file(dir.join("cover.jpg"));
            }
            let _ = std::fs::remove_dir(dir);
            if let Some(up) = dir.parent() {
                let _ = std::fs::remove_dir(up);
            }
        }
        m.files.remove(d);
        p.removed += 1;
        p.done += 1;
        report(&p);
    }
    let mut covers_done: HashSet<PathBuf> = HashSet::new();
    let device_name = if dev.kind == "encore" { "the iPod" } else { "the player" };
    for (i, (d, t, _, target)) in want.iter().enumerate() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        p.current = format!("{}{} — {}", if target.is_some() { "Converting " } else { "" }, t.artist, t.title);
        report(&p);
        let to = root.join(d);
        let dir = to.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't write to {device_name}: {e}"))?;
        match target {
            None => {
                let tmp = to.with_extension("gleampart");
                std::fs::copy(&t.path, &tmp).map_err(|e| format!("couldn't copy {}: {e}", t.title))?;
                std::fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
            }
            Some(x) => {
                // convert beside the computer's copy first, then move it over
                let work = std::env::temp_dir().join(format!("gleam-sync-{}", std::process::id()));
                let _ = std::fs::create_dir_all(&work);
                let made = match crate::convert::convert(Path::new(&t.path), &work, x) {
                    Ok(f) => f,
                    Err(e) => {
                        p.error = Some(format!("couldn't convert {}: {e}", t.title));
                        p.done += 1;
                        report(&p);
                        continue;
                    }
                };
                let tmp = to.with_extension("gleampart");
                std::fs::copy(&made, &tmp).map_err(|e| format!("couldn't copy {}: {e}", t.title))?;
                let _ = std::fs::remove_file(&made);
                std::fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
            }
        }
        let src = Path::new(&t.path);
        // lyrics: Song.lrc next to the song
        let lrc = src.with_extension("lrc");
        if lrc.exists() {
            let _ = std::fs::copy(&lrc, to.with_extension("lrc"));
        }
        // the album's cover, once per folder, as a baseline JPEG Encore reads
        if covers_done.insert(dir.clone()) && !dir.join("cover.jpg").exists() {
            if let Some(raw) = crate::art::raw_cover(src) {
                if let Some(jpg) = crate::art::to_baseline_jpeg(&raw, 500) {
                    let _ = std::fs::write(dir.join("cover.jpg"), jpg);
                }
            }
        }
        let (size, mtime) = stamp(src);
        m.files.insert(d.clone(), Entry { source: t.path.clone(), size, mtime, conv: conv_id(target) });
        p.copied += 1;
        p.done += 1;
        // save the manifest now and then, so a pulled cable loses little
        if i % 20 == 19 {
            let _ = save(dev, &m);
        }
        report(&p);
    }
    save(dev, &m)?;
    write_playlists(dev, songs, playlists, &m);
    p.finished = true;
    p.current.clear();
    Ok(p)
}

/// Playlists as .m3u8 files in /Playlists, which Encore (Rockbox) and most
/// USB players read. Only Gleam's own playlist files are replaced.
fn write_playlists(dev: &Device, songs: &[Track], lists: &[(String, Vec<i64>)], m: &Manifest) {
    if lists.is_empty() {
        return;
    }
    let dir = dev.root.join("Playlists");
    let _ = std::fs::create_dir_all(&dir);
    // where each song went
    let mut at: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for (dest, e) in &m.files {
        at.insert(e.source.as_str(), dest.as_str());
    }
    for (name, ids) in lists {
        let mut out = String::from("#EXTM3U\n");
        for id in ids {
            let Some(t) = songs.iter().find(|t| t.id == *id) else { continue };
            let Some(dest) = at.get(t.path.as_str()) else { continue };
            out += &format!("#EXTINF:{},{} - {}\n/{}\n", t.duration.round() as i64, t.artist, t.title, dest);
        }
        let _ = std::fs::write(dir.join(format!("{}.m3u8", safe(name, "Playlist"))), out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_safe() {
        assert_eq!(safe("AC/DC: Live?", "x"), "AC_DC_ Live_");
        assert_eq!(safe("  ...  ", "Unknown"), "Unknown");
    }
}

#[cfg(test)]
mod convert_tests {
    use super::*;

    #[test]
    fn converts_for_a_basic_player_and_writes_playlists() {
        let dir = std::env::temp_dir().join("gleam-usb-sync-test");
        let _ = std::fs::remove_dir_all(&dir);
        let lib = dir.join("lib");
        let player = dir.join("player");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&player).unwrap();
        let rate = 44100;
        let x: Vec<f32> = (0..rate * 2).flat_map(|i| { let v = (i as f32 * 0.03).sin() * 0.3; [v, v] }).collect();
        let wav = lib.join("song.wav");
        crate::convert::write_wav_for_tests(&wav, &x, rate as u32, 2).unwrap();
        let t = Track { id: 7, path: wav.to_string_lossy().into(), title: "Xtal".into(), artist: "Aphex Twin feat. Nobody".into(), album: "SAW".into(), track: 1, duration: 2.0, format: "WAV".into(), ..Default::default() };
        let dev = Device { root: player.clone(), kind: "usb".into(), convert: "keep".into(), plays: vec!["mp3".into(), "m4a".into()] };
        let p = plan(&dev, std::slice::from_ref(&t));
        assert_eq!((p.add, p.converts), (1, 1));
        let stop = AtomicBool::new(false);
        let r = run(&dev, std::slice::from_ref(&t), &[("Ambient".into(), vec![7])], &stop, &|_| {}).unwrap();
        assert_eq!(r.copied, 1, "{r:?}");
        // under the main artist, as an MP3
        let song = player.join("Music/Aphex Twin/SAW/01 Xtal.mp3");
        assert!(song.exists());
        let m3u = std::fs::read_to_string(player.join("Playlists/Ambient.m3u8")).unwrap();
        assert!(m3u.contains("/Music/Aphex Twin/SAW/01 Xtal.mp3"), "{m3u}");
        // nothing to do the second time
        let p = plan(&dev, std::slice::from_ref(&t));
        assert_eq!((p.add, p.update, p.keep), (0, 0, 1));
        // asking for MP3 320 instead converts it again
        let dev2 = Device { convert: "mp3_320".into(), ..dev };
        assert_eq!(plan(&dev2, std::slice::from_ref(&t)).update, 1);
    }
}
