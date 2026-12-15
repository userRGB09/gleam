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
    // tests keep their files apart
    let base = std::env::var("GLEAM_DATA_DIR_TEST").map(PathBuf::from).unwrap_or_else(|_| crate::settings::data_dir());
    let d = base.join("visualizers");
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

/// Butterchurn presets: MilkDrop presets already converted to JSON.
pub fn is_butterchurn(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with('{') && t[..t.len().min(20000)].contains("\"baseVals\"")
}

pub fn install_butterchurn(name: &str, text: &str) -> Result<VizPlugin, String> {
    if !is_butterchurn(text) {
        return Err("this isn't a Butterchurn preset".into());
    }
    serde_json::from_str::<serde_json::Value>(text).map_err(|e| format!("this preset is damaged ({e})"))?;
    if text.len() > 1_000_000 {
        return Err("this preset is too big".into());
    }
    let name = milk_name(name.trim_end_matches(".json"));
    std::fs::write(milk_dir().join(format!("{name}.json")), text).map_err(|e| e.to_string())?;
    Ok(VizPlugin { format: "milkdrop/1".into(), id: "milkdrop".into(), name, ..Default::default() })
}

// ------------------------------------------------------------ shaders

/// Shader visualizers (.frag / .glsl): Shadertoy-style `mainImage`, or a
/// plain fragment shader with `main` (GLSL Sandbox style).
fn shader_dir() -> PathBuf {
    let d = dir().join("shaders");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn is_shader(text: &str) -> bool {
    let t = &text[..text.len().min(200_000)];
    (t.contains("mainImage") || t.contains("void main")) && (t.contains("vec4") || t.contains("gl_FragColor")) && !t.contains("[preset00]")
}

pub fn install_shader(name: &str, text: &str) -> Result<VizPlugin, String> {
    if !is_shader(text) {
        return Err("this isn't a fragment shader (it needs mainImage or main)".into());
    }
    if text.len() > 256_000 {
        return Err("this shader is too big".into());
    }
    let name = milk_name(name.trim_end_matches(".frag").trim_end_matches(".glsl"));
    std::fs::write(shader_dir().join(format!("{name}.frag")), text).map_err(|e| e.to_string())?;
    Ok(VizPlugin { format: "shader/1".into(), id: "shaders".into(), name, ..Default::default() })
}

pub fn shaders() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(shader_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("frag")))
        .filter_map(|e| e.path().file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    v.sort_by_key(|a| a.to_lowercase());
    v
}

pub fn shader_text(name: &str) -> Option<String> {
    std::fs::read_to_string(shader_dir().join(format!("{}.frag", milk_name(name)))).ok()
}

pub fn shader_remove(name: &str) {
    let _ = std::fs::remove_file(shader_dir().join(format!("{}.frag", milk_name(name))));
}

/// What a pack added.
#[derive(Clone, Debug, Serialize, Default)]
pub struct PackResult {
    pub milk: usize,
    pub shaders: usize,
    pub plugins: Vec<VizPlugin>,
    pub skipped: usize,
}

/// Installs one visualizer file of any kind Gleam knows.
pub fn install_any(name: &str, text: &str, lower_name: &str) -> Result<VizPlugin, String> {
    if lower_name.ends_with(".milk") || is_milk(text) {
        install_milk(name, text)
    } else if lower_name.ends_with(".json") || is_butterchurn(text) {
        install_butterchurn(name, text)
    } else if lower_name.ends_with(".frag") || lower_name.ends_with(".glsl") || lower_name.ends_with(".fs") || is_shader(text) {
        install_shader(name, text)
    } else {
        install(&parse(text, name)?)
    }
}

