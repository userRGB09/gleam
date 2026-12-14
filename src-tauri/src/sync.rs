//! Encore Sync: copies songs, covers and lyrics to an Encore iPod, into
//! Music/Artist/Album folders. A manifest on the iPod remembers what Gleam
//! put there, so later syncs copy only what's new or changed, and take off
//! only what Gleam added (never your own files).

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
}

#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    /// path on the iPod (relative, "/" separators) → where it came from
    files: BTreeMap<String, Entry>,
}

fn manifest_path(root: &Path) -> PathBuf {
    root.join(".rockbox").join("encore").join("gleam_sync.json")
}

fn load(root: &Path) -> Manifest {
    std::fs::read(manifest_path(root)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(root: &Path, m: &Manifest) -> Result<(), String> {
    let p = manifest_path(root);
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

fn dest_for(t: &Track) -> String {
    let artist = if !t.album_artist.is_empty() { &t.album_artist } else { &t.artist };
    let ext = Path::new(&t.path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "mp3".into());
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

fn work(root: &Path, songs: &[Track]) -> (Manifest, Vec<(String, Track, bool)>, Vec<String>, usize) {
    let m = load(root);
    let mut want: Vec<(String, Track, bool)> = Vec::new();
    let mut keep = 0;
    let mut wanted: HashSet<String> = HashSet::new();
    for t in songs {
        let d = dest_for(t);
        if !wanted.insert(d.clone()) {
            continue;
        }
        let (size, mtime) = stamp(Path::new(&t.path));
        match m.files.get(&d) {
            Some(e) if e.source == t.path && e.size == size && e.mtime == mtime && root.join(&d).exists() => keep += 1,
            Some(_) => want.push((d, t.clone(), true)),
            None => want.push((d, t.clone(), false)),
        }
    }
    let remove: Vec<String> = m.files.keys().filter(|k| !wanted.contains(*k)).cloned().collect();
    (m, want, remove, keep)
}

pub fn plan(root: &Path, songs: &[Track]) -> Plan {
    let (_, want, remove, keep) = work(root, songs);
    let bytes_add: u64 = want.iter().map(|(_, t, _)| stamp(Path::new(&t.path)).0).sum();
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
    }
}

/// Copies and removes, reporting as it goes. Covers go in as cover.jpg in
/// each album folder (Encore's own covers come from there or the song), and
/// lyrics as Song.lrc beside each song.
pub fn run(root: &Path, songs: &[Track], stop: &AtomicBool, report: &dyn Fn(&Progress)) -> Result<Progress, String> {
    let (mut m, want, remove, _) = work(root, songs);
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
    for (i, (d, t, _)) in want.iter().enumerate() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        p.current = format!("{} — {}", t.artist, t.title);
        report(&p);
        let to = root.join(d);
        let dir = to.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't write to the iPod: {e}"))?;
        let tmp = to.with_extension("gleampart");
        std::fs::copy(&t.path, &tmp).map_err(|e| format!("couldn't copy {}: {e}", t.title))?;
        std::fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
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
        m.files.insert(d.clone(), Entry { source: t.path.clone(), size, mtime });
        p.copied += 1;
        p.done += 1;
        // save the manifest now and then, so a pulled cable loses little
        if i % 20 == 19 {
            let _ = save(root, &m);
        }
        report(&p);
    }
    save(root, &m)?;
    p.finished = true;
    p.current.clear();
    Ok(p)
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
