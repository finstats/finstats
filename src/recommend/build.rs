//! Reading what the engine needs from FinStats' own tables, working out every person's points for every film and show
//! they have not watched, and storing them (`rec_scores`) for the pages to draw from. The library is small enough
//! (thousands of titles, tens of people) that the whole thing is worked out again each time, in well under a second.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use serde_json::json;

use super::Domain;
use super::features::{self, Described, Kind};
use super::score::{self, Weights};
use super::signals::{self, Episode, Play, Said, Strength};
use super::taste::{self, Fact, Taste};
use crate::db::rusqlite::{Connection, params};

/// The engine's numbers: the taste's, how far films and shows lend each other taste, and how much a title's own
/// history and the watchlist count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub taste: taste::Params,
    /// How much of the other domain's affinity fills a gap in this one (themes carry over; formats do not).
    pub cross: f64,
    /// A title's own strength, for one not finished (abandoned, or liked or disliked without watching), times this.
    pub own: f64,
    pub watchlist: f64,
    /// How much each kind counts: films, shows.
    pub weights: [Weights; 2],
}

impl Default for Params {
    fn default() -> Self {
        Params { taste: taste::Params::default(), cross: 0.4, own: 3.0, watchlist: 0.5, weights: [Weights::default_for(Domain::Movie), Weights::default_for(Domain::Show)] }
    }
}

/// A tag counts once this many titles have it: one film's oddity is no taste.
const TAG_MIN_TITLES: usize = 3;
/// A tag on more than this share of a domain's titles says too little to count ("based on novel or book" may; "sequel"
/// is noise already).
const TAG_MAX_SHARE: f64 = 0.15;

/// Which kinds carry over between films and shows, as a share of `Params::cross`.
fn carries(kind: Kind) -> f64 {
    match kind {
        Kind::Genre | Kind::Language => 1.0,
        // Star Trek the films and Star Trek the shows are one franchise.
        Kind::Actor | Kind::Decade | Kind::Tag | Kind::Franchise => 0.7,
        Kind::Studio | Kind::Director | Kind::Length => 0.0,
    }
}

/// What a preference adds to an affinity: love, like, dislike, avoid (2, 1, -1, -2).
pub fn preference(level: i64) -> f64 {
    match level {
        2.. => 0.6,
        1 => 0.3,
        -1 => -0.4,
        ..=-2 => -0.9,
        _ => 0.0,
    }
}

/// Every feature the library has, numbered.
#[derive(Debug, Default)]
pub struct Vocab {
    pub keys: Vec<String>,
    pub labels: Vec<String>,
    pub kinds: Vec<Kind>,
    index: HashMap<String, u32>,
}

impl Vocab {
    fn add(&mut self, key: &str, label: &str) -> Option<u32> {
        if let Some(i) = self.index.get(key) {
            return Some(*i);
        }
        let kind = Kind::of(key)?;
        let i = self.keys.len() as u32;
        self.keys.push(key.to_string());
        self.labels.push(label.to_string());
        self.kinds.push(kind);
        self.index.insert(key.to_string(), i);
        Some(i)
    }

    pub fn get(&self, key: &str) -> Option<u32> {
        self.index.get(key).copied()
    }
}

/// One film or show, its copies (HD and 4K are one title) folded into it.
#[derive(Debug, Clone)]
pub struct Title {
    pub id: String,
    pub domain: Domain,
    pub copies: Vec<String>,
    pub rating: Option<f64>,
    pub runtime_s: i64,
    /// A show's episodes in the library.
    pub episodes: usize,
    pub features: Vec<(u32, f32)>,
}

#[derive(Debug, Default)]
pub struct Library {
    pub vocab: Vocab,
    pub titles: Vec<Title>,
    pub features: Vec<Vec<(u32, f32)>>,
    /// Any copy's item id, and any episode's, to its title.
    pub by_item: HashMap<String, usize>,
    /// Per domain: each feature's share of the titles, and its rarity.
    pub share: [Vec<f64>; 2],
    pub idf: [Vec<f64>; 2],
}

fn d(domain: Domain) -> usize {
    match domain {
        Domain::Movie => 0,
        Domain::Show => 1,
    }
}

