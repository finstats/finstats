//! A title's points for one person. Its features are scored kind by kind, each kind kept between -1 and 1 (a weighted
//! mean of the person's affinities, with a pull towards the strongest one, so one favourite actor still matters in a
//! cast of forty), and the kinds are added with their weights. Bounded per kind, a title with a long cast or many
//! genres cannot win by having more of them, and the most a title can score is the sum of its kinds' weights.

use super::Domain;
use super::features::Kind;

/// How much each kind counts, per domain. A show has no director in Jellyfin's terms; its people are its cast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights(pub [f64; Kind::ALL.len()]);

impl Weights {
    pub fn default_for(domain: Domain) -> Self {
        let mut w = [0.0; Kind::ALL.len()];
        let set = |w: &mut [f64; Kind::ALL.len()], k: Kind, v: f64| w[k.index()] = v;
        match domain {
            Domain::Movie => {
                set(&mut w, Kind::Genre, 2.5);
                // Cast and director were 1.2 each: the owner found them too strong (2026-12-17), and the backtest
                // put next-watched films in the same places at 0.8.
                set(&mut w, Kind::Actor, 0.8);
                set(&mut w, Kind::Director, 0.8);
                set(&mut w, Kind::Studio, 0.5);
                set(&mut w, Kind::Language, 0.7);
                set(&mut w, Kind::Decade, 0.4);
                set(&mut w, Kind::Length, 0.4);
                set(&mut w, Kind::Tag, 0.4);
                set(&mut w, Kind::Franchise, 1.0);
            }
            Domain::Show => {
                set(&mut w, Kind::Genre, 2.5);
                set(&mut w, Kind::Actor, 0.6);
                set(&mut w, Kind::Studio, 0.6);
                set(&mut w, Kind::Language, 0.7);
                set(&mut w, Kind::Decade, 0.4);
                set(&mut w, Kind::Length, 0.3);
                set(&mut w, Kind::Tag, 0.4);
                set(&mut w, Kind::Franchise, 1.0);
            }
        }
        Weights(w)
    }

    pub fn of(&self, k: Kind) -> f64 {
        self.0[k.index()]
    }
}

/// Mean against strongest, within a kind.
const MEAN: f64 = 0.7;
/// Tags are many and a little random: their mean is taken over at least this many tags' worth (missing ones count as
/// nothing), and no single tag is pulled towards, so two tags of a thinly described title cannot outweigh forty of a
/// well described one.
const TAG_FLOOR: f64 = 20.0;

/// The points, and what made them: `(feature, points)`, largest first by size.
#[derive(Debug, Clone, PartialEq)]
pub struct Scored {
    pub points: f64,
    pub because: Vec<(u32, f64)>,
}

/// Score one title from its features `(feature, weight)`, each feature's kind and rarity (`idf`), the person's
/// affinity for a feature, and the kinds' weights.
pub fn score(features: &[(u32, f32)], kinds: &[Kind], idf: &[f64], affinity: impl Fn(u32) -> f64, weights: &Weights) -> Scored {
    let mut points = 0.0;
    let mut because: Vec<(u32, f64)> = vec![];
    for kind in Kind::ALL {
        let kw = weights.of(kind);
        if kw == 0.0 {
            continue;
        }
        let of_kind: Vec<(u32, f64, f64)> = features
            .iter()
            .filter(|(f, _)| kinds.get(*f as usize) == Some(&kind))
            .map(|&(f, w)| (f, f64::from(w) * idf.get(f as usize).copied().unwrap_or(1.0).max(0.05), affinity(f)))
            .collect();
        let total: f64 = of_kind.iter().map(|x| x.1).sum();
        if of_kind.is_empty() || total <= 0.0 {
            continue;
        }
        let (mean_share, total) = if kind == Kind::Tag { (1.0, total.max(TAG_FLOOR * total / of_kind.len() as f64)) } else { (MEAN, total) };
        let mean = of_kind.iter().map(|(_, w, a)| w * a).sum::<f64>() / total;
        let peak = of_kind.iter().max_by(|x, y| x.2.abs().total_cmp(&y.2.abs())).map(|x| (x.0, x.2)).unwrap_or((0, 0.0));
        points += kw * (mean_share * mean + (1.0 - mean_share) * peak.1);
        for (f, w, a) in &of_kind {
            let mut c = kw * mean_share * w * a / total;
            if *f == peak.0 && mean_share < 1.0 {
                c += kw * (1.0 - mean_share) * peak.1;
            }
            if c != 0.0 {
                because.push((*f, c));
            }
        }
    }
    because.sort_by(|x, y| y.1.abs().total_cmp(&x.1.abs()));
    because.truncate(5);
    Scored { points, because }
}

