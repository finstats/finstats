//! What the Jellyfin plugin (finstats-recommendations) fetches every few minutes: everybody's rows for the web client's
//! home screen, in one answer. The plugin keeps them and answers from them; it never asks FinStats while a home screen
//! loads. Jellyfin's own "Latest" rows stay the newest additions: the picks are rows of their own.
//!
//! For each person, the rows: picked for you (films, shows: a few draws each, which the plugin shows in turn), what is
//! new and suits them, the newest releases, the next in a franchise they started, their best matches, and their
//! favourite genres. What is trending this week (`trending`), from TMDB or Seerr when one is connected. And the seasons
//! the plugin's settings describe (Christmas, Halloween: a genre or tag list each), which the plugin sends and shows
//! only while they last. The plugin's settings choose which it shows, and in what order. Every title is
//! one they may open in Jellyfin (the copy, as a draw gives it), never one they blocked, never one they watched (unless a
//! season says so: a Christmas film is seen again every year). Nothing
//! here is remembered as shown (`serve::draw_unremembered`): most of it nobody sees.

use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Domain;
use super::serve::{self, Ask, Chance};
use super::trending::Trending;
use crate::access::Access;
use crate::db::rusqlite::{Connection, params_from_iter, types::Value as SqlValue};
use crate::i18n::{self, Arg, t};
use crate::ids;

/// Draws of "Picked for you", shown in turn, so the home screen changes between syncs.
pub const DRAWS: usize = 3;
/// Titles in a row.
pub const ROW_COUNT: usize = 20;
/// Fewer than this and a row is left out.
pub const ROW_MIN: usize = 3;
/// "New for you": added in the last this many days.
pub const NEW_DAYS: i64 = 30;
/// Genre rows per domain at most: their favourite genres, best first. The plugin's settings say how many it shows.
pub const GENRE_ROWS: usize = 5;

/// Seasons asked for at most, and genres or tags in one.
pub const SEASONS_MAX: usize = 20;
pub const SEASON_WORDS_MAX: usize = 50;

/// A season as the plugin's settings describe it. Which seasons are on today is the plugin's business (its server's
/// calendar, its owner's dates): it sends them all, and shows the ones that are.
#[derive(Deserialize, Debug, Clone)]
pub struct Season {
    /// Becomes the row's key, `season:<key>`.
    pub key: String,
    /// The row's title, as the owner wrote it.
    pub title: String,
    /// A title is in season when it has any of these genres or tags (as Jellyfin spells them; case does not matter).
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Also what they watched: a Christmas film is seen again every year.
    #[serde(default)]
    pub watched: bool,
    /// `movie`, `show` or `both` (the default): both are one row, a film and a show in turn.
    #[serde(default)]
    pub kinds: Option<String>,
}

impl Season {
    /// Usable as it came: a key of letters, digits and dashes, a title, and something to look for. Long lists and long
    /// words are cut, not refused.
    fn tidy(mut self) -> Option<Season> {
        let ok_key = !self.key.is_empty() && self.key.len() <= 40 && self.key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        self.title = self.title.chars().filter(|c| !c.is_control()).take(80).collect::<String>().trim().to_string();
        let words = |v: Vec<String>| -> Vec<String> { v.into_iter().map(|w| w.trim().chars().take(100).collect::<String>()).filter(|w| !w.is_empty()).take(SEASON_WORDS_MAX).collect() };
        self.genres = words(self.genres);
        self.tags = words(self.tags);
        (ok_key && !self.title.is_empty() && !(self.genres.is_empty() && self.tags.is_empty())).then_some(self)
    }

    /// The owner's title as they wrote it; a season the plugin comes with, still under its own name (Christmas,
    /// Halloween), in every language too.
    fn titled(&self) -> (String, Option<Value>) {
        let key = format!("server.recommend.season_{}", self.key.replace('-', "_"));
        let named = ["en-GB", "en-US"].iter().map(|l| i18n::say(l, &key, &[])).any(|n| n != key && n.eq_ignore_ascii_case(&self.title));
        if named { titled(&key, &[]) } else { (self.title.clone(), None) }
    }