impl Library {
    /// Number the features, fold copies, and count each feature's share per domain. A tag counts once three titles have
    /// it and while it is not on more than `TAG_MAX_SHARE` of a domain; a franchise once two titles share it.
    pub fn new(described: Vec<DescribedRow>) -> Self {
        let mut lib = Library::default();
        let mut folded: BTreeMap<(Domain, String), usize> = BTreeMap::new();
        let mut described = described;
        described.sort_by(|a, b| a.0.cmp(&b.0));
        // Each title's features first, to count which tags and franchises are shared.
        let mut seen_fold: HashSet<(Domain, String)> = HashSet::new();
        let mut uses: HashMap<String, [usize; 2]> = HashMap::new();
        let mut per_domain = [0usize; 2];
        let described: Vec<(DescribedRow, Vec<features::Feature>)> = described
            .into_iter()
            .map(|row| {
                let fold = (row.1, row.2.clone().unwrap_or_else(|| format!("id:{}", row.0)));
                let fs = if seen_fold.insert(fold) { features::features(row.1, &row.6) } else { vec![] };
                if !fs.is_empty() {
                    per_domain[d(row.1)] += 1;
                }
                for f in &fs {
                    uses.entry(f.key.clone()).or_default()[d(row.1)] += 1;
                }
                (row, fs)
            })
            .collect();
        let kept = |key: &str| match Kind::of(key) {
            Some(Kind::Tag) => {
                let n = uses.get(key).copied().unwrap_or_default();
                n[0] + n[1] >= TAG_MIN_TITLES && (0..2).all(|i| n[i] as f64 <= TAG_MAX_SHARE * per_domain[i].max(1) as f64)
            }
            Some(Kind::Franchise) => uses.get(key).is_some_and(|n| n[0] + n[1] >= 2),
            _ => true,
        };
        for ((id, domain, same_as, rating, runtime_s, episodes, _), feats) in described {
            let fold = (domain, same_as.unwrap_or_else(|| format!("id:{id}")));
            if let Some(&t) = folded.get(&fold) {
                lib.titles[t].copies.push(id.clone());
                lib.titles[t].episodes = lib.titles[t].episodes.max(episodes);
                lib.by_item.insert(id, t);
                continue;
            }
            let mut fs = vec![];
            for f in feats.into_iter().filter(|f| kept(&f.key)) {
                if let Some(i) = lib.vocab.add(&f.key, &f.label) {
                    fs.push((i, f.weight));
                }
            }
            let t = lib.titles.len();
            folded.insert(fold, t);
            lib.by_item.insert(id.clone(), t);
            lib.titles.push(Title { id: id.clone(), domain, copies: vec![id], rating, runtime_s, episodes, features: fs });
        }
        let n = lib.vocab.keys.len();
        for domain in Domain::ALL {
            let titles: Vec<&Title> = lib.titles.iter().filter(|t| t.domain == domain).collect();
            let count = titles.len().max(1) as f64;
            let mut share = vec![0.0; n];
            let mut df = vec![0.0; n];
            for t in &titles {
                for &(f, w) in &t.features {
                    share[f as usize] += f64::from(w) / count;
                    df[f as usize] += 1.0;
                }
            }
            lib.idf[d(domain)] = df.iter().map(|x| (count / (1.0 + x)).ln().max(0.05)).collect();
            lib.share[d(domain)] = share;
        }
        lib.features = lib.titles.iter().map(|t| t.features.clone()).collect();
        lib
    }
}

/// One person's history, as the engine reads it.
#[derive(Debug, Default, Clone)]
pub struct History {
    pub movie_plays: HashMap<usize, Vec<Play>>,
    /// Per show, per episode id: its plays and runtime.
    pub episode_plays: HashMap<usize, HashMap<String, (Vec<Play>, i64)>>,
    /// Item ids Jellyfin or the person marked seen (films and episodes).
    pub marked: HashSet<String>,
    pub said: HashMap<usize, Said>,
    pub watchlist: HashSet<usize>,
    /// Feature preferences: (feature, level).
    pub preferences: Vec<(u32, i64)>,
    /// Titles they asked never to be recommended: a weak no to what they are made of.
    pub blocked: HashSet<usize>,
}

impl History {
    /// The history as it stood at `t`: plays started before it. Marks and what was said carry no reliable time, so a
    /// look back leaves them out.
    pub fn before(&self, t: i64) -> History {
        let keep = |ps: &Vec<Play>| ps.iter().copied().filter(|p| p.started_at < t).collect::<Vec<_>>();
        History {
            movie_plays: self.movie_plays.iter().map(|(k, v)| (*k, keep(v))).filter(|(_, v)| !v.is_empty()).collect(),
            episode_plays: self
                .episode_plays
                .iter()
                .map(|(k, eps)| (*k, eps.iter().map(|(e, (p, r))| (e.clone(), (keep(p), *r))).filter(|(_, (p, _))| !p.is_empty()).collect::<HashMap<_, _>>()))
                .filter(|(_, eps)| !eps.is_empty())
                .collect(),
            ..History::default()
        }
    }
}