/// The library's own opinion of a title, small next to the person's: a community rating of 6.5 is neutral.
pub fn quality(rating: Option<f64>) -> f64 {
    rating.filter(|r| r.is_finite() && *r > 0.0).map(|r| ((r - 6.5) / 2.5).clamp(-1.0, 1.0) * 0.5).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 0 genre:superhero, 1 genre:horror, 2..42 actors, 42 actor:favourite.
    fn kinds() -> Vec<Kind> {
        let mut k = vec![Kind::Genre, Kind::Genre];
        k.extend(std::iter::repeat_n(Kind::Actor, 41));
        k
    }

    #[test]
    fn a_superhero_horror_film_for_somebody_who_loves_one_and_avoids_the_other() {
        let k = kinds();
        let idf = vec![1.0; k.len()];
        let aff = |f: u32| match f {
            0 => 0.8,
            1 => -0.4,
            _ => 0.0,
        };
        let w = Weights::default_for(Domain::Movie);
        let clayface = score(&[(0, 1.0), (1, 1.0)], &k, &idf, aff, &w);
        let pure_hero = score(&[(0, 1.0)], &k, &idf, aff, &w);
        let pure_horror = score(&[(1, 1.0)], &k, &idf, aff, &w);
        assert!(pure_hero.points > clayface.points && clayface.points > 0.0 && pure_horror.points < 0.0, "{pure_hero:?} {clayface:?} {pure_horror:?}");
        assert_eq!(clayface.because[0].0, 0, "the superhero part is the biggest reason");
        assert!(clayface.because.iter().any(|(f, c)| *f == 1 && *c < 0.0));
    }

    #[test]
    fn a_long_cast_cannot_win_by_being_long_and_one_favourite_still_counts() {
        let k = kinds();
        let idf = vec![1.0; k.len()];
        let aff = |f: u32| if f == 42 { 1.0 } else { 0.2 };
        let w = Weights::default_for(Domain::Movie);
        let big: Vec<(u32, f32)> = (2..42).map(|f| (f, 1.0)).collect();
        let small = [(2u32, 1.0f32)];
        assert!((score(&big, &k, &idf, aff, &w).points - score(&small, &k, &idf, aff, &w).points).abs() < 1e-9);
        let mut with_fav = big.clone();
        with_fav.push((42, 0.2));
        assert!(score(&with_fav, &k, &idf, aff, &w).points > score(&big, &k, &idf, aff, &w).points + 0.15);
    }

    #[test]
    fn two_tags_of_a_thin_title_do_not_outweigh_forty_of_a_full_one() {
        let k = vec![Kind::Tag; 42];
        let idf = vec![1.0; k.len()];
        let aff = |f: u32| if f < 2 { 0.9 } else { 0.4 };
        let w = Weights::default_for(Domain::Movie);
        let thin = score(&[(0, 1.0), (1, 1.0)], &k, &idf, aff, &w);
        let full = score(&(2..42).map(|f| (f, 1.0)).collect::<Vec<_>>(), &k, &idf, aff, &w);
        assert!(full.points > thin.points, "{full:?} {thin:?}");
        assert!(full.points <= w.of(Kind::Tag) + 1e-9);
    }

    #[test]
    fn every_kind_is_bounded_so_the_most_is_the_sum_of_the_weights() {
        let k = kinds();
        let idf = vec![1.0; k.len()];
        let w = Weights::default_for(Domain::Movie);
        let s = score(&[(0, 1.0), (1, 1.0), (2, 1.0)], &k, &idf, |_| 1.0, &w);
        assert!((s.points - (w.of(Kind::Genre) + w.of(Kind::Actor))).abs() < 1e-9);
    }

    #[test]
    fn unknown_features_are_neutral() {
        let k = kinds();
        let s = score(&[(0, 1.0)], &k, &vec![1.0; k.len()], |_| 0.0, &Weights::default_for(Domain::Show));
        assert_eq!(s.points, 0.0);
        assert!(s.because.is_empty());
    }

    #[test]
    fn the_library_rating_nudges_and_never_dominates() {
        assert_eq!(quality(None), 0.0);
        assert_eq!(quality(Some(6.5)), 0.0);
        assert!(quality(Some(9.0)) > 0.0 && quality(Some(10.0)) <= 0.5);
        assert!(quality(Some(2.0)) >= -0.5);
    }
}
