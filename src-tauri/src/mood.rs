//! The Mood Sphere: 25 moods (the set music services label songs with) set
//! around a sphere, and every song placed inside it by how it sounds.
//!
//! Three directions do the work: how bright and happy a song sounds
//! (major key, treble), how much energy it has (loudness, density, tempo)
//! and how rough it is (noise and distortion, low end). Each mood sits at the
//! point on the sphere where those meet (Melancholy: dark, calm, smooth;
//! Aggressive: dark, intense, rough). Songs are spread by how they compare
//! with the rest of your library, so a calm library still fills the sphere.

use crate::db::Track;
use crate::discover::Sound;
use serde::Serialize;
use std::collections::HashMap;

/// (name, valence, arousal, grit, colour)
pub const MOODS: [(&str, f32, f32, f32, &str); 25] = [
    ("Aggressive", -0.55, 0.85, 0.9, "#e0342b"),
    ("Brooding", -0.7, -0.3, 0.45, "#5b3f8c"),
    ("Cool", 0.15, 0.05, 0.25, "#3fb6c9"),
    ("Defiant", -0.25, 0.7, 0.6, "#c2410c"),
    ("Easygoing", 0.55, -0.35, -0.35, "#8bc34a"),
    ("Empowering", 0.6, 0.7, 0.15, "#ff9800"),
    ("Energizing", 0.5, 0.95, -0.05, "#ffc107"),
    ("Excited", 0.8, 0.75, 0.05, "#ff5722"),
    ("Fiery", -0.1, 0.9, 0.65, "#ff3d00"),
    ("Gritty", -0.35, 0.35, 0.95, "#795548"),
    ("Lively", 0.85, 0.55, -0.15, "#ffeb3b"),
    ("Melancholy", -0.8, -0.5, -0.15, "#3f51b5"),
    ("Peaceful", 0.4, -0.9, -0.55, "#80deea"),
    ("Romantic", 0.5, -0.45, -0.45, "#f06292"),
    ("Rowdy", 0.25, 0.8, 0.8, "#d84315"),
    ("Sensual", 0.25, -0.2, 0.05, "#ad1457"),
    ("Sentimental", 0.05, -0.6, -0.55, "#ce93d8"),
    ("Serious", -0.45, 0.05, 0.2, "#546e7a"),
    ("Somber", -0.85, -0.7, 0.05, "#263238"),
    ("Sophisticated", 0.3, -0.1, -0.6, "#009688"),
    ("Stirring", 0.15, 0.45, -0.4, "#7e57c2"),
    ("Tender", 0.45, -0.75, -0.75, "#f8bbd0"),
    ("Upbeat", 0.95, 0.6, -0.25, "#ffd54f"),
    ("Urgent", -0.35, 0.8, 0.35, "#b71c1c"),
    ("Yearning", -0.45, -0.3, -0.4, "#7986cb"),
];