/// Every title this person has a strength for, per domain.
pub fn strengths(lib: &Library, h: &History, now: i64) -> [HashMap<usize, Strength>; 2] {
    let mut out: [HashMap<usize, Strength>; 2] = [HashMap::new(), HashMap::new()];
    let marked = |t: &Title| t.copies.iter().any(|c| h.marked.contains(c));
    let mut movies: HashSet<usize> = h.movie_plays.keys().copied().collect();
    let mut shows: HashSet<usize> = h.episode_plays.keys().copied().collect();
    for &t in h.said.keys() {
        match lib.titles[t].domain {
            Domain::Movie => movies.insert(t),
            Domain::Show => shows.insert(t),
        };
    }
    for (i, t) in lib.titles.iter().enumerate() {
        if t.domain == Domain::Movie && marked(t) {
            movies.insert(i);
        }
    }
    for t in movies {
        let title = &lib.titles[t];
        let plays = h.movie_plays.get(&t).map(Vec::as_slice).unwrap_or(&[]);
        let said = h.said.get(&t).copied().unwrap_or_default();
        if let Some(s) = signals::movie(plays, title.runtime_s, marked(title), said, now) {
            out[0].insert(t, s);
        }
    }
    for t in shows {
        let title = &lib.titles[t];
        let eps: Vec<Episode> = h
            .episode_plays
            .get(&t)
            .map(|m| m.iter().map(|(id, (plays, runtime_s))| Episode { plays: plays.clone(), runtime_s: *runtime_s, marked_seen: h.marked.contains(id) }).collect())
            .unwrap_or_default();
        let said = h.said.get(&t).copied().unwrap_or_default();
        if let Some(s) = signals::show(&eps, title.episodes, said, now) {
            out[1].insert(t, s);
        }
    }
    out
}

/// One stored score.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub title: usize,
    pub domain: Domain,
    pub points: f64,
    /// A wildcard candidate: mostly made of what they have not watched, nothing they clearly dislike, and well rated.
    pub wild: bool,
    pub because: Vec<(u32, f64)>,
    /// Already watched (a show: started). Scored all the same, for when they ask to see what they watched too.
    pub seen: bool,
}

/// A person's tastes for both domains, each with the other's filling its gaps.
pub fn tastes(lib: &Library, h: &History, strengths: &[HashMap<usize, Strength>; 2], p: &Params, now: i64) -> [Taste; 2] {
    let facts = |i: usize| -> Vec<Fact> {
        let mut f: Vec<Fact> = strengths[i].iter().map(|(t, s)| Fact { title: *t, s: s.value, weight: s.weight, at: s.at }).collect();
        for b in &h.blocked {
            if usize::from(lib.titles[*b].domain == Domain::Show) == i && !strengths[i].contains_key(b) {
                f.push(Fact { title: *b, s: -0.2, weight: 0.5, at: now });
            }
        }
        f
    };
    let own: Vec<Taste> = (0..2)
        .map(|i| taste::taste(&facts(i), &taste::Library { titles: &lib.features, share: &lib.share[i], kinds: &lib.vocab.kinds }, &p.taste, now))
        .collect();
    let mut out = [own[0].clone(), own[1].clone()];
    for i in 0..2 {
        let other = &own[1 - i];
        for (&f, &a) in &other.affinity {
            let kind = lib.vocab.kinds[f as usize];
            let lend = p.cross * carries(kind);
            if lend == 0.0 {
                continue;
            }
            let e = own[i].exposure(f);
            let sure = e / (e + p.taste.k);
            *out[i].affinity.entry(f).or_insert(0.0) += lend * (1.0 - sure) * a;
        }
        for &(f, level) in &h.preferences {
            let v = out[i].affinity.entry(f).or_insert(0.0);
            *v = (*v + preference(level)).clamp(-1.0, 1.0);
        }
    }
    out
}

