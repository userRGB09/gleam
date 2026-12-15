//! Get Info editing: every field iTunes shows (composer, grouping,
//! compilation, BPM, comments, sort names, lyrics) plus covers, written into
//! the music files themselves so the iPod and other apps see them too.
//!
//! Only the fields you changed are written; an empty value clears one.
//! A file holding its info in one kind of tag (a WAV's RIFF INFO, say) keeps
//! all of it when Gleam adds the kind it writes to.

use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, ItemValue, Tag, TagItem};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Clone, Debug, Serialize, Default)]
pub struct Extra {
    pub composer: String,
    pub grouping: String,
    pub compilation: bool,
    pub bpm: String,
    pub comment: String,
    pub sort_title: String,
    pub sort_artist: String,
    pub sort_album: String,
    pub sort_album_artist: String,
    pub lyrics: String,
    pub track_total: u32,
    pub disc_total: u32,
    pub sample_rate: u32,
    pub channels: u8,
    pub bits: u8,
    /// what kind of tag the file keeps its info in
    pub tag_kind: String,
    pub has_art: bool,
}

/// How each field is stored.
fn key_of(field: &str) -> Option<ItemKey> {
    Some(match field {
        "title" => ItemKey::TrackTitle,
        "artist" => ItemKey::TrackArtist,
        "album" => ItemKey::AlbumTitle,
        "album_artist" => ItemKey::AlbumArtist,
        "composer" => ItemKey::Composer,
        "grouping" => ItemKey::ContentGroup,
        "genre" => ItemKey::Genre,
        "compilation" => ItemKey::FlagCompilation,
        "bpm" => ItemKey::IntegerBpm,
        "comment" => ItemKey::Comment,
        "sort_title" => ItemKey::TrackTitleSortOrder,
        "sort_artist" => ItemKey::TrackArtistSortOrder,
        "sort_album" => ItemKey::AlbumTitleSortOrder,
        "sort_album_artist" => ItemKey::AlbumArtistSortOrder,
        "lyrics" => ItemKey::Lyrics,
        _ => return None,
    })
}

fn text(tags: &[&Tag], k: &ItemKey) -> String {
    tags.iter().find_map(|t| t.get_string(k).map(String::from)).unwrap_or_default()
}

pub fn read(path: &Path) -> Extra {
    let Ok(f) = Probe::open(path).and_then(|p| p.read()) else { return Extra::default() };
    let p = f.properties();
    // the primary tag first, then any other the file has
    let mut tags: Vec<&Tag> = Vec::new();
    if let Some(t) = f.primary_tag() {
        tags.push(t);
    }
    for t in f.tags() {
        if !tags.iter().any(|x| x.tag_type() == t.tag_type()) {
            tags.push(t);
        }
    }
    let comp = text(&tags, &ItemKey::FlagCompilation);
    Extra {
        composer: text(&tags, &ItemKey::Composer),
        grouping: text(&tags, &ItemKey::ContentGroup),
        compilation: comp == "1" || comp.eq_ignore_ascii_case("true"),
        bpm: { let b = text(&tags, &ItemKey::IntegerBpm); if b.is_empty() { text(&tags, &ItemKey::Bpm) } else { b } },
        comment: tags.iter().find_map(|t| t.comment().map(|c| c.to_string())).unwrap_or_default(),
        sort_title: text(&tags, &ItemKey::TrackTitleSortOrder),
        sort_artist: text(&tags, &ItemKey::TrackArtistSortOrder),
        sort_album: text(&tags, &ItemKey::AlbumTitleSortOrder),
        sort_album_artist: text(&tags, &ItemKey::AlbumArtistSortOrder),
        lyrics: text(&tags, &ItemKey::Lyrics),
        track_total: tags.iter().find_map(|t| t.track_total()).unwrap_or(0),
        disc_total: tags.iter().find_map(|t| t.disk_total()).unwrap_or(0),
        sample_rate: p.sample_rate().unwrap_or(0),
        channels: p.channels().unwrap_or(0),
        bits: p.bit_depth().unwrap_or(0),
        tag_kind: tags.first().map(|t| format!("{:?}", t.tag_type())).unwrap_or_else(|| "none".into()),
        has_art: tags.iter().any(|t| !t.pictures().is_empty()),
    }
}

