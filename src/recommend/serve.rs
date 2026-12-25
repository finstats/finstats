//! What the pages ask for: a draw from a person's stored scores (`draw`), and what they tell the engine (a thumb or a
//! rating, a block, a preference, their own randomness). Everything here acts on one person, the caller, and nothing
//! here works a score out: a draw is a few reads and a weighted shuffle.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use serde_json::{Value, json};

use super::Domain;
use super::features::Kind;
use super::pick;
use crate::access::Access;
use crate::db::rusqlite::{Connection, OptionalExtension, params, params_from_iter, types::Value as SqlValue};

/// The most titles one draw returns.
pub const MAX_COUNT: usize = 50;
/// The core of a pool: the best titles a draw mostly comes from.
const CORE_MAX: usize = 300;
/// At most this share of one draw shares a genre.
const SAME_GENRE: f64 = 0.5;
/// At most this many of one franchise (`family`) in a draw, while there is anything else to show.
const SAME_FAMILY: usize = 2;
/// This many of one collection among a person's best matches are shown as the collection, once, rather than each film.
const AS_COLLECTION: usize = 3;

/// A person's randomness and wildcard share: their own where they chose one, else the server's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chance {
    pub randomness: i64,
    pub wildcard_pct: i64,
}

pub fn chance(c: &Connection, user_id: &str, server: Chance) -> Result<(Chance, Option<i64>, Option<i64>)> {
    let own: Option<(Option<i64>, Option<i64>)> = c.query_row("SELECT randomness, wildcard_pct FROM rec_settings WHERE user_id = ?1", [user_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (r, w) = own.unwrap_or((None, None));
    Ok((Chance { randomness: r.unwrap_or(server.randomness).clamp(0, 100), wildcard_pct: w.unwrap_or(server.wildcard_pct).clamp(0, 50) }, r, w))
}

/// One title in a person's pool.
struct Candidate {
    id: String,
    shown_id: String,
    score: f64,
    wild: bool,
    seen: bool,
}

/// What a draw is for: films or shows, only titles with a feature when one is given, and how many.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    pub domain: Domain,
    pub feature: Option<&'a str>,
    pub count: usize,
    /// Titles they already watched as well: Hide what I've watched turned off.
    pub seen: bool,
    /// Three or more of one collection among the best matches as one card (`AS_COLLECTION`); off, each film is its own,
    /// still at most two of a collection.
    pub collections: bool,
    /// Their best matches, best first, with no chance in it: the Best matches tab. Not remembered as shown, so looking
    /// at the list does not tire the draws.
    pub best: bool,
}

/// Draw titles for `user_id`: from what they may see, never what they blocked. Mostly from the core of the pool, a
/// wildcard share from further down, each draw different, a title shown often lately and not opened less likely. What
/// is drawn is remembered as shown. With `best`, their best matches in order instead, and nothing remembered.
/// Every title carries `match`: where it stands among everything of its domain scored for them (`match_pcts`).
pub fn draw(c: &Connection, user_id: &str, access: &Access, ask: Ask, chance: Chance, now: i64, uniform: impl FnMut() -> f64) -> Result<Vec<Value>> {
    draw_as(c, user_id, access, ask, chance, now, uniform, !ask.best)
}

/// A draw that is not remembered as shown, for the Jellyfin plugin (`export`): it fetches a few draws ahead for every
/// person, most of which nobody sees, so remembering them would tire titles nobody was shown. What the person was
/// shown on FinStats' own page still tires the plugin's draws.
pub fn draw_unremembered(c: &Connection, user_id: &str, access: &Access, ask: Ask, chance: Chance, now: i64, uniform: impl FnMut() -> f64) -> Result<Vec<Value>> {
    draw_as(c, user_id, access, ask, chance, now, uniform, false)
}

#[allow(clippy::too_many_arguments)]
fn draw_as(c: &Connection, user_id: &str, access: &Access, ask: Ask, chance: Chance, now: i64, mut uniform: impl FnMut() -> f64, remember: bool) -> Result<Vec<Value>> {
    let Ask { domain, feature, count, seen, collections: as_cards, best } = ask;
    let count = count.clamp(1, MAX_COUNT);
    let (clause, access_args) = access.items_sql("i");
    let mut args: Vec<SqlValue> = vec![user_id.to_string().into(), domain.code().to_string().into()];
    let filter = match feature {
        Some(f) => {
            args.push(f.to_string().into());
            "AND EXISTS (SELECT 1 FROM rec_title_features ff WHERE ff.item_id = s.item_id AND ff.feature = ?3)"
        }
        None => "",
    };
    let unseen = if seen { "" } else { "AND s.seen = 0" };
    // The access clause's places are numbered after ours: SQLite numbers a bare `?` by where it stands in the text, and
    // the clause stands before them.
    let clause = number_places(&clause, args.len() + 1);
    args.extend(access_args);
    let sql = format!(
        "SELECT s.item_id, s.score, s.wild, s.seen,
                (SELECT k.copy_id FROM rec_copies k JOIN items i ON i.id = k.copy_id WHERE k.item_id = s.item_id AND i.removed = 0 AND {clause} ORDER BY k.copy_id LIMIT 1) AS shown
         FROM rec_scores s
         WHERE s.user_id = ?1 AND s.domain = ?2 {filter} {unseen}
           AND NOT EXISTS (SELECT 1 FROM rec_blocks b WHERE b.user_id = s.user_id AND b.target = 'title:' || s.item_id)
           AND NOT EXISTS (SELECT 1 FROM rec_title_features tf JOIN rec_blocks b ON b.user_id = s.user_id AND b.target = tf.feature WHERE tf.item_id = s.item_id)
         ORDER BY s.score DESC, s.item_id"
    );
    let mut pool: Vec<Candidate> = vec![];
    {
        let mut stmt = c.prepare(&sql)?;
        let mut rows = stmt.query(params_from_iter(args.iter()))?;
        while let Some(r) = rows.next()? {
            if let Some(shown_id) = r.get::<_, Option<String>>(4)? {
                pool.push(Candidate { id: r.get(0)?, score: r.get(1)?, wild: r.get(2)?, seen: r.get(3)?, shown_id });
            }
        }
    }
    if pool.is_empty() {
        return Ok(vec![]);
    }
    let tired = if best { HashMap::new() } else { fatigue(c, user_id, now)? };
    let matched = match_pcts(c, user_id, domain)?;
    let z = pick::zscores(&pool.iter().map(|p| p.score).collect::<Vec<_>>());
    let keyed: Vec<f64> = pool.iter().zip(z).map(|(p, z)| z - tired.get(&p.id).copied().unwrap_or(0.0)).collect();
    let n = pool.len();
    let core_len = (count * 3).max(n / 4).min(CORE_MAX).min(n);
    let wild_k = ((count as f64) * chance.wildcard_pct as f64 / 100.0).round() as usize;
    // A collection with enough of its films among the best matches is one card: the best of them stands for it in the
    // draw, and the rest wait in the card, not beside it.
    let collection = collections_of(c, &pool)?;
    let mut in_core: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, cand) in pool.iter().enumerate().take(core_len) {
        if let Some(set) = collection.get(&cand.id) {
            in_core.entry(set.as_str()).or_default().push(i);
        }
    }
    let mut stands_for: HashMap<usize, String> = HashMap::new();
    let mut waiting: HashSet<usize> = HashSet::new();
    for (set, members) in &in_core {
        if !as_cards || members.len() < AS_COLLECTION {
            continue;
        }
        let top = *members.iter().max_by(|a, b| keyed[**a].total_cmp(&keyed[**b]).then(b.cmp(a))).expect("members");
        stands_for.insert(top, (*set).to_string());
        waiting.extend((0..n).filter(|i| *i != top && collection.get(&pool[*i].id).is_some_and(|s| s == set)));
    }
    let ordered: Vec<usize> = if best {
        (0..n).filter(|i| !waiting.contains(i)).take(count).collect()
    } else {
        // Wildcards: further down than the core, but from the better half, and made of what they have not watched.
        let wild_pool: Vec<usize> = (core_len..n).filter(|i| pool[*i].wild && !waiting.contains(i) && (*i as f64) < n as f64 * 0.5).collect();
        let wild_pool = if wild_pool.is_empty() { (core_len..n).filter(|i| pool[*i].wild && !waiting.contains(i)).collect() } else { wild_pool };
        let t = pick::temperature(chance.randomness);
        let groups = groups_of(c, &pool, &collection)?;
        let mut picked: Vec<usize> = vec![];
        let mut per_group: HashMap<String, usize> = HashMap::new();
        let cap = ((count as f64) * SAME_GENRE).ceil().max(1.0) as usize;
        let mut take = |order: Vec<usize>, want: usize, picked: &mut Vec<usize>, strict: bool| {
            let mut got = 0;
            for i in order {
                if got >= want {
                    break;
                }
                if picked.contains(&i) || waiting.contains(&i) {
                    continue;
                }
                let gs = groups.get(&pool[i].id).cloned().unwrap_or_default();
                let full = |g: &String| per_group.get(g).copied().unwrap_or(0) >= if g.starts_with("family:") { SAME_FAMILY } else { cap };
                if strict && gs.iter().any(full) {
                    continue;
                }
                for g in gs {
                    *per_group.entry(g).or_default() += 1;
                }
                picked.push(i);
                got += 1;
            }
        };
        let core_keys: Vec<f64> = keyed[..core_len].to_vec();
        let wild_keys: Vec<f64> = wild_pool.iter().map(|i| keyed[*i]).collect();
        let wild_order: Vec<usize> = pick::draw_order(&wild_keys, t, &mut uniform).into_iter().map(|j| wild_pool[j]).collect();
        take(wild_order, wild_k.min(wild_pool.len()), &mut picked, true);
        let wild_got = picked.len();
        let core_order = pick::draw_order(&core_keys, t, &mut uniform);
        take(core_order.clone(), count - wild_got, &mut picked, true);
        // Too few for the genre and franchise rules (a small pool, a filter on one genre): fill without them.
        take(core_order, count.saturating_sub(picked.len()), &mut picked, false);
        if picked.len() < count {
            let rest = pick::draw_order(&keyed[core_len..], t, &mut uniform).into_iter().map(|j| j + core_len).collect();
            take(rest, count - picked.len(), &mut picked, false);
        }
        // The wildcards go among the rest, not first.
        let mut ordered: Vec<usize> = picked[wild_got..].to_vec();
        for w in &picked[..wild_got] {
            let at = ((uniform() * (ordered.len() + 1) as f64) as usize).min(ordered.len());
            ordered.insert(at, *w);
        }
        ordered
    };
    let mut out = vec![];
    {
        let mut shown = c.prepare("INSERT INTO rec_impressions(user_id, item_id, shown_at) VALUES (?1, ?2, ?3)")?;
        let mut item = c.prepare("SELECT name, type, production_year, runtime_s, community_rating, image_tag, backdrop_tag, genres FROM items WHERE id = ?1")?;
        let mut card = |i: usize| -> Result<Option<Value>> {
            let cand = &pool[i];
            if remember {
                shown.execute(params![user_id, cand.id, now])?;
            }
            Ok(item
                .query_row([&cand.shown_id], |r| {
                    let genres: Vec<String> = r.get::<_, Option<String>>(7)?.and_then(|g| serde_json::from_str(&g).ok()).unwrap_or_default();
                    Ok(json!({
                        "id": cand.shown_id,
                        "name": r.get::<_, String>(0)?,
                        "type": r.get::<_, String>(1)?,
                        "year": r.get::<_, Option<i64>>(2)?,
                        "runtime_s": r.get::<_, Option<i64>>(3)?,
                        "community_rating": r.get::<_, Option<f64>>(4)?,
                        "image_tag": r.get::<_, Option<String>>(5)?,
                        "backdrop_tag": r.get::<_, Option<String>>(6)?,
                        "genres": genres,
                        "seen": cand.seen,
                        "match": matched.get(&cand.id).copied().unwrap_or(0),
                    }))
                })
                .optional()?)
        };
        for i in ordered {
            let Some(set) = stands_for.get(&i) else {
                if let Some(v) = card(i)? {
                    out.push(v);
                }
                continue;
            };
            // The collection: its films in this person's order, the best first, and its name.
            let mut members: Vec<usize> = (0..n).filter(|j| collection.get(&pool[*j].id) == Some(set)).collect();
            members.sort_by(|a, b| keyed[*b].total_cmp(&keyed[*a]).then(a.cmp(b)));
            let mut films = vec![];
            for j in &members {
                if let Some(v) = card(*j)? {
                    films.push(v);
                }
            }
            let name: String = c.query_row("SELECT name FROM collections WHERE id = ?1", [set], |r| r.get(0)).optional()?.unwrap_or_default();
            let Some(first) = films.first() else { continue };
            out.push(json!({
                "id": set,
                "type": "BoxSet",
                "name": name,
                "poster_id": first["id"],
                "genres": first["genres"],
                "seen": films.iter().all(|f| f["seen"] == true),
                "match": first["match"],
                "items": films,
            }));
        }
    }
    Ok(out)
}

