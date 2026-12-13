//! Gleam settings, saved as JSON in the user's config folder.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folders Gleam reads music from.
    pub folders: Vec<String>,
    /// "watch": leave files where they are and watch the folders (default).
    /// "organize": copy added music into `organize_folder` as Artist/Album/.
    pub mode: String,
    pub organize_folder: String,
    /// "classic" (Classic White, default) or "sunmetal".
    pub skin: String,
    /// "bars", "wave" or "sunrays".
    pub visualizer: String,
    pub volume: f32,
}

impl Default for Settings {
    fn default() -> Self {
        let music = dirs::audio_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
            .unwrap_or_else(|| PathBuf::from("."));
        Settings {
            folders: vec![music.to_string_lossy().into_owned()],
            mode: "watch".into(),
            organize_folder: music.join("Gleam").to_string_lossy().into_owned(),
            skin: "classic".into(),
            visualizer: "bars".into(),
            volume: 0.8,
        }
    }
}

pub fn data_dir() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(std::env::temp_dir);
    let dir = base.join("Gleam");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let tmp = settings_path().with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, settings_path())?;
        Ok(())
    }
}
