# Gleam Media Player

**By Seventh.** Your music library, with Encore sync.
© 1980–2008 Seventh. Gleam and Encore are fictional brands.

## Status

Stage 1 (this build):

- **Library:** like iTunes Media, Gleam keeps your music in its own folder (`Music/Gleam/Gleam Media`). Click Add Music or drag songs onto the window, and they are copied in and sorted by artist and album. In Settings you can switch to watching folders where they are instead.
- **Playback:** MP3, AAC/M4A, Apple Lossless, FLAC, Ogg Vorbis, WAV and AIFF.
- **Views:** album-grouped list, album grid, Home, Now Playing, and the Now Playing List.
- **Visualizers:** Bars, Wave, Sunrays, MilkDrop, and Gleam's own takes on the classic Windows Media Player styles: Alchemy, Bars & Waves, Ambience and Battery.
- **Ratings and play counts.**
- **Skins:** Classic White (default) and SunMetal.
- **Theme Designer** (Settings → Look): make your own SunMetal, or a light Aero-style glass theme. You can set hue, saturation, brightness, contrast, luminosity, accent and glow. You can add sunrays, or frosted glass with transparency and blur. On macOS and Windows 11 the window itself can turn to real glass, so the desktop shows through. Themes you make are saved.
- **Playlists:** create, rename, delete, drag songs in or reorder them, and use Smart playlists built from rules (genre, year, rating, plays, BPM, key, energy, added or last played). Smart playlists can start from templates.
- **Mix (DJ transitions on your own playlists):** open a playlist, choose Edit Mix, and pick any gap between two songs.
  - The editor shows both songs' waveforms and beat grids. You can set the blend to 2, 4, 8 or 16 bars, and drag where each song goes out or comes in (it snaps to bars).
  - Choose a preset (Smooth, Fade, Rise, Filter, Echo Out, Bass Swap, Cut) or Custom: volume curves, lows, mids and highs, low-pass and high-pass. Preview plays the transition.
  - **Smart Reorder** puts the songs in an order where tempo and key flow.
  - BPM and Camelot key are shown next to each song. Blends are beatmatched only while they play; keys are never changed.
- **Effects:** for the music and for the DJ's voice. A 5-band EQ, echo, reverb, chorus, flanger, robot, telephone, lo-fi, drive, stereo width and voice pitch, with presets.

- **Get Info and Look Up** (right-click a song or album): finds the album on MusicBrainz, or recognizes untagged songs by their sound with AcoustID. You check the changes before they're saved. Also adds the front cover from Cover Art Archive (saved as a JPEG that Encore can display) and timed lyrics from LRCLIB (saved as `.lrc` files for Sing on Encore).
- **Fix Missing Info**: looks up every album that's missing its cover, year or genre. Sure matches are saved right away; the rest wait in Needs Review. Gleam never renames songs in a batch without asking.
- **Duplicates**: finds songs that are in the library more than once (same recording, same audio, or identical files) and keeps the best copy. The extras go to the Trash, never straight to deletion.
- **Encore DJ prep** (Sync tab): works out each song's tempo, beat grid, key (Camelot), energy and mix points, then writes `/.rockbox/encore/analysis.txt` to a connected Encore. It uses the same format and cache as Gleam Prep.

- **Now Playing:**
  - Synced lyrics: from the song's `.lrc` file, or found on LRCLIB while it plays. Tap a line to jump to it.
  - Full Screen: visualizer, big karaoke lyrics, and controls that hide while you watch.