pub enum Art {
    Keep,
    Set(Vec<u8>),
    Remove,
}

/// Some encoders write FLAC files with nothing but the stream info, and tag
/// writers then have nowhere to put tags. Adds an empty comment block and
/// some padding so they do.
pub fn flac_make_room(path: &Path) -> std::io::Result<()> {
    let d = std::fs::read(path)?;
    if d.len() < 8 || &d[..4] != b"fLaC" {
        return Ok(());
    }
    let mut i = 4;
    let mut last_at;
    loop {
        if i + 4 > d.len() {
            return Ok(());
        }
        let (h, n) = (d[i], u32::from_be_bytes([0, d[i + 1], d[i + 2], d[i + 3]]) as usize);
        if h & 0x7f == 4 {
            return Ok(()); // already has comments
        }
        last_at = i;
        i += 4 + n;
        if h & 0x80 != 0 {
            break;
        }
    }
    let mut out = Vec::with_capacity(d.len() + 8300);
    out.extend_from_slice(&d[..i]);
    out[last_at] &= 0x7f; // no longer the last block
    let vendor = b"Gleam";
    let mut vc = Vec::new();
    vc.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    vc.extend_from_slice(vendor);
    vc.extend_from_slice(&0u32.to_le_bytes());
    out.push(4);
    out.extend_from_slice(&(vc.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(&vc);
    out.push(0x80 | 1); // padding, last
    out.extend_from_slice(&8192u32.to_be_bytes()[1..]);
    out.extend(std::iter::repeat(0u8).take(8192));
    out.extend_from_slice(&d[i..]);
    let tmp = path.with_extension("gleam-tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(tmp, path)
}

/// Writes the changed fields (and a cover change) into one file.
pub fn write(path: &Path, fields: &HashMap<String, String>, art: &Art) -> Result<(), String> {
    let _ = flac_make_room(path);
    let mut tagged = Probe::open(path).and_then(|p| p.read()).map_err(|e| e.to_string())?;
    let tt = tagged.primary_tag_type();
    if tagged.tag(tt).is_none() {
        // start from what the file's other tags say, so nothing is lost
        let mut fresh = Tag::new(tt);
        if let Some(other) = tagged.first_tag() {
            for item in other.items() {
                fresh.insert(item.clone());
            }
            for pic in other.pictures() {
                fresh.push_picture(pic.clone());
            }
        }
        tagged.insert_tag(fresh);
    }
    let tag = tagged.tag_mut(tt).ok_or("this file can't hold tags")?;
    for (field, value) in fields {
        let v = value.trim();
        let num = || v.parse::<u32>().ok().filter(|n| *n > 0);
        match field.as_str() {
            "year" => match num() {
                Some(y) => tag.set_year(y),
                None => tag.remove_year(),
            },
            "track" => match num() {
                Some(n) => tag.set_track(n),
                None => tag.remove_track(),
            },
            "track_total" => match num() {
                Some(n) => tag.set_track_total(n),
                None => tag.remove_track_total(),
            },
            "disc" => match num() {
                Some(n) => tag.set_disk(n),
                None => tag.remove_disk(),
            },
            "disc_total" => match num() {
                Some(n) => tag.set_disk_total(n),
                None => tag.remove_disk_total(),
            },
            "comment" => {
                if v.is_empty() {
                    tag.remove_comment();
                } else {
                    tag.set_comment(v.to_string());
                }
            }
            "compilation" => {
                if v == "1" || v == "true" {
                    tag.insert(TagItem::new(ItemKey::FlagCompilation, ItemValue::Text("1".into())));
                } else {
                    tag.remove_key(&ItemKey::FlagCompilation);
                }
            }
            "bpm" => {
                // ID3 and MP4 keep a whole number (TBPM, tmpo); Vorbis comments a "BPM" text
                tag.remove_key(&ItemKey::Bpm);
                tag.remove_key(&ItemKey::IntegerBpm);
                if let Some(n) = v.parse::<f64>().ok().filter(|n| *n > 0.0) {
                    let n = (n.round() as u32).to_string();
                    if !tag.insert_text(ItemKey::IntegerBpm, n.clone()) {
                        tag.insert_text(ItemKey::Bpm, n);
                    }
                }
            }
            other => {
                let Some(k) = key_of(other) else { continue };
                if v.is_empty() {
                    tag.remove_key(&k);
                } else {
                    tag.insert_text(k, v.to_string());
                }
            }
        }
    }
    match art {
        Art::Keep => {}
        Art::Set(jpeg) => {
            tag.remove_picture_type(PictureType::CoverFront);
            tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(MimeType::Jpeg), None, jpeg.clone()));
        }
        Art::Remove => {
            while !tag.pictures().is_empty() {
                tag.remove_picture(0);
            }
        }
    }
    tagged.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

/// Any image (JPEG, PNG, WebP, GIF...) as a JPEG cover, at most 1200 px.
pub fn to_cover(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|_| "that isn't an image Gleam can read".to_string())?;
    let img = if img.width() > 1200 || img.height() > 1200 { img.resize(1200, 1200, image::imageops::FilterType::Lanczos3) } else { img };
    let mut out = std::io::Cursor::new(Vec::new());
    img.to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_every_kind_of_file() {
        let dir = std::env::temp_dir().join("gleam-tagedit-test");
        let _ = std::fs::create_dir_all(&dir);
        let src = dir.join("tone.wav");
        let rate = 44100;
        let x: Vec<f32> = (0..rate).flat_map(|i| { let v = (i as f32 * 0.05).sin() * 0.2; [v, v] }).collect();
        crate::convert::write_wav_for_tests(&src, &x, rate as u32, 2).unwrap();
        let mut files = vec![src.clone()];
        for f in ["mp3", "flac"] {
            files.push(crate::convert::convert(&src, &dir.join("out"), &crate::convert::Target { format: f.into(), kbps: 192 }).unwrap());
        }
        let cover = {
            let img = image::RgbImage::from_fn(64, 64, |x, y| image::Rgb([x as u8 * 4, y as u8 * 4, 128]));
            let mut b = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(img).write_to(&mut b, image::ImageFormat::Png).unwrap();
            to_cover(&b.into_inner()).unwrap()
        };
        if dir.join("ff.flac").exists() {
            files.insert(0, dir.join("ff.flac"));
        }
        for f in files {
            let mut m: HashMap<String, String> = HashMap::new();
            for (k, v) in [("title", "Xtal"), ("artist", "Aphex Twin"), ("album", "Selected Ambient Works 85-92"), ("album_artist", "Aphex Twin"), ("composer", "Richard D. James"), ("grouping", "Ambient"), ("genre", "Electronic"), ("year", "1992"), ("track", "1"), ("track_total", "13"), ("disc", "1"), ("disc_total", "2"), ("compilation", "0"), ("bpm", "90"), ("comment", "remastered"), ("sort_artist", "Twin, Aphex")] {
                m.insert(k.into(), v.into());
            }
            write(&f, &m, &Art::Set(cover.clone())).unwrap_or_else(|e| panic!("{f:?}: {e}"));
            // then change just one field: the rest stays
            let mut one = HashMap::new();
            one.insert("comment".to_string(), "edited".to_string());
            write(&f, &one, &Art::Keep).unwrap();
            let t = crate::library::read_track(&f);
            let e = read(&f);
            let name = f.display().to_string();
            assert_eq!((t.title.as_str(), t.artist.as_str(), t.album_artist.as_str()), ("Xtal", "Aphex Twin", "Aphex Twin"), "{name}");
            assert_eq!((t.year, t.track, t.disc), (1992, 1, 1), "{name}");
            assert_eq!((e.composer.as_str(), e.grouping.as_str(), e.bpm.as_str(), e.comment.as_str(), e.sort_artist.as_str()), ("Richard D. James", "Ambient", "90", "edited", "Twin, Aphex"), "{name}");
            assert!(e.has_art, "{name}: cover missing");
            write(&f, &HashMap::new(), &Art::Remove).unwrap();
            assert!(!read(&f).has_art, "{name}: cover not removed");
        }
    }
}
