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

pub fn plan(
    a: &Track,
    aa: Option<&Analysis>,
    b: &Track,
    ab: Option<&Analysis>,
    set: &PairSetting,
) -> MixPlan {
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
    p
}

/// Reorders songs so each flows into the next (nearest neighbour, then
/// 2-opt). Songs without analysis keep their places at the end.
pub fn smart_order(items: &[(i64, Option<Analysis>)]) -> Vec<i64> {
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
    let cost = |i: usize, j: usize| flow_cost(&have[i].1, &have[j].1);
    // start from the calmest song, build up from there
    let start = (0..n).min_by_key(|&i| have[i].1.energy).unwrap_or(0);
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