/// A title's franchise, as well as a name says it: its first word that is not an article ("Jackass 3D" and "Jackass:
/// The Movie" are one, "The Hobbit: ..." are one). Rough (Star Wars and Star Trek are one too), and only ever a limit on
/// how many share a draw, so a wrong guess costs a little variety and nothing else.
fn family(name: &str) -> String {
    let words: Vec<String> = name
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.iter().find(|w| !matches!(w.as_str(), "the" | "a" | "an")).or(words.first()).cloned().unwrap_or_default()
}

/// How well each title matches this person, 0 to 100: the share of what they have not watched of its domain that it
/// beats, so their best match not yet watched is 100 (a film they watched and loved is 100 too). The same yardstick
/// whatever the switches show, so a number does not move when Hide what I've watched is turned off.
fn match_pcts(c: &Connection, user_id: &str, domain: Domain) -> Result<HashMap<String, i64>> {
    let mut stmt = c.prepare("SELECT item_id, score, seen FROM rec_scores WHERE user_id = ?1 AND domain = ?2")?;
    let rows: Vec<(String, f64, bool)> = stmt.query_map(params![user_id, domain.code()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
    let mut yardstick: Vec<f64> = rows.iter().filter(|r| !r.2).map(|r| r.1).collect();
    if yardstick.is_empty() {
        yardstick = rows.iter().map(|r| r.1).collect();
    }
    yardstick.sort_by(f64::total_cmp);
    let last = yardstick.len().saturating_sub(1).max(1) as f64;
    Ok(rows
        .into_iter()
        .map(|(id, score, _)| {
            let beats = yardstick.partition_point(|s| *s < score) as f64;
            (id, (beats * 100.0 / last).round().min(100.0) as i64)
        })
        .collect())
}

/// Every bare `?` in `sql` numbered in order from `first`.
pub(super) fn number_places(sql: &str, first: usize) -> String {
    let mut out = String::with_capacity(sql.len() + 8);
    let mut n = first;
    let mut chars = sql.chars().peekable();
    while let Some(ch) = chars.next() {
        out.push(ch);
        if ch == '?' && !chars.peek().is_some_and(|c| c.is_ascii_digit()) {
            out.push_str(&n.to_string());
            n += 1;
        }
    }
    out
}

/// The Jellyfin collection each title of the pool is in (through any of its copies); one in several, the first by id.
fn collections_of(c: &Connection, pool: &[Candidate]) -> Result<HashMap<String, String>> {
    let ids: HashSet<&str> = pool.iter().map(|p| p.id.as_str()).collect();
    let mut out: HashMap<String, String> = HashMap::new();
    let mut stmt = c.prepare(
        "SELECT COALESCE(k.item_id, ci.item_id), ci.collection_id FROM collection_items ci LEFT JOIN rec_copies k ON k.copy_id = ci.item_id ORDER BY ci.collection_id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        if ids.contains(id.as_str()) {
            out.entry(id).or_insert(r.get(1)?);
        }
    }
    Ok(out)
}

/// Each title's genres and its franchise (`family:`: its Jellyfin collection, else a guess from its name), for the
/// draw's rules against ten dramas or four sequels in a row.
fn groups_of(c: &Connection, pool: &[Candidate], collection: &HashMap<String, String>) -> Result<HashMap<String, Vec<String>>> {
    let ids: HashSet<&str> = pool.iter().map(|p| p.id.as_str()).collect();
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    let mut named = c.prepare("SELECT name FROM items WHERE id = ?1")?;
    for id in &ids {
        let family = match collection.get(*id) {
            Some(set) => Some(format!("family:collection:{set}")),
            None => named.query_row([id], |r| r.get::<_, String>(0)).optional()?.map(|name| format!("family:{}", family(&name))),
        };
        if let Some(f) = family {
            out.entry((*id).to_string()).or_default().push(f);
        }
    }
    let mut stmt = c.prepare("SELECT item_id, feature FROM rec_title_features WHERE feature LIKE 'genre:%'")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        if ids.contains(id.as_str()) {
            out.entry(id).or_default().push(r.get(1)?);
        }
    }
    Ok(out)
}