/// Every film and show this person has not watched (a show: not started), with its points.
pub fn score_person(lib: &Library, h: &History, p: &Params, now: i64) -> Vec<Row> {
    let st = strengths(lib, h, now);
    let tastes = tastes(lib, h, &st, p, now);
    let mut rows = vec![];
    for (t, title) in lib.titles.iter().enumerate() {
        let i = d(title.domain);
        let own = st[i].get(&t);
        let seen = own.is_some_and(|s| s.done);
        let taste = &tastes[i];
        let weights = p.weights[i];
        let s = score::score(&title.features, &lib.vocab.kinds, &lib.idf[i], |f| taste.of(f), &weights);
        let mut points = s.points + score::quality(title.rating);
        if let Some(own) = own {
            points += p.own * own.value;
        }
        if h.watchlist.contains(&t) {
            points += p.watchlist;
        }
        let total: f32 = title.features.iter().map(|(_, w)| w).sum();
        let unknown: f32 = title.features.iter().filter(|(f, _)| taste.exposure(*f) < 0.5).map(|(_, w)| w).sum();
        let disliked = title.features.iter().any(|(f, _)| taste.of(*f) < -0.5);
        let wild = total > 0.0 && unknown / total >= 0.5 && !disliked && title.rating.is_some_and(|r| r >= 6.5);
        rows.push(Row { title: t, domain: title.domain, points, wild: wild && !seen, because: s.because, seen });
    }
    rows
}

/// Everything read at once.
pub struct Snapshot {
    pub library: Library,
    pub people: Vec<(String, History)>,
}

/// A title as read: id, domain, what makes copies one, rating, runtime, episodes, and its description.
pub type DescribedRow = (String, Domain, Option<String>, Option<f64>, i64, usize, Described);

fn json_list(raw: Option<String>) -> Vec<String> {
    raw.and_then(|r| serde_json::from_str::<Vec<String>>(&r).ok()).unwrap_or_default()
}

/// What makes two items one title: the same kind and the same TMDB id (else IMDb, else TVDB).
fn same_as(provider_ids: Option<&str>) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(provider_ids?).ok()?;
    ["Tmdb", "Imdb", "Tvdb"].iter().find_map(|k| v.get(*k).and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()).map(|s| format!("{}:{}", k.to_lowercase(), s.trim())))
}

