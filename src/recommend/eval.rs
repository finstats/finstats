//! The backtest: how well the engine would have guessed what people went on to watch. For every person with enough
//! history, their last titles chosen (up to a fifth, at most ten) are hidden; the engine scores the library as it would
//! have on the day before the first of them, and the report says where those titles landed. Two baselines stand next to
//! it on the same candidates: what most people had watched, and the community rating. Every weight in the engine is a
//! starting point until this says otherwise (`finstats recommend-eval`).

use std::collections::HashMap;

use super::Domain;
use super::build::{self, History, Library, Params, Snapshot};

/// Where the hidden titles landed, for one domain and one way of ranking.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Landed {
    pub hidden: usize,
    pub top10: usize,
    pub top50: usize,
    /// Sum of each hidden title's place as a share of the candidates (0 the top, 1 the bottom).
    pub place: f64,
}

impl Landed {
    fn add(&mut self, rank: usize, of: usize) {
        self.hidden += 1;
        self.top10 += usize::from(rank < 10);
        self.top50 += usize::from(rank < 50);
        self.place += rank as f64 / of.max(1) as f64;
    }

    pub fn recall10(&self) -> f64 {
        self.top10 as f64 / self.hidden.max(1) as f64
    }

    pub fn recall50(&self) -> f64 {
        self.top50 as f64 / self.hidden.max(1) as f64
    }