#[derive(Serialize, Clone, Debug)]
pub struct Label {
    pub name: String,
    pub pos: [f32; 3],
    pub color: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Dot {
    pub id: i64,
    pub pos: [f32; 3],
    /// index of its closest mood, and the next two
    pub moods: [usize; 3],
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Sphere {
    pub labels: Vec<Label>,
    pub songs: Vec<Dot>,
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / l, v[1] / l, v[2] / l]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A song's raw (valence, arousal, grit).
fn raw(s: &Sound) -> [f32; 3] {
    let tempo = if s.bpm > 0.0 { ((s.bpm - 60.0) / 120.0).clamp(0.0, 1.0) } else { 0.5 };
    [s.major * 0.65 + s.bright * 0.35, s.energy * 0.75 + tempo * 0.25, s.noise * 0.7 + s.bass * 0.3]
}

/// Places every measured song: compared with the library (so songs spread
/// out), then inside the unit sphere (never past its edge).
/// The moods' places: where they mean to be, then nudged apart so no two
/// crowd each other (each stays near its own spot).
pub fn label_positions() -> Vec<[f32; 3]> {
    let home: Vec<[f32; 3]> = MOODS.iter().map(|(_, v, a, g, _)| unit([*v, *a, *g])).collect();
    let mut p = home.clone();
    for _ in 0..400 {
        let mut next = p.clone();
        for i in 0..p.len() {
            let mut f = [0.0f32; 3];
            for j in 0..p.len() {
                if i == j {
                    continue;
                }
                let d = [p[i][0] - p[j][0], p[i][1] - p[j][1], p[i][2] - p[j][2]];
                let l2 = dot(d, d).max(1e-4);
                // push apart, strongly when close
                let k = 0.004 / (l2 * l2.sqrt());
                for c in 0..3 {
                    f[c] += d[c] * k;
                }
            }
            // and a pull home
            for c in 0..3 {
                f[c] += (home[i][c] - p[i][c]) * 0.02;
            }
            next[i] = unit([p[i][0] + f[0], p[i][1] + f[1], p[i][2] + f[2]]);
        }
        p = next;
    }
    p
}

pub fn sphere(tracks: &[Track], sounds: &HashMap<String, Sound>) -> Sphere {
    let pos = label_positions();
    let labels = MOODS.iter().zip(pos).map(|((n, _, _, _, c), p)| Label { name: n.to_string(), pos: p, color: c.to_string() }).collect::<Vec<_>>();
    let have: Vec<(i64, [f32; 3])> = tracks.iter().filter_map(|t| sounds.get(&t.path).map(|s| (t.id, raw(s)))).collect();
    if have.is_empty() {
        return Sphere { labels, songs: vec![] };
    }
    let n = have.len() as f32;
    let mut mean = [0.0f32; 3];
    for (_, v) in &have {
        for k in 0..3 {
            mean[k] += v[k] / n;
        }
    }
    let mut sd = [0.0f32; 3];
    for (_, v) in &have {
        for k in 0..3 {
            sd[k] += (v[k] - mean[k]).powi(2) / n;
        }
    }
    let sd = sd.map(|x| x.sqrt().max(0.05));
    let songs = have
        .into_iter()
        .map(|(id, v)| {
            let z = [(v[0] - mean[0]) / sd[0], (v[1] - mean[1]) / sd[1], (v[2] - mean[2]) / sd[2]];
            // spread smoothly into -1..1, then keep within the sphere
            let p = z.map(|x| (x * 0.6).tanh());
            let len = dot(p, p).sqrt();
            let pos = if len > 0.95 { p.map(|x| x * 0.95 / len) } else { p };
            let dir = unit(p);
            let mut order: Vec<usize> = (0..MOODS.len()).collect();
            order.sort_by(|a, b| dot(dir, labels[*b].pos).partial_cmp(&dot(dir, labels[*a].pos)).unwrap());
            Dot { id, pos, moods: [order[0], order[1], order[2]] }
        })
        .collect();
    Sphere { labels, songs }
}

/// The songs that best fit a mood, best first: pointing its way, and far
/// enough out to really have it.
pub fn songs_for(s: &Sphere, mood: usize, n: usize) -> Vec<i64> {
    let Some(target) = s.labels.get(mood).map(|l| l.pos) else { return vec![] };
    let mut scored: Vec<(f32, i64)> = s
        .songs
        .iter()
        .map(|d| {
            let len = dot(d.pos, d.pos).sqrt();
            let cos = dot(unit(d.pos), target);
            (cos * (0.4 + 0.6 * len.min(1.0)) + if d.moods[0] == mood { 0.25 } else { 0.0 }, d.id)
        })
        .filter(|(sc, _)| *sc > 0.2)
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    scored.into_iter().take(n).map(|x| x.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moods_land_where_they_should() {
        let mk = |id: i64, energy: f32, bright: f32, major: f32, noise: f32, bpm: f32| {
            (Track { id, path: format!("/{id}"), ..Default::default() }, Sound { energy, bright, major, bass: 0.3, noise, bpm })
        };
        let list = [
            mk(1, 0.95, 0.4, 0.1, 0.95, 160.0), // aggressive
            mk(2, 0.15, 0.3, 0.1, 0.1, 70.0),   // melancholy / somber
            mk(3, 0.85, 0.8, 0.95, 0.2, 128.0), // upbeat / excited
            mk(4, 0.1, 0.55, 0.9, 0.05, 72.0),  // tender / peaceful
            mk(5, 0.5, 0.5, 0.5, 0.5, 110.0),
            mk(6, 0.45, 0.45, 0.55, 0.45, 100.0),
        ];
        let tracks: Vec<Track> = list.iter().map(|x| x.0.clone()).collect();
        let sounds: HashMap<String, Sound> = list.iter().map(|x| (x.0.path.clone(), x.1.clone())).collect();
        let s = sphere(&tracks, &sounds);
        assert_eq!(s.labels.len(), 25);
        assert!(s.songs.iter().all(|d| dot(d.pos, d.pos).sqrt() <= 0.951), "a song outside the sphere");
        let top = |id: i64| s.labels[s.songs.iter().find(|d| d.id == id).unwrap().moods[0]].name.clone();
        assert!(["Aggressive", "Fiery", "Rowdy", "Gritty", "Defiant", "Urgent"].contains(&top(1).as_str()), "{}", top(1));
        assert!(["Melancholy", "Somber", "Brooding", "Yearning"].contains(&top(2).as_str()), "{}", top(2));
        assert!(["Upbeat", "Excited", "Lively", "Energizing", "Empowering"].contains(&top(3).as_str()), "{}", top(3));
        assert!(["Tender", "Peaceful", "Romantic", "Sentimental", "Easygoing", "Sophisticated"].contains(&top(4).as_str()), "{}", top(4));
        let mel = MOODS.iter().position(|m| m.0 == "Melancholy").unwrap();
        assert_eq!(songs_for(&s, mel, 3).first(), Some(&2));
        // no two moods crowd each other
        let p = label_positions();
        let mut closest = f32::MAX;
        for i in 0..p.len() {
            for j in i + 1..p.len() {
                closest = closest.min(dot([p[i][0] - p[j][0], p[i][1] - p[j][1], p[i][2] - p[j][2]], [p[i][0] - p[j][0], p[i][1] - p[j][1], p[i][2] - p[j][2]]).sqrt());
            }
        }
        assert!(closest > 0.38, "two moods only {closest} apart");
    }
}
