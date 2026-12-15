//! Burning playlists to CD and DVD:
//!
//! - Audio CD: up to 80 minutes, plays in any CD player. Songs are written
//!   as CD audio (16-bit, 44.1 kHz).
//! - MP3 CD / DVD: a data disc of MP3s in Artist/Album folders with a
//!   playlist, for MP3 car stereos and players (about 150 songs on a CD,
//!   over 1,000 on a DVD).
//! - Data disc: the song files as they are, for backup.
//!
//! The burning itself is done by the system's own tools: drutil on a Mac,
//! IMAPI on Windows, wodim/growisofs on Linux.

use crate::db::Track;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Serialize, serde::Deserialize, Clone, Debug, Default)]
pub struct Drive {
    pub id: String,
    pub name: String,
    /// "none", "CD-R", "CD-RW", "DVD-R", "DVD+R", "DVD-RW", "BD-R"...
    pub media: String,
    pub blank: bool,
    /// room on the disc
    pub free_bytes: u64,
    pub free_secs: f64,
    pub note: String,
}

pub const CD_SECS: f64 = 80.0 * 60.0;
pub const CD_BYTES: u64 = 700 * 1024 * 1024;
pub const DVD_BYTES: u64 = 4_700_000_000;

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))
}

/// "79:57:73" (minutes:seconds:frames) -> seconds
fn msf(s: &str) -> Option<f64> {
    let p: Vec<f64> = s.trim().split(':').filter_map(|x| x.trim().parse().ok()).collect();
    (p.len() == 3).then(|| p[0] * 60.0 + p[1] + p[2] / 75.0)
}

