//! Get Info: finds an album on MusicBrainz (by name, by song, or by sound
//! with AcoustID), pairs its songs with the files, and writes the results
//! into the files: tags, a front cover Encore can show, and lyrics.

use crate::db::{self, Track, MISSING_ALBUM};
use crate::online::{self, Net, ReleaseCandidate, ReleaseInfo, ReleaseTrack};
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub year: i64,
    pub track: i64,
    pub track_total: i64,
    pub disc: i64,
    pub disc_total: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Row {
    pub track_id: i64,
    pub file: String,
    pub current: Tags,
    /// None: no song on the album fits this file
    pub new: Option<Tags>,
    pub recording_id: String,
    pub release_track_id: String,
    pub fit: f32,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Proposal {
    pub candidates: Vec<ReleaseCandidate>,
    pub release: Option<ReleaseInfo>,
    pub rows: Vec<Row>,
    /// small preview of the cover (data: URL)
    pub cover: Option<String>,
    /// safe to apply without asking
    pub confident: bool,
    pub message: String,
}

fn current_tags(t: &Track) -> Tags {
    Tags {
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: if t.missing & MISSING_ALBUM != 0 { String::new() } else { t.album.clone() },
        album_artist: t.album_artist.clone(),
        genre: t.genre.clone(),
        year: t.year,
        track: t.track,
        disc: t.disc,
        ..Default::default()
    }
}

// --------------------------------------------------------------- matching

/// Lower case, no punctuation, no "(feat. ...)" or "[Remastered]" parts,
/// no leading track number: what's left of a title for comparing.
pub fn norm(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.to_lowercase().chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            '&' => out.push_str(" and "),
            c if c.is_alphanumeric() => out.push(c),
            _ => out.push(' '),
        }
    }
    let mut words: Vec<&str> = out.split_whitespace().collect();
    // "01 song", "1 song" from file names
    if words.len() > 1 && words[0].chars().all(|c| c.is_ascii_digit()) && words[0].len() <= 3 {
        words.remove(0);
    }
    if let Some(p) = words.iter().position(|w| *w == "feat" || *w == "ft" || *w == "featuring") {
        words.truncate(p);
    }
    words.join(" ")
}

/// 0..1 similarity (1 - normalised edit distance).
pub fn similar(a: &str, b: &str) -> f32 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    1.0 - prev[b.len()] as f32 / a.len().max(b.len()) as f32
}

/// A track number from a file name like "07 Song.mp3" or "Track 07.mp3".
fn number_from_name(path: &str) -> i64 {
    let stem = Path::new(path).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let stem = stem.trim_start_matches("track").trim_start_matches(['_', '-', ' ']);
    let digits: String = stem.chars().take_while(|c| c.is_ascii_digit()).collect();
    if (1..=3).contains(&digits.len()) { digits.parse().unwrap_or(0) } else { 0 }
}

/// Pairs each file with a song on the album: best fits first, by title,
/// length and track number. A file AcoustID recognised as a recording on
/// the album always pairs with that song. Returns (release track index,
/// fit) per file.
pub fn pair(files: &[Track], rel: &[ReleaseTrack], heard: &[Vec<String>]) -> Vec<Option<(usize, f32)>> {
    let mut pairs = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let ft = norm(&f.title);
        let fnum = if f.track > 0 { f.track } else { number_from_name(&f.path) };
        for (j, r) in rel.iter().enumerate() {
            if heard.get(i).is_some_and(|h| h.iter().any(|id| *id == r.recording_id)) {
                pairs.push((1.5, i, j));
                continue;
            }
            let title = similar(&ft, &norm(&r.title));
            let dur = if f.duration > 0.0 && r.length > 0.0 {
                1.0 - ((f.duration - r.length).abs() as f32 / 10.0).min(1.0)
            } else {
                0.5
            };
            let num = if fnum > 0 && fnum == r.number && (f.disc <= 1 && r.disc == 1 || f.disc == r.disc) { 1.0 } else { 0.0 };
            pairs.push((0.6 * title + 0.25 * dur + 0.15 * num, i, j));
        }
    }
    pairs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut out = vec![None; files.len()];
    let mut used = vec![false; rel.len()];
    for (score, i, j) in pairs {
        if score < 0.45 || out[i].is_some() || used[j] {
            continue;
        }
        out[i] = Some((j, score.min(1.0)));
        used[j] = true;
    }
    out
}

// ----------------------------------------------------------------- lookup

