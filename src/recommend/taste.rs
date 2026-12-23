//! A person's taste: for every feature, an affinity from -1 to 1, read from the strengths of the titles they watched
//! (`signals`). Two things make it, over two horizons:
//!
//! - **Enjoyment**: how well titles with this feature went, measured half against how titles usually go *for them*
//!   (some people finish everything, so a finish says less from them) and half as it is.
//! - **Seeking**: do they choose it more often than the library holds it? Never choosing a genre the library is full of
//!   is a mild no; dropping it is a strong one (enjoyment outweighs seeking).
//!
//! The long horizon remembers years; the current one weeks. The current one only counts as much as there is recent
//! watching to go on, so a quiet month never makes somebody forget that they love action films.

use std::collections::HashMap;

use super::features::Kind;

/// The numbers the taste is read with. Their defaults are starting points; the backtest (`eval`) is how they are tuned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub long_half_d: f64,
    pub current_half_d: f64,
    /// How many titles' worth of "like everything else" a feature starts from (shrinks a feature seen once).
    pub k: f64,
    /// Weight of enjoyment, and of seeking.
    pub a: f64,
    pub b: f64,
    /// The most the current horizon may count.
    pub alpha_max: f64,
    /// Titles it takes before seeking counts fully, and before the current horizon does.
    pub conf_titles: f64,
    pub current_titles: f64,
}

impl Default for Params {
    fn default() -> Self {
        Params { long_half_d: 1095.0, current_half_d: 45.0, k: 3.0, a: 2.0, b: 1.6, alpha_max: 0.35, conf_titles: 10.0, current_titles: 8.0 }
    }
}

const EPS: f64 = 0.01;
/// How much of a person's own habit is taken off before a feature's enjoyment counts.
const RELATIVE: f64 = 0.5;
/// Not choosing a feature counts this much of choosing it, and at most one step of it: never trying horror must stay a
/// milder no than trying it and dropping it.
const NOT_CHOSEN: f64 = 0.5;
const DAY: f64 = 86_400.0;

/// One title's strength for this person (`title` indexes the library's titles).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fact {
    pub title: usize,
    pub s: f64,
    pub weight: f64,
    pub at: i64,
}

/// What the library holds, for one domain: every title's features `(feature, weight)`, each feature's share of the
/// titles, and each feature's kind.
pub struct Library<'a> {
    pub titles: &'a [Vec<(u32, f32)>],
    pub share: &'a [f64],
    pub kinds: &'a [Kind],
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Taste {
    pub affinity: HashMap<u32, f64>,
    /// How much of each feature they have watched (the long horizon's weight), for how sure an affinity is.
    pub exposure: HashMap<u32, f64>,
}

impl Taste {
    pub fn of(&self, f: u32) -> f64 {
        self.affinity.get(&f).copied().unwrap_or(0.0)
    }

    pub fn exposure(&self, f: u32) -> f64 {
        self.exposure.get(&f).copied().unwrap_or(0.0)
    }
}

/// One horizon's affinities, and the evidence it rests on (titles, decayed).
fn horizon(facts: &[Fact], lib: &Library, p: &Params, half_d: f64, now: i64) -> (HashMap<u32, f64>, HashMap<u32, f64>, f64) {
    let decay = |at: i64| 0.5f64.powf(((now - at).max(0) as f64 / DAY) / half_d);
    let mut sums: HashMap<u32, (f64, f64)> = HashMap::new();
    let (mut mass, mut mass_s, mut titles) = (0.0, 0.0, 0.0);
    for f in facts {
        let Some(features) = lib.titles.get(f.title) else { continue };
        let d = f.weight * decay(f.at);
        mass += d;
        mass_s += d * f.s;
        titles += decay(f.at);
        for &(feat, w) in features {
            let e = sums.entry(feat).or_default();
            e.0 += f64::from(w) * d * f.s;
            e.1 += f64::from(w) * d;
        }
    }
    let mut aff = HashMap::new();
    if mass <= 0.0 {
        return (aff, HashMap::new(), 0.0);
    }
    let mu = mass_s / mass;
    let conf = 1.0 - (-titles / p.conf_titles).exp();
    let read = |feat: u32, s: f64, w: f64| -> f64 {
        // Never watched: nothing to have enjoyed or not.
        let q = if w > 0.0 { (s + p.k * mu) / (w + p.k) - RELATIVE * mu } else { 0.0 };
        let share = lib.share.get(feat as usize).copied().unwrap_or(0.0);
        let lift = ((w / mass + EPS) / (share + EPS)).ln();
        // Choosing it less than the library holds it is a mild no, and only for the kinds where that says something.
        let lift = if lift >= 0.0 {
            lift.min(2.0)
        } else if lib.kinds.get(feat as usize).is_some_and(|k| k.negative_lift()) {
            NOT_CHOSEN * lift.max(-1.0)
        } else {
            0.0
        };
        (p.a * q + p.b * conf * lift).tanh()
    };
    for (&feat, &(s, w)) in &sums {
        aff.insert(feat, read(feat, s, w));
    }
    // Never chosen at all: only the kinds where that says something, and only what the library actually holds.
    for (feat, kind) in lib.kinds.iter().enumerate() {
        let feat = feat as u32;
        if kind.negative_lift() && !sums.contains_key(&feat) && lib.share.get(feat as usize).is_some_and(|s| *s > 0.0) {
            aff.insert(feat, read(feat, 0.0, 0.0));
        }
    }
    let exposure = sums.into_iter().map(|(f, (_, w))| (f, w)).collect();
    (aff, exposure, titles)
}