pub fn read(c: &Connection) -> Result<Snapshot> {
    let mut episodes_of: HashMap<String, (usize, i64, i64)> = HashMap::new();
    let mut episode_runtime: HashMap<String, (String, i64)> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT id, series_id, runtime_s FROM items WHERE type = 'Episode' AND removed = 0 AND series_id IS NOT NULL")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (id, series, runtime): (String, String, Option<i64>) = (r.get(0)?, r.get(1)?, r.get(2)?);
            let e = episodes_of.entry(series.clone()).or_default();
            e.0 += 1;
            if let Some(rt) = runtime.filter(|x| *x > 0) {
                e.1 += rt;
                e.2 += 1;
            }
            episode_runtime.insert(id, (series, runtime.unwrap_or(0)));
        }
    }
    let mut people: HashMap<String, Vec<(String, String, String, i64)>> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT item_id, kind, person_id, name, sort FROM item_people")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            people.entry(r.get(0)?).or_default().push((r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?));
        }
    }
    let mut collections: HashMap<String, Vec<(String, String)>> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT ci.item_id, s.id, s.name FROM collection_items ci JOIN collections s ON s.id = ci.collection_id ORDER BY s.id")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            collections.entry(r.get(0)?).or_default().push((r.get(1)?, r.get(2)?));
        }
    }
    let mut described: Vec<DescribedRow> = vec![];
    {
        let mut stmt = c.prepare(
            "SELECT id, type, production_year, runtime_s, community_rating, genres, studios, original_language, provider_ids, name, tags
             FROM items WHERE removed = 0 AND type IN ('Movie', 'Series')",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            let domain = if r.get::<_, String>(1)? == "Movie" { Domain::Movie } else { Domain::Show };
            let (episodes, runtime_s) = match domain {
                Domain::Movie => (0, r.get::<_, Option<i64>>(3)?.unwrap_or(0)),
                Domain::Show => episodes_of.get(&id).map(|(n, sum, with)| (*n, if *with > 0 { sum / with } else { 0 })).unwrap_or((0, 0)),
            };
            let desc = Described {
                genres: json_list(r.get(5)?),
                studios: json_list(r.get(6)?),
                language: r.get(7)?,
                year: r.get(2)?,
                runtime_s: Some(runtime_s).filter(|x| *x > 0),
                people: people.remove(&id).unwrap_or_default(),
                name: r.get(9)?,
                tags: json_list(r.get(10)?),
                collections: collections.remove(&id).unwrap_or_default(),
            };
            described.push((id, domain, same_as(r.get::<_, Option<String>>(8)?.as_deref()), r.get(4)?, runtime_s, episodes, desc));
        }
    }
    let mut lib = Library::new(described);
    for (ep, (series, _)) in &episode_runtime {
        if let Some(&t) = lib.by_item.get(series) {
            lib.by_item.insert(ep.clone(), t);
        }
    }
    let mut hist: BTreeMap<String, History> = BTreeMap::new();
    {
        let mut stmt = c.prepare("SELECT id FROM users WHERE removed = 0 AND is_disabled = 0")?;
        for id in stmt.query_map([], |r| r.get::<_, String>(0))? {
            hist.insert(id?, History::default());
        }
    }
    {
        let mut stmt = c.prepare(
            "SELECT p.user_id, p.item_type, p.item_id, p.series_id, p.started_at, p.duration_s, p.position_s, p.runtime_s
             FROM visible_playbacks p WHERE p.item_type IN ('Movie', 'Episode')",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let user: String = r.get(0)?;
            let Some(h) = hist.get_mut(&user) else { continue };
            let (kind, item, series): (String, String, Option<String>) = (r.get(1)?, r.get(2)?, r.get(3)?);
            let play = Play { started_at: r.get(4)?, duration_s: r.get::<_, Option<i64>>(5)?.unwrap_or(0), position_s: r.get(6)? };
            let play_runtime: Option<i64> = r.get(7)?;
            if kind == "Movie" {
                if let Some(&t) = lib.by_item.get(&item) {
                    h.movie_plays.entry(t).or_default().push(play);
                }
            } else if let Some(&t) = series.as_ref().and_then(|s| lib.by_item.get(s)) {
                let runtime = episode_runtime.get(&item).map(|x| x.1).filter(|x| *x > 0).or(play_runtime).unwrap_or(0);
                h.episode_plays.entry(t).or_default().entry(item).or_insert_with(|| (vec![], runtime)).0.push(play);
            }
        }
    }
    {
        let mut stmt = c.prepare("SELECT user_id, item_id FROM user_items WHERE played = 1 UNION SELECT user_id, item_id FROM manual_seen")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (user, item): (String, String) = (r.get(0)?, r.get(1)?);
            if let Some(h) = hist.get_mut(&user) {
                // A marked episode makes its show one they started.
                if let Some((series, runtime)) = episode_runtime.get(&item)
                    && let Some(&t) = lib.by_item.get(series)
                {
                    h.episode_plays.entry(t).or_default().entry(item.clone()).or_insert_with(|| (vec![], *runtime));
                }
                h.marked.insert(item);
            }
        }
    }
    {
        let mut stmt = c.prepare("SELECT user_id, item_id FROM user_items WHERE is_favorite = 1")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (user, item): (String, String) = (r.get(0)?, r.get(1)?);
            if let (Some(h), Some(&t)) = (hist.get_mut(&user), lib.by_item.get(&item))
                && lib.titles[t].copies.contains(&item)
            {
                h.said.entry(t).or_default().favourite = true;
            }
        }
    }
    {
        let mut stmt = c.prepare("SELECT user_id, item_id, thumb, rating, at FROM rec_feedback")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (user, item): (String, String) = (r.get(0)?, r.get(1)?);
            if let (Some(h), Some(&t)) = (hist.get_mut(&user), lib.by_item.get(&item)) {
                let s = h.said.entry(t).or_default();
                s.thumb = r.get::<_, i64>(2)?.clamp(-1, 1) as i8;
                s.rating = r.get::<_, Option<i64>>(3)?.filter(|x| (1..=5).contains(x)).map(|x| x as u8);
                s.at = s.at.max(r.get(4)?);
            }
        }
    }
    {
        let mut stmt = c.prepare("SELECT user_id, item_id FROM watchlist WHERE item_id IS NOT NULL")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (user, item): (String, String) = (r.get(0)?, r.get(1)?);
            if let (Some(h), Some(&t)) = (hist.get_mut(&user), lib.by_item.get(&item)) {
                h.watchlist.insert(t);
            }
        }
    }
    {
        let mut stmt = c.prepare("SELECT user_id, feature, level FROM rec_preferences")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (user, feature, level): (String, String, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
            if let (Some(h), Some(f)) = (hist.get_mut(&user), lib.vocab.get(&feature)) {
                h.preferences.push((f, level));
            }
        }
    }
    {
        let mut stmt = c.prepare("SELECT user_id, target FROM rec_blocks WHERE target LIKE 'title:%'")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (user, target): (String, String) = (r.get(0)?, r.get(1)?);
            if let (Some(h), Some(&t)) = (hist.get_mut(&user), target.strip_prefix("title:").and_then(|id| lib.by_item.get(id))) {
                h.blocked.insert(t);
            }
        }
    }
    Ok(Snapshot { library: lib, people: hist.into_iter().collect() })
}