pub struct LookupInput<'a> {
    pub tracks: Vec<Track>,
    /// a specific edition the person picked from the list
    pub release_id: Option<String>,
    pub acoustid_user_key: &'a str,
    /// fingerprints already taken by DJ analysis, by path
    pub fingerprints: std::collections::HashMap<String, Vec<u32>>,
}

/// Finds the album these songs belong to and proposes new tags for them.
pub fn lookup(net: &Net, inp: LookupInput, cover_cache: &parking_lot::Mutex<std::collections::HashMap<String, Vec<u8>>>) -> Result<Proposal, String> {
    let tracks = &inp.tracks;
    if tracks.is_empty() {
        return Err("no songs to look up".into());
    }
    let first = &tracks[0];
    let has_album = tracks.iter().any(|t| t.missing & MISSING_ALBUM == 0);
    let artist = if first.album_artist.is_empty() { first.artist.clone() } else { first.album_artist.clone() };
    let mut candidates: Vec<ReleaseCandidate> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    // recordings AcoustID heard in each file (same order as tracks)
    let mut heard: Vec<Vec<String>> = vec![Vec::new(); tracks.len()];

    if inp.release_id.is_none() {
        if has_album {
            candidates = online::search_releases(net, &first.album, &artist, tracks.len())?;
        }
        let good = |c: &[ReleaseCandidate]| c.first().is_some_and(|b| b.score >= 85);
        if !good(&candidates) && !first.title.is_empty() {
            for c in online::search_by_song(net, &first.title, &first.artist, first.duration).unwrap_or_default() {
                if !candidates.iter().any(|x| x.id == c.id) {
                    candidates.push(c);
                }
            }
            candidates.sort_by(|a, b| b.score.cmp(&a.score));
        }
        if !good(&candidates) {
            // recognise the songs by their sound
            let mut songs = Vec::new();
            let mut which = Vec::new();
            for (i, t) in tracks.iter().enumerate().take(12) {
                let raw = match inp.fingerprints.get(&t.path) {
                    Some(fp) if !fp.is_empty() => fp.clone(),
                    _ => match crate::dj::decode_mono(Path::new(&t.path)) {
                        Ok(y) => crate::dj::fingerprint(&y),
                        Err(_) => continue,
                    },
                };
                if !raw.is_empty() {
                    songs.push((crate::dj::encode_fingerprint(&raw), t.duration));
                    which.push(i);
                }
            }
            match online::acoustid_releases(net, inp.acoustid_user_key, &songs) {
                Ok((found, per_song)) => {
                    for (k, recs) in per_song.into_iter().enumerate() {
                        if let Some(&i) = which.get(k) {
                            heard[i] = recs;
                        }
                    }
                    for c in found {
                        if !candidates.iter().any(|x| x.id == c.id) {
                            candidates.push(c);
                        }
                    }
                    candidates.sort_by(|a, b| b.score.cmp(&a.score));
                }
                Err(e) => notes.push(format!("Couldn't recognise the songs by sound: {e}.")),
            }
        }
        if candidates.is_empty() {
            return Ok(Proposal {
                message: if notes.is_empty() { "No match on MusicBrainz.".into() } else { notes.join(" ") },
                rows: tracks.iter().map(|t| Row { track_id: t.id, file: file_name(&t.path), current: current_tags(t), ..Default::default() }).collect(),
                ..Default::default()
            });
        }
    }
    let rid = inp.release_id.clone().unwrap_or_else(|| candidates[0].id.clone());
    let rel = online::release_info(net, &rid)?;
    if candidates.is_empty() {
        candidates.push(ReleaseCandidate { id: rel.id.clone(), title: rel.title.clone(), artist: rel.artist.clone(), date: rel.date.clone(), score: 100, ..Default::default() });
    }

    let pairs = pair(tracks, &rel.tracks, &heard);
    let disc_total = rel.discs;
    let rows: Vec<Row> = tracks
        .iter()
        .zip(&pairs)
        .map(|(t, p)| {
            let mut row = Row { track_id: t.id, file: file_name(&t.path), current: current_tags(t), ..Default::default() };
            if let Some((j, fit)) = p {
                let r = &rel.tracks[*j];
                row.new = Some(Tags {
                    title: r.title.clone(),
                    artist: r.artist.clone(),
                    album: rel.title.clone(),
                    album_artist: rel.artist.clone(),
                    genre: if rel.genre.is_empty() { t.genre.clone() } else { rel.genre.clone() },
                    year: if rel.year > 0 { rel.year } else { t.year },
                    track: r.number,
                    track_total: r.disc_tracks,
                    disc: r.disc,
                    disc_total,
                });
                row.recording_id = r.recording_id.clone();
                row.release_track_id = r.track_id.clone();
                row.fit = *fit;
            }
            row
        })
        .collect();

    let cover = {
        let mut cache = cover_cache.lock();
        if !cache.contains_key(&rel.id) {
            drop(cache);
            let got = online::front_cover(net, &rel.id, &rel.group_id).and_then(|raw| crate::art::to_baseline_jpeg(&raw, 500));
            cache = cover_cache.lock();
            cache.insert(rel.id.clone(), got.unwrap_or_default());
        }
        cache.get(&rel.id).filter(|b| !b.is_empty()).and_then(|b| thumb(b, 240))
    };

    let matched = rows.iter().filter(|r| r.new.is_some()).count();
    let avg_fit = rows.iter().map(|r| r.fit).sum::<f32>() / rows.len().max(1) as f32;
    let best = candidates.iter().find(|c| c.id == rel.id).map(|c| c.score).unwrap_or(0);
    // Never "sure" when the match would rename songs that already have real
    // titles, or change a real artist, to something quite different: that
    // calls for a person to look first.
    let renames = tracks.iter().zip(&rows).any(|(t, r)| {
        let Some(n) = &r.new else { return false };
        let title_real = t.missing & crate::db::MISSING_TITLE == 0;
        let artist_real = t.missing & crate::db::MISSING_ARTIST == 0 && t.artist != "Unknown Artist";
        (title_real && similar(&norm(&t.title), &norm(&n.title)) < 0.6)
            || (artist_real && similar(&norm(&t.artist), &norm(&n.artist)) < 0.5)
    });
    if renames {
        notes.push("This would rename songs or change the artist, so check it first.".into());
    }
    let confident = matched == rows.len() && avg_fit >= 0.8 && !renames && (best >= 90 || inp.release_id.is_some());
    if matched < rows.len() {
        notes.push(format!("{} of {} songs didn't match a song on this album.", rows.len() - matched, rows.len()));
    }
    Ok(Proposal { candidates, release: Some(rel), rows, cover, confident, message: notes.join(" ") })
}

