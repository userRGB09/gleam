//! Encore DJ on the computer: a personal DJ that picks songs from your
//! library, mixes them in time and in key, and talks between them.
//!
//! - Picks from what you play most, rate highest, and skip least, in themed
//!   runs ("on repeat", "throwbacks", "rediscover", "fresh", a genre run).
//! - Mixes: beatmatched blends with a bass swap, using the DJ analysis.
//! - Talks: a host voice (the computer's own text-to-speech) introduces runs
//!   and songs, with the music turned down underneath.
//! - "Switch it up" jumps to a different vibe right away; requests ("something
//!   chill", "90s", "more like this", an artist or a genre) start a new run.
//!
//! Everything runs on your computer: no account, no servers.

use crate::db::{self, Analysis, Track};
use crate::player::{Cmd, MixPlan, Player, QueueItem};
use parking_lot::Mutex;
use rand::Rng;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Default)]
pub struct DjState {
    pub active: bool,
    /// the theme of the current run, e.g. "Throwbacks you loved"
    pub segment: String,
    /// what the DJ last said
    pub caption: String,
    pub up_next: Option<i64>,
    pub voice: bool,
    pub talking: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Theme {
    Repeat,
    Throwback,
    Rediscover,
    Fresh,
    Genre(String),
    Request(Request),
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Request {
    text: String,
    energy: Option<(i64, i64)>,
    decade: Option<(i64, i64)>,
    genres: Vec<String>,
    artists: Vec<String>,
    like: Option<i64>,
    unplayed: bool,
    favorites: bool,
    faster: bool,
    slower: bool,
}

struct Segment {
    theme: Theme,
    /// short title for the screen ("Throwbacks")
    title: String,
    /// how the DJ says it ("some throwbacks you loved")
    say: String,
    left: usize,
}

pub struct Dj {
    pub state: Mutex<DjState>,
    inner: Mutex<Inner>,
    /// one DJ action at a time: starting, planning after a song starts,
    /// switching. Song-start events can arrive while starting is still
    /// planning, which would otherwise plan twice.
    op: Mutex<()>,
}

#[derive(Default)]
struct Inner {
    active: bool,
    segment: Option<Segment>,
    played: Vec<i64>,
    /// what's queued after the current song
    next: Option<i64>,
    /// a line to say when `next` starts
    say_next: Option<String>,
    songs_since_talk: usize,
    last_theme: Option<String>,
    voice_name: String,
    talk: String,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn camelot(k: &str) -> Option<(i32, bool)> {
    let (n, l) = k.split_at(k.len().checked_sub(1)?);
    Some((n.parse().ok()?, l == "B"))
}

/// 0 = same key, 1 = neighbour, 2 = energy-boost move, 9 = clash
fn key_distance(a: &str, b: &str) -> i32 {
    let (Some((na, ma)), Some((nb, mb))) = (camelot(a), camelot(b)) else { return 5 };
    let d = ((na - nb).rem_euclid(12)).min((nb - na).rem_euclid(12));
    match (d, ma == mb) {
        (0, true) => 0,
        (0, false) | (1, true) => 1,
        (2, true) => 2,
        _ => 9,
    }
}

/// Tempo ratio to bring b to a's tempo, allowing half/double time.
fn tempo_ratio(a: f64, b: f64) -> Option<f64> {
    if a <= 0.0 || b <= 0.0 {
        return None;
    }
    [b, b * 2.0, b / 2.0].iter().map(|bb| a / bb).find(|r| (r - 1.0).abs() <= 0.08)
}

impl Dj {
    pub fn new() -> Arc<Dj> {
        Arc::new(Dj {
            state: Mutex::new(DjState::default()),
            inner: Mutex::new(Inner { talk: "sometimes".into(), ..Default::default() }),
            op: Mutex::new(()),
        })
    }

    pub fn set_voice(&self, voice: &str, talk: &str) {
        let mut i = self.inner.lock();
        i.voice_name = voice.to_string();
        i.talk = talk.to_string();
    }

    pub fn active(&self) -> bool {
        self.inner.lock().active
    }

    // ------------------------------------------------------------ picking

    fn taste(tracks: &[Track]) -> (HashMap<String, f64>, HashMap<String, f64>) {
        let mut artist: HashMap<String, f64> = HashMap::new();
        let mut genre: HashMap<String, f64> = HashMap::new();
        for t in tracks {
            let w = (t.plays as f64).ln_1p() + t.rating as f64 * 0.6 - t.skips as f64 * 0.4;
            if w > 0.0 {
                *artist.entry(t.artist.to_lowercase()).or_default() += w;
                if !t.genre.is_empty() {
                    *genre.entry(t.genre.to_lowercase()).or_default() += w;
                }
            }
        }
        (artist, genre)
    }

    fn fits(theme: &Theme, t: &Track, a: Option<&Analysis>, taste_artist: &HashMap<String, f64>, cur: Option<&Track>) -> bool {
        Self::fits_at(theme, t, a, taste_artist, cur, false)
    }

    /// `loose`: a mood in a request is a preference, not a rule.
    fn fits_at(theme: &Theme, t: &Track, a: Option<&Analysis>, taste_artist: &HashMap<String, f64>, cur: Option<&Track>, loose: bool) -> bool {
        let year_now = 1970 + now() / 31_557_600;
        match theme {
            Theme::Repeat => t.plays >= 3 || t.rating >= 4,
            Theme::Throwback => (t.plays >= 2 && now() - t.last_played > 30 * 86400) || (t.year > 0 && t.year <= year_now - 10 && (t.plays > 0 || t.rating >= 3)),
            Theme::Rediscover => t.plays <= 1 && taste_artist.get(&t.artist.to_lowercase()).copied().unwrap_or(0.0) > 1.0,
            Theme::Fresh => now() - t.added < 60 * 86400,
            Theme::Genre(g) => t.genre.to_lowercase() == *g,
            Theme::Request(r) => {
                let named = !r.genres.is_empty() || !r.artists.is_empty();
                if let (Some((lo, hi)), false) = (r.energy, named || loose) {
                    match a {
                        Some(a) if a.energy >= lo && a.energy <= hi => {}
                        _ => return false,
                    }
                }
                if let Some((y0, y1)) = r.decade {
                    if t.year < y0 || t.year > y1 {
                        return false;
                    }
                }
                if !r.genres.is_empty() && !r.genres.iter().any(|g| t.genre.to_lowercase().contains(g)) {
                    return false;
                }
                if !r.artists.is_empty() && !r.artists.iter().any(|x| t.artist.to_lowercase().contains(x) || t.album_artist.to_lowercase().contains(x)) {
                    return false;
                }
                if r.unplayed && t.plays > 0 {
                    return false;
                }
                if r.favorites && t.plays < 3 && t.rating < 4 {
                    return false;
                }
                if r.like.is_some() {
                    if let Some(c) = cur {
                        let same = t.artist.eq_ignore_ascii_case(&c.artist) || (!t.genre.is_empty() && t.genre.eq_ignore_ascii_case(&c.genre));
                        if !same {
                            return false;
                        }
                    }
                }
                true
            }
        }
    }

    /// The best next song: fits the run, mixes well out of the current song,
    /// suits your taste, and hasn't been played lately.
    fn pick(&self, tracks: &[Track], analysis: &HashMap<String, Analysis>, cur: Option<&Track>, theme: &Theme, played: &HashSet<i64>) -> Option<Track> {
        // 0: everything as asked; 1: songs heard lately (or earlier in this
        // session) are allowed again; 2: a requested mood becomes a preference
        (0..3).find_map(|relax| self.pick_from(tracks, analysis, cur, theme, played, relax))
    }

    fn pick_from(&self, tracks: &[Track], analysis: &HashMap<String, Analysis>, cur: Option<&Track>, theme: &Theme, played: &HashSet<i64>, relax: u8) -> Option<Track> {
        let strict = relax == 0;
        let (artist_w, genre_w) = Self::taste(tracks);
        let cur_a = cur.and_then(|c| analysis.get(&c.path));
        let mut rng = rand::thread_rng();
        let mut best: Option<(f64, &Track)> = None;
        for t in tracks {
            if (strict && played.contains(&t.id)) || Some(t.id) == cur.map(|c| c.id) || t.duration < 60.0 {
                continue;
            }
            if strict && now() - t.last_played < 3 * 3600 {
                continue; // heard it in the last few hours
            }
            let a = analysis.get(&t.path);
            if !Self::fits_at(theme, t, a, &artist_w, cur, relax >= 2) {
                continue;
            }
            let mut s = (t.plays as f64).ln_1p() * 0.8 + t.rating as f64 * 0.5 - t.skips as f64 * 0.7;
            s += artist_w.get(&t.artist.to_lowercase()).copied().unwrap_or(0.0).ln_1p() * 0.6;
            s += genre_w.get(&t.genre.to_lowercase()).copied().unwrap_or(0.0).ln_1p() * 0.3;
            if let (Some(ca), Some(a)) = (cur_a, a) {
                // a smooth mix: compatible key, close tempo, a sensible energy step
                s += match key_distance(&ca.key, &a.key) {
                    0 => 1.6,
                    1 => 1.2,
                    2 => 0.6,
                    _ => -0.8,
                };
                s += if tempo_ratio(ca.bpm, a.bpm).is_some() { 2.0 } else { -1.5 };
                s -= ((a.energy - ca.energy).abs() as f64 / 25.0).min(1.5);
            } else if a.is_some() {
                s += 0.4; // analysed songs mix better
            }
            if let (Theme::Request(r), Some(a)) = (theme, a) {
                if let Some((lo, hi)) = r.energy {
                    // mood as a preference: closer to the asked-for energy wins
                    let mid = (lo + hi) as f64 / 2.0;
                    s -= ((a.energy as f64 - mid).abs() / 15.0).min(2.0);
                }
            }
            if let (Some(c), Theme::Request(r)) = (cur_a, theme) {
                if let Some(a) = a {
                    if r.faster {
                        s += ((a.bpm - c.bpm) / 10.0).clamp(-1.0, 1.5);
                    }
                    if r.slower {
                        s += ((c.bpm - a.bpm) / 10.0).clamp(-1.0, 1.5);
                    }
                }
            }
            if let Some(c) = cur {
                if c.artist.eq_ignore_ascii_case(&t.artist) && !matches!(theme, Theme::Request(_)) {
                    s -= 1.0; // vary the artists
                }
            }
            s += rng.gen_range(0.0..0.9); // keep it fresh
            if best.as_ref().is_none_or(|b| s > b.0) {
                best = Some((s, t));
            }
        }
        best.map(|b| b.1.clone())
    }

    fn new_segment(&self, tracks: &[Track], avoid: Option<&str>) -> Segment {
        let (_, genre_w) = Self::taste(tracks);
        let mut genres: Vec<(f64, String)> = genre_w.into_iter().map(|(g, w)| (w, g)).collect();
        genres.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut rng = rand::thread_rng();
        let mut options: Vec<(Theme, String, String)> = vec![
            (Theme::Repeat, "On Repeat".into(), "songs you've had on repeat".into()),
            (Theme::Throwback, "Throwbacks".into(), "some throwbacks you loved".into()),
            (Theme::Rediscover, "Rediscover".into(), "songs you haven't played much, from artists you like".into()),
            (Theme::Fresh, "Fresh Finds".into(), "what's new in your library".into()),
        ];
        if let Some((_, g)) = genres.get(rng.gen_range(0..genres.len().clamp(1, 4))) {
            let article = if g.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
            options.push((Theme::Genre(g.clone()), format!("{} Run", title_case(g)), format!("{article} {} run", g)));
        }
        // only themes with enough songs, and not the same as last time
        let (artist_w, _) = Self::taste(tracks);
        let mut ok: Vec<(Theme, String, String)> = options
            .into_iter()
            .filter(|(th, title, _)| Some(title.as_str()) != avoid && tracks.iter().filter(|t| Self::fits(th, t, None, &artist_w, None)).take(6).count() >= 5)
            .collect();
        if ok.is_empty() {
            ok.push((Theme::Request(Request::default()), "Your Mix".into(), "a mix from your library".into()));
        }
        let (theme, title, say) = ok.swap_remove(rng.gen_range(0..ok.len()));
        Segment { theme, title, say, left: rng.gen_range(3..=5) }
    }

    // ------------------------------------------------------------ mixing

    fn plan(cur: Option<(&Track, Option<&Analysis>)>, next: &Track, na: Option<&Analysis>) -> MixPlan {
        let mut p = MixPlan { in_at: 0.0, fade: 6.0, ..Default::default() };
        if let Some(a) = na {
            // start at the first downbeat: skips silence before the music
            p.in_at = (a.downbeat as f64 / 1000.0).min(next.duration * 0.25);
            p.bpm_in = a.bpm;
        }
        if let Some((ct, ca)) = cur {
            p.out_at = (ct.duration - 8.0).max(ct.duration * 0.5);
            if let Some(ca) = ca {
                p.bpm_out = ca.bpm;
                let bar = 4.0 * 60.0 / ca.bpm.max(60.0);
                // mix out at the outro cue (on a bar line), over 8 bars
                p.fade = (8.0 * bar).clamp(8.0, 18.0);
                p.out_at = (ca.outro as f64 / 1000.0).min(ct.duration - p.fade - 1.0).max(ct.duration * 0.5);
                if let Some(na) = na {
                    match tempo_ratio(ca.bpm, na.bpm) {
                        Some(r) => {
                            p.bpm_in = ca.bpm / r; // as seen by the player: ratio within 8%
                            p.bass_swap = true;
                            if key_distance(&ca.key, &na.key) >= 9 {
                                p.fade = (4.0 * bar).clamp(5.0, 10.0); // keys clash: keep it short
                            }
                        }
                        None => {
                            // too far apart to beatmatch: a quick, clean blend
                            p.bpm_in = 0.0;
                            p.bpm_out = 0.0;
                            p.fade = 4.0;
                        }
                    }
                } else {
                    p.bpm_out = 0.0;
                    p.fade = 6.0;
                }
            }
        }
        p
    }

    // ------------------------------------------------------------ talking

    fn line_for(&self, i: &Inner, t: &Track, seg_say: Option<&str>, first: bool) -> Option<String> {
        if i.talk == "never" {
            return None;
        }
        let mut rng = rand::thread_rng();
        let year = if t.year > 0 { format!(" from {}", t.year) } else { String::new() };
        let song = format!("{} by {}", t.title, t.artist);
        if first {
            let seg = seg_say.unwrap_or("some music for you");
            return Some(format!("Hey, it's your Encore DJ. Let's start with {seg}. Here's {song}."));
        }
        if let Some(seg) = seg_say {
            let opens = [
                format!("Switching it up: {seg}. Starting with {song}."),
                format!("Okay, new direction: {seg}. Here's {song}{year}."),
                format!("Let's go somewhere else: {seg}, beginning with {song}."),
            ];
            return Some(opens[rng.gen_range(0..opens.len())].clone());
        }
        let often = if i.talk == "often" { 2 } else { 4 };
        if i.songs_since_talk + 1 < often {
            return None;
        }
        let mut lines = vec![format!("This is {song}{year}.")];
        if t.plays >= 10 {
            lines.push(format!("You've played this one {} times. Here's {song}.", t.plays));
        } else if t.plays == 0 {
            lines.push(format!("Something you haven't played yet: {song}."));
        }
        if t.year > 0 && t.year <= 1970 + now() / 31_557_600 - 10 {
            lines.push(format!("Going back to {} with {song}.", t.year));
        }
        if t.rating >= 5 {
            lines.push(format!("One of your five-star songs. {song}."));
        }
        Some(lines[rng.gen_range(0..lines.len())].clone())
    }

    /// Speaks a line: the computer's voice, rendered to audio for the mixer.
    fn render_voice(&self, text: &str) -> Option<Arc<Vec<f32>>> {
        let voice = self.inner.lock().voice_name.clone();
        let out = std::env::temp_dir().join(format!("gleam-dj-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let ok = speak_to_file(text, &voice, &out);
        if !ok {
            return None;
        }
        let (st, rate) = crate::sing::decode_stereo(out.to_str()?).ok().map(|(v, _)| (v, crate::sing::RATE))?;
        let _ = std::fs::remove_file(&out);
        Some(Arc::new(crate::sing::resample_stereo(&st, rate, crate::player::OUT_RATE).iter().map(|s| s * 0.9).collect()))
    }

    // ------------------------------------------------------------ session

    fn snapshot(db: &Mutex<rusqlite::Connection>) -> (Vec<Track>, HashMap<String, Analysis>) {
        let c = db.lock();
        let tracks = db::all_tracks(&c).unwrap_or_default();
        let analysis: HashMap<String, Analysis> = tracks
            .iter()
            .filter_map(|t| db::get_analysis(&c, &t.path, (t.duration * 1000.0) as i64).map(|a| (t.path.clone(), a)))
            .collect();
        (tracks, analysis)
    }

    fn item(t: &Track, mix: Option<MixPlan>) -> QueueItem {
        QueueItem { id: t.id, path: t.path.clone(), duration: t.duration, mix }
    }

    /// Make sure a song has DJ analysis (it takes a second or two).
    fn ensure_analysis(db: &Mutex<rusqlite::Connection>, t: &Track, have: &mut HashMap<String, Analysis>) {
        if have.contains_key(&t.path) {
            return;
        }
        if let Ok((a, fp)) = crate::dj::analyze_file(Path::new(&t.path)) {
            let bytes: Vec<u8> = fp.iter().flat_map(|w| w.to_le_bytes()).collect();
            let _ = db::put_analysis(&db.lock(), &t.path, &a, Some(&bytes));
            have.insert(t.path.clone(), a);
        }
    }

    pub fn start(&self, db: &Mutex<rusqlite::Connection>, player: &Player) -> Result<(), String> {
        let _op = self.op.lock();
        self.start_inner(db, player)
    }

    fn start_inner(&self, db: &Mutex<rusqlite::Connection>, player: &Player) -> Result<(), String> {
        let (tracks, mut analysis) = Self::snapshot(db);
        if tracks.len() < 10 {
            return Err("Encore DJ needs at least 10 songs in your library.".into());
        }
        let seg = self.new_segment(&tracks, None);
        let played = HashSet::new();
        let first = self.pick(&tracks, &analysis, None, &seg.theme, &played).or_else(|| tracks.iter().max_by_key(|t| t.plays).cloned()).ok_or("no songs to play")?;
        Self::ensure_analysis(db, &first, &mut analysis);
        let mut fp = MixPlan::default();
        if let Some(a) = analysis.get(&first.path) {
            fp.in_at = (a.downbeat as f64 / 1000.0).min(first.duration * 0.25);
        }
        {
            let mut i = self.inner.lock();
            *i = Inner { active: true, voice_name: i.voice_name.clone(), talk: i.talk.clone(), ..Default::default() };
            i.played.push(first.id);
            i.last_theme = Some(seg.title.clone());
            let line = self.line_for(&i, &first, Some(&seg.say), true);
            i.segment = Some(seg);
            drop(i);
            let mut st = self.state.lock();
            st.active = true;
            st.segment = self.inner.lock().segment.as_ref().map(|s| s.title.clone()).unwrap_or_default();
            st.caption = line.clone().unwrap_or_default();
            drop(st);
            player.send(Cmd::SetQueue(vec![Self::item(&first, Some(fp))], 0));
            if let Some(l) = line {
                if let Some(clip) = self.render_voice(&l) {
                    player.send(Cmd::Voice(clip));
                }
            }
        }
        self.plan_next(db, player, &first, &tracks, &mut analysis);
        Ok(())
    }

    pub fn stop(&self) {
        self.inner.lock().active = false;
        let mut st = self.state.lock();
        st.active = false;
        st.up_next = None;
        st.caption.clear();
    }

    /// Choose and queue the song after `cur`.
    fn plan_next(&self, db: &Mutex<rusqlite::Connection>, player: &Player, cur: &Track, tracks: &[Track], analysis: &mut HashMap<String, Analysis>) {
        let (theme, seg_change) = {
            let mut i = self.inner.lock();
            if !i.active {
                return;
            }
            let need_new = i.segment.as_ref().is_none_or(|s| s.left == 0);
            if need_new {
                let last = i.last_theme.clone();
                drop(i);
                let seg = self.new_segment(tracks, last.as_deref());
                i = self.inner.lock();
                i.last_theme = Some(seg.title.clone());
                i.segment = Some(seg);
            }
            let s = i.segment.as_mut().unwrap();
            s.left = s.left.saturating_sub(1);
            (s.theme.clone(), if need_new { Some(s.say.clone()) } else { None })
        };
        Self::ensure_analysis(db, cur, analysis);
        let played: HashSet<i64> = self.inner.lock().played.iter().copied().collect();
        let next = self.pick(tracks, analysis, Some(cur), &theme, &played).or_else(|| {
            // nothing fits the run any more: any good mix will do
            self.pick(tracks, analysis, Some(cur), &Theme::Request(Request::default()), &played)
        });
        let Some(next) = next else { return };
        Self::ensure_analysis(db, &next, analysis);
        let plan = Self::plan(Some((cur, analysis.get(&cur.path))), &next, analysis.get(&next.path));
        let line = {
            let i = self.inner.lock();
            self.line_for(&i, &next, seg_change.as_deref(), false)
        };
        {
            let mut i = self.inner.lock();
            i.next = Some(next.id);
            i.say_next = line;
            i.played.push(next.id);
        }
        self.state.lock().up_next = Some(next.id);
        player.send(Cmd::Append(vec![Self::item(&next, Some(plan))]));
    }

    /// A new song started playing (called from the player's events).
    pub fn on_track_started(&self, db: &Mutex<rusqlite::Connection>, player: &Player, id: i64) {
        let _op = self.op.lock();
        if !self.active() {
            return;
        }
        let (tracks, mut analysis) = Self::snapshot(db);
        let Some(cur) = tracks.iter().find(|t| t.id == id).cloned() else { return };
        let say = {
            let mut i = self.inner.lock();
            if i.next.is_some() && i.next != Some(id) {
                // the song after this one is already planned (the first song
                // of a session, or a song the person picked)
                return;
            }
            if i.next != Some(id) {
                None
            } else {
                i.next = None;
                let s = i.say_next.take();
                if s.is_some() {
                    i.songs_since_talk = 0;
                } else {
                    i.songs_since_talk += 1;
                }
                s
            }
        };
        if let Some(line) = say {
            {
                let mut st = self.state.lock();
                st.caption = line.clone();
                st.segment = self.inner.lock().segment.as_ref().map(|s| s.title.clone()).unwrap_or_default();
            }
            if let Some(clip) = self.render_voice(&line) {
                player.send(Cmd::Voice(clip));
            }
        }
        self.plan_next(db, player, &cur, &tracks, &mut analysis);
    }

    /// "Switch it up": a different vibe, now.
    pub fn switch(&self, db: &Mutex<rusqlite::Connection>, player: &Player, current: Option<i64>, req: Option<Request>) -> Result<String, String> {
        let _op = self.op.lock();
        if !self.active() {
            self.start_inner(db, player)?;
            if req.is_none() {
                return Ok(self.state.lock().caption.clone());
            }
        }
        let (tracks, mut analysis) = Self::snapshot(db);
        let cur = current.and_then(|id| tracks.iter().find(|t| t.id == id).cloned());
        let played: HashSet<i64> = self.inner.lock().played.iter().copied().collect();
        let (seg, ack, next) = match req {
            Some(r) => {
                let title = describe(&r);
                let seg = Segment { theme: Theme::Request(r), title: title.clone(), say: title.to_lowercase(), left: 5 };
                let next = self.pick(&tracks, &analysis, cur.as_ref(), &seg.theme, &played).ok_or_else(|| format!("I couldn't find {} in your library.", title.to_lowercase()))?;
                (seg, Some(format!("You got it: {}.", title.to_lowercase())), next)
            }
            None => {
                // a different run; if one has nothing left, try another
                let mut last = self.inner.lock().last_theme.clone();
                let mut found = None;
                for _ in 0..4 {
                    let seg = self.new_segment(&tracks, last.as_deref());
                    if let Some(n) = self.pick(&tracks, &analysis, cur.as_ref(), &seg.theme, &played) {
                        found = Some((seg, n));
                        break;
                    }
                    last = Some(seg.title);
                }
                let (seg, n) = match found {
                    Some(x) => x,
                    None => {
                        let seg = Segment { theme: Theme::Request(Request::default()), title: "Your Mix".into(), say: "a mix from your library".into(), left: 4 };
                        let n = self.pick(&tracks, &analysis, cur.as_ref(), &seg.theme, &played).ok_or("Your library needs more songs for that.")?;
                        (seg, n)
                    }
                };
                (seg, None, n)
            }
        };
        let title = seg.title.clone();
        let say = seg.say.clone();
        Self::ensure_analysis(db, &next, &mut analysis);
        let line = match &ack {
            Some(a) => format!("{a} Here's {} by {}.", next.title, next.artist),
            None => format!("Switching it up: {say}. Here's {} by {}.", next.title, next.artist),
        };
        {
            let mut i = self.inner.lock();
            i.last_theme = Some(title.clone());
            let mut seg = seg;
            seg.left = seg.left.saturating_sub(1);
            i.segment = Some(seg);
            i.next = Some(next.id);
            i.say_next = Some(line.clone());
            i.played.push(next.id);
        }
        {
            let mut st = self.state.lock();
            st.segment = title;
            st.up_next = Some(next.id);
        }
        // replace what was coming, and blend into the new song right away
        let mut plan = Self::plan(None, &next, analysis.get(&next.path));
        plan.fade = 2.5;
        player.send(Cmd::MixNow(Self::item(&next, Some(plan)), 2.5));
        Ok(line)
    }
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Understands simple requests: moods, decades, genres and artists from your
/// library, "more like this", "something new", "my favorites", faster/slower.
pub fn parse_request(text: &str, tracks: &[Track], current: Option<i64>) -> Request {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.split(|c: char| !c.is_alphanumeric()).any(|x| x == *w) || (w.contains(' ') && t.contains(w)));
    let mut r = Request { text: text.trim().to_string(), ..Default::default() };
    if has(&["chill", "calm", "relax", "relaxing", "mellow", "sleep", "study", "quiet", "soft", "sad", "slow"]) {
        r.energy = Some((0, 50));
    }
    if has(&["upbeat", "happy", "hype", "party", "energetic", "energy", "workout", "gym", "dance", "pump", "banger", "bangers", "loud"]) {
        r.energy = Some((55, 100));
    }
    for (words, span) in [
        (&["60s", "sixties"][..], (1960, 1969)),
        (&["70s", "seventies"][..], (1970, 1979)),
        (&["80s", "eighties"][..], (1980, 1989)),
        (&["90s", "nineties"][..], (1990, 1999)),
        (&["2000s", "00s", "noughties"][..], (2000, 2009)),
        (&["2010s", "10s"][..], (2010, 2019)),
        (&["2020s", "20s"][..], (2020, 2029)),
    ] {
        if has(words) {
            r.decade = Some(span);
        }
    }
    if has(&["throwback", "throwbacks", "old", "classic", "classics"]) && r.decade.is_none() {
        r.decade = Some((0, 1970 + now() / 31_557_600 - 10));
    }
    if has(&["more like this", "like this", "similar", "same vibe"]) {
        r.like = current;
    }
    if has(&["new", "discover", "unheard", "never"]) {
        r.unplayed = true;
    }
    if has(&["favorite", "favorites", "favourite", "favourites", "best", "top"]) {
        r.favorites = true;
    }
    r.faster = has(&["faster", "speed up", "harder"]);
    r.slower = has(&["slower", "slow down", "softer"]);
    let mut genres: Vec<String> = tracks.iter().map(|x| x.genre.to_lowercase()).filter(|g| g.len() >= 3).collect();
    genres.sort();
    genres.dedup();
    const MOODS: &[&str] = &["chill", "calm", "relax", "mellow", "sad", "happy", "party", "dance", "workout", "upbeat", "energetic", "hype", "soft", "loud", "slow"];
    for g in genres {
        if t.contains(&g) && !(r.energy.is_some() && MOODS.contains(&g.as_str())) {
            r.genres.push(g);
        }
    }
    let mut artists: Vec<String> = tracks.iter().map(|x| x.artist.to_lowercase()).filter(|a| a.len() >= 3 && a != "unknown artist").collect();
    artists.sort();
    artists.dedup();
    for a in artists {
        if t.contains(&a) {
            r.artists.push(a);
        }
    }
    r
}

fn describe(r: &Request) -> String {
    let mut bits: Vec<String> = Vec::new();
    match r.energy {
        Some((0, _)) => bits.push("something chill".into()),
        Some(_) => bits.push("something upbeat".into()),
        None => {}
    }
    let genres: Vec<&String> = r.genres.iter().filter(|g| !bits.iter().any(|b| b.to_lowercase().contains(g.as_str()))).collect();
    if !genres.is_empty() {
        bits.push(title_case(&genres.iter().map(|g| g.as_str()).collect::<Vec<_>>().join(" and ")));
    }
    if !r.artists.is_empty() {
        bits.push(title_case(&r.artists.join(" and ")));
    }
    if let Some((y0, _)) = r.decade {
        if y0 > 0 {
            bits.push(format!("from the {}s", y0));
        } else {
            bits.push("throwbacks".into());
        }
    }
    if r.like.is_some() {
        bits.push("more like this".into());
    }
    if r.unplayed {
        bits.push("songs you haven't played yet".into());
    }
    if r.favorites {
        bits.push("your favorites".into());
    }
    if r.faster {
        bits.push("picking up the pace".into());
    }
    if r.slower {
        bits.push("slowing it down".into());
    }
    if bits.is_empty() {
        format!("\"{}\"", r.text)
    } else {
        let s = bits.join(", ");
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }
}

// ----------------------------------------------------------- text to speech

/// The computer's built-in voices (macOS `say`, Windows speech, espeak).
pub fn voices() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("say").args(["-v", "?"]).output();
        if let Ok(o) = out {
            return String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| l.contains("en_") || l.contains("en-"))
                .filter_map(|l| l.split("  ").next().map(|n| n.trim().to_string()))
                .filter(|n| !n.is_empty())
                .collect();
        }
    }
    #[cfg(target_os = "windows")]
    {
        let ps = "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).GetInstalledVoices() | % { $_.VoiceInfo.Name }";
        if let Ok(o) = std::process::Command::new("powershell").args(["-NoProfile", "-Command", ps]).output() {
            return String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        }
    }
    Vec::new()
}

fn speak_to_file(text: &str, voice: &str, out: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        let mut c = std::process::Command::new("say");
        if !voice.is_empty() {
            c.args(["-v", voice]);
        }
        c.args(["--file-format=WAVE", "--data-format=LEI16@22050", "-o"]).arg(out).arg(text);
        return c.status().map(|s| s.success()).unwrap_or(false) && out.exists();
    }
    #[cfg(target_os = "windows")]
    {
        let esc = |s: &str| s.replace('\'', "''");
        let pick = if voice.is_empty() { String::new() } else { format!("$s.SelectVoice('{}');", esc(voice)) };
        let ps = format!(
            "Add-Type -AssemblyName System.Speech; $s=New-Object System.Speech.Synthesis.SpeechSynthesizer; {pick} $s.SetOutputToWaveFile('{}'); $s.Speak('{}'); $s.Dispose()",
            esc(&out.to_string_lossy()),
            esc(text)
        );
        return std::process::Command::new("powershell").args(["-NoProfile", "-Command", &ps]).status().map(|s| s.success()).unwrap_or(false) && out.exists();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = voice;
        for bin in ["espeak-ng", "espeak"] {
            if std::process::Command::new(bin).args(["-s", "165", "-w"]).arg(out).arg(text).status().map(|s| s.success()).unwrap_or(false) && out.exists() {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_and_tempos() {
        assert_eq!(key_distance("8A", "8A"), 0);
        assert_eq!(key_distance("8A", "9A"), 1);
        assert_eq!(key_distance("8A", "8B"), 1);
        assert_eq!(key_distance("12A", "1A"), 1);
        assert_eq!(key_distance("8A", "3B"), 9);
        assert!(tempo_ratio(128.0, 126.0).is_some());
        assert!((tempo_ratio(128.0, 64.0).unwrap() - 1.0).abs() < 1e-9);
        assert!(tempo_ratio(128.0, 100.0).is_none());
    }
    #[test]
    fn requests() {
        let t = |artist: &str, genre: &str| Track { artist: artist.into(), genre: genre.into(), ..Default::default() };
        let lib = vec![t("The Lanterns", "Indie Rock"), t("Sola Vey", "Dream Pop")];
        let r = parse_request("play something chill, maybe some dream pop", &lib, None);
        assert_eq!(r.energy, Some((0, 50)));
        assert_eq!(r.genres, vec!["dream pop".to_string()]);
        let r = parse_request("90s bangers", &lib, None);
        assert_eq!(r.decade, Some((1990, 1999)));
        assert_eq!(r.energy, Some((55, 100)));
        let r = parse_request("more The Lanterns", &lib, Some(3));
        assert_eq!(r.artists, vec!["the lanterns".to_string()]);
        assert_eq!(describe(&parse_request("something chill", &lib, None)), "Something chill");
    }
}