- **Add-on visualizers:** download them from the gallery (`visualizers/` in this repo), or add your own `.gleamviz` or `.js` file. They run in a sandbox. See `visualizers/README.md`.
- **MilkDrop:** plays `.milk` presets with butterchurn (WebGL 2). It comes with a pack of presets; add your own `.milk` files from More Visualizers → Add from File. Windows Media Player visualization plug-ins are Windows DLLs that only run inside WMP, so Gleam can't load them.
- **Sing:** turn the singer down, change the key, slow it down or speed it up.
  - The singer is removed by an AI model (MDX-Net Kim Vocal 2, from the Ultimate Vocal Remover project), run by ONNX Runtime.
  - On Apple silicon it runs through Core ML (Neural Engine and GPU); elsewhere it runs on the CPU.
  - The model is a one-time download of about 80 MB, and separated vocals are cached.
  - Until the AI is ready, or on computers that can't run it (Intel Macs), a mid/side filter takes over.
  - Key and speed changes use Signalsmith Stretch.
- **Encore DJ on the computer:**
  - A personal radio stream that rotates through Heavy Rotation, Forgotten Favorites, New for You, and genre runs or what's fresh. It picks from your plays, ratings and skips.
  - **Switch It Up** changes the vibe right away. Suggested prompts appear as pills, built from your library and what's playing.
  - Requests by text or by voice: "something chill", "90s", "more like this", an artist or a genre. Spoken requests are turned into text on your computer by Whisper (tiny, English), a one-time download of about 125 MB. Nothing you say leaves your computer.
  - Four hosts with their own way of talking, voice and voice effect: Encore, Nova, Sage and Static. You can turn commentary on or off.
  - Steering: Skip, Not This, Less Like This, More Like This, and Pick Something Else for Up Next. Each song says why it was picked. The session history lets you play a song again.
  - Mixes beatmatched and in key. It picks a transition that suits the move (a rise when the energy lifts, an echo-out when keys clash).
  - What it doesn't do: it never changes a song's key, and tempo changes last only for a blend. Sing's Key and Speed are off while the DJ plays.
  - Everything runs on your computer.
- **1.0.4140, the big update:**
  - Version numbers (1.0.XXXX), **Check for Updates**, real menus (Mac menu bar, or under the title bar), the **mini player**, a **desktop widget**, **album art themes**, and live icons that move with the music.
  - **Stems Pro:** split a song into vocals, bass, the drum kit (kick, snare, toms, hi-hats, cymbals) and everything else, and turn each up, down or off while it plays. Vocals, drums and bass are AI (MDX-Net); the kit is split by sound.
  - **Karaoke scoring**, **Practice mode** (A–B loop, slow down, mute your part, live chords), **song credits**, **recording your mixes**, and **Sleep & Wake**.
  - **Search by sound** ("rainy night synth"), **song radio**, the **Mood Map**, **Albumgaze**, **Gleam Rewind**, **lyric cards**, and **quality badges**.
  - **Music videos:** a 2007-style watch page, videos in Now Playing that blend in Encore DJ (Video DJ), canvas loops, and YouTube links.
  - **Encore Sync** (music, covers, lyrics), **Virtual Encore**, and the **converter** (MP3, FLAC, WAV, AIFF; AAC and Apple Lossless on a Mac).
  - **Gleam Messenger:** profiles for Gleamers with a Best Friend star, a feed, guestbooks, DMs with emoji, nudges and games, listening parties, shared DJ sets and Gleam Charts. Plus the **Marketplace** for independent artists. See `docs/ONLINE-SETUP.md` to set up the server.
- **Crossfade** between songs (Settings), up to 12 seconds.

Coming next:

1. Copying music, covers and lyrics to Encore (Sync).
2. Virtual Encore.
3. A converter, in the spirit of XLD and fre:ac.

### Online services

Gleam names itself (`GleamMediaPlayer/<version> ( https://github.com/userRGB09/gleam )`) on every request, and sends MusicBrainz at most one request per second, as MusicBrainz asks.

- **Built-in AcoustID key:** Gleam's own key comes from the `ACOUSTID_KEY` repository secret when GitHub builds the app. It is never stored in the code.
- **Your own AcoustID key:** from 2027, AcoustID also asks each person for their own free key. Enter yours in Settings → Online.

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
