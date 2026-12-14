//! Add-on visualizers.
//!
//! A visualizer is one `.gleamviz` file: JSON with a name, an author and the
//! JavaScript that draws it. Gleam runs that code in a sandboxed frame that
//! can only draw: it gets the music's spectrum and waveform 60 times a second
//! and has no access to your files, your library or the network.
//!
//! The gallery is a list on GitHub (visualizers/index.json in Gleam's repo).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const GALLERY: &str =
    "https://raw.githubusercontent.com/userRGB09/gleam/main/visualizers/index.json";

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct VizPlugin {
    #[serde(default)]
    pub format: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// JavaScript calling gleam.visualizer({...})
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct GalleryItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    pub url: String,
    #[serde(default)]
    pub installed: bool,
}

fn dir() -> PathBuf {
    let d = crate::settings::data_dir().join("visualizers");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn safe_id(s: &str) -> String {
    let id: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    if id.is_empty() {
        "visualizer".into()
    } else {
        id.to_lowercase()
    }
}

/// Reads a .gleamviz (JSON) or a plain .js file with "// @name" lines.
pub fn parse(text: &str, fallback_name: &str) -> Result<VizPlugin, String> {
    let mut p = if text.trim_start().starts_with('{') {
        serde_json::from_str::<VizPlugin>(text)
            .map_err(|e| format!("this isn't a Gleam visualizer ({e})"))?
    } else {
        let meta = |key: &str| {
            text.lines()
                .take(30)
                .find_map(|l| {
                    l.trim()
                        .strip_prefix("//")
                        .map(str::trim)
                        .and_then(|l| l.strip_prefix(key))
                        .map(|v| v.trim().to_string())
                })
                .unwrap_or_default()
        };
        let name = meta("@name");
        VizPlugin {
            format: "gleamviz/1".into(),
            id: String::new(),
            name: if name.is_empty() {
                fallback_name.into()
            } else {
                name
            },
            author: meta("@author"),
            version: meta("@version"),
            description: meta("@description"),
            code: text.to_string(),
        }
    };
    if !p.code.contains("gleam.visualizer") {
        return Err("this file doesn't contain a Gleam visualizer".into());
    }
    if p.code.len() > 2_000_000 {
        return Err("this visualizer is too big".into());
    }
    p.id = safe_id(if p.id.is_empty() { &p.name } else { &p.id });
    Ok(p)
}

pub fn install(p: &VizPlugin) -> Result<VizPlugin, String> {
    let path = dir().join(format!("{}.gleamviz", p.id));
    std::fs::write(
        &path,
        serde_json::to_string_pretty(p).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let mut out = p.clone();
    out.code.clear();
    Ok(out)
}

pub fn installed() -> Vec<VizPlugin> {
    let mut out: Vec<VizPlugin> = std::fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "gleamviz"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| serde_json::from_str::<VizPlugin>(&t).ok())
        .map(|mut p| {
            p.code.clear();
            p
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

pub fn code(id: &str) -> Option<String> {
    let t = std::fs::read_to_string(dir().join(format!("{}.gleamviz", safe_id(id)))).ok()?;
    serde_json::from_str::<VizPlugin>(&t).ok().map(|p| p.code)
}

pub fn remove(id: &str) {
    let _ = std::fs::remove_file(dir().join(format!("{}.gleamviz", safe_id(id))));
}

// ------------------------------------------------------------ MilkDrop

/// MilkDrop presets (.milk) live in their own folder; the "MilkDrop"
/// visualizer cycles through them and the ones built in.
fn milk_dir() -> PathBuf {
    let d = dir().join("milkdrop");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn is_milk(text: &str) -> bool {
    let t = &text[..text.len().min(4000)].to_lowercase();
    t.contains("[preset00]") || (t.contains("per_frame_") && t.contains("fdecay"))
}

fn milk_name(s: &str) -> String {
    let n: String = s
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .take(120)
        .collect();
    let n = n.trim().trim_end_matches(".milk").trim().to_string();
    if n.is_empty() {
        "preset".into()
    } else {
        n
    }
}

pub fn install_milk(name: &str, text: &str) -> Result<VizPlugin, String> {
    if !is_milk(text) {
        return Err("this isn't a MilkDrop preset".into());
    }
    if text.len() > 1_000_000 {
        return Err("this preset is too big".into());
    }
    let name = milk_name(name);
    std::fs::write(milk_dir().join(format!("{name}.milk")), text).map_err(|e| e.to_string())?;
    Ok(VizPlugin {
        format: "milkdrop/1".into(),
        id: "milkdrop".into(),
        name,
        ..Default::default()
    })
}

pub fn milk_presets() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(milk_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("milk"))
        })
        .filter_map(|e| {
            e.path()
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .collect();
    v.sort_by_key(|a| a.to_lowercase());
    v
}

pub fn milk_text(name: &str) -> Option<String> {
    std::fs::read_to_string(milk_dir().join(format!("{}.milk", milk_name(name)))).ok()
}

pub fn milk_remove(name: &str) {
    let _ = std::fs::remove_file(milk_dir().join(format!("{}.milk", milk_name(name))));
}

pub fn gallery(net: &crate::online::Net) -> Result<Vec<GalleryItem>, String> {
    let url = std::env::var("GLEAM_VIZ_GALLERY").unwrap_or_else(|_| GALLERY.into());
    let raw = if let Some(path) = url.strip_prefix("file://") {
        std::fs::read(path).map_err(|e| e.to_string())?
    } else {
        net.bytes(&url)
            .map_err(|e| format!("couldn't load the gallery: {e}"))?
    };
    let mut list: Vec<GalleryItem> = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    let have: Vec<String> = installed().into_iter().map(|p| p.id).collect();
    for it in &mut list {
        it.installed = have.contains(&safe_id(&it.id));
        // relative links are relative to the gallery list
        if !it.url.contains("://") {
            if let Some((base, _)) = url.rsplit_once('/') {
                it.url = format!("{base}/{}", it.url);
            }
        }
    }
    Ok(list)
}

pub fn download(net: &crate::online::Net, url: &str) -> Result<VizPlugin, String> {
    if url.to_lowercase().ends_with(".milk") {
        let bytes = net
            .bytes(url)
            .map_err(|e| format!("couldn't download the preset: {e}"))?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let name = urlencoding::decode(url.rsplit('/').next().unwrap_or("preset"))
            .map(|s| s.into_owned())
            .unwrap_or_else(|_| "preset".into());
        return install_milk(&name, &text);
    }
    let raw = if let Some(path) = url.strip_prefix("file://") {
        std::fs::read(path).map_err(|e| e.to_string())?
    } else {
        net.bytes(url)?
    };
    let text = String::from_utf8(raw).map_err(|_| "not a text file".to_string())?;
    let p = parse(&text, "Visualizer")?;
    install(&p)
}