/// Reads macOS's `drutil status`.
pub fn parse_drutil(text: &str) -> Option<Drive> {
    if !text.contains("Vendor") && !text.contains("Type:") && !text.contains("No Media") {
        return None;
    }
    let mut d = Drive { id: "1".into(), media: "none".into(), ..Default::default() };
    let lines: Vec<&str> = text.lines().collect();
    // "Vendor Product Rev" is a heading; the drive's name is the line under it
    if let Some(i) = lines.iter().position(|l| l.trim_start().starts_with("Vendor")) {
        if let Some(n) = lines.get(i + 1) {
            d.name = n.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }
    for line in &lines {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("Type:") {
            d.media = rest.split_whitespace().next().unwrap_or("").to_string();
        }
        if l.starts_with("Writability:") {
            d.blank = l.contains("blank");
        }
        if let Some(rest) = l.strip_prefix("Space Free:") {
            // "79:57:73  blocks:   359848 /  736.96MB /  702.82MiB"
            let mut it = rest.split("blocks:");
            if let Some(t) = it.next().and_then(msf) {
                d.free_secs = t;
            }
            if let Some(b) = it.next() {
                if let Some(n) = b.split('/').next().and_then(|x| x.trim().parse::<u64>().ok()) {
                    d.free_bytes = n * 2048;
                }
            }
        }
    }
    if text.contains("No Media Inserted") || text.contains("No Media") {
        d.media = "none".into();
    }
    if d.name.is_empty() {
        d.name = "Disc drive".into();
    }
    Some(d)
}

pub fn drives() -> Vec<Drive> {
    #[cfg(target_os = "macos")]
    {
        if let Some(t) = run("drutil", &["status"]) {
            return parse_drutil(&t).into_iter().collect();
        }
        Vec::new()
    }
    #[cfg(target_os = "linux")]
    {
        let mut out = Vec::new();
        for dev in ["/dev/sr0", "/dev/sr1", "/dev/cdrom"] {
            if Path::new(dev).exists() && !out.iter().any(|d: &Drive| d.id == dev) {
                let info = run("wodim", &[&format!("dev={dev}"), "-atip"]).unwrap_or_default();
                let blank = info.contains("Disk Is erasable") || info.contains("blank") || info.contains("ATIP info");
                out.push(Drive {
                    id: dev.into(),
                    name: format!("Disc drive ({dev})"),
                    media: if info.contains("No disk") || info.is_empty() { "none".into() } else { "disc".into() },
                    blank,
                    free_bytes: 0,
                    free_secs: 0.0,
                    note: if info.is_empty() { "Install wodim and growisofs to burn on Linux.".into() } else { String::new() },
                });
            }
        }
        out
    }
    #[cfg(target_os = "windows")]
    {
        let script = r#"$m = New-Object -ComObject IMAPI2.MsftDiscMaster2
foreach ($id in $m) {
  $r = New-Object -ComObject IMAPI2.MsftDiscRecorder2; $r.InitializeDiscRecorder($id)
  $f = New-Object -ComObject IMAPI2.MsftDiscFormat2Data; $f.Recorder = $r
  $media = 'none'; $free = 0; $blank = $false
  try { $media = [string]$f.CurrentPhysicalMediaType; $free = [int64]$f.FreeSectorsOnMedia * 2048; $blank = $f.MediaHeuristicallyBlank } catch {}
  Write-Output ($id + '|' + $r.VendorId.Trim() + ' ' + $r.ProductId.Trim() + '|' + $media + '|' + $free + '|' + $blank)
}"#;
        let t = run("powershell", &["-NoProfile", "-Command", script]).unwrap_or_default();
        t.lines()
            .filter_map(|l| {
                let p: Vec<&str> = l.trim().split('|').collect();
                (p.len() == 5).then(|| Drive {
                    id: p[0].into(),
                    name: p[1].into(),
                    // IMAPI media type numbers: 2-3 CD-R/RW... keep the number readable
                    media: match p[2] {
                        "0" | "" => "none".into(),
                        "2" | "3" => "CD-R".into(),
                        "4" => "CD-RW".into(),
                        "5" | "6" | "7" | "8" | "9" | "10" | "11" | "12" | "13" | "14" => "DVD".into(),
                        x => format!("disc ({x})"),
                    },
                    free_bytes: p[3].parse().unwrap_or(0),
                    free_secs: 0.0,
                    blank: p[4].eq_ignore_ascii_case("true"),
                    note: String::new(),
                })
            })
            .collect()
    }
}

/// What a burn holds and whether it fits.
#[derive(Serialize, Clone, Debug, Default)]
pub struct Fit {
    pub songs: usize,
    pub secs: f64,
    pub bytes: u64,
    pub capacity_secs: f64,
    pub capacity_bytes: u64,
    /// how many songs (from the start) fit
    pub fits: usize,
}

pub fn fit(kind: &str, songs: &[Track], drive: Option<&Drive>) -> Fit {
    let dvd = drive.map(|d| d.media.to_uppercase().contains("DVD")).unwrap_or(false);
    let cap_bytes = drive.map(|d| d.free_bytes).filter(|b| *b > 0).unwrap_or(if dvd { DVD_BYTES } else { CD_BYTES });
    let cap_secs = drive.map(|d| d.free_secs).filter(|s| *s > 0.0).unwrap_or(CD_SECS);
    let size = |t: &Track| -> u64 {
        match kind {
            "mp3" => (t.duration * 256.0 * 1000.0 / 8.0) as u64 + 40_000,
            _ => t.size.max(0) as u64,
        }
    };
    let mut f = Fit { songs: songs.len(), capacity_secs: cap_secs, capacity_bytes: cap_bytes, ..Default::default() };
    for t in songs {
        f.secs += t.duration + if kind == "audio" { 2.0 } else { 0.0 };
        f.bytes += size(t);
        let ok = if kind == "audio" { f.secs <= cap_secs } else { f.bytes <= cap_bytes };
        if ok {
            f.fits += 1;
        }
    }
    f
}

fn safe(s: &str) -> String {
    let t: String = s.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).collect();
    let t: String = t.trim().chars().take(60).collect();
    if t.is_empty() { "Untitled".into() } else { t }
}

