//! Encore devices: finding a connected iPod running Encore and writing the
//! DJ analysis (/.rockbox/encore/analysis.txt) for every song on it.
//!
//! The analysis cache on the iPod (analysis.cache) uses the same JSON format
//! as Gleam Prep, so the two tools share each other's work.

use crate::db::{self, Analysis, Track};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize)]
pub struct Device {
    pub root: String,
    pub name: String,
}

/// Mounted drives that have Encore on them.
pub fn devices() -> Vec<Device> {
    let mut roots: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "macos")]
    roots.extend(
        std::fs::read_dir("/Volumes")
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            // the startup disk and disk images (.dmg) are never an iPod
            .filter(|p| !std::fs::symlink_metadata(p).map(|m| m.file_type().is_symlink()).unwrap_or(true)),
    );
    #[cfg(target_os = "linux")]
    {
        let user = std::env::var("USER").unwrap_or_default();
        for base in [format!("/media/{user}"), format!("/run/media/{user}"), "/media".into(), "/mnt".into()] {
            roots.extend(std::fs::read_dir(base).into_iter().flatten().flatten().map(|e| e.path()));
        }
    }
    #[cfg(target_os = "windows")]
    for c in b'D'..=b'Z' {
        roots.push(PathBuf::from(format!("{}:\\", c as char)));
    }
    if let Ok(extra) = std::env::var("GLEAM_ENCORE_ROOT") {
        roots.push(PathBuf::from(extra)); // for testing without an iPod
    }
    let mut out = Vec::new();
    for r in roots {
        if r.join(".rockbox").join("encore").is_dir() || r.join(".rockbox").join("rocks").join("apps").join("encore.rock").exists() {
            let name = r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| r.to_string_lossy().into_owned());
            out.push(Device { root: r.to_string_lossy().into_owned(), name });
        }
    }
    out.dedup_by(|a, b| a.root == b.root);
    out
}

/// "/Music/Artist/Song.mp3": the path Encore sees for a file on the iPod.
pub fn device_path(root: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(root).unwrap_or(file);
    let mut s = String::from("/");
    s.push_str(&rel.to_string_lossy().replace('\\', "/"));
    s
}

/// All songs on the device, skipping hidden folders like .rockbox.
pub fn device_music(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'))
        .flatten()
        .filter(|e| e.file_type().is_file() && crate::library::is_audio(e.path()))
        .map(|e| e.into_path())
        .collect();
    out.sort();
    out
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct PrepReport {
    pub songs: usize,
    pub from_cache: usize,
    pub from_library: usize,
    pub analysed: usize,
    pub failed: usize,
    pub file: String,
}

fn cache_entry(a: &Analysis, size: u64, mtime: i64) -> Value {
    json!({
        "bpm": a.bpm, "key": a.key, "keyname": crate::dj::key_name(&a.key),
        "energy": a.energy, "downbeat": a.downbeat, "intro": a.intro, "outro": a.outro,
        "length": a.length, "size": size, "mtime": mtime,
    })
}

fn from_cache(v: &Value) -> Option<Analysis> {
    Some(Analysis {
        bpm: v.get("bpm")?.as_f64()?,
        key: v.get("key")?.as_str()?.to_string(),
        energy: v.get("energy")?.as_i64()?,
        downbeat: v.get("downbeat")?.as_i64()?,
        intro: v.get("intro")?.as_i64()?,
        outro: v.get("outro")?.as_i64()?,
        length: v.get("length")?.as_i64()?,
    })
}

/// Same song in the library (title, artist, about the same length) that was
/// already analysed: no need to read it again over USB.
fn library_match<'a>(lib: &'a HashMap<(String, String), Vec<&'a Track>>, t: &Track) -> Option<&'a Track> {
    let k = (t.title.to_lowercase(), t.artist.to_lowercase());
    lib.get(&k)?.iter().copied().find(|l| (l.duration - t.duration).abs() < 1.5)
}

/// Analyses every song on an Encore device and writes analysis.txt.
pub fn prepare(
    root: &Path,
    library: &[Track],
    db: &parking_lot::Mutex<rusqlite::Connection>,
    progress: &dyn Fn(usize, usize, &str),
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<PrepReport, String> {
    let enc = root.join(".rockbox").join("encore");
    std::fs::create_dir_all(&enc).map_err(|e| format!("can't write to the iPod: {e}"))?;
    let cache_path = enc.join("analysis.cache");
    let mut cache: serde_json::Map<String, Value> = std::fs::read_to_string(&cache_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .filter(|m| m.get("_version").and_then(|v| v.as_i64()) == Some(1))
        .unwrap_or_default();
    cache.insert("_version".into(), json!(1));

    let mut lib: HashMap<(String, String), Vec<&Track>> = HashMap::new();
    for t in library.iter().filter(|t| t.bpm > 0.0) {
        lib.entry((t.title.to_lowercase(), t.artist.to_lowercase())).or_default().push(t);
    }

    let files = device_music(root);
    let mut rep = PrepReport { songs: files.len(), ..Default::default() };
    let save = |cache: &serde_json::Map<String, Value>| {
        let _ = std::fs::write(&cache_path, serde_json::to_string(&Value::Object(cache.clone())).unwrap_or_default());
    };
    for (i, f) in files.iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let key = device_path(root, f);
        progress(i, files.len(), &key);
        let meta = std::fs::metadata(f).ok();
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let mtime = crate::library::mtime_of(f);
        if let Some(c) = cache.get(&key) {
            if c.get("size").and_then(|v| v.as_u64()) == Some(size) && c.get("mtime").and_then(|v| v.as_i64()) == Some(mtime) && from_cache(c).is_some() {
                rep.from_cache += 1;
                continue;
            }
        }
        let tags = crate::library::read_track(f);
        let found = library_match(&lib, &tags).and_then(|l| db::get_analysis(&db.lock(), &l.path, (l.duration * 1000.0) as i64));
        let a = match found {
            Some(mut a) => {
                rep.from_library += 1;
                a.length = (tags.duration * 1000.0) as i64;
                a
            }
            None => match crate::dj::analyze_file(f) {
                Ok((a, _)) => {
                    rep.analysed += 1;
                    a
                }
                Err(_) => {
                    rep.failed += 1;
                    continue;
                }
            },
        };
        cache.insert(key, cache_entry(&a, size, mtime));
        if i % 25 == 0 {
            save(&cache);
        }
    }
    // forget songs no longer on the iPod
    let present: std::collections::HashSet<String> = files.iter().map(|f| device_path(root, f)).collect();
    cache.retain(|k, _| k.starts_with('_') || present.contains(k));
    save(&cache);

    // the file Encore reads: one line per song
    let out = enc.join("analysis.txt");
    let tmp = enc.join("analysis.txt.tmp");
    let mut keys: Vec<&String> = cache.keys().filter(|k| !k.starts_with('_')).collect();
    keys.sort();
    let mut text = String::from(crate::dj::ANALYSIS_HEADER);
    text.push('\n');
    for k in keys {
        if let Some(a) = from_cache(&cache[k]) {
            text.push_str(&crate::dj::analysis_line(k, &a));
            text.push('\n');
        }
    }
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &out).map_err(|e| e.to_string())?;
    rep.file = out.to_string_lossy().into_owned();
    progress(files.len(), files.len(), "");
    Ok(rep)
}
