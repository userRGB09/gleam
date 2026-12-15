//! Gleam settings, saved as JSON in the user's config folder.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Settings format. 0 = first release, 2 = Gleam Media folder default.
    /// A file without it is from the first release, so it must read as 0.
    #[serde(default = "first_release")]
    pub version: u32,
    /// Folders Gleam reads music from.
    pub folders: Vec<String>,
    /// "organize" (default): Gleam only reads its Gleam Media folder, and music
    /// you add is copied into it as Artist/Album/, like iTunes Media.
    /// "watch": leave files where they are and watch the folders.
    pub mode: String,
    pub organize_folder: String,
    /// "classic" (Classic White, default) or "sunmetal".
    pub skin: String,
    /// "bars", "wave" or "sunrays".
    pub visualizer: String,
    pub volume: f32,
    /// The person's own AcoustID key (free at acoustid.org), which AcoustID
    /// requires next to Gleam's from 2027.
    pub acoustid_user_key: String,
    /// lyrics found while playing are saved as .lrc next to the song
    pub save_lyrics: bool,
    /// seconds of crossfade between songs outside DJ (0 = gapless)
    pub crossfade: f32,
    /// the visualizer last used: "bars", "wave", "sunrays" or "plugin:<id>"
    pub show_lyrics: bool,
    /// Encore DJ: the computer voice it speaks with ("" = system default)
    pub dj_voice: String,
    /// how much the DJ talks: "often", "sometimes" or "never"
    pub dj_talk: String,
    /// Encore DJ host: "encore", "nova", "sage" or "static"
    pub dj_host: String,
    /// what Encore Sync copies: {"all": true} or {"all": false, "playlists": [ids]}
    pub sync: serde_json::Value,
    /// effects on the music and on the DJ's voice
    pub song_fx: crate::fx::FxSettings,
    pub voice_fx: crate::fx::FxSettings,
    /// the look: Classic White, SunMetal, or a custom theme
    pub theme: serde_json::Value,
    pub custom_themes: Vec<serde_json::Value>,
    /// USB players' sync settings, by name
    pub players: serde_json::Value,
    /// look for music videos for songs you add, and offer three to pick from
    pub find_videos: bool,
    /// songs added from this time on (unix seconds) are looked for; set the
    /// first time, so a whole existing library isn't searched at once
    pub videos_since: i64,
    /// how Encore DJ mixes: "smooth" (long blends), "balanced" or "quick"
    pub dj_feel: String,
    /// optional free tokens that add more credits (Discogs search, Genius)
    pub discogs_token: String,
    pub genius_token: String,
}

pub const VERSION: u32 = 2;

fn first_release() -> u32 {
    0
}

fn music_dir() -> PathBuf {
    dirs::audio_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Music")))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// ~/Music/Gleam/Gleam Media
pub fn gleam_media_dir() -> PathBuf {
    music_dir().join("Gleam").join("Gleam Media")
}

impl Default for Settings {
    fn default() -> Self {
        let media = gleam_media_dir().to_string_lossy().into_owned();
        Settings {
            version: VERSION,
            folders: vec![media.clone()],
            mode: "organize".into(),
            organize_folder: media,
            acoustid_user_key: String::new(),
            save_lyrics: true,
            crossfade: 0.0,
            show_lyrics: true,
            dj_voice: String::new(),
            dj_talk: "sometimes".into(),
            dj_host: "encore".into(),
            sync: serde_json::json!({ "all": true }),
            song_fx: Default::default(),
            voice_fx: crate::fx::preset("Announcer"),
            theme: serde_json::Value::Null,
            custom_themes: Vec::new(),
            dj_feel: "balanced".into(),
            find_videos: true,
            players: serde_json::json!({}),
            videos_since: 0,
            discogs_token: String::new(),
            genius_token: String::new(),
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
        let mut s: Settings = std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if s.version < VERSION {
            // The first release watched the whole Music folder. Anyone still on
            // that untouched default moves to the Gleam Media folder; choices
            // people made themselves are kept.
            let old_default = vec![music_dir().to_string_lossy().into_owned()];
            if s.mode == "watch" && s.folders == old_default {
                let d = Settings::default();
                s.folders = d.folders;
                s.mode = d.mode;
                s.organize_folder = d.organize_folder;
            }
            s.version = VERSION;
            let _ = s.save();
        }
        if s.mode == "organize" {
            let _ = std::fs::create_dir_all(&s.organize_folder);
        }
        s
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let tmp = settings_path().with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, settings_path())?;
        Ok(())
    }
}