/// Puts the songs in a folder, ready for the burner.
pub fn stage(kind: &str, songs: &[Track], dir: &Path, report: &dyn Fn(usize, &str)) -> Result<Vec<PathBuf>, String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut m3u = String::from("#EXTM3U\n");
    for (i, t) in songs.iter().enumerate() {
        report(i, &t.title);
        let src = Path::new(&t.path);
        match kind {
            "audio" => {
                // CD audio: 16-bit, 44.1 kHz, stereo
                let f = dir.join(format!("{:02} {}.wav", i + 1, safe(&t.title)));
                crate::convert::to_cd_wav(src, &f)?;
                out.push(f);
            }
            _ => {
                let artist = if t.album_artist.is_empty() { crate::library::primary_artist(&t.artist) } else { t.album_artist.clone() };
                let folder = dir.join(safe(&artist)).join(safe(if t.album.is_empty() { "Unknown Album" } else { &t.album }));
                std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
                let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                let file = if kind == "mp3" && ext != "mp3" {
                    let made = crate::convert::convert(src, &folder, &crate::convert::Target { format: "mp3".into(), kbps: 256 })?;
                    let named = folder.join(format!("{:02} {}.mp3", i + 1, safe(&t.title)));
                    std::fs::rename(&made, &named).map_err(|e| e.to_string())?;
                    named
                } else {
                    let named = folder.join(format!("{:02} {}.{ext}", i + 1, safe(&t.title)));
                    std::fs::copy(src, &named).map_err(|e| e.to_string())?;
                    named
                };
                let rel = file.strip_prefix(dir).unwrap_or(&file).to_string_lossy().replace('\\', "/");
                m3u += &format!("#EXTINF:{},{} - {}\n{}\n", t.duration.round() as i64, t.artist, t.title, rel);
                out.push(file);
            }
        }
    }
    if kind != "audio" {
        let _ = std::fs::write(dir.join("Playlist.m3u"), m3u);
    }
    Ok(out)
}

