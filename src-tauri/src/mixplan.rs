//! How to blend one song into the next: where the old one starts leaving,
//! where the new one comes in, how many bars it takes, the tempo match and
//! the sound of the blend. Used by Encore DJ and by playlist Mix.

use crate::db::{Analysis, Track};
use crate::player::MixPlan;
use serde::{Deserialize, Serialize};

/// A transition as the person set it in the Mix editor (anything left out
/// is worked out automatically).
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct PairSetting {
    /// "Auto" or a preset name ("Smooth", "Fade", "Rise", ...)
    pub preset: String,
    /// blend length in bars (2..16); 0 = automatic
    pub bars: u32,
    /// seconds into the outgoing song where the blend starts
    pub out_at: Option<f64>,
    /// seconds into the incoming song where it starts
    pub in_at: Option<f64>,
    /// custom curves (the Custom controls); overrides the preset
    pub custom: Option<crate::fx::Transition>,
}

pub fn camelot(k: &str) -> Option<(i32, bool)> {
    let (n, l) = k.split_at(k.len().checked_sub(1)?);
    Some((n.parse().ok()?, l == "B"))
}

/// 0 = same key, 1 = neighbour, 2 = energy-boost move, 9 = clash, 5 = unknown
pub fn key_distance(a: &str, b: &str) -> i32 {
    let (Some((na, ma)), Some((nb, mb))) = (camelot(a), camelot(b)) else {
        return 5;
    };
    let d = ((na - nb).rem_euclid(12)).min((nb - na).rem_euclid(12));
    match (d, ma == mb) {
        (0, true) => 0,
        (0, false) | (1, true) => 1,
        (2, true) => 2,
        _ => 9,
    }
}

/// The playback-rate change that brings b's beat to a's tempo, allowing
/// half/double time, if it is within 8% (beyond that a beatmatch sounds off).
pub fn tempo_ratio(a: f64, b: f64) -> Option<f64> {
    if a <= 0.0 || b <= 0.0 {
        return None;
    }
    [b, b * 2.0, b / 2.0]
        .iter()
        .map(|bb| a / bb)
        .find(|r| (r - 1.0).abs() <= 0.08)
}

/// How well b follows a (lower is better), for Smart Reorder and the DJ.
pub fn flow_cost(a: &Analysis, b: &Analysis) -> f64 {
    let key = match key_distance(&a.key, &b.key) {
        0 => 0.0,
        1 => 0.6,
        2 => 1.4,
        5 => 2.0,
        _ => 3.5,
    };
    let tempo = match tempo_ratio(a.bpm, b.bpm) {
        Some(r) => (r - 1.0).abs() * 25.0,
        None => 4.0,
    };
    let energy = (b.energy - a.energy).abs() as f64 / 20.0;
    key + tempo + energy
}

/// How eagerly transitions are made: "smooth" (long blends), "balanced" or
/// "quick" (short blends and cuts). Set from Settings.
pub static FEEL: parking_lot::Mutex<String> = parking_lot::Mutex::new(String::new());

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Electronic,
    HipHop,
    Song,
}

fn kind_of(genre: &str, bpm: f64) -> Kind {
    let g = genre.to_lowercase();
    let any = |w: &[&str]| w.iter().any(|x| g.contains(x));
    if any(&["house", "techno", "trance", "edm", "electro", "dance", "dubstep", "drum and bass", "drum & bass", "dnb", "garage", "disco", "club", "hardstyle", "electronic"]) {
        Kind::Electronic
    } else if any(&["hip hop", "hip-hop", "hiphop", "rap", "trap", "r&b", "rnb", "drill", "grime"]) {
        Kind::HipHop
    } else if g.is_empty() && (118.0..=132.0).contains(&bpm) {
        Kind::Electronic
    } else {
        Kind::Song
    }
}

fn mmss(t: f32) -> String {
    let t = t.max(0.0) as u32;
    format!("{}:{:02}", t / 60, t % 60)
}

