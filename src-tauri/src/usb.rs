//! USB music players and drives: any player that shows up as a disk (old
//! Sansa, Sony Walkman, Zune-style and generic MP3 players, thumb drives).
//! Encore iPods have their own card, so they're left out here.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone, Debug)]
pub struct Player {
    pub root: String,
    pub name: String,
    pub free: u64,
    pub total: u64,
    /// it has a Music folder or a player's own files (not just a drive)
    pub player_like: bool,
}

fn describe(root: PathBuf, name: String) -> Option<Player> {
    if !root.is_dir() || root.join(".rockbox").is_dir() {
        return None;
    }
    let names: Vec<String> = std::fs::read_dir(&root).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
    let player_like = names.iter().any(|n| ["music", "playlists", "podcasts", "audiobooks", "sansa", "walkman", "mp3"].contains(&n.as_str()) || n.ends_with(".dat") && n.contains("db"));
    Some(Player {
        free: fs2::available_space(&root).unwrap_or(0),
        total: fs2::total_space(&root).unwrap_or(0),
        root: root.to_string_lossy().into_owned(),
        name,
        player_like,
    })
}

#[cfg(target_os = "macos")]
fn is_usb_disk(p: &Path) -> bool {
    // disk images (installers) and the Mac's own disks don't count
    let Ok(out) = std::process::Command::new("diskutil").arg("info").arg(p).output() else { return false };
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |k: &str| text.lines().find(|l| l.trim_start().starts_with(k)).map(|l| l.split(':').nth(1).unwrap_or("").trim().to_string()).unwrap_or_default();
    let protocol = field("Protocol");
    let location = field("Device Location");
    protocol != "Disk Image" && (protocol == "USB" || location == "External" || field("Removable Media").contains("Removable"))
}

pub fn list() -> Vec<Player> {
    let mut out = Vec::new();
    #[cfg(target_os = "macos")]
    {
        for e in std::fs::read_dir("/Volumes").into_iter().flatten().flatten() {
            let p = e.path();
            // the startup disk shows up here as a link to /
            if std::fs::read_link(&p).is_ok() || !is_usb_disk(&p) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            out.extend(describe(p, name));
        }
    }
    #[cfg(target_os = "linux")]
    {
        let user = std::env::var("USER").unwrap_or_default();
        for base in [format!("/media/{user}"), format!("/run/media/{user}"), "/media".to_string()] {
            for e in std::fs::read_dir(&base).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() && !out.iter().any(|x: &Player| x.root == p.to_string_lossy()) {
                    let name = e.file_name().to_string_lossy().into_owned();
                    out.extend(describe(p, name));
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        // removable drives (DriveType 2)
        if let Ok(o) = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=2' | ForEach-Object { $_.DeviceID + '|' + $_.VolumeName }"])
            .output()
        {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                let mut it = line.trim().splitn(2, '|');
                let (Some(id), name) = (it.next(), it.next().unwrap_or("")) else { continue };
                if id.is_empty() {
                    continue;
                }
                let root = PathBuf::from(format!("{id}\\"));
                out.extend(describe(root, if name.is_empty() { format!("USB Drive ({id})") } else { name.to_string() }));
            }
        }
    }
    let _ = Path::new("");
    out
}