/// How tired each title is of being shown to this person (`pick::fatigue`), from the last 30 days.
fn fatigue(c: &Connection, user_id: &str, now: i64) -> Result<HashMap<String, f64>> {
    let mut shown: HashMap<String, Vec<i64>> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT item_id, shown_at FROM rec_impressions WHERE user_id = ?1 AND shown_at > ?2")?;
        let mut rows = stmt.query(params![user_id, now - 30 * super::signals::DAY])?;
        while let Some(r) = rows.next()? {
            shown.entry(r.get(0)?).or_default().push(r.get(1)?);
        }
    }
    let mut opened: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = c.prepare("SELECT item_id, at FROM rec_opened WHERE user_id = ?1")?;
        let mut rows = stmt.query([user_id])?;
        while let Some(r) = rows.next()? {
            opened.insert(r.get(0)?, r.get(1)?);
        }
    }
    Ok(shown.into_iter().map(|(id, at)| (id.clone(), pick::fatigue(&at, opened.get(&id).copied(), now))).collect())
}

/// The title (its first copy) an item id is, among films and shows.
pub fn title_of(c: &Connection, item_id: &str) -> Result<Option<(String, String)>> {
    let id = item_id.to_string();
    Ok(c.query_row(
        "SELECT COALESCE((SELECT k.item_id FROM rec_copies k WHERE k.copy_id = i.id), i.id), i.name FROM items i WHERE i.id = ?1 AND i.type IN ('Movie', 'Series')",
        [&id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?)
}

/// Why a title scored what it did for this person, for the page to say when they ask: its `match`, the features that
/// counted most (stored with the score as `because`, the five largest either way) each with how many titles of that
/// domain they watched have it and a few of them, the bit Jellyfin's rating added, and the watchlist. `None`: no such
/// title, none they may see, or not scored for them.
pub fn why(c: &Connection, user_id: &str, access: &Access, item_id: &str) -> Result<Option<Value>> {
    let id = item_id.to_string();
    let Some((title, name)) = title_of(c, &id)? else { return Ok(None) };
    let (clause, args) = access.items_sql("i");
    let mut all: Vec<SqlValue> = vec![id.clone().into()];
    let clause = number_places(&clause, 2);
    all.extend(args);
    let visible: bool = c.query_row(&format!("SELECT EXISTS (SELECT 1 FROM items i WHERE i.id = ?1 AND {clause})"), params_from_iter(all.iter()), |r| r.get(0))?;
    if !visible {
        return Ok(None);
    }
    let row: Option<(String, bool, String)> = c
        .query_row("SELECT domain, seen, because FROM rec_scores WHERE user_id = ?1 AND item_id = ?2", params![user_id, title], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let Some((code, seen, because)) = row else { return Ok(None) };
    let Some(domain) = Domain::parse(&code) else { return Ok(None) };
    let matched = match_pcts(c, user_id, domain)?.get(&title).copied().unwrap_or(0);
    let parts: Vec<Value> = serde_json::from_str(&because).unwrap_or_default();
    let mut label = c.prepare("SELECT label FROM rec_features WHERE feature = ?1")?;
    // Other titles of this domain they watched with the feature, the best liked first (a watched title's score carries how much
    // they took to it).
    let mut watched = c.prepare(
        "SELECT i.name FROM rec_scores s JOIN rec_title_features f ON f.item_id = s.item_id JOIN items i ON i.id = s.item_id
         WHERE s.user_id = ?1 AND s.domain = ?2 AND s.seen = 1 AND f.feature = ?3 AND s.item_id <> ?4 ORDER BY s.score DESC, i.name",
    )?;
    let mut reasons = vec![];
    for part in parts {
        let (Some(feature), Some(points)) = (part["f"].as_str(), part["p"].as_f64()) else { continue };
        let names: Vec<String> = watched.query_map(params![user_id, code, feature, title], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let label: String = label.query_row([feature], |r| r.get(0)).optional()?.unwrap_or_else(|| feature.split_once(':').map(|x| x.1).unwrap_or(feature).to_string());
        let kind = Kind::of(feature).map(|k| k.code()).unwrap_or("");
        reasons.push(json!({ "feature": feature, "kind": kind, "label": label, "points": points, "watched": names.len(), "examples": names.into_iter().take(3).collect::<Vec<_>>() }));
    }
    let rating: Option<f64> = c.query_row("SELECT community_rating FROM items WHERE id = ?1", [&title], |r| r.get(0)).optional()?.flatten();
    let on_watchlist: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM watchlist w LEFT JOIN rec_copies k ON k.copy_id = w.item_id WHERE w.user_id = ?1 AND COALESCE(k.item_id, w.item_id) = ?2)",
        params![user_id, title],
        |r| r.get(0),
    )?;
    Ok(Some(json!({
        "id": id,
        "name": name,
        "kind": domain.code(),
        "match": matched,
        "seen": seen,
        "reasons": reasons,
        "rating": rating,
        "rating_points": (super::score::quality(rating) * 100.0).round() / 100.0,
        "watchlist": on_watchlist,
    })))
}

/// A person opened a title they were shown: it is no longer tired.
pub fn opened(c: &Connection, user_id: &str, item_id: &str, now: i64) -> Result<bool> {
    let Some((title, _)) = title_of(c, item_id)? else { return Ok(false) };
    c.execute("INSERT INTO rec_opened(user_id, item_id, at) VALUES (?1, ?2, ?3) ON CONFLICT(user_id, item_id) DO UPDATE SET at = excluded.at", params![user_id, title, now])?;
    Ok(true)
}

/// What a person said about a title: their thumb and rating.
pub fn feedback(c: &Connection, user_id: &str, item_id: &str) -> Result<Option<(i64, Option<i64>)>> {
    let Some((title, _)) = title_of(c, item_id)? else { return Ok(None) };
    let row: Option<(i64, Option<i64>)> = c.query_row("SELECT thumb, rating FROM rec_feedback WHERE user_id = ?1 AND item_id = ?2", params![user_id, title], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(Some(row.unwrap_or((0, None))))
}

/// Keep a thumb (-1, 0, 1) and a rating (1 to 5, or none); both empty forgets it. `false`: no such title.
pub fn set_feedback(c: &Connection, user_id: &str, item_id: &str, thumb: i64, rating: Option<i64>, now: i64) -> Result<bool> {
    let Some((title, _)) = title_of(c, item_id)? else { return Ok(false) };
    if thumb == 0 && rating.is_none() {
        c.execute("DELETE FROM rec_feedback WHERE user_id = ?1 AND item_id = ?2", params![user_id, title])?;
    } else {
        c.execute(
            "INSERT INTO rec_feedback(user_id, item_id, thumb, rating, at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(user_id, item_id) DO UPDATE SET thumb = excluded.thumb, rating = excluded.rating, at = excluded.at",
            params![user_id, title, thumb, rating, now],
        )?;
    }
    Ok(true)
}

/// What a block or a preference names, said back: `(target as stored, label, films, shows)`. A title is `title:<id>`,
/// with its copies folded; a feature must be one the library has.
pub fn target(c: &Connection, raw: &str) -> Result<Option<(String, String, i64, i64)>> {
    if let Some(id) = raw.strip_prefix("title:") {
        let Some((title, name)) = title_of(c, id)? else { return Ok(None) };
        let movie: bool = c.query_row("SELECT type = 'Movie' FROM items WHERE id = ?1", [&title], |r| r.get(0)).optional()?.unwrap_or(false);
        return Ok(Some((format!("title:{title}"), name, i64::from(movie), i64::from(!movie))));
    }
    if Kind::of(raw).is_none() {
        return Ok(None);
    }
    Ok(c.query_row("SELECT feature, label, movies, shows FROM rec_features WHERE feature = ?1", [raw], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional()?)
}

/// Block a title or a feature for this person. `false`: nothing by that name.
pub fn block(c: &Connection, user_id: &str, raw: &str, now: i64) -> Result<bool> {
    let Some((t, label, ..)) = target(c, raw)? else { return Ok(false) };
    c.execute("INSERT OR IGNORE INTO rec_blocks(user_id, target, label, at) VALUES (?1, ?2, ?3, ?4)", params![user_id, t, label, now])?;
    Ok(true)
}

/// Undo a block. Taking away one that is not there is fine.
pub fn unblock(c: &Connection, user_id: &str, raw: &str) -> Result<()> {
    let stored = match raw.strip_prefix("title:") {
        Some(id) => title_of(c, id)?.map(|(t, _)| format!("title:{t}")).unwrap_or_else(|| raw.to_string()),
        None => raw.to_string(),
    };
    c.execute("DELETE FROM rec_blocks WHERE user_id = ?1 AND target = ?2", params![user_id, stored])?;
    Ok(())
}

pub fn blocks(c: &Connection, user_id: &str) -> Result<Vec<Value>> {
    let mut stmt = c.prepare("SELECT target, label, at FROM rec_blocks WHERE user_id = ?1 ORDER BY at DESC, target")?;
    let rows = stmt.query_map([user_id], |r| Ok(json!({ "target": r.get::<_, String>(0)?, "label": r.get::<_, String>(1)?, "at": r.get::<_, i64>(2)? })))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Keep a preference: love 2, like 1, dislike -1, avoid -2; 0 forgets it. `false`: no such feature.
pub fn set_preference(c: &Connection, user_id: &str, feature: &str, level: i64, now: i64) -> Result<bool> {
    if level == 0 {
        c.execute("DELETE FROM rec_preferences WHERE user_id = ?1 AND feature = ?2", params![user_id, feature])?;
        return Ok(true);
    }
    if feature.starts_with("title:") {
        return Ok(false);
    }
    let Some((f, label, ..)) = target(c, feature)? else { return Ok(false) };
    c.execute(
        "INSERT INTO rec_preferences(user_id, feature, label, level, at) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(user_id, feature) DO UPDATE SET level = excluded.level, at = excluded.at",
        params![user_id, f, label, level, now],
    )?;
    Ok(true)
}

pub fn preferences(c: &Connection, user_id: &str) -> Result<Vec<Value>> {
    let mut stmt = c.prepare("SELECT feature, label, level, at FROM rec_preferences WHERE user_id = ?1 ORDER BY level DESC, label")?;
    let rows = stmt.query_map([user_id], |r| Ok(json!({ "feature": r.get::<_, String>(0)?, "label": r.get::<_, String>(1)?, "level": r.get::<_, i64>(2)?, "at": r.get::<_, i64>(3)? })))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Keep a person's own randomness and wildcard share; `None` goes back to the server's.
pub fn set_chance(c: &Connection, user_id: &str, randomness: Option<i64>, wildcard_pct: Option<i64>, now: i64) -> Result<()> {
    if randomness.is_none() && wildcard_pct.is_none() {
        c.execute("DELETE FROM rec_settings WHERE user_id = ?1", [user_id])?;
    } else {
        c.execute(
            "INSERT INTO rec_settings(user_id, randomness, wildcard_pct, at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(user_id) DO UPDATE SET randomness = excluded.randomness, wildcard_pct = excluded.wildcard_pct, at = excluded.at",
            params![user_id, randomness, wildcard_pct, now],
        )?;
    }
    Ok(())
}

/// Features to filter on, prefer or block, the most common first: of one kind, of one domain, matching `q`.
pub fn features(c: &Connection, domain: Option<Domain>, kind: Option<Kind>, q: &str, limit: usize) -> Result<Vec<Value>> {
    let count = match domain {
        Some(Domain::Movie) => "movies",
        Some(Domain::Show) => "shows",
        None => "(movies + shows)",
    };
    let like = format!("%{}%", q.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
    let prefix = kind.map(|k| format!("{}:%", k.code())).unwrap_or_else(|| "%".into());
    let sql = format!("SELECT feature, label, movies, shows FROM rec_features WHERE {count} > 0 AND feature LIKE ?1 AND label LIKE ?2 ESCAPE '\\' ORDER BY {count} DESC, label LIMIT ?3");
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map(params![prefix, like, limit as i64], |r| {
        let feature: String = r.get(0)?;
        let kind = Kind::of(&feature).map(|k| k.code()).unwrap_or("");
        Ok(json!({ "feature": feature, "kind": kind, "label": r.get::<_, String>(1)?, "movies": r.get::<_, i64>(2)?, "shows": r.get::<_, i64>(3)? }))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommend::build::tests::{NOW, conn, library};
    use crate::recommend::build::{Params, rebuild};

    fn ready() -> Connection {
        let mut c = conn();
        library(&c);
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        c
    }

    fn seq(seed: u64) -> impl FnMut() -> f64 {
        let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            ((x >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
    }

    const CALM: Chance = Chance { randomness: 0, wildcard_pct: 0 };

    fn ids(v: &[Value]) -> Vec<String> {
        v.iter().map(|x| x["id"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn a_draw_is_of_one_domain_and_never_what_they_watched() {
        let c = ready();
        let films = ids(&draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: None, count: 10, seen: false, collections: true, best: false }, CALM, NOW, seq(1)).unwrap());
        assert_eq!(films.len(), 5, "{films:?}");
        assert!(!films.iter().any(|f| f == "hero1" || f == "hero2" || f == "show1"));
        let shows = ids(&draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Show, feature: None, count: 10, seen: false, collections: true, best: false }, CALM, NOW, seq(1)).unwrap());
        assert_eq!(shows, ["show1"]);
    }

    #[test]
    fn a_block_hides_a_title_or_a_whole_genre_and_undoing_it_brings_them_back() {
        let c = ready();
        let draw_all = |c: &Connection| ids(&draw(c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: None, count: 10, seen: false, collections: true, best: false }, CALM, NOW, seq(2)).unwrap());
        assert!(block(&c, "alice", "genre:horror", NOW).unwrap());
        assert!(block(&c, "alice", "title:hero3uhd", NOW).unwrap(), "a copy blocks its title");
        let left = draw_all(&c);
        assert_eq!(left, ["drama1"], "{left:?}");
        unblock(&c, "alice", "genre:horror").unwrap();
        unblock(&c, "alice", "title:hero3uhd").unwrap();
        assert_eq!(draw_all(&c).len(), 5);
        assert!(!block(&c, "alice", "genre:nothing-like-it", NOW).unwrap());
        assert!(!block(&c, "alice", "title:nope", NOW).unwrap());
    }

    #[test]
    fn a_filter_keeps_to_its_feature() {
        let c = ready();
        let horror = ids(&draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: Some("genre:horror"), count: 10, seen: false, collections: true, best: false }, CALM, NOW, seq(3)).unwrap());
        let mut sorted = horror.clone();
        sorted.sort();
        assert_eq!(sorted, ["heroh", "horror1", "horror2"]);
    }

    #[test]
    fn only_what_jellyfin_lets_them_see_and_through_whichever_copy_they_may_open() {
        let c = ready();
        c.execute_batch("UPDATE users SET access_all = 0, access_libraries = '[\"films4k\"]' WHERE id = 'alice'").unwrap();
        let access = Access::of(&c, "alice", false).unwrap();
        let films = ids(&draw(&c, "alice", &access, Ask { domain: Domain::Movie, feature: None, count: 10, seen: false, collections: true, best: false }, CALM, NOW, seq(4)).unwrap());
        assert_eq!(films, ["hero3uhd"], "only the 4K library is hers");
    }

    #[test]
    fn a_calm_draw_starts_with_the_best_and_every_draw_is_remembered_as_shown() {
        let c = ready();
        let first = ids(&draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: None, count: 1, seen: false, collections: true, best: false }, CALM, NOW, seq(5)).unwrap());
        assert_eq!(first, ["hero3"]);
        let shown: i64 = c.query_row("SELECT COUNT(*) FROM rec_impressions WHERE user_id = 'alice'", [], |r| r.get(0)).unwrap();
        assert_eq!(shown, 1);
    }

    #[test]
    fn feedback_preferences_and_chance_are_kept_and_forgotten() {
        let c = ready();
        assert!(set_feedback(&c, "bob", "hero3uhd", 1, Some(4), NOW).unwrap());
        assert_eq!(feedback(&c, "bob", "hero3").unwrap(), Some((1, Some(4))), "copies are one title");
        assert!(set_feedback(&c, "bob", "hero3", 0, None, NOW).unwrap());
        assert_eq!(feedback(&c, "bob", "hero3").unwrap(), Some((0, None)));
        assert!(!set_feedback(&c, "bob", "s1e1", 1, None, NOW).unwrap(), "an episode is not a title");
        assert!(set_preference(&c, "bob", "genre:drama", 2, NOW).unwrap());
        assert_eq!(preferences(&c, "bob").unwrap()[0]["label"], "Drama");
        assert!(!set_preference(&c, "bob", "title:hero1", 2, NOW).unwrap());
        set_chance(&c, "bob", Some(90), None, NOW).unwrap();
        let server = Chance { randomness: 35, wildcard_pct: 10 };
        assert_eq!(chance(&c, "bob", server).unwrap().0, Chance { randomness: 90, wildcard_pct: 10 });
        set_chance(&c, "bob", None, None, NOW).unwrap();
        assert_eq!(chance(&c, "bob", server).unwrap().0, server);
    }

    #[test]
    fn a_franchise_is_known_by_its_first_real_word() {
        assert_eq!(family("Jackass: The Movie"), family("Jackass 3D"));
        assert_eq!(family("The Hobbit: An Unexpected Journey"), family("The Hobbit: The Desolation of Smaug"));
        assert_eq!(family("Scary Movie 4"), "scary");
        assert_eq!(family("Hero Three"), "hero");
        assert_ne!(family("The Green Mile"), family("The Hangover"));
        assert_eq!(family("The"), "the");
    }

    #[test]
    fn a_draw_holds_at_most_two_of_one_franchise() {
        let mut c = conn();
        library(&c);
        c.execute_batch(
            r#"INSERT INTO items(id, type, name, production_year, runtime_s, community_rating, genres, studios, provider_ids, library_id, removed, updated_at) VALUES
                 ('fall1', 'Movie', 'Pratfall', 2015, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"201"}', 'films', 0, 0),
                 ('fall2', 'Movie', 'Pratfall 2', 2016, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"202"}', 'films', 0, 0),
                 ('fall3', 'Movie', 'Pratfall: Again', 2017, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"203"}', 'films', 0, 0),
                 ('fall4', 'Movie', 'Pratfall Forever', 2018, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"204"}', 'films', 0, 0);"#,
        )
        .unwrap();
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        for seed in 1..20 {
            let got = ids(&draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: None, count: 5, seen: false, collections: true, best: false }, CALM, NOW, seq(seed)).unwrap());
            assert_eq!(got.len(), 5, "{got:?}");
            assert!(got.iter().filter(|g| g.starts_with("fall")).count() <= 2, "{got:?}");
        }
        // Asked for more than the rest can fill, the franchise fills the gap.
        let all = ids(&draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: None, count: 20, seen: false, collections: true, best: false }, CALM, NOW, seq(1)).unwrap());
        assert_eq!(all.iter().filter(|g| g.starts_with("fall")).count(), 4, "{all:?}");
    }

    #[test]
    fn what_they_watched_comes_back_only_when_asked_and_says_so() {
        let c = ready();
        let ask = |seen| Ask { domain: Domain::Movie, feature: None, count: 20, seen, collections: true, best: false };
        let hidden = draw(&c, "alice", &Access::everything(), ask(false), CALM, NOW, seq(1)).unwrap();
        assert!(!ids(&hidden).iter().any(|f| f == "hero1" || f == "hero2"), "{:?}", ids(&hidden));
        assert!(hidden.iter().all(|v| v["seen"] == false));
        let all = draw(&c, "alice", &Access::everything(), ask(true), CALM, NOW, seq(1)).unwrap();
        let hero1 = all.iter().find(|v| v["id"] == "hero1").expect("a film they watched, asked for");
        assert_eq!(hero1["seen"], true);
        assert_eq!(all.len(), hidden.len() + 2, "{:?}", ids(&all));
    }

    fn with_pratfalls(c: &mut Connection, in_collection: &[&str]) {
        c.execute_batch(
            r#"INSERT INTO items(id, type, name, production_year, runtime_s, community_rating, genres, studios, provider_ids, library_id, removed, updated_at) VALUES
                 ('fall1', 'Movie', 'Pratfall', 2015, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"201"}', 'films', 0, 0),
                 ('fall2', 'Movie', 'Pratfall 2', 2016, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"202"}', 'films', 0, 0),
                 ('fall3', 'Movie', 'Pratfall: Again', 2017, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"203"}', 'films', 0, 0),
                 ('fall4', 'Movie', 'Pratfall Forever', 2018, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"204"}', 'films', 0, 0);
               INSERT INTO collections(id, name, updated_at) VALUES ('pratfalls', 'Pratfall Collection', 0);"#,
        )
        .unwrap();
        for id in in_collection {
            c.execute("INSERT INTO collection_items(collection_id, item_id) VALUES ('pratfalls', ?1)", [id]).unwrap();
        }
        rebuild(c, &Params::default(), NOW).unwrap();
    }

    #[test]
    fn three_of_one_collection_are_one_card() {
        let mut c = conn();
        library(&c);
        with_pratfalls(&mut c, &["fall1", "fall2", "fall3", "fall4"]);
        for seed in 1..10 {
            let got = draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: None, count: 5, seen: false, collections: true, best: false }, CALM, NOW, seq(seed)).unwrap();
            assert_eq!(got.len(), 5, "{:?}", ids(&got));
            assert!(!ids(&got).iter().any(|g| g.starts_with("fall")), "the films are in the card, not beside it: {:?}", ids(&got));
            let card = got.iter().find(|v| v["type"] == "BoxSet").expect("a collection card");
            assert_eq!(card["id"], "pratfalls");
            assert_eq!(card["name"], "Pratfall Collection");
            assert_eq!(card["items"].as_array().unwrap().len(), 4);
            assert!(card["poster_id"].as_str().unwrap().starts_with("fall"));
        }
    }

    #[test]
    fn two_of_a_collection_are_two_films_and_a_collection_caps_them_whatever_their_names() {
        let mut c = conn();
        library(&c);
        // Two of the collection, named nothing alike; the other two are no part of it.
        c.execute_batch(r#"INSERT INTO items(id, type, name, production_year, runtime_s, community_rating, genres, studios, provider_ids, library_id, removed, updated_at) VALUES ('odd', 'Movie', 'Quite Another Name', 2019, 6000, 7.5, '["Superhero","Action"]', '["Studio A"]', '{"Tmdb":"205"}', 'films', 0, 0);"#).unwrap();
        with_pratfalls(&mut c, &["fall1", "odd"]);
        let got = draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: None, count: 20, seen: false, collections: true, best: false }, CALM, NOW, seq(1)).unwrap();
        assert!(!got.iter().any(|v| v["type"] == "BoxSet"), "{:?}", ids(&got));
        assert!(ids(&got).contains(&"odd".to_string()) && ids(&got).contains(&"fall1".to_string()));
    }

    #[test]
    fn with_collections_off_the_films_come_one_by_one_and_still_two_at_most() {
        let mut c = conn();
        library(&c);
        with_pratfalls(&mut c, &["fall1", "fall2", "fall3", "fall4"]);
        for seed in 1..10 {
            let got = draw(&c, "alice", &Access::everything(), Ask { domain: Domain::Movie, feature: None, count: 5, seen: false, collections: false, best: false }, CALM, NOW, seq(seed)).unwrap();
            assert!(!got.iter().any(|v| v["type"] == "BoxSet"), "{:?}", ids(&got));
            assert_eq!(got.len(), 5, "{:?}", ids(&got));
            assert!(ids(&got).iter().filter(|g| g.starts_with("fall")).count() <= 2, "{:?}", ids(&got));
        }
    }

    #[test]
    fn best_matches_are_in_order_the_same_every_time_and_not_remembered_as_shown() {
        let c = ready();
        let ask = Ask { domain: Domain::Movie, feature: None, count: 10, seen: false, collections: true, best: true };
        let wild = Chance { randomness: 100, wildcard_pct: 50 };
        let first = draw(&c, "alice", &Access::everything(), ask, wild, NOW, seq(1)).unwrap();
        let again = draw(&c, "alice", &Access::everything(), ask, wild, NOW, seq(99)).unwrap();
        assert_eq!(ids(&first), ids(&again));
        assert_eq!(ids(&first)[0], "hero3");
        let matches: Vec<i64> = first.iter().map(|v| v["match"].as_i64().unwrap()).collect();
        assert!(matches.windows(2).all(|w| w[0] >= w[1]), "{matches:?}");
        let shown: i64 = c.query_row("SELECT COUNT(*) FROM rec_impressions WHERE user_id = 'alice'", [], |r| r.get(0)).unwrap();
        assert_eq!(shown, 0);
    }

    #[test]
    fn a_match_is_how_much_of_their_list_a_title_beats() {
        let c = ready();
        let m = match_pcts(&c, "alice", Domain::Movie).unwrap();
        let mut values: Vec<i64> = m.values().copied().collect();
        values.sort();
        assert_eq!(*values.last().unwrap(), 100);
        assert_eq!(values[0], 0);
        assert_eq!(m["hero3"], 100, "their best not yet watched: {m:?}");
        assert_eq!(m["hero1"], 100, "a film they watched and score above it: {m:?}");
    }

    #[test]
    fn why_names_what_counted_and_what_they_watched_with_it() {
        let c = ready();
        let w = why(&c, "alice", &Access::everything(), "hero3uhd").unwrap().expect("a title she has a score for");
        assert_eq!(w["id"], "hero3uhd");
        assert_eq!(w["match"], 100);
        let reasons = w["reasons"].as_array().unwrap();
        let superhero = reasons.iter().find(|r| r["feature"] == "genre:superhero").expect("{reasons:?}");
        assert_eq!(superhero["kind"], "genre");
        assert_eq!(superhero["label"], "Superhero");
        assert!(superhero["points"].as_f64().unwrap() > 0.0);
        assert_eq!(superhero["watched"], 2, "hero1 and hero2");
        assert_eq!(superhero["examples"].as_array().unwrap().len(), 2);
        let own = why(&c, "alice", &Access::everything(), "hero1").unwrap().unwrap();
        assert_eq!(own["seen"], true);
        let superhero = own["reasons"].as_array().unwrap().iter().find(|r| r["feature"] == "genre:superhero").cloned().unwrap();
        assert_eq!(superhero["watched"], 1, "a film is not its own example: {superhero}");
        assert!(why(&c, "alice", &Access::everything(), "nope").unwrap().is_none());
        assert!(why(&c, "alice", &Access::everything(), "s1e1").unwrap().is_none(), "an episode is not a title");
    }

    #[test]
    fn why_is_not_told_about_a_title_they_may_not_see() {
        let c = ready();
        c.execute_batch("UPDATE users SET access_all = 0, access_libraries = '[\"films4k\"]' WHERE id = 'alice'").unwrap();
        let access = Access::of(&c, "alice", false).unwrap();
        assert!(why(&c, "alice", &access, "drama1").unwrap().is_none());
        assert!(why(&c, "alice", &access, "hero3uhd").unwrap().is_some());
    }

    #[test]
    fn bare_places_are_numbered_after_the_numbered_ones() {
        assert_eq!(number_places("a IN (SELECT value FROM json_each(?)) AND v.user_id = ? AND x = ?1", 4), "a IN (SELECT value FROM json_each(?4)) AND v.user_id = ?5 AND x = ?1");
    }

    #[test]
    fn features_are_offered_by_how_common_they_are() {
        let c = ready();
        let genres = features(&c, Some(Domain::Movie), Some(Kind::Genre), "", 10).unwrap();
        assert_eq!(genres[0]["label"], "Superhero");
        let found = features(&c, None, None, "orr", 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["feature"], "genre:horror");
        assert!(features(&c, None, None, "%", 10).unwrap().is_empty(), "a % is a character, not a wildcard");
    }
}