/// Burns the staged folder. `name` labels a data disc.
pub fn burn(kind: &str, dir: &Path, drive: &Drive, name: &str, line: &dyn Fn(&str)) -> Result<(), String> {
    let label: String = safe(name).chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ' || *c == '_').take(30).collect();
    let label = if label.trim().is_empty() { "GLEAM".to_string() } else { label };
    let _ = &label;
    let status = |mut c: Command| -> Result<(), String> {
        use std::io::{BufRead, BufReader};
        let mut child = c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().map_err(|e| format!("couldn't start the burner: {e}"))?;
        if let Some(out) = child.stdout.take() {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                line(&l);
            }
        }
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            use std::io::Read;
            let _ = e.read_to_string(&mut err);
        }
        let ok = child.wait().map(|s| s.success()).unwrap_or(false);
        if ok { Ok(()) } else { Err(if err.trim().is_empty() { "the disc couldn't be burned".into() } else { err.trim().lines().last().unwrap_or("").to_string() }) }
    };
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("drutil");
        c.arg("burn");
        if kind == "audio" {
            c.arg("-audio");
        }
        c.arg(dir);
        let _ = drive;
        return status(c);
    }
    #[cfg(target_os = "linux")]
    {
        if kind == "audio" {
            let mut c = Command::new("wodim");
            c.args(["-v", "-dao", "-audio", "-pad", &format!("dev={}", drive.id)]);
            let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
            files.sort();
            c.args(files);
            return status(c);
        }
        let mut c = Command::new("growisofs");
        c.args(["-Z", &drive.id, "-J", "-R", "-V", &label]).arg(dir);
        return status(c);
    }
    #[cfg(target_os = "windows")]
    {
        let d = dir.to_string_lossy().replace('\'', "''");
        let script = if kind == "audio" {
            format!(
                r#"Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices; using System.Runtime.InteropServices.ComTypes;
public static class S {{ [DllImport("shlwapi.dll", CharSet=CharSet.Unicode, PreserveSig=false)] public static extern IStream SHCreateStreamOnFileEx(string f, uint m, uint a, bool c, IStream t); }}
"@
$r = New-Object -ComObject IMAPI2.MsftDiscRecorder2; $r.InitializeDiscRecorder('{id}')
$t = New-Object -ComObject IMAPI2.MsftDiscFormat2TrackAtOnce; $t.Recorder = $r; $t.ClientName = 'Gleam'
$t.PrepareMedia()
Get-ChildItem '{d}' -Filter *.wav | Sort-Object Name | ForEach-Object {{ Write-Output ('Writing ' + $_.Name); $s = [S]::SHCreateStreamOnFileEx($_.FullName, 0, 0, $false, $null); $s.Seek(44, 0, [IntPtr]::Zero); $t.AddAudioTrack($s) }}
$t.ReleaseMedia(); Write-Output 'Done'"#,
                id = drive.id
            )
        } else {
            format!(
                r#"$r = New-Object -ComObject IMAPI2.MsftDiscRecorder2; $r.InitializeDiscRecorder('{id}')
$f = New-Object -ComObject IMAPI2.MsftDiscFormat2Data; $f.Recorder = $r; $f.ClientName = 'Gleam'
$fs = New-Object -ComObject IMAPI2FS.MsftFileSystemImage; $fs.ChooseImageDefaults($r); $fs.VolumeName = '{label}'
$fs.Root.AddTree('{d}', $false)
$img = $fs.CreateResultImage(); Write-Output 'Writing'; $f.Write($img.ImageStream); Write-Output 'Done'"#,
                id = drive.id
            )
        };
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", &script]);
        return status(c);
    }
    #[allow(unreachable_code)]
    Err("Burning isn't available on this computer.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_drive_and_what_fits() {
        let blank = "Vendor   Product           Rev\n MATSHITA DVD-R   UJ-8A8    HB11\n\n           Type: CD-R               Name: /dev/disk4\n       Sessions: 0                  Tracks: 0\n   Overwritable:   00:00:00         blocks:        0 /   0.00MB /   0.00MiB\n     Space Free:   79:57:73         blocks:   359848 / 736.96MB / 702.82MiB\n      Space Used:   00:00:00         blocks:        0 /   0.00MB /   0.00MiB\n    Writability:   appendable, blank, overwritable\n";
        let d = parse_drutil(blank).unwrap();
        assert_eq!(d.media, "CD-R");
        assert!(d.blank);
        assert!((d.free_secs - (79.0 * 60.0 + 57.0 + 73.0 / 75.0)).abs() < 0.01);
        assert_eq!(d.free_bytes, 359848 * 2048);
        assert!(d.name.contains("MATSHITA"));
        let none = parse_drutil("Vendor   Product           Rev\n MATSHITA DVD-R   UJ-8A8    HB11\n\n           Type: No Media Inserted\n").unwrap();
        assert_eq!(none.media, "none");
        let t = |secs: f64| Track { duration: secs, size: 8_000_000, ..Default::default() };
        let songs: Vec<Track> = (0..25).map(|_| t(240.0)).collect();
        let f = fit("audio", &songs, Some(&d));
        // 4-minute songs with 2-second gaps: 19 fit in 80 minutes
        assert_eq!(f.fits, 19);
        let f = fit("mp3", &songs, Some(&d));
        assert_eq!(f.fits, 25);
    }

    #[test]
    fn stages_an_audio_cd() {
        let dir = std::env::temp_dir().join("gleam-burn-test");
        let _ = std::fs::create_dir_all(&dir);
        let src = dir.join("in.wav");
        // 48 kHz mono in: CD audio out
        let x: Vec<f32> = (0..48000).map(|i| (i as f32 * 0.02).sin() * 0.5).collect();
        crate::convert::write_wav_for_tests(&src, &x, 48000, 1).unwrap();
        let t = Track { title: "Tone: A/B".into(), path: src.to_string_lossy().into(), duration: 1.0, ..Default::default() };
        let files = stage("audio", &[t], &dir.join("stage"), &|_, _| {}).unwrap();
        assert_eq!(files[0].file_name().unwrap().to_string_lossy(), "01 Tone_ A_B.wav");
        let b = std::fs::read(&files[0]).unwrap();
        assert_eq!(&b[22..24], &2u16.to_le_bytes()); // stereo
        assert_eq!(&b[24..28], &44100u32.to_le_bytes());
        assert_eq!(&b[34..36], &16u16.to_le_bytes());
        // one second at 44.1 kHz, 4 bytes a frame
        assert!(((b.len() - 44) as i64 - 176400).abs() < 400, "{}", b.len());
    }
}
