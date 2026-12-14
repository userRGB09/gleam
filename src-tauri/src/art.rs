//! Album artwork: embedded pictures first, then image files in the folder.

use base64::Engine;
use lofty::prelude::*;
use lofty::probe::Probe;
use std::path::Path;

const FOLDER_NAMES: &[&str] = &["cover", "folder", "front", "album", "artwork"];

fn embedded(path: &Path) -> Option<Vec<u8>> {
    let tagged = Probe::open(path).ok()?.read().ok()?;
    for tag in tagged.tags() {
        if let Some(p) = tag
            .pictures()
            .iter()
            .find(|p| p.pic_type() == lofty::picture::PictureType::CoverFront)
            .or_else(|| tag.pictures().first())
        {
            return Some(p.data().to_vec());
        }
    }
    None
}

fn folder_image(path: &Path) -> Option<Vec<u8>> {
    let dir = path.parent()?;
    let entries: Vec<_> = std::fs::read_dir(dir).ok()?.filter_map(Result::ok).collect();
    for want in FOLDER_NAMES {
        for e in &entries {
            let p = e.path();
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            if stem == *want && matches!(ext.as_str(), "jpg" | "jpeg" | "png") {
                return std::fs::read(p).ok();
            }
        }
    }
    None
}

/// Whether the song's folder has a cover image file.
pub fn has_folder_image(path: &Path) -> bool {
    let Some(dir) = path.parent() else { return false };
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    rd.filter_map(Result::ok).any(|e| {
        let p = e.path();
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        FOLDER_NAMES.contains(&stem.as_str()) && matches!(ext.as_str(), "jpg" | "jpeg" | "png")
    })
}

/// Re-encodes any image as a baseline (not progressive) JPEG no larger than
/// `max` pixels: the only kind of JPEG Encore's decoder can show.
pub fn to_baseline_jpeg(raw: &[u8], max: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory(raw).ok()?;
    let img = if img.width() > max || img.height() > max { img.resize(max, max, image::imageops::FilterType::Lanczos3) } else { img };
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
    enc.encode_image(&img.to_rgb8()).ok()?;
    Some(out)
}

/// Artwork for a song as a `data:` URL, scaled to fit `size` pixels.
pub fn artwork_data_url(path: &Path, size: u32) -> Option<String> {
    let raw = embedded(path).or_else(|| folder_image(path))?;
    let img = image::load_from_memory(&raw).ok()?;
    let img = if img.width() > size || img.height() > size {
        img.thumbnail(size, size)
    } else {
        img
    };
    let mut out = std::io::Cursor::new(Vec::new());
    img.to_rgb8()
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    ))
}

/// The cover's original bytes: embedded, else an image in the folder.
pub fn raw_cover(path: &Path) -> Option<Vec<u8>> {
    embedded(path).or_else(|| folder_image(path))
}