/// Curves for a transition style over `bars` bars; `enter` is where (0..1)
/// the incoming song's chosen point is heard.
pub fn shape(style: &str, bars: f32, enter: f32) -> crate::fx::Transition {
    use crate::fx::{Curve, DeckCurves, Transition};
    const KILL: f32 = -30.0;
    let beat = 1.0 / (bars.max(0.25) * 4.0);
    // the bass swap: on the downbeat in the middle, over one beat
    let mid = if bars >= 2.0 { ((bars / 2.0).round() / bars).clamp(0.25, 0.75) } else { 0.5 };
    let (s0, s1) = ((mid - beat / 2.0).max(0.0), (mid + beat / 2.0).min(1.0));
    let none = Curve::hold(0.0);
    let flat = DeckCurves::flat;
    let tr = |out: DeckCurves, inn: DeckCurves, echo: Curve| Transition { preset: style.into(), out, inn, echo };
    match style {
        "Smooth" => {
            let mut out = flat(Curve::go(1.0, 0.0, mid, 1.0));
            out.low = Curve::go(0.0, KILL, s0, s1);
            let mut inn = flat(Curve::go(0.0, 1.0, enter.min(mid - beat), mid));
            inn.low = Curve::go(KILL, 0.0, s0, s1);
            inn.high = Curve::go(-12.0, 0.0, enter, mid + beat * 4.0);
            tr(out, inn, none)
        }
        "Bass Swap" => {
            let mut out = flat(Curve::go(1.0, 0.0, mid, 1.0));
            out.low = Curve::go(0.0, KILL, s0, s1);
            let mut inn = flat(Curve::go(0.0, 1.0, enter, (enter + 0.25).min(mid)));
            inn.low = Curve::go(KILL, 0.0, s0, s1);
            tr(out, inn, none)
        }
        "Vocal Blend" => {
            // the outgoing singer rides over the new song's band, then the
            // new singer takes over on the last downbeat
            let last = (1.0 - 4.0 * beat).max(mid);
            let mut out = flat(Curve::go(1.0, 0.0, last, 1.0));
            out.inst = Curve::go(1.0, 0.0, enter, mid);
            out.low = Curve::go(0.0, KILL, s0, s1);
            let mut inn = flat(Curve::go(0.0, 1.0, enter, (enter + 2.0 * beat).min(1.0)));
            inn.vox = Curve::go(0.0, 1.0, last, (last + beat).min(1.0));
            inn.low = Curve::go(KILL, 0.0, s0, s1);
            tr(out, inn, none)
        }
        "Drop Swap" | "Cut" => {
            // a clean cut exactly on the downbeat
            let out = flat(Curve::go(1.0, 0.0, enter, (enter + 0.04).min(1.0)));
            let inn = flat(Curve::go(0.0, 1.0, enter, (enter + 0.01).min(1.0)));
            tr(out, inn, none)
        }
        "Echo Out" => {
            // the last half bar rings out in an echo; the new song drops in
            // on the next downbeat at full volume
            let out = flat(Curve::go(1.0, 0.0, enter - 0.02, enter));
            let inn = flat(Curve::go(0.0, 1.0, enter, (enter + 0.01).min(1.0)));
            tr(out, inn, Curve::go(0.0, 1.0, (enter - 0.12).max(0.0), (enter - 0.02).max(0.0)))
        }
        other => {
            let mut t = crate::fx::transition(other);
            t.preset = other.into();
            t
        }
    }
}