    pub fn mean_place(&self) -> f64 {
        self.place / self.hidden.max(1) as f64
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    /// Per domain (films, shows): people tested, and the engine's, popularity's and the rating's results.
    pub people: [usize; 2],
    pub engine: [Landed; 2],
    pub popular: [Landed; 2],
    pub rated: [Landed; 2],
}

/// When a person first played each title.
fn first_plays(h: &History) -> HashMap<usize, i64> {
    let mut out: HashMap<usize, i64> = HashMap::new();
    for (t, plays) in &h.movie_plays {
        if let Some(m) = plays.iter().map(|p| p.started_at).min() {
            out.insert(*t, m);
        }
    }
    for (t, eps) in &h.episode_plays {
        if let Some(m) = eps.values().flat_map(|(p, _)| p.iter().map(|x| x.started_at)).min() {
            out.insert(*t, m);
        }
    }
    out
}

fn rank_of(order: &[usize], t: usize) -> Option<usize> {
    order.iter().position(|x| *x == t)
}

pub fn backtest(snap: &Snapshot, p: &Params, now: i64) -> Report {
    let lib: &Library = &snap.library;
    let firsts: Vec<HashMap<usize, i64>> = snap.people.iter().map(|(_, h)| first_plays(h)).collect();
    let mut report = Report::default();
    for (who, (_, h)) in snap.people.iter().enumerate() {
        let full = build::strengths(lib, h, now);
        for domain in Domain::ALL {
            let i = usize::from(domain == Domain::Show);
            // Titles they chose and took to, in the order they first played them.
            let mut chosen: Vec<(i64, usize)> = full[i]
                .iter()
                .filter(|(_, s)| s.done && s.value > 0.0)
                .filter_map(|(t, _)| firsts[who].get(t).map(|at| (*at, *t)))
                .collect();
            chosen.sort();
            let n = chosen.len();
            if n < 6 {
                continue;
            }
            let hide = (n / 5).clamp(1, 10);
            let t0 = chosen[n - hide].0;
            let hidden: Vec<usize> = chosen[n - hide..].iter().map(|x| x.1).collect();
            let rows: Vec<build::Row> = build::score_person(lib, &h.before(t0), p, t0).into_iter().filter(|r| r.domain == domain && !r.seen).collect();
            if rows.is_empty() {
                continue;
            }
            report.people[i] += 1;
            let mut by_engine: Vec<(f64, usize)> = rows.iter().map(|r| (r.points, r.title)).collect();
            by_engine.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            let popularity = |t: usize| firsts.iter().enumerate().filter(|(o, f)| *o != who && f.get(&t).is_some_and(|at| *at < t0)).count() as f64;
            let mut by_popular: Vec<(f64, usize)> = rows.iter().map(|r| (popularity(r.title), r.title)).collect();
            by_popular.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            let mut by_rating: Vec<(f64, usize)> = rows.iter().map(|r| (lib.titles[r.title].rating.unwrap_or(0.0), r.title)).collect();
            by_rating.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            let orders = [&by_engine, &by_popular, &by_rating].map(|o| o.iter().map(|x| x.1).collect::<Vec<_>>());
            for t in hidden {
                for (k, order) in orders.iter().enumerate() {
                    if let Some(r) = rank_of(order, t) {
                        let target = match k {
                            0 => &mut report.engine[i],
                            1 => &mut report.popular[i],
                            _ => &mut report.rated[i],
                        };
                        target.add(r, order.len());
                    }
                }
            }
        }
    }
    report
}

pub fn print(report: &Report) -> String {
    let mut out = String::new();
    for (i, name) in ["Films", "Shows"].iter().enumerate() {
        out.push_str(&format!("{name}: {} people, {} hidden titles\n", report.people[i], report.engine[i].hidden));
        out.push_str("                 in top 10   in top 50   mean place (0 = top)\n");
        for (label, l) in [("engine", &report.engine[i]), ("most watched", &report.popular[i]), ("best rated", &report.rated[i])] {
            out.push_str(&format!("  {label:<14} {:>8.1}%   {:>8.1}%   {:>8.3}\n", l.recall10() * 100.0, l.recall50() * 100.0, l.mean_place()));
        }
    }
    out
}

/// Try `trials` variations of the numbers around the defaults, and keep the best by mean place over both domains.
pub fn search(snap: &Snapshot, trials: usize, now: i64) -> Vec<(f64, Params)> {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 11) as f64 / (1u64 << 53) as f64
    };
    let quality = |r: &Report| {
        let hidden = (r.engine[0].hidden + r.engine[1].hidden).max(1) as f64;
        (r.engine[0].place + r.engine[1].place) / hidden
    };
    let mut tried = vec![];
    let base = Params::default();
    tried.push((quality(&backtest(snap, &base, now)), base));
    for _ in 0..trials {
        let mut p = base;
        p.taste.a = 0.5 + next() * 3.5;
        p.taste.b = next() * 2.0;
        p.taste.k = 1.0 + next() * 9.0;
        p.taste.alpha_max = next() * 0.6;
        p.taste.long_half_d = 180.0 + next() * 2000.0;
        p.taste.conf_titles = 3.0 + next() * 30.0;
        p.cross = next() * 0.8;
        tried.push((quality(&backtest(snap, &p, now)), p));
    }
    tried.sort_by(|a, b| a.0.total_cmp(&b.0));
    tried
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommend::build::tests::{NOW, conn};

    #[test]
    fn the_engine_finds_the_next_film_of_somebody_with_one_clear_taste() {
        let c = conn();
        c.execute_batch(r#"INSERT INTO users(id, name, removed, updated_at) VALUES ('alice', 'alice', 0, 0), ('bob', 'bob', 0, 0);"#).unwrap();
        // 12 superhero films and 30 others; alice watches superhero films one a month, bob watches the others.
        let mut sql = String::new();
        for n in 0..42 {
            let genre = if n < 12 { "Superhero" } else { ["Drama", "Romance", "Documentary"][n % 3] };
            sql.push_str(&format!(
                "INSERT INTO items(id, type, name, runtime_s, community_rating, genres, provider_ids, removed, updated_at) VALUES ('f{n}', 'Movie', 'Film {n}', 6000, {}, '[\"{genre}\"]', '{{\"Tmdb\":\"{n}\"}}', 0, 0);\n",
                5.0 + (n % 5) as f64
            ));
        }
        for n in 0..10 {
            let at = 1_700_000_000 + n * 30 * 86_400;
            sql.push_str(&format!("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('jellystat', 'alice', 'alice', 'f{n}', 'x', 'Movie', {at}, {at}, 5900);\n"));
        }
        for n in 12..40 {
            let at = 1_700_000_000 + n * 86_400;
            sql.push_str(&format!("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES ('jellystat', 'bob', 'bob', 'f{n}', 'x', 'Movie', {at}, {at}, 5900);\n"));
        }
        c.execute_batch(&sql).unwrap();
        let snap = build::read(&c).unwrap();
        let r = backtest(&snap, &Params::default(), NOW);
        assert_eq!(r.people[0], 2);
        assert!(r.engine[0].hidden >= 2);
        assert!(r.engine[0].mean_place() < r.popular[0].mean_place(), "{}", print(&r));
        assert!(r.engine[0].recall10() >= 0.99, "{}", print(&r));
    }
}