pub fn taste(facts: &[Fact], lib: &Library, p: &Params, now: i64) -> Taste {
    let (long, exposure, _) = horizon(facts, lib, p, p.long_half_d, now);
    let (current, _, recent) = horizon(facts, lib, p, p.current_half_d, now);
    let alpha = p.alpha_max * (1.0 - (-recent / p.current_titles).exp());
    let mut affinity = HashMap::new();
    for f in long.keys().chain(current.keys()) {
        let l = long.get(f).copied().unwrap_or(0.0);
        let c = current.get(f).copied().unwrap_or(0.0);
        affinity.insert(*f, (1.0 - alpha) * l + alpha * c);
    }
    Taste { affinity, exposure }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const D: i64 = 86_400;
    // Features: 0 genre:superhero, 1 genre:horror, 2 genre:drama, 3 actor:a.
    const KINDS: [Kind; 4] = [Kind::Genre, Kind::Genre, Kind::Genre, Kind::Actor];

    /// 10 superhero films, 10 horror films, 10 dramas, the first two superhero films with actor a.
    fn library() -> (Vec<Vec<(u32, f32)>>, Vec<f64>) {
        let mut titles = vec![];
        for g in 0..3u32 {
            for n in 0..10 {
                let mut f = vec![(g, 1.0)];
                if g == 0 && n < 2 {
                    f.push((3, 1.0));
                }
                titles.push(f);
            }
        }
        let share = vec![10.0 / 30.0, 10.0 / 30.0, 10.0 / 30.0, 2.0 / 30.0];
        (titles, share)
    }

    fn fact(title: usize, s: f64, days_ago: i64) -> Fact {
        Fact { title, s, weight: 1.0, at: NOW - days_ago * D }
    }

    fn read(facts: &[Fact]) -> Taste {
        let (titles, share) = library();
        taste(facts, &Library { titles: &titles, share: &share, kinds: &KINDS }, &Params::default(), NOW)
    }

    #[test]
    fn loved_and_sought_is_positive_and_never_chosen_is_mildly_negative() {
        let t = read(&(0..6).map(|n| fact(n, 0.8, 100)).collect::<Vec<_>>());
        assert!(t.of(0) > 0.3, "superhero {}", t.of(0));
        assert!(t.of(1) < 0.0 && t.of(1) > -0.5, "never chose horror: a mild no ({})", t.of(1));
    }

    #[test]
    fn dropping_a_genre_says_more_than_never_choosing_it() {
        let mut never = (0..6).map(|n| fact(n, 0.6, 100)).collect::<Vec<_>>();
        never.extend((20..24).map(|n| fact(n, 0.6, 100)));
        let mut dropped = never.clone();
        dropped.extend((10..13).map(|n| fact(n, -0.6, 100)));
        assert!(read(&dropped).of(1) < read(&never).of(1), "{} {}", read(&dropped).of(1), read(&never).of(1));
        assert!(read(&dropped).of(1) < -0.4);
    }

    #[test]
    fn enjoyment_is_measured_against_their_own_habit() {
        // Finishes everything: dramas finished like everything else are not singled out.
        let mut facts: Vec<Fact> = (0..5).map(|n| fact(n, 0.6, 100)).collect();
        facts.extend((10..15).map(|n| fact(n, 0.6, 100)));
        facts.extend((20..25).map(|n| fact(n, 0.6, 100)));
        let t = read(&facts);
        assert!((t.of(0) - t.of(2)).abs() < 1e-9, "{} {}", t.of(0), t.of(2));
        // A finish from somebody who finishes everything says less than one from somebody who drops half of what they start.
        let mut picky: Vec<Fact> = (0..5).map(|n| fact(n, 0.6, 100)).collect();
        picky.extend((20..25).map(|n| fact(n, -0.5, 100)));
        assert!(read(&picky).of(0) > t.of(0), "{} {}", read(&picky).of(0), t.of(0));
    }

    #[test]
    fn never_seeing_an_actor_says_nothing() {
        let t = read(&(20..26).map(|n| fact(n, 0.6, 100)).collect::<Vec<_>>());
        assert_eq!(t.of(3), 0.0);
    }

    #[test]
    fn a_quiet_spell_does_not_forget_a_long_love() {
        let loved_long_ago: Vec<Fact> = (0..8).map(|n| fact(n, 0.9, 400)).collect();
        let mut lately_drama = loved_long_ago.clone();
        lately_drama.extend((20..23).map(|n| fact(n, 0.6, 10)));
        let t = read(&lately_drama);
        assert!(t.of(0) > 0.3, "still loves superheroes: {}", t.of(0));
        assert!(t.exposure(0) > 0.0 && t.exposure(1) == 0.0);
    }

    #[test]
    fn recent_watching_moves_the_taste_but_only_so_far() {
        let base: Vec<Fact> = (0..8).map(|n| fact(n, 0.6, 600)).chain((20..22).map(|n| fact(n, 0.6, 600))).collect();
        let mut binge = base.clone();
        binge.extend((22..30).map(|n| fact(n, 0.9, 5)));
        let before = read(&base).of(2);
        let after = read(&binge).of(2);
        assert!(after > before, "{before} {after}");
        assert!(read(&binge).of(0) > 0.0, "a month of dramas does not undo the superheroes");
    }

    #[test]
    fn no_history_is_no_taste() {
        assert!(read(&[]).affinity.is_empty());
    }
}