/// Plans the change from song a into song b. Uses each song's close reading
/// (djgrid) when it's been made: transitions start on a phrase of the old
/// song, the new one comes in on a downbeat of its own (often so its drop
/// lands as the old one leaves), singing doesn't overlap, and the beats are
/// listed so the player keeps them locked.
pub fn plan(a: &Track, aa: Option<&Analysis>, b: &Track, ab: Option<&Analysis>, set: &PairSetting) -> MixPlan {
    let ga = crate::djgrid::cached(&a.path);
    let gb = crate::djgrid::cached(&b.path);
    match (aa, ab, ga, gb) {
        (Some(x), Some(y), Some(g1), Some(g2)) if g1.bars.len() >= 8 && g2.bars.len() >= 8 => plan_grids(a, x, &g1, b, y, &g2, set),
        _ => plan_simple(a, aa, b, ab, set),
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_grids(a: &Track, aa: &Analysis, ga: &crate::djgrid::Grid, b: &Track, ab: &Analysis, gb: &crate::djgrid::Grid, set: &PairSetting) -> MixPlan {
    let mut p = MixPlan::default();
    let r = tempo_ratio(aa.bpm, ab.bpm);
    let kd = key_distance(&aa.key, &ab.key);
    let kind = kind_of(&a.genre, aa.bpm);
    let kind_b = kind_of(&b.genre, ab.bpm);
    let feel = FEEL.lock().clone();
    let auto = set.custom.is_none() && (set.preset.is_empty() || set.preset == "Auto");
    let mut base: f32 = match (kind, kind_b) {
        (Kind::Electronic, Kind::Electronic) => 16.0,
        (Kind::HipHop, _) | (_, Kind::HipHop) => 2.0,
        _ => 8.0,
    };
    if feel == "smooth" {
        base = (base * 2.0).min(32.0);
    } else if feel == "quick" {
        base = (base / 2.0).max(1.0);
    }
    let both_sep = ga.vocals_from == "separated" && gb.vocals_from == "separated";
    // ---- the style
    let mut style = if auto {
        match r {
            None => {
                if kind == Kind::HipHop || ab.energy >= aa.energy + 10 { "Drop Swap" } else { "Echo Out" }
            }
            Some(_) if kd >= 9 => {
                base = base.min(4.0);
                if aa.energy > ab.energy + 15 { "Filter" } else { "Bass Swap" }
            }
            Some(_) if base <= 2.0 => "Bass Swap",
            Some(_) if kind == Kind::Electronic && kind_b == Kind::Electronic => "Smooth",
            Some(_) => {
                if ab.energy >= aa.energy + 15 { "Rise" } else { "Bass Swap" }
            }
        }
        .to_string()
    } else if set.custom.is_some() {
        "Custom".to_string()
    } else {
        set.preset.clone()
    };
    let cut_like = |s: &str| matches!(s, "Drop Swap" | "Cut" | "Echo Out");
    let mut bars = if set.bars > 0 { set.bars as f32 } else if cut_like(&style) { if style == "Echo Out" { 2.0 } else { 1.0 } } else { base };
    let nb_a = ga.bars.len();
    let end_a = ga.energy.iter().rposition(|e| *e > 0.15).unwrap_or(nb_a - 1).max(nb_a / 2);
    // ---- where the new song comes in: its drop (landing as the old song
    // leaves), its intro, or its first downbeat
    let in_cue = |bars: f32, style: &str| -> (usize, &'static str) {
        if let Some(t) = set.in_at {
            return (gb.bar_at(t as f32), "your cue");
        }
        let need = bars.ceil() as usize;
        if let Some(d) = gb.cue_in.iter().find(|c| c.kind == "drop") {
            if !cut_like(style) && d.bar >= need && gb.vocal_in(d.bar - need, d.bar) < 0.3 {
                return (d.bar - need, "drop");
            }
            if style == "Drop Swap" {
                return (d.bar, "drop");
            }
        }
        let start = gb.cue_in.first().map(|c| c.bar).unwrap_or(0);
        (start, "start")
    };
    // ---- where the old song starts leaving: the latest phrase where its
    // singing has finished for the length of the blend
    let pick_out = |bars: f32, need_clear: bool| -> Option<usize> {
        let n = bars.ceil() as usize;
        let mut cands: Vec<usize> = ga.phrases.iter().copied().filter(|&p| p >= nb_a / 3 && p + n <= end_a + 1).collect();
        cands.reverse();
        cands.into_iter().find(|&p| !need_clear || ga.vocal_in(p, p + n) < 0.3)
    };
    let mut out_bar;
    let mut note = String::new();
    if let Some(t) = set.out_at {
        out_bar = ga.bar_at(t as f32);
    } else {
        let blend = !cut_like(&style);
        let (ib, _) = in_cue(bars, &style);
        let b_clear = gb.vocal_in(ib, ib + bars.ceil() as usize) < 0.3;
        match pick_out(bars, blend) {
            Some(o) if b_clear || !blend => out_bar = o,
            _ if blend && auto => {
                // the singing would overlap
                if both_sep && r.is_some() {
                    style = "Vocal Blend".into();
                    out_bar = pick_out(bars, false).unwrap_or(end_a.saturating_sub(bars as usize));
                    note = "the outgoing singer rides over the new song's band".into();
                } else if let Some(o) = [bars / 2.0, 4.0, 2.0].iter().filter(|x| **x >= 2.0 && **x < bars).find_map(|x| pick_out(*x, true).map(|o| (o, *x))) .map(|(o, x)| { bars = x; o }) {
                    out_bar = o;
                    note = "kept short so the singing doesn't overlap".into();
                } else {
                    style = "Echo Out".into();
                    bars = 2.0;
                    let last = ga.last_vocal_bar().unwrap_or(end_a);
                    out_bar = ga.phrases.iter().copied().find(|p| *p > last && p + 2 <= end_a + 1).unwrap_or_else(|| pick_out(2.0, false).unwrap_or(end_a.saturating_sub(2)));
                    note = "an echo carries the last line out".into();
                }
            }
            _ => out_bar = pick_out(bars, false).unwrap_or(end_a.saturating_sub(bars as usize)),
        }
    }
    out_bar = out_bar.min(nb_a.saturating_sub(2));
    let (in_bar, in_kind) = in_cue(bars, &style);
    // ---- exact times
    let out_at = set.out_at.map(|t| ga.snap_beat(t as f32)).unwrap_or(ga.bars[out_bar]);
    let fade = (ga.bar_time(out_bar + bars.max(0.25).ceil() as usize) - ga.bar_time(out_bar)) * (bars / bars.ceil()).min(1.0);
    let fade = fade.max(0.05);
    let rate = r.unwrap_or(1.0) as f32;
    let cue = set.in_at.map(|t| gb.snap_beat(t as f32)).unwrap_or(gb.bars[in_bar.min(gb.bars.len() - 1)]);
    // when in the blend the chosen point is heard
    let want_enter = match style.as_str() {
        "Echo Out" => 0.5,
        "Drop Swap" | "Cut" => 0.0,
        _ => 0.0,
    };
    let mut in_at = cue - want_enter * fade * rate;
    if in_at < 0.0 {
        in_at = 0.0;
    }
    let enter = (((cue - in_at) / rate) / fade).clamp(0.0, 1.0);
    // a cut happens at the end of the old song's phrase: start the blend a
    // beat early so the cut lands exactly on the next downbeat
    let (out_at, fade, in_at, enter) = if matches!(style.as_str(), "Drop Swap" | "Cut") && set.out_at.is_none() {
        let bar_len = ga.bar_len(out_bar);
        let o = ga.bar_time(out_bar + bars.max(1.0) as usize) - bar_len / 4.0;
        let f = bar_len / 4.0 + 0.05;
        let i = (cue - bar_len / 4.0 * rate).max(0.0);
        let e = (((cue - i) / rate) / f).clamp(0.0, 1.0);
        (o, f, i, e)
    } else {
        (out_at, fade, in_at, enter)
    };
    p.out_at = out_at as f64;
    p.in_at = in_at as f64;
    p.fade = fade as f64;
    if let Some(rr) = r {
        p.bpm_out = aa.bpm;
        p.bpm_in = aa.bpm / rr;
        p.bass_swap = true;
        let bar_a = ga.bar_len(out_bar);
        let bar_b = gb.bar_len(in_bar);
        p.beats_out = ga.beats.iter().copied().filter(|t| *t >= out_at - 2.0 * bar_a && *t <= out_at + fade + 2.0 * bar_a).collect();
        p.beats_in = gb.beats.iter().copied().filter(|t| *t >= in_at - bar_b && *t <= in_at + fade * rate + 9.0 * bar_b).collect();
        p.ramp = if bars >= 8.0 { 8.0 * bar_b as f64 } else { 4.0 * bar_b as f64 };
    }
    p.transition = Some(match &set.custom {
        Some(c) => c.clone(),
        None => shape(&style, bars, enter),
    });
    // ---- in words, for the DJ's screen and the Mix editor
    let mut why = vec![format!(
        "{style}{}",
        if cut_like(&style) { String::new() } else { format!(" over {} bar{}", bars, if bars == 1.0 { "" } else { "s" }) }
    )];
    let out_kind = ga.cue_out.iter().find(|c| c.bar == out_bar).map(|c| c.kind.as_str()).unwrap_or("phrase");
    why.push(format!("out at {} ({})", mmss(out_at), if set.out_at.is_some() { "your cue" } else { out_kind }));
    why.push(format!(
        "in at {}{}",
        mmss(cue),
        match in_kind {
            "drop" if !cut_like(&style) => ", its drop lands as the old song leaves".to_string(),
            "drop" => " on its drop".to_string(),
            "your cue" => " (your cue)".to_string(),
            _ => String::new(),
        }
    ));
    match r {
        Some(rr) => {
            let eff = aa.bpm / rr;
            let time = if eff * 1.5 < ab.bpm {
                " (matched in half time)"
            } else if eff > ab.bpm * 1.5 {
                " (matched in double time)"
            } else {
                ""
            };
            why.push(format!("{:.0} → {:.0} BPM{time}, nudged {:.1}% and eased back", aa.bpm, ab.bpm, (rr - 1.0).abs() * 100.0))
        }
        None => why.push(format!("{:.0} and {:.0} BPM are too far apart to beatmatch", aa.bpm, ab.bpm)),
    }
    why.push(format!(
        "{} → {}{}",
        aa.key,
        ab.key,
        match kd {
            0 => " same key",
            1 => " in harmony",
            2 => " energy lift",
            9 => " keys clash",
            _ => "",
        }
    ));
    if !note.is_empty() {
        why.push(note);
    }
    p.style = style;
    p.why = why.join(" · ");
    p
}

fn plan_simple(a: &Track, aa: Option<&Analysis>, b: &Track, ab: Option<&Analysis>, set: &PairSetting) -> MixPlan {
    let mut p = MixPlan::default();
    let bpm_a = aa.map(|x| x.bpm).unwrap_or(0.0);
    let bar = if bpm_a > 0.0 { 4.0 * 60.0 / bpm_a } else { 2.0 };
    let matched = match (aa, ab) {
        (Some(x), Some(y)) => tempo_ratio(x.bpm, y.bpm),
        _ => None,
    };
    let bars = if set.bars > 0 {
        set.bars.clamp(1, 32) as f64
    } else if matched.is_some() {
        8.0
    } else {
        4.0
    };
    p.fade = (bars * bar).clamp(1.0, 40.0);
    if set.preset == "Cut" && set.custom.is_none() {
        p.fade = (bar / 4.0).max(0.25);
    }
    p.in_at = set.in_at.unwrap_or_else(|| {
        ab.map(|x| (x.downbeat as f64 / 1000.0).min(b.duration * 0.25))
            .unwrap_or(0.0)
    });
    p.out_at = set.out_at.unwrap_or_else(|| {
        let default = (a.duration - p.fade - 1.0).max(a.duration * 0.5);
        aa.map(|x| {
            (x.outro as f64 / 1000.0)
                .min(a.duration - p.fade - 1.0)
                .max(a.duration * 0.5)
        })
        .unwrap_or(default)
    });
    p.out_at = p.out_at.clamp(0.0, (a.duration - 0.5).max(0.0));
    if let (Some(x), Some(r)) = (aa, matched) {
        p.bpm_out = x.bpm;
        p.bpm_in = x.bpm / r;
        p.bass_swap = true;
    }
    p.transition = Some(match &set.custom {
        Some(c) => c.clone(),
        None => {
            let name = if set.preset.is_empty() || set.preset == "Auto" {
                if matched.is_some() {
                    "Smooth"
                } else {
                    "Fade"
                }
            } else {
                set.preset.as_str()
            };
            crate::fx::transition(name)
        }
    });
    p.style = p.transition.as_ref().map(|t| t.preset.clone()).unwrap_or_default();
    p.why = match (aa, ab) {
        (Some(_), Some(_)) => format!("{} (reading the beats more closely…)", p.style),
        _ => format!("{}: analyze both songs to beatmatch them", p.style),
    };
    let _ = b;
    p
}

/// Reorders songs so each flows into the next (nearest neighbour, then
/// 2-opt). Songs without analysis keep their places at the end.
pub fn smart_order(items: &[(i64, Option<Analysis>)]) -> Vec<i64> {
    smart_order_with(items, &Default::default(), None)
}

/// Smart order with pairings people skipped made costlier, and optionally
/// a fixed first song.
pub fn smart_order_with(items: &[(i64, Option<Analysis>)], penalty: &std::collections::HashMap<(i64, i64), f64>, first: Option<i64>) -> Vec<i64> {
    let have: Vec<(i64, Analysis)> = items
        .iter()
        .filter_map(|(id, a)| a.clone().map(|a| (*id, a)))
        .collect();
    let missing: Vec<i64> = items
        .iter()
        .filter(|(_, a)| a.is_none())
        .map(|(id, _)| *id)
        .collect();
    if have.len() < 3 {
        return items.iter().map(|x| x.0).collect();
    }
    let n = have.len();
    let cost = |i: usize, j: usize| flow_cost(&have[i].1, &have[j].1) + penalty.get(&(have[i].0, have[j].0)).copied().unwrap_or(0.0);
    // start from the chosen song, or the calmest, and build up from there
    let start = first.and_then(|f| have.iter().position(|h| h.0 == f)).unwrap_or_else(|| (0..n).min_by_key(|&i| have[i].1.energy).unwrap_or(0));
    let mut order = vec![start];
    let mut used = vec![false; n];
    used[start] = true;
    while order.len() < n {
        let last = *order.last().unwrap();
        let next = (0..n)
            .filter(|&j| !used[j])
            .min_by(|&x, &y| cost(last, x).partial_cmp(&cost(last, y)).unwrap())
            .unwrap();
        used[next] = true;
        order.push(next);
    }
    // 2-opt: reverse stretches while that makes the whole path flow better
    let path_cost = |o: &[usize]| o.windows(2).map(|w| cost(w[0], w[1])).sum::<f64>();
    let mut best = path_cost(&order);
    for _ in 0..20 {
        let mut improved = false;
        for i in 1..n.saturating_sub(1) {
            for k in i + 1..n {
                let mut cand = order.clone();
                cand[i..=k].reverse();
                let c = path_cost(&cand);
                if c + 1e-9 < best {
                    best = c;
                    order = cand;
                    improved = true;
                }
            }
        }
        if !improved || n > 400 {
            break;
        }
    }
    order
        .into_iter()
        .map(|i| have[i].0)
        .chain(missing)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn an(bpm: f64, key: &str, energy: i64) -> Analysis {
        Analysis {
            bpm,
            key: key.into(),
            energy,
            downbeat: 500,
            intro: 8000,
            outro: 150000,
            length: 180000,
        }
    }
    #[test]
    fn reorder_flows() {
        let items = vec![
            (1, Some(an(128.0, "8A", 70))),
            (2, Some(an(90.0, "3B", 30))),
            (3, Some(an(126.0, "9A", 65))),
            (4, Some(an(92.0, "3B", 35))),
            (5, None),
            (6, Some(an(124.0, "8A", 60))),
        ];
        let o = smart_order(&items);
        assert_eq!(o.len(), 6);
        assert_eq!(*o.last().unwrap(), 5);
        // the two slow songs sit together, and so do the three 124-128 BPM songs
        let pos = |id| o.iter().position(|x| *x == id).unwrap() as i64;
        assert_eq!((pos(2) - pos(4)).abs(), 1);
        let fast: Vec<i64> = [1, 3, 6].iter().map(|&i| pos(i)).collect();
        assert_eq!(fast.iter().max().unwrap() - fast.iter().min().unwrap(), 2);
    }
    #[test]
    fn plans() {
        let t = |d: f64| Track {
            duration: d,
            ..Default::default()
        };
        let p = plan(
            &t(180.0),
            Some(&an(128.0, "8A", 60)),
            &t(200.0),
            Some(&an(126.0, "9A", 60)),
            &PairSetting {
                bars: 16,
                ..Default::default()
            },
        );
        assert!((p.fade - 16.0 * 4.0 * 60.0 / 128.0).abs() < 1e-6);
        assert!(p.bass_swap);
        assert_eq!(p.transition.as_ref().unwrap().preset, "Smooth");
        let p = plan(
            &t(180.0),
            Some(&an(128.0, "8A", 60)),
            &t(200.0),
            Some(&an(90.0, "3B", 30)),
            &PairSetting::default(),
        );
        assert_eq!(p.transition.as_ref().unwrap().preset, "Fade");
        assert_eq!(p.bpm_in, 0.0);
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;
    use crate::djgrid::{self, Grid};

    /// A made-up song read closely: `bars` bars at `bpm`, singing in
    /// [v0, v1), quiet for the last 2 bars, a drop at `drop` if given.
    fn grid(bpm: f64, bars: usize, v0: usize, v1: usize, drop: Option<usize>) -> Grid {
        let beat = 60.0 / bpm as f32;
        let beats: Vec<f32> = (0..bars * 4).map(|k| 0.25 + k as f32 * beat).collect();
        let bar_t: Vec<f32> = beats.iter().step_by(4).copied().collect();
        let mut energy = vec![0.8f32; bars];
        if let Some(d) = drop {
            for e in energy.iter_mut().take(d) {
                *e = 0.4;
            }
        }
        for e in energy.iter_mut().skip(bars - 2) {
            *e = 0.05;
        }
        let mut g = Grid {
            bpm,
            beats,
            bars: bar_t,
            phrases: (0..bars).step_by(8).collect(),
            energy: energy.clone(),
            bass: energy,
            vocal: (0..bars).map(|i| if (v0..v1).contains(&i) { 1.0 } else { 0.0 }).collect(),
            rms: vec![0.3; bars],
            vocals_from: "estimated".into(),
            ..Default::default()
        };
        djgrid::find_cues(&mut g);
        g
    }

    fn an(bpm: f64, key: &str, len: f64) -> Analysis {
        Analysis { bpm, key: key.into(), energy: 60, downbeat: 250, intro: 0, outro: 0, length: (len * 1000.0) as i64 }
    }

    #[test]
    fn plans_on_phrases_around_the_singing() {
        let ta = Track { path: "/a.mp3".into(), duration: 72.0 * 2.0 + 1.0, genre: "House".into(), ..Default::default() };
        let tb = Track { path: "/b.mp3".into(), duration: 200.0, genre: "House".into(), ..Default::default() };
        // A: 64 bars at 120, singing bars 8-48; B: 124 BPM, drop at bar 16,
        // singing from bar 24
        djgrid::insert_for_tests("/a.mp3", grid(120.0, 72, 8, 48, None));
        djgrid::insert_for_tests("/b.mp3", grid(124.0, 96, 24, 80, Some(16)));
        let p = plan(&ta, Some(&an(120.0, "8A", 145.0)), &tb, Some(&an(124.0, "9A", 200.0)), &PairSetting::default());
        eprintln!("{}", p.why);
        assert_eq!(p.style, "Smooth");
        // 16 bars, starting on A's phrase at bar 48 (the singing has ended)
        let ga = djgrid::cached("/a.mp3").unwrap();
        assert!((p.out_at as f32 - ga.bars[48]).abs() < 1e-3, "out at {}", p.out_at);
        assert!((p.fade - 32.0).abs() < 0.01, "fade {}", p.fade);
        // B comes in 16 bars before its drop (bar 0), so the drop lands as A leaves
        let gb = djgrid::cached("/b.mp3").unwrap();
        assert!((p.in_at as f32 - gb.bars[0]).abs() < 1e-3, "in at {}", p.in_at);
        assert!(p.why.contains("drop lands"));
        assert!(p.beats_out.len() > 60 && p.beats_in.len() > 60);
        assert!((p.bpm_out / p.bpm_in - 120.0 / 124.0).abs() < 1e-6);
        // the bass swap happens on a downbeat in the middle
        let low = p.transition.as_ref().unwrap().out.low;
        assert!((low.start + low.end) / 2.0 - 0.5 < 1e-4);

        // too far apart in tempo: a cut on A's phrase into B's drop
        djgrid::insert_for_tests("/c.mp3", grid(90.0, 64, 4, 40, Some(8)));
        let tc = Track { path: "/c.mp3".into(), duration: 64.0 * 60.0 / 90.0 * 4.0, genre: "Hip Hop".into(), ..Default::default() };
        let p = plan(&ta, Some(&an(120.0, "8A", 145.0)), &tc, Some(&an(90.0, "3B", 171.0)), &PairSetting::default());
        eprintln!("{}", p.why);
        assert!(matches!(p.style.as_str(), "Drop Swap" | "Echo Out"), "{}", p.style);
        assert_eq!(p.bpm_in, 0.0);
    }
}
