# Gleam Media Player

**By Seventh.** Your music library, with Encore sync.
© 1980–2008 Seventh. Gleam and Encore are fictional brands.

## Status

Stage 1 (this build):

- **Library:** like iTunes Media, Gleam keeps your music in its own folder (`Music/Gleam/Gleam Media`). Click Add Music or drag songs onto the window, and they are copied in and sorted by artist and album. In Settings you can switch to watching folders where they are instead.
- **Playback:** MP3, AAC/M4A, Apple Lossless, FLAC, Ogg Vorbis, WAV and AIFF.
- **Views:** album-grouped list, album grid, Home, Now Playing, and the Now Playing List.
- **Visualizers:** Bars, Wave and Sunrays.
- **Ratings and play counts.**
- **Skins:** Classic White (default) and SunMetal.

Coming next:

1. Get Info: MusicBrainz, AcoustID, Cover Art Archive, LRCLIB.
2. Encore sync and DJ prep.
3. Virtual Encore.

## Download

Every push to `main` builds Gleam for Mac, Windows and Linux. To download a build:

1. Open the **Actions** tab.
2. Open the latest **Build Gleam** run.
3. Download **Gleam-mac**, **Gleam-windows** or **Gleam-linux** from the Artifacts section.

The builds aren't signed by Apple or Microsoft, so the first launch needs one extra step:

- **Mac:** open the `.dmg` and drag Gleam to Applications. The first time, right-click Gleam, choose **Open**, then **Open** again. If macOS says the app "is damaged", run `xattr -cr "/Applications/Gleam Media Player.app"` in Terminal, then open it again.
- **Windows:** if SmartScreen appears, choose **More info**, then **Run anyway**.
- **Linux:** make the `.AppImage` executable and run it, or install the `.deb`.

## Building yourself

You need Node 20+, Rust, and on Linux the WebKitGTK and ALSA development packages. Then run:

```sh
npm install
npx tauri build
```

## Layout

- `ui/` — the interface (HTML, CSS, JavaScript): the Classic White and SunMetal skins, plus the visualizers.
- `src-tauri/src/` — the engine (Rust):
  - `library.rs` — scans and watches music folders, reads tags, and runs organize mode.
  - `db.rs` — the library database (SQLite).
  - `player.rs` — playback and the play queue.
  - `viz.rs` — spectrum and waveform data for the visualizers.
  - `art.rs` — album artwork, from embedded pictures or cover images in the folder.

Gleam is free software under the GNU GPL v2 or later, like Encore and Rockbox.