    fn domains(&self) -> Vec<Domain> {
        match self.kinds.as_deref() {
            Some("movie") => vec![Domain::Movie],
            Some("show") => vec![Domain::Show],
            _ => Domain::ALL.to_vec(),
        }
    }
}

/// What the plugin adds to its question: what is trending, and its seasons.
#[derive(Default)]
pub struct Extra {
    pub trending: Trending,
    pub seasons: Vec<Season>,
}

/// Everybody's picks (see the module). Titles are in the language of the request.
pub fn home(c: &Connection, server: Chance, now: i64, mut uniform: impl FnMut() -> f64, extra: &Extra) -> Result<Value> {
    let trending = [in_library(c, Domain::Movie, extra.trending.of(Domain::Movie))?, in_library(c, Domain::Show, extra.trending.of(Domain::Show))?];
    let seasons: Vec<Season> = extra.seasons.iter().take(SEASONS_MAX).cloned().filter_map(Season::tidy).collect();
    let people: Vec<(String, bool)> = c
        .prepare(
            "SELECT u.id, u.is_admin FROM users u WHERE u.removed = 0 AND u.is_disabled = 0
               AND EXISTS (SELECT 1 FROM rec_scores s WHERE s.user_id = u.id) ORDER BY u.id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut users = serde_json::Map::new();
    for (user_id, is_admin) in people {
        let access = Access::of(c, &user_id, is_admin)?;
        let (chance, ..) = serve::chance(c, &user_id, server)?;
        let mut picks = |d: Domain| -> Result<Vec<Vec<String>>> {
            let mut draws = vec![];
            for _ in 0..DRAWS {
                let ask = Ask { domain: d, feature: None, count: ROW_COUNT, seen: false, collections: false, best: false };
                draws.push(ids(&serve::draw_unremembered(c, &user_id, &access, ask, chance, now, &mut uniform)?));
            }
            Ok(draws)
        };
        let picked = [picks(Domain::Movie)?, picks(Domain::Show)?];
        let best = |d: Domain| -> Result<Vec<String>> {
            let ask = Ask { domain: d, feature: None, count: ROW_COUNT, seen: false, collections: false, best: true };
            Ok(ids(&serve::draw_unremembered(c, &user_id, &access, ask, chance, now, || 0.5)?))
        };
        let since = now - NEW_DAYS * 86_400;
        let one = |v: Vec<String>| vec![v];
        let [picked_films, picked_shows] = picked;
        let mut rows = vec![
            ("picks-movie".to_string(), "movie", titled("server.recommend.row_picks_films", &[]), picked_films),
            ("picks-show".to_string(), "show", titled("server.recommend.row_picks_shows", &[]), picked_shows),
            ("new-movie".to_string(), "movie", titled("server.recommend.row_new_films", &[]), one(ranked(c, &user_id, &access, Domain::Movie, Only::AddedSince(since))?)),
            ("new-show".to_string(), "show", titled("server.recommend.row_new_shows", &[]), one(ranked(c, &user_id, &access, Domain::Show, Only::AddedSince(since))?)),
            ("newest-movie".to_string(), "movie", titled("server.recommend.row_newest_films", &[]), one(ranked(c, &user_id, &access, Domain::Movie, Only::Newest)?)),
            ("newest-show".to_string(), "show", titled("server.recommend.row_newest_shows", &[]), one(ranked(c, &user_id, &access, Domain::Show, Only::Newest)?)),
            ("franchise".to_string(), "movie", titled("server.recommend.row_franchise", &[]), one(ranked(c, &user_id, &access, Domain::Movie, Only::NextInFranchise)?)),
            ("trending-movie".to_string(), "movie", titled("server.recommend.row_trending_films", &[]), one(ranked(c, &user_id, &access, Domain::Movie, Only::Among(&trending[0]))?)),
            ("trending-show".to_string(), "show", titled("server.recommend.row_trending_shows", &[]), one(ranked(c, &user_id, &access, Domain::Show, Only::Among(&trending[1]))?)),
            ("best-movie".to_string(), "movie", titled("server.recommend.row_best_films", &[]), one(best(Domain::Movie)?)),
            ("best-show".to_string(), "show", titled("server.recommend.row_best_shows", &[]), one(best(Domain::Show)?)),
        ];
        // Rows that may hold what they watched: the plugin then shows those too.
        let mut watched_too: Vec<String> = vec![];
        for season in &seasons {
            let lists = season
                .domains()
                .into_iter()
                .map(|d| ranked(c, &user_id, &access, d, Only::InSeason(season)))
                .collect::<Result<Vec<_>>>()?;
            let kind = match season.domains()[..] {
                [d] => d.code(),
                _ => "mixed",
            };
            rows.push((format!("season:{}", season.key), kind, season.titled(), one(in_turn(lists))));
            if season.watched {
                watched_too.push(format!("season:{}", season.key));
            }
        }
        for d in Domain::ALL {
            let mut made = 0;
            for (feature, label) in favourite_genres(c, &user_id, d)? {
                if made == GENRE_ROWS {
                    break;
                }
                let items = ranked(c, &user_id, &access, d, Only::Feature(feature.clone()))?;
                if items.len() < ROW_MIN {
                    continue;
                }
                made += 1;
                let key = if d == Domain::Movie { "row_genre_films" } else { "row_genre_shows" };
                rows.push((format!("genre-{}:{}", d.code(), &feature["genre:".len()..]), d.code(), titled(&format!("server.recommend.{key}"), &[("genre", label.into())]), one(items)));
            }
        }
        let rows: Vec<Value> = rows
            .into_iter()
            .filter(|r| r.3.first().is_some_and(|d| d.len() >= ROW_MIN))
            .map(|(key, kind, (title, titles), draws)| {
                let watched = watched_too.contains(&key);
                // Ids as Jellyfin knows them: the plugin runs inside the server they are from.
                let draws: Vec<Vec<&str>> = draws.iter().map(|d| d.iter().map(|id| ids::bare(id)).collect()).collect();
                let mut row = json!({ "key": key, "kind": kind, "title": title, "draws": draws, "watched": watched });
                if let Some(titles) = titles {
                    row["titles"] = titles;
                }
                row
            })
            .collect();
        users.insert(ids::bare(&user_id).to_string(), json!({ "rows": rows }));
    }
    Ok(json!({ "version": 1, "generated_at": now, "users": users }))
}

/// A row's title in the language of the request, and in every language FinStats speaks, by tag: the plugin shows each
/// person the one their Jellyfin speaks.
fn titled(key: &str, args: &[(&str, Arg)]) -> (String, Option<Value>) {
    let all: serde_json::Map<String, Value> = i18n::LOCALES.iter().map(|l| (l.to_string(), Value::String(i18n::say(l, key, args)))).collect();
    (t(key, args), Some(Value::Object(all)))
}

/// Lists taken from in turn, a title from each, until there are enough: films and shows, one row.
fn in_turn(lists: Vec<Vec<String>>) -> Vec<String> {
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    (0..longest).flat_map(|i| lists.iter().filter_map(move |l| l.get(i).cloned())).take(ROW_COUNT).collect()
}

/// The titles (as the recommendations know them, one for all copies) with these TMDB ids, in their order.
fn in_library(c: &Connection, domain: Domain, tmdb: &[String]) -> Result<Vec<String>> {
    let kind = if domain == Domain::Movie { "Movie" } else { "Series" };
    let mut stmt = c.prepare_cached(
        "SELECT k.item_id FROM item_external e JOIN items i ON i.id = e.item_id JOIN rec_copies k ON k.copy_id = e.item_id
          WHERE e.source = 'Tmdb' AND e.value = ?1 AND i.type = ?2 AND i.removed = 0 ORDER BY k.item_id LIMIT 1",
    )?;
    let mut out: Vec<String> = vec![];
    for id in tmdb {
        if let Some(title) = stmt.query_map([id.as_str(), kind], |r| r.get::<_, String>(0))?.next().transpose()?
            && !out.contains(&title)
        {
            out.push(title);
        }
    }
    Ok(out)
}

fn ids(items: &[Value]) -> Vec<String> {
    items.iter().filter_map(|v| v["id"].as_str().map(str::to_string)).collect()
}

/// Which titles a row is of.
enum Only<'a> {
    /// Shares a franchise with one they watched: Iron Man 3 after Iron Man and Iron Man 2.
    NextInFranchise,
    /// A copy of it was added to Jellyfin since then.
    AddedSince(i64),
    /// The newest releases, newest first (by premiere date, else year), not by match.
    Newest,
    /// Has this feature (`genre:drama`).
    Feature(String),
    /// One of these titles, in this order (what is trending).
    Among(&'a [String]),
    /// Has one of the season's genres or tags, and may have been watched when the season says so.
    InSeason(&'a Season),
}

/// The genres of what they watched of a domain, most first (each title counting by how much of it is the genre), with
/// their labels. Ties by name, so the rows keep their order between syncs.
fn favourite_genres(c: &Connection, user_id: &str, domain: Domain) -> Result<Vec<(String, String)>> {
    let mut stmt = c.prepare(
        "SELECT f.feature, IFNULL(l.label, substr(f.feature, 7)) FROM rec_scores w
           JOIN rec_title_features f ON f.item_id = w.item_id AND f.feature LIKE 'genre:%'
           LEFT JOIN rec_features l ON l.feature = f.feature
          WHERE w.user_id = ?1 AND w.domain = ?2 AND w.seen = 1
          GROUP BY f.feature ORDER BY SUM(f.weight) DESC, f.feature",
    )?;
    let rows = stmt.query_map([user_id, domain.code()], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Their best unwatched matches of `only`, best first, as the copy they may open; never one they blocked.
fn ranked(c: &Connection, user_id: &str, access: &Access, domain: Domain, only: Only) -> Result<Vec<String>> {
    if let Only::Among(titles) = &only
        && titles.is_empty()
    {
        return Ok(vec![]);
    }
    let mut args: Vec<SqlValue> = vec![user_id.to_string().into(), domain.code().to_string().into()];
    let unseen = match &only {
        Only::InSeason(season) if season.watched => "",
        _ => "AND s.seen = 0",
    };
    let filter = match &only {
        Only::NextInFranchise => {
            "AND EXISTS (SELECT 1 FROM rec_title_features f
                           JOIN rec_title_features g ON g.feature = f.feature AND g.item_id <> f.item_id
                           JOIN rec_scores w ON w.user_id = s.user_id AND w.domain = s.domain AND w.item_id = g.item_id AND w.seen = 1
                          WHERE f.item_id = s.item_id AND f.feature LIKE 'franchise:%')"
        }
        Only::AddedSince(since) => {
            args.push((*since).into());
            "AND EXISTS (SELECT 1 FROM rec_copies k JOIN items n ON n.id = k.copy_id WHERE k.item_id = s.item_id AND n.removed = 0 AND n.date_created >= ?3)"
        }
        Only::Newest => "",
        Only::Feature(f) => {
            args.push(f.clone().into());
            "AND EXISTS (SELECT 1 FROM rec_title_features ff WHERE ff.item_id = s.item_id AND ff.feature = ?3)"
        }
        Only::Among(titles) => {
            args.push(serde_json::to_string(titles)?.into());
            "AND s.item_id IN (SELECT value FROM json_each(?3))"
        }
        Only::InSeason(season) => {
            args.push(serde_json::to_string(&season.genres)?.into());
            args.push(serde_json::to_string(&season.tags)?.into());
            // On any copy: the genres and tags Jellyfin has, as JSON arrays, compared without regard to case.
            "AND EXISTS (SELECT 1 FROM rec_copies k JOIN items n ON n.id = k.copy_id
                          WHERE k.item_id = s.item_id AND n.removed = 0
                            AND (EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(n.genres) THEN n.genres ELSE '[]' END) g, json_each(?3) w WHERE g.value = w.value COLLATE NOCASE)
                              OR EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(n.tags) THEN n.tags ELSE '[]' END) g, json_each(?4) w WHERE g.value = w.value COLLATE NOCASE)))"
        }
    };
    let order = match &only {
        Only::Newest => {
            "(SELECT MAX(IFNULL(substr(n.premiere_date, 1, 10), n.production_year || '-12-31')) FROM rec_copies k JOIN items n ON n.id = k.copy_id WHERE k.item_id = s.item_id AND n.removed = 0) DESC, s.score DESC, s.item_id"
        }
        // TMDB's order, not the match: it is what everybody is watching.
        Only::Among(_) => "(SELECT key FROM json_each(?3) WHERE value = s.item_id), s.item_id",
        _ => "s.score DESC, s.item_id",
    };
    let (clause, access_args) = access.items_sql("i");
    let clause = serve::number_places(&clause, args.len() + 1);
    args.extend(access_args);
    let sql = format!(
        "SELECT (SELECT k.copy_id FROM rec_copies k JOIN items i ON i.id = k.copy_id WHERE k.item_id = s.item_id AND i.removed = 0 AND {clause} ORDER BY k.copy_id LIMIT 1) AS shown
         FROM rec_scores s
         WHERE s.user_id = ?1 AND s.domain = ?2 {unseen} {filter}
           AND NOT EXISTS (SELECT 1 FROM rec_blocks b WHERE b.user_id = s.user_id AND b.target = 'title:' || s.item_id)
           AND NOT EXISTS (SELECT 1 FROM rec_title_features tf JOIN rec_blocks b ON b.user_id = s.user_id AND b.target = tf.feature WHERE tf.item_id = s.item_id)
         ORDER BY {order}"
    );
    let mut stmt = c.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(args.iter()))?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        if let Some(id) = r.get::<_, Option<String>>(0)? {
            out.push(id);
            if out.len() == ROW_COUNT {
                break;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommend::build::tests::{NOW, conn, library};
    use crate::recommend::build::{Params, rebuild};

    const CALM: Chance = Chance { randomness: 0, wildcard_pct: 0 };

    fn ready() -> Connection {
        let mut c = conn();
        library(&c);
        c.execute_batch(
            r#"INSERT INTO items(id, type, name, production_year, runtime_s, genres, provider_ids, library_id, removed, updated_at, date_created) VALUES
                 ('pf1', 'Movie', 'Pratfall', 2015, 6000, '["Comedy"]', '{"Tmdb":"301"}', 'films', 0, 0, 0),
                 ('pf2', 'Movie', 'Pratfall 2', 2016, 6000, '["Comedy"]', '{"Tmdb":"302"}', 'films', 0, 0, 0),
                 ('pf3', 'Movie', 'Pratfall 3', 2018, 6000, '["Comedy"]', '{"Tmdb":"303"}', 'films', 0, 0, 0),
                 ('pf4', 'Movie', 'Pratfall 4: Again', 2020, 6000, '["Comedy"]', '{"Tmdb":"304"}', 'films', 0, 0, 0);
               UPDATE items SET date_created = 0 WHERE date_created IS NULL;
               UPDATE users SET access_all = 1;
               INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
                 ('jellystat', 'alice', 'alice', 'pf1', 'Pratfall', 'Movie', 1760100000, 1760106000, 5900);"#,
        )
        .unwrap();
        rebuild(&mut c, &Params::default(), NOW).unwrap();
        c
    }

    fn user<'a>(v: &'a Value, id: &str) -> &'a Value {
        &v["users"][id]
    }

    fn row<'a>(v: &'a Value, id: &str, key: &str) -> Option<&'a Value> {
        user(v, id)["rows"].as_array().unwrap().iter().find(|r| r["key"] == key)
    }

    fn strs(v: &Value) -> Vec<&str> {
        v.as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect()
    }

    #[test]
    fn picked_for_you_comes_in_draws_and_nothing_is_remembered_as_shown() {
        let c = ready();
        let v = home(&c, CALM, NOW, || 0.5, &Extra::default()).unwrap();
        let films = &row(&v, "alice", "picks-movie").expect("picked for you")["draws"];
        assert_eq!(films.as_array().unwrap().len(), DRAWS);
        let first = strs(&films[0]);
        assert!(!first.is_empty() && !first.contains(&"hero1") && !first.contains(&"pf1"), "never what she watched: {first:?}");
        assert!(row(&v, "alice", "picks-show").is_none(), "one show is too few for a row");
        assert!(user(&v, "bob").is_object(), "everybody with scores");
        let shown: i64 = c.query_row("SELECT COUNT(*) FROM rec_impressions", [], |r| r.get(0)).unwrap();
        assert_eq!(shown, 0);
    }

    #[test]
    fn the_next_in_a_franchise_she_started_is_a_row_and_a_block_keeps_it_out() {
        let c = ready();
        let v = home(&c, CALM, NOW, || 0.5, &Extra::default()).unwrap();
        let next = row(&v, "alice", "franchise").expect("a franchise row");
        let mut got = strs(&next["draws"][0]);
        got.sort();
        assert_eq!(got, ["pf2", "pf3", "pf4"]);
        assert!(row(&v, "bob", "franchise").is_none(), "bob started none");

        serve::block(&c, "alice", "title:pf3", NOW).unwrap();
        let v = home(&c, CALM, NOW, || 0.5, &Extra::default()).unwrap();
        assert!(row(&v, "alice", "franchise").is_none(), "two are too few for a row");
    }

    #[test]
    fn new_for_you_is_only_what_arrived_lately_and_only_what_they_may_see() {
        let c = ready();
        c.execute_batch(&format!("UPDATE items SET date_created = {} WHERE id IN ('horror1', 'horror2', 'drama1', 'hero3uhd')", NOW - 86_400)).unwrap();
        let v = home(&c, CALM, NOW, || 0.5, &Extra::default()).unwrap();
        let mut got = strs(&row(&v, "alice", "new-movie").expect("new films")["draws"][0]);
        got.sort();
        assert_eq!(got, ["drama1", "hero3", "horror1", "horror2"], "hero3 arrived as its 4K copy, and comes as the copy she may open");

        c.execute_batch("UPDATE users SET access_all = 0, access_libraries = '[\"films4k\"]' WHERE id = 'alice'").unwrap();
        let v = home(&c, CALM, NOW, || 0.5, &Extra::default()).unwrap();
        assert!(row(&v, "alice", "new-movie").is_none(), "only the 4K copy is hers, and one is too few");
        assert!(row(&v, "alice", "picks-movie").is_none(), "nor is one film");
    }

    #[test]
    fn newest_is_by_release_newest_first_and_never_what_she_watched() {
        let c = ready();
        c.execute_batch(
            "UPDATE items SET premiere_date = '2024-05-01T00:00:00Z' WHERE id = 'drama1';
             UPDATE items SET premiere_date = '2023-01-01T00:00:00Z' WHERE id = 'horror1';",
        )
        .unwrap();
        let v = home(&c, CALM, NOW, || 0.5, &Extra::default()).unwrap();
        let got = strs(&row(&v, "alice", "newest-movie").expect("newest films")["draws"][0]);
        assert_eq!(&got[..2], ["drama1", "horror1"], "by premiere date first: {got:?}");
        assert!(!got.contains(&"pf1") && !got.contains(&"hero1"), "{got:?}");
    }

    #[test]
    fn a_genre_she_watches_is_a_row_of_its_own() {
        let c = ready();
        let v = home(&c, CALM, NOW, || 0.5, &Extra::default()).unwrap();
        let rows: Vec<&str> = user(&v, "alice")["rows"].as_array().unwrap().iter().map(|r| r["key"].as_str().unwrap()).collect();
        let genres: Vec<&&str> = rows.iter().filter(|k| k.starts_with("genre-movie:")).collect();
        assert!(!genres.is_empty() && genres.len() <= GENRE_ROWS, "{rows:?}");
        let first = row(&v, "alice", genres[0]).unwrap();
        assert!(first["title"].as_str().unwrap().contains("for you"), "{first}");
        assert!(row(&v, "bob", "genre-movie:superhero").is_none(), "bob watched nothing");
    }

    #[test]
    fn every_title_is_in_every_language_and_a_season_under_its_own_name_too() {
        let c = ready();
        c.execute_batch(r#"UPDATE items SET tags = '["christmas"]' WHERE id IN ('drama1', 'pf2', 'pf3');"#).unwrap();
        let mut christmas = season("christmas", &[], &["christmas"], false, Some("movie"));
        christmas.title = "Christmas".into();
        let v = home(&c, CALM, NOW, || 0.5, &Extra { trending: Trending::default(), seasons: vec![christmas] }).unwrap();
        let picks = row(&v, "alice", "picks-movie").unwrap();
        assert_eq!(picks["titles"].as_object().unwrap().len(), crate::i18n::LOCALES.len());
        assert_eq!(picks["titles"]["nb-NO"], "Filmer valgt for deg");
        assert_eq!(picks["titles"]["en-GB"], picks["title"], "and the request's language as before");
        let christmas = row(&v, "alice", "season:christmas").unwrap();
        assert_eq!((christmas["titles"]["nb-NO"].as_str(), christmas["titles"]["en-US"].as_str()), (Some("Jul"), Some("Christmas")));
    }

    #[test]
    fn trending_is_in_tmdb_order_and_only_what_the_library_has_and_she_has_not_seen() {
        let c = ready();
        crate::pipeline::rebuild_external(&c).unwrap();
        let trending = Trending { movies: ["6", "999", "3", "1", "5", "7"].map(String::from).to_vec(), shows: vec!["90".into()] };
        let v = home(&c, CALM, NOW, || 0.5, &Extra { trending, seasons: vec![] }).unwrap();
        let got = strs(&row(&v, "alice", "trending-movie").expect("trending films")["draws"][0]);
        assert_eq!(got, ["horror2", "hero3", "horror1", "drama1"], "999 is not here, hero1 she watched, and hero3 is the copy she may open");
        assert!(row(&v, "alice", "trending-show").is_none(), "one show is too few");
        let v = home(&c, CALM, NOW, || 0.5, &Extra::default()).unwrap();
        assert!(row(&v, "alice", "trending-movie").is_none(), "nothing connected, no row");
    }

    fn season(key: &str, genres: &[&str], tags: &[&str], watched: bool, kinds: Option<&str>) -> Season {
        Season {
            key: key.into(),
            title: format!("{key} time"),
            genres: genres.iter().map(|g| g.to_string()).collect(),
            tags: tags.iter().map(|g| g.to_string()).collect(),
            watched,
            kinds: kinds.map(String::from),
        }
    }

    #[test]
    fn a_season_is_its_genres_or_tags_and_may_bring_back_what_she_watched() {
        let c = ready();
        c.execute_batch(r#"UPDATE items SET tags = '["christmas","snow"]' WHERE id IN ('drama1', 'pf2', 'pf3'); UPDATE items SET tags = 'not json' WHERE id = 'pf4';"#).unwrap();
        let seasons = vec![
            season("halloween", &["horror"], &[], false, None),
            season("christmas", &[], &["Christmas"], false, Some("movie")),
            season("heroes", &["SUPERHERO"], &[], true, Some("movie")),
            season("bad key!", &["Drama"], &[], false, None),
            season("empty", &[], &[" "], false, None),
        ];
        let v = home(&c, CALM, NOW, || 0.5, &Extra { trending: Trending::default(), seasons }).unwrap();
        let halloween = row(&v, "alice", "season:halloween").expect("halloween");
        assert_eq!((halloween["kind"].as_str(), halloween["title"].as_str()), (Some("mixed"), Some("halloween time")));
        let mut got = strs(&halloween["draws"][0]);
        got.sort();
        assert_eq!(got, ["heroh", "horror1", "horror2"], "a genre, whatever its case");
        let mut got = strs(&row(&v, "alice", "season:christmas").expect("christmas")["draws"][0]);
        got.sort();
        assert_eq!(got, ["drama1", "pf2", "pf3"], "a tag; a title with tags that are not JSON is simply not in season");
        let heroes = strs(&row(&v, "alice", "season:heroes").expect("heroes")["draws"][0]);
        assert!(heroes.contains(&"hero1"), "watched, and back for the season: {heroes:?}");
        assert_eq!(row(&v, "alice", "season:heroes").unwrap()["watched"], true, "so the plugin shows it");
        assert_eq!(halloween["watched"], false);
        assert!(halloween.get("titles").is_none(), "a title the owner wrote is theirs, in one language");
        assert!(row(&v, "alice", "season:bad key!").is_none() && row(&v, "alice", "season:empty").is_none());
    }

    #[test]
    fn films_and_shows_take_turns_in_one_row() {
        let lists = vec![vec!["m1".to_string(), "m2".into(), "m3".into()], vec!["s1".to_string()]];
        assert_eq!(in_turn(lists), ["m1", "s1", "m2", "m3"]);
    }
}