fn thumb(jpeg: &[u8], size: u32) -> Option<String> {
    use base64::Engine;
    let img = image::load_from_memory(jpeg).ok()?.thumbnail(size, size);
    let mut out = std::io::Cursor::new(Vec::new());
    img.to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
    Some(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner())))
}

fn file_name(p: &str) -> String {
    Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

// ------------------------------------------------------------------ apply

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ApplyOptions {
    pub info: bool,
    pub artwork: bool,
    pub lyrics: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct ApplyReport {
    pub updated: usize,
    pub covers: usize,
    pub lyrics: usize,
    pub errors: Vec<String>,
}

/// Writes tags into one file. `None` fields are left as they are.
pub fn write_tags(
    path: &Path,
    tags: Option<&Tags>,
    ids: Option<(&str, &str, &ReleaseInfo)>,
    cover_jpeg: Option<&[u8]>,
    plain_lyrics: Option<&str>,
    dj: Option<(f64, &str)>,
) -> Result<(), String> {
    let _ = crate::tagedit::flac_make_room(path);
    let mut tagged = Probe::open(path).and_then(|p| p.read()).map_err(|e| e.to_string())?;
    let tt = tagged.primary_tag_type();
    if tagged.tag(tt).is_none() {
        // keep what the file's other tags say (a WAV's RIFF INFO, say)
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
    if let Some(t) = tags {
        if !t.title.is_empty() {
            tag.set_title(t.title.clone());
        }
        if !t.artist.is_empty() {
            tag.set_artist(t.artist.clone());
        }
        if !t.album.is_empty() {
            tag.set_album(t.album.clone());
        }
        if !t.album_artist.is_empty() {
            tag.insert_text(ItemKey::AlbumArtist, t.album_artist.clone());
        }
        if !t.genre.is_empty() {
            tag.set_genre(t.genre.clone());
        }
        if t.year > 0 {
            tag.set_year(t.year as u32);
        }
        if t.track > 0 {
            tag.set_track(t.track as u32);
        }
        if t.track_total > 0 {
            tag.set_track_total(t.track_total as u32);
        }
        if t.disc > 0 {
            tag.set_disk(t.disc as u32);
        }
        if t.disc_total > 0 {
            tag.set_disk_total(t.disc_total as u32);
        }
    }
    if let Some((rec, trk, rel)) = ids {
        for (k, v) in [
            (ItemKey::MusicBrainzRecordingId, rec),
            (ItemKey::MusicBrainzTrackId, trk),
            (ItemKey::MusicBrainzReleaseId, rel.id.as_str()),
            (ItemKey::MusicBrainzReleaseGroupId, rel.group_id.as_str()),
            (ItemKey::MusicBrainzReleaseArtistId, rel.artist_id.as_str()),
        ] {
            if !v.is_empty() {
                tag.insert_text(k, v.to_string());
            }
        }
    }
    if let Some(jpeg) = cover_jpeg {
        tag.remove_picture_type(PictureType::CoverFront);
        tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(MimeType::Jpeg), None, jpeg.to_vec()));
    }
    if let Some(l) = plain_lyrics {
        tag.insert_text(ItemKey::Lyrics, l.to_string());
    }
    if let Some((bpm, key)) = dj {
        tag.insert_text(ItemKey::Bpm, format!("{}", bpm.round() as i64));
        if !key.is_empty() {
            tag.insert_text(ItemKey::InitialKey, crate::dj::key_name(key));
        }
    }
    if tt == lofty::tag::TagType::Id3v2 {
        // MP3s: the generic tag drops the MusicBrainz recording ID, so save
        // an ID3v2 tag with it added as a UFID frame.
        use lofty::id3::v2::{Frame, Id3v2Tag, UniqueFileIdentifierFrame};
        let mut id3: Id3v2Tag = tag.clone().into();
        if let Some((rec, _, _)) = ids.filter(|(r, _, _)| !r.is_empty()) {
            // MusicBrainz keeps the recording ID in a UFID frame on MP3s
            id3.insert(Frame::UniqueFileIdentifier(UniqueFileIdentifierFrame::new(
                "http://musicbrainz.org".to_string(),
                rec.as_bytes().to_vec(),
            )));
        }
        return id3.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string());
    }
    tagged.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

/// Writes an approved proposal into the files.
pub fn apply(net: &Net, db: &parking_lot::Mutex<rusqlite::Connection>, rows: &[Row], rel: &ReleaseInfo, cover: Option<&[u8]>, opts: &ApplyOptions) -> ApplyReport {
    let mut rep = ApplyReport::default();
    let mut folders_done = std::collections::HashSet::new();
    for row in rows {
        let Some(new) = &row.new else { continue };
        let Some(track) = db::get_track(&db.lock(), row.track_id) else { continue };
        let path = Path::new(&track.path);

        let mut plain = None;
        if opts.lyrics {
            if let Some(l) = online::lyrics(net, &new.title, &new.artist, &new.album, track.duration) {
                if !l.synced.is_empty() {
                    // Encore reads timed lyrics from Song.lrc next to Song.mp3
                    let lrc = path.with_extension("lrc");
                    if !lrc.exists() {
                        let head = format!("[ar:{}]\n[al:{}]\n[ti:{}]\n", new.artist, new.album, new.title);
                        if std::fs::write(&lrc, head + &l.synced).is_ok() {
                            rep.lyrics += 1;
                        }
                    }
                }
                if !l.plain.is_empty() {
                    plain = Some(l.plain);
                    if l.synced.is_empty() {
                        rep.lyrics += 1;
                    }
                }
            }
        }
        let art = if opts.artwork { cover } else { None };
        let res = write_tags(
            path,
            opts.info.then_some(new),
            opts.info.then_some((row.recording_id.as_str(), row.release_track_id.as_str(), rel)),
            art,
            plain.as_deref(),
            None,
        );
        match res {
            Ok(()) => {
                rep.updated += 1;
                if art.is_some() {
                    rep.covers += 1;
                }
            }
            Err(e) => rep.errors.push(format!("{}: {e}", row.file)),
        }
        // a cover.jpg beside the songs, for players that look for one
        if let (Some(jpeg), Some(dir)) = (art, path.parent()) {
            if folders_done.insert(dir.to_path_buf()) && !crate::art::has_folder_image(path) {
                let _ = std::fs::write(dir.join("cover.jpg"), jpeg);
            }
        }
        refresh(db, path);
    }
    rep
}

/// Re-reads a file Gleam just changed into the library.
pub fn refresh(db: &parking_lot::Mutex<rusqlite::Connection>, path: &Path) {
    let t = crate::library::read_track(path);
    let mtime = crate::library::mtime_of(path);
    let conn = db.lock();
    let _ = db::upsert(&conn, &t, mtime);
}

/// The MusicBrainz recording ID saved in a song's tags, if any.
pub fn recording_id_of(path: &str) -> Option<String> {
    use lofty::prelude::*;
    let f = lofty::read_from_path(path).ok()?;
    for t in f.tags() {
        if let Some(v) = t.get_string(&lofty::tag::ItemKey::MusicBrainzRecordingId) {
            if v.len() >= 32 {
                return Some(v.to_string());
            }
        }
    }
    None
}
