//! Encore DJ mixing one of your playlists: every song read closely (beats,
//! phrases, singing), put in an order that flows (or yours), and mixed song
//! to song with transitions planned for each pair.
//!
//! While it plays, each next transition is planned again with whatever is
//! known by then (Sing's separated vocals make the singing exact), and a
//! song skipped right after a transition counts against that pairing.

use crate::db::{self, Analysis, Track};
use crate::djgrid;
use crate::mixplan::{self, PairSetting};
use crate::player::{Cmd, MixPlan, Player, QueueItem};
use parking_lot::Mutex;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

#[derive(Clone, Debug, Serialize, Default)]
pub struct PlanInfo {
    pub style: String,
    pub why: String,
    pub fade: f64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct MixState {
    pub active: bool,
    pub playlist: i64,
    pub name: String,
    pub ids: Vec<i64>,
    pub index: usize,
    /// plans[i]: how song i is mixed in (plans[0] is empty)
    pub plans: Vec<PlanInfo>,
    pub talk: bool,
}

#[derive(Default)]
struct Inner {
    st: MixState,
    settings: Vec<PairSetting>,
    /// (previous song, this song, when it came in)
    came_in: Option<(i64, i64, Instant)>,
    /// songs to have Sing separate first (the opening ones)
    first: Vec<(i64, String)>,
}

#[derive(Default)]
pub struct MixSession {
    inner: Mutex<Inner>,
}

/// Analysis and close reading for one song (slow the first time).
pub fn prepare(db: &Mutex<Connection>, t: &Track, an: &mut HashMap<String, Analysis>) -> Option<std::sync::Arc<djgrid::Grid>> {
    if !an.contains_key(&t.path) {
        let (a, fp) = crate::dj::analyze_file(Path::new(&t.path)).ok()?;
        let bytes: Vec<u8> = fp.iter().flat_map(|w| w.to_le_bytes()).collect();
        let _ = db::put_analysis(&db.lock(), &t.path, &a, Some(&bytes));
        an.insert(t.path.clone(), a);
    }
    djgrid::ensure(db, &t.path, an.get(&t.path)?)
}

fn find<'a>(tracks: &'a [Track], id: i64) -> Option<&'a Track> {
    tracks.iter().find(|t| t.id == id)
}

impl MixSession {
    pub fn state(&self) -> MixState {
        self.inner.lock().st.clone()
    }

    pub fn active(&self) -> bool {
        self.inner.lock().st.active
    }

    pub fn stop(&self) {
        let mut i = self.inner.lock();
        i.st.active = false;
        i.came_in = None;
    }

    /// Builds the queue for a playlist mix and remembers it.
    #[allow(clippy::too_many_arguments)]
    pub fn start(&self, db: &Mutex<Connection>, tracks: &[Track], an: &HashMap<String, Analysis>, playlist: i64, name: &str, ids: Vec<i64>, settings: Vec<PairSetting>, talk: bool) -> Vec<QueueItem> {
        {
            let c = db.lock();
            for id in &ids {
                if let Some(t) = find(tracks, *id) {
                    let _ = djgrid::load(&c, &t.path);
                }
            }
        }
        let mut q = Vec::new();
        let mut plans = Vec::new();
        for (k, id) in ids.iter().enumerate() {
            let Some(t) = find(tracks, *id) else { continue };
            let mix = if k == 0 {
                None
            } else {
                find(tracks, ids[k - 1]).map(|prev| mixplan::plan(prev, an.get(&prev.path), t, an.get(&t.path), settings.get(k).unwrap_or(&PairSetting::default())))
            };
            plans.push(mix.as_ref().map(|m| PlanInfo { style: m.style.clone(), why: m.why.clone(), fade: m.fade }).unwrap_or_default());
            q.push(QueueItem { id: t.id, path: t.path.clone(), duration: t.duration, mix });
        }
        let mut i = self.inner.lock();
        i.st = MixState { active: true, playlist, name: name.to_string(), ids: q.iter().map(|x| x.id).collect(), index: 0, plans, talk };
        i.first = q.iter().take(3).map(|x| (x.id, x.path.clone())).collect();
        i.settings = settings;
        i.came_in = None;
        q
    }

    /// Has Sing separate the singers of the first songs (exact singing
    /// for the first transitions), when Sing's model is there.
    pub fn warm_up(&self, sing: &crate::sing::Worker) {
        let first = std::mem::take(&mut self.inner.lock().first);
        if crate::sing::info().installed {
            for (id, path) in first {
                if crate::sing::cached(&path).is_none() {
                    sing.request(id, path);
                }
            }
        }
    }

    /// A song started: note the transition into it, and plan the next one
    /// again with everything known now (sharper singing from Sing, say).
    pub fn on_track_started(&self, db: &Mutex<Connection>, player: &Player, sing: &crate::sing::Worker, id: i64) {
        let (index, next_id, set) = {
            let mut i = self.inner.lock();
            if !i.st.active {
                return;
            }
            let Some(index) = i.st.ids.iter().position(|x| *x == id) else {
                // something else is playing now
                i.st.active = false;
                return;
            };
            let prev = index.checked_sub(1).and_then(|k| i.st.ids.get(k)).copied();
            if let Some(p) = prev {
                let style = i.st.plans.get(index).map(|x| x.style.clone()).unwrap_or_default();
                djgrid::note_play(&db.lock(), p, id, &style);
                i.came_in = Some((p, id, Instant::now()));
            }
            i.st.index = index;
            let next = i.st.ids.get(index + 1).copied();
            (index, next, i.settings.get(index + 1).cloned().unwrap_or_default())
        };
        let Some(next_id) = next_id else { return };
        let (cur, nxt) = {
            let c = db.lock();
            (db::get_track(&c, id), db::get_track(&c, next_id))
        };
        let (Some(cur), Some(nxt)) = (cur, nxt) else { return };
        // Sing's vocals for the songs after this one make their singing
        // exact by the time their transitions are planned
        if crate::sing::info().installed {
            let later: Vec<i64> = {
                let i = self.inner.lock();
                i.st.ids.iter().skip(index + 1).take(2).copied().collect()
            };
            for lid in later {
                if let Some(t) = db::get_track(&db.lock(), lid) {
                    if crate::sing::cached(&t.path).is_none() {
                        sing.request(t.id, t.path.clone());
                    }
                }
            }
        }
        let mut an: HashMap<String, Analysis> = HashMap::new();
        {
            let c = db.lock();
            for t in [&cur, &nxt] {
                if let Some(a) = db::get_analysis(&c, &t.path, (t.duration * 1000.0) as i64) {
                    an.insert(t.path.clone(), a);
                }
            }
        }
        let _ = prepare(db, &cur, &mut an);
        let _ = prepare(db, &nxt, &mut an);
        let plan: MixPlan = mixplan::plan(&cur, an.get(&cur.path), &nxt, an.get(&nxt.path), &set);
        let info = PlanInfo { style: plan.style.clone(), why: plan.why.clone(), fade: plan.fade };
        player.send(Cmd::SetMix(index + 1, plan));
        let mut i = self.inner.lock();
        if let Some(p) = i.st.plans.get_mut(index + 1) {
            *p = info;
        }
    }

    /// The person skipped a song: if it had just come in, the transition
    /// (or the pairing) didn't work for them.
    pub fn on_skip(&self, db: &Mutex<Connection>, now_playing: Option<i64>) {
        let i = self.inner.lock();
        if let Some((p, id, at)) = i.came_in {
            if now_playing == Some(id) && at.elapsed().as_secs() < 40 {
                djgrid::note_skip(&db.lock(), p, id);
            }
        }
    }
}