/// Installs every preset in a .zip / .pack of visualizers: MilkDrop
/// (.milk, Butterchurn .json), shaders (.frag, .glsl) and .gleamviz.
pub fn install_pack(path: &std::path::Path) -> Result<PackResult, String> {
    use std::io::Read;
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|_| "this isn't a .zip archive".to_string())?;
    let mut out = PackResult::default();
    let mut total = 0u64;
    for i in 0..z.len().min(5000) {
        let Ok(mut e) = z.by_index(i) else { continue };
        if e.is_dir() {
            continue;
        }
        // only the file's own name is used, never its folders
        let full = e.name().replace('\\', "/");
        let base = full.rsplit('/').next().unwrap_or("").to_string();
        let lower = base.to_lowercase();
        let known = [".milk", ".json", ".frag", ".glsl", ".fs", ".gleamviz"].iter().any(|x| lower.ends_with(x));
        if !known || base.starts_with('.') || full.contains("__MACOSX") {
            out.skipped += 1;
            continue;
        }
        if e.size() > 2_000_000 || total > 300_000_000 {
            out.skipped += 1;
            continue;
        }
        let mut text = String::new();
        if e.by_ref().take(2_000_001).read_to_string(&mut text).is_err() {
            out.skipped += 1;
            continue;
        }
        total += text.len() as u64;
        let stem = base.rsplit_once('.').map(|x| x.0).unwrap_or(&base).to_string();
        match install_any(&stem, &text, &lower) {
            Ok(p) if p.format == "milkdrop/1" => out.milk += 1,
            Ok(p) if p.format == "shader/1" => out.shaders += 1,
            Ok(p) => out.plugins.push(p),
            Err(_) => out.skipped += 1,
        }
    }
    if out.milk + out.shaders + out.plugins.len() == 0 {
        return Err("no visualizers or presets in this pack".into());
    }
    Ok(out)
}

pub fn milk_presets() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(milk_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("milk") || x.eq_ignore_ascii_case("json"))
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
    let n = milk_name(name);
    std::fs::read_to_string(milk_dir().join(format!("{n}.milk"))).or_else(|_| std::fs::read_to_string(milk_dir().join(format!("{n}.json")))).ok()
}

pub fn milk_remove(name: &str) {
    let n = milk_name(name);
    let _ = std::fs::remove_file(milk_dir().join(format!("{n}.milk")));
    let _ = std::fs::remove_file(milk_dir().join(format!("{n}.json")));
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

#[cfg(test)]
mod pack_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn installs_a_pack() {
        let home = std::env::temp_dir().join("gleam-viz-pack-test");
        let _ = std::fs::remove_dir_all(&home);
        std::env::set_var("GLEAM_DATA_DIR_TEST", &home);
        let path = home.with_extension("zip");
        {
            let f = std::fs::File::create(&path).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("pack/Fire.milk", o).unwrap();
            z.write_all(b"[preset00]\nfDecay=0.98\nper_frame_1=wave_r = 0.5;\n").unwrap();
            z.start_file("pack/glow.frag", o).unwrap();
            z.write_all(b"void mainImage(out vec4 c, in vec2 p){ c = vec4(p.x / iResolution.x, 0.0, 0.0, 1.0); }").unwrap();
            z.start_file("pack/conv.json", o).unwrap();
            z.write_all(b"{\"baseVals\": {\"decay\": 0.9}, \"shapes\": []}").unwrap();
            z.start_file("pack/readme.txt", o).unwrap();
            z.write_all(b"hi").unwrap();
            z.start_file("__MACOSX/pack/._Fire.milk", o).unwrap();
            z.write_all(b"junk").unwrap();
            z.finish().unwrap();
        }
        let r = install_pack(&path).unwrap();
        assert_eq!((r.milk, r.shaders, r.skipped), (2, 1, 2), "{r:?}");
        assert!(milk_presets().contains(&"Fire".to_string()));
        assert!(milk_presets().contains(&"conv".to_string()));
        assert!(shaders().contains(&"glow".to_string()));
        assert!(shader_text("glow").unwrap().contains("mainImage"));
    }
}