/// What a rebuild did, for the log.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    pub people: usize,
    pub titles: usize,
    pub scores: usize,
}

/// Work every score out again and store it, with the library's features for filters and blocks.
pub fn rebuild(c: &mut Connection, p: &Params, now: i64) -> Result<Done> {
    let snap = read(c)?;
    let lib = &snap.library;
    let scored: Vec<(String, Vec<Row>)> = snap.people.iter().map(|(id, h)| (id.clone(), score_person(lib, h, p, now))).collect();
    let tx = c.transaction()?;
    tx.execute_batch("DELETE FROM rec_scores; DELETE FROM rec_title_features; DELETE FROM rec_features; DELETE FROM rec_copies;")?;
    {
        let mut copy = tx.prepare("INSERT OR IGNORE INTO rec_copies(copy_id, item_id) VALUES (?1, ?2)")?;
        let mut tf = tx.prepare("INSERT OR IGNORE INTO rec_title_features(item_id, feature, weight) VALUES (?1, ?2, ?3)")?;
        let mut counts: Vec<[i64; 2]> = vec![[0, 0]; lib.vocab.keys.len()];
        for t in &lib.titles {
            for c in &t.copies {
                copy.execute(params![c, t.id])?;
            }
            for &(f, w) in &t.features {
                tf.execute(params![t.id, lib.vocab.keys[f as usize], f64::from(w)])?;
                counts[f as usize][d(t.domain)] += 1;
            }
        }
        let mut feat = tx.prepare("INSERT INTO rec_features(feature, label, movies, shows) VALUES (?1, ?2, ?3, ?4)")?;
        for (i, key) in lib.vocab.keys.iter().enumerate() {
            feat.execute(params![key, lib.vocab.labels[i], counts[i][0], counts[i][1]])?;
        }
        let mut ins = tx.prepare("INSERT INTO rec_scores(user_id, domain, item_id, score, wild, because, computed_at, seen) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
        for (user, rows) in &scored {
            for r in rows {
                let because: Vec<serde_json::Value> = r.because.iter().map(|(f, pts)| json!({ "f": lib.vocab.keys[*f as usize], "p": (pts * 100.0).round() / 100.0 })).collect();
                ins.execute(params![user, r.domain.code(), lib.titles[r.title].id, r.points, r.wild, serde_json::Value::Array(because).to_string(), now, r.seen])?;
            }
        }
    }
    // Shown long ago tires nothing any more (`pick::fatigue` looks back 30 days).
    tx.execute("DELETE FROM rec_impressions WHERE shown_at < ?1", [now - 60 * signals::DAY])?;
    tx.commit()?;
    Ok(Done { people: scored.len(), titles: lib.titles.len(), scores: scored.iter().map(|(_, r)| r.len()).sum() })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const NOW: i64 = 1_800_000_000;

    pub fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c
    }

    /// alice loves superhero films and never watches horror; bob has watched nothing. Two copies of one film.
    pub fn library(c: &Connection) {
        c.execute_batch(
            r#"INSERT INTO users(id, name, is_admin, is_disabled, removed, updated_at) VALUES ('alice', 'alice', 0, 0, 0, 0), ('bob', 'bob', 0, 0, 0, 0);
               INSERT INTO items(id, type, name, production_year, runtime_s, community_rating, genres, studios, provider_ids, library_id, removed, updated_at) VALUES
                 ('hero1', 'Movie', 'Hero One', 2010, 6000, 7.0, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"1"}', 'films', 0, 0),
                 ('hero2', 'Movie', 'Hero Two', 2012, 6000, 7.0, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"2"}', 'films', 0, 0),
                 ('hero3', 'Movie', 'Hero Three', 2014, 6000, 7.0, '["Superhero","Action"]', '["Studio B"]', '{"Tmdb":"3"}', 'films', 0, 0),
                 ('hero3uhd', 'Movie', 'Hero Three', 2014, 6000, 7.0, '["Superhero","Action"]', '["Studio B"]', '{"Tmdb":"3"}', 'films4k', 0, 0),
                 ('heroh', 'Movie', 'Hero Horror', 2020, 6000, 7.0, '["Superhero","Horror"]', '["Studio C"]', '{"Tmdb":"4"}', 'films', 0, 0),
                 ('horror1', 'Movie', 'Horror One', 2020, 6000, 7.0, '["Horror"]', '["Studio C"]', '{"Tmdb":"5"}', 'films', 0, 0),
                 ('horror2', 'Movie', 'Horror Two', 2021, 6000, 7.0, '["Horror"]', '["Studio C"]', '{"Tmdb":"6"}', 'films', 0, 0),
                 ('drama1', 'Movie', 'Drama One', 1990, 6000, 7.0, '["Drama"]', '["Studio D"]', '{"Tmdb":"7"}', 'films', 0, 0),
                 ('show1', 'Series', 'Low Orbit', 2021, 0, 8.0, '["Action & Adventure"]', '["Network"]', '{"Tmdb":"90"}', 'shows', 0, 0),
                 ('s1e1', 'Episode', 'Pilot', NULL, 2600, NULL, NULL, NULL, NULL, 'shows', 0, 0),
                 ('s1e2', 'Episode', 'Two', NULL, 2600, NULL, NULL, NULL, NULL, 'shows', 0, 0);
               UPDATE items SET series_id = 'show1' WHERE type = 'Episode';
               INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
                 ('jellystat', 'alice', 'alice', 'hero1', 'Hero One', 'Movie', 1700000000, 1700006000, 5900),
                 ('jellystat', 'alice', 'alice', 'hero1', 'Hero One', 'Movie', 1750000000, 1750006000, 5900),
                 ('jellystat', 'alice', 'alice', 'hero2', 'Hero Two', 'Movie', 1760000000, 1760006000, 5900);"#,
        )
        .unwrap();
    }

    fn scores(c: &Connection, user: &str) -> Vec<(String, f64)> {
        c.prepare("SELECT item_id, score FROM rec_scores WHERE user_id = ?1 AND domain = 'movie' AND seen = 0 ORDER BY score DESC")
            .unwrap()
            .query_map([user], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn a_tag_counts_on_three_titles_and_a_franchise_on_two() {
        let mut c = conn();
        library(&c);
        c.execute_batch(
            r#"INSERT INTO items(id, type, name, production_year, runtime_s, genres, provider_ids, library_id, removed, updated_at) VALUES
                 ('pf1', 'Movie', 'Pratfall', 2015, 6000, '["Comedy"]', '{"Tmdb":"301"}', 'films', 0, 0),
                 ('pf3', 'Movie', 'Pratfall 3', 2018, 6000, '["Comedy"]', '{"Tmdb":"302"}', 'films', 0, 0);
               UPDATE items SET tags = '["time travel", "only here", "duringcreditsstinger"]' WHERE id IN ('hero1', 'hero2');
               UPDATE items SET tags = '["time travel", "duringcreditsstinger"]' WHERE id = 'drama1';"#,
        )
        .unwrap();
        // Enough other films that three are a rare tag, not one on every other title.
        for n in 0..20 {
            c.execute("INSERT INTO items(id, type, name, genres, provider_ids, library_id, removed, updated_at) VALUES (?1, 'Movie', ?2, '[\"Drama\"]', ?3, 'films', 0, 0)", [format!("x{n}"), format!("Unlike Any {n}x"), format!("{{\"Tmdb\":\"9{n}\"}}")]).unwrap();
        }
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        let has = |f: &str| -> i64 { c.query_row("SELECT COUNT(*) FROM rec_title_features WHERE feature = ?1", [f], |r| r.get(0)).unwrap() };
        assert_eq!(has("tag:time travel"), 3);
        assert_eq!(has("tag:only here"), 0, "two titles are not enough for a tag");
        assert_eq!(has("franchise:name:pratfall"), 2, "Pratfall and Pratfall 3");
        assert_eq!(has("franchise:name:drama one"), 0, "a name of its own is no franchise");
        assert_eq!(has("tag:duringcreditsstinger"), 0, "noise");
    }

    #[test]
    fn what_alice_has_seen_is_not_recommended_and_what_she_loves_comes_first() {
        let mut c = conn();
        library(&c);
        let done = rebuild(&mut c, &Params::default(), NOW).unwrap();
        assert_eq!(done.people, 2);
        let s = scores(&c, "alice");
        let ids: Vec<&str> = s.iter().map(|x| x.0.as_str()).collect();
        assert!(!ids.contains(&"hero1") && !ids.contains(&"hero2"), "{ids:?}");
        let watched: Vec<String> = c.prepare("SELECT item_id FROM rec_scores WHERE user_id = 'alice' AND seen = 1 ORDER BY 1").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(watched, ["hero1", "hero2"], "what they watched is scored too, marked");
        assert_eq!(ids[0], "hero3", "{s:?}");
        let pos = |id: &str| ids.iter().position(|x| *x == id).unwrap();
        assert!(pos("heroh") < pos("horror1"), "the superhero half of a superhero horror film counts: {s:?}");
    }

    #[test]
    fn copies_of_one_title_are_one() {
        let mut c = conn();
        library(&c);
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        let ids: Vec<String> = scores(&c, "alice").into_iter().map(|x| x.0).collect();
        assert_eq!(ids.iter().filter(|i| i.starts_with("hero3")).count(), 1);
        let copies: i64 = c.query_row("SELECT COUNT(*) FROM rec_copies WHERE item_id = 'hero3'", [], |r| r.get(0)).unwrap();
        assert_eq!(copies, 2);
    }

    #[test]
    fn somebody_with_no_history_still_gets_every_title_scored_by_the_library() {
        let mut c = conn();
        library(&c);
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        assert_eq!(scores(&c, "bob").len(), 7);
        let shows: i64 = c.query_row("SELECT COUNT(*) FROM rec_scores WHERE user_id = 'bob' AND domain = 'show' AND seen = 0", [], |r| r.get(0)).unwrap();
        assert_eq!(shows, 1);
    }

    #[test]
    fn a_started_show_is_not_recommended_and_its_episodes_belong_to_it() {
        let mut c = conn();
        library(&c);
        c.execute_batch("INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s) VALUES ('jellystat', 'bob', 'bob', 's1e1', 'Pilot', 'Episode', 'show1', 1790000000, 1790002600, 2500);").unwrap();
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        let shows: i64 = c.query_row("SELECT COUNT(*) FROM rec_scores WHERE user_id = 'bob' AND domain = 'show' AND seen = 0", [], |r| r.get(0)).unwrap();
        assert_eq!(shows, 0);
    }

    #[test]
    fn a_dislike_and_a_watchlist_entry_move_an_unwatched_title_and_a_preference_moves_its_genre() {
        let mut c = conn();
        library(&c);
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        let before: HashMap<String, f64> = scores(&c, "bob").into_iter().collect();
        c.execute_batch(
            "INSERT INTO rec_feedback(user_id, item_id, thumb, rating, at) VALUES ('bob', 'drama1', -1, NULL, 1799999000);
             INSERT INTO watchlist(user_id, kind, item_id, title, added_at) VALUES ('bob', 'Movie', 'horror1', 'Horror One', 1799999000);
             INSERT INTO rec_preferences(user_id, feature, label, level, at) VALUES ('bob', 'genre:superhero', 'Superhero', 2, 1799999000);",
        )
        .unwrap();
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        let after: HashMap<String, f64> = scores(&c, "bob").into_iter().collect();
        assert!(after["drama1"] < before["drama1"] - 1.0, "{before:?} {after:?}");
        assert!(after["horror1"] > before["horror1"]);
        assert!(after["hero1"] > before["hero1"] + 0.3 && after["hero1"] > after["horror2"] + 0.5, "a loved genre lifts its titles above the rest: {before:?} {after:?}");
        assert!(after["horror2"] < after["horror1"], "the watchlist moves only its own title");
    }

    #[test]
    fn a_look_back_sees_only_what_was_played_before() {
        let c = conn();
        library(&c);
        let snap = read(&c).unwrap();
        let alice = &snap.people.iter().find(|(id, _)| id == "alice").unwrap().1;
        let then = alice.before(1_755_000_000);
        assert_eq!(then.movie_plays.values().map(Vec::len).sum::<usize>(), 2);
        assert!(then.said.is_empty());
    }
}
