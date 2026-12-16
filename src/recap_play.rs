//! What the recap's full-screen story ("Play your year", `web/assets/js/recap/`) needs beyond the recap itself: `play`
//! in `GET /api/recap`. The top shows with the months and weeks they were watched in, the top films, the actors with
//! the facts their cards show, a title for each top genre, the era the year's titles came from, the posters for the
//! wall, the shows met for the first time and the years before. Built from plays alone, within the recap's own
//! `Window` (the period, the person, `min_play_s`), and only for the app: a published profile never reads it.

use std::collections::{BTreeSet, HashMap};

use anyhow::Result;
use crate::dates::{self, Date};
use serde_json::{Map, Value, json};

use crate::db::SqlValue;
use crate::db::rusqlite::{Connection, params_from_iter};
use crate::recap::{NOT_LIVE_TV, TITLE_ID, Window, titles_sql};
use crate::stats::{REAL_GENRE, one_json, rows_json};

/// Shows on the story's list, and the ones whose months and weeks are told.
const SHOWS: i64 = 20;
const MOVIES: i64 = 10;
const PEOPLE: i64 = 20;
/// Actors with a card of their own.
const CARDS: usize = 5;
const GENRES: i64 = 5;
/// Posters on the wall the countdown flies through.
const WALL: i64 = 48;
const NEW_SHOWS: i64 = 8;
/// Years back the time machine goes.
const PAST_YEARS: usize = 8;

const MONTH: &str = "CAST(strftime('%m', p.started_at, 'unixepoch', 'localtime') AS INTEGER)";
const DAY: &str = "date(p.started_at, 'unixepoch', 'localtime')";

/// `user`: whose year (none for the whole server's, which places nobody). `year`: the calendar year asked for, none for
/// the last twelve months, which have no years before them.
pub fn build(c: &Connection, w: &Window, user: Option<&str>, year: Option<i64>, min_play_s: i64) -> Result<Value> {
    Ok(json!({
        "shows": shows(c, w)?,
        "movies": movies(c, w)?,
        "people": people(c, w, user, min_play_s)?,
        "people_count": people_count(c, w)?,
        "genres": genres(c, w)?,
        "genres_count": c.query_row(
            &format!("SELECT COUNT(DISTINCT g.value) FROM ({}) t CROSS JOIN items gi ON gi.id = t.item_id, json_each(gi.genres) g WHERE {REAL_GENRE}", titles_sql(w)),
            params_from_iter(w.args.iter()), |r| r.get::<_, i64>(0))?,
        "wall": wall(c, w)?,
        "era": era(c, w)?,
        "new_shows": new_shows(c, w)?,
        "past": match year { Some(y) => past(c, w, y)?, None => vec![] },
    }))
}

/// The longest run of calendar weeks in a row (ISO weeks, Monday first) among these days.
pub(crate) fn weeks_in_a_row(days: &BTreeSet<Date>) -> i64 {
    let weeks: BTreeSet<Date> = days.iter().map(|d| dates::monday(*d)).collect();
    let (mut best, mut run, mut last): (i64, i64, Option<Date>) = (0, 0, None);
    for wk in weeks {
        run = if last.is_some_and(|l| dates::days_between(l, wk) == 7) { run + 1 } else { 1 };
        best = best.max(run);
        last = Some(wk);
    }
    best
}

/// A release year as the page says it: its decade and which part of it ("the early 80s"), in the page's language.
pub(crate) fn era_of(year: i64) -> Value {
    let part = match year.rem_euclid(10) {
        0..=3 => "early",
        4..=6 => "mid",
        _ => "late",
    };
    json!({ "year": year, "decade": year - year.rem_euclid(10), "part": part })
}

fn ids(rows: &[Map<String, Value>]) -> Vec<String> {
    rows.iter().filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_string)).collect()
}

/// `?, ?, ?` for an `IN` over `n` values.
fn marks(n: usize) -> String {
    vec!["?"; n].join(", ")
}

/// The window's `WHERE` and its arguments, narrowed to `key IN (ids)`.
fn within(w: &Window, extra: &str, key: &str, vals: &[String]) -> (String, Vec<SqlValue>) {
    let mut args = w.args.clone();
    args.extend(vals.iter().map(|v| SqlValue::from(v.clone())));
    (format!("{} AND {extra} AND {key} IN ({})", w.wh, marks(vals.len())), args)
}

/// For each of these titles (or people), the days it was played and the measure per month: `(days, months)`. The months
/// are the window's last twelve: "the last twelve months" begin in this month a year ago, and two months of one name
/// are not one bar.
fn calendar(c: &Connection, w: &Window, sql: &str, args: &[SqlValue]) -> Result<HashMap<String, (BTreeSet<Date>, [i64; 12])>> {
    let mut out: HashMap<String, (BTreeSet<Date>, [i64; 12])> = HashMap::new();
    let since: String = c.query_row("SELECT date(?1 - 1, 'unixepoch', 'localtime', 'start of month', '-11 months')", [w.to], |r| r.get(0))?;
    let mut stmt = c.prepare(sql)?;
    let mut rows = stmt.query(params_from_iter(args.iter()))?;
    while let Some(r) = rows.next()? {
        let (id, day, m, n): (String, String, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        let e = out.entry(id).or_insert_with(|| (BTreeSet::new(), [0; 12]));
        if let Some(d) = dates::day(&day) {
            e.0.insert(d);
        }
        if day >= since {
            e.1[(m.clamp(1, 12) - 1) as usize] += n;
        }
    }
    Ok(out)
}

fn best_month(months: &[i64; 12]) -> Value {
    months.iter().enumerate().max_by_key(|(i, n)| (**n, std::cmp::Reverse(*i))).filter(|(_, n)| **n > 0).map_or(Value::Null, |(i, _)| json!(i + 1))
}

fn first_day(days: &BTreeSet<Date>) -> Value {
    days.first().map_or(Value::Null, |d| json!(d.to_string()))
}

/// The shows watched longest in the window.
fn show_list(c: &Connection, w: &Window, most: i64) -> Result<Vec<Map<String, Value>>> {
    rows_json(
        c,
        &format!(
            "SELECT p.series_id AS id, COALESCE(i.name, MAX(p.series_name), 'Unknown series') AS name, CAST(i.production_year AS TEXT) AS sub,
                    p.series_id AS image_item_id, COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s, COUNT(DISTINCT p.item_id) AS episodes
             FROM visible_playbacks p LEFT JOIN items i ON i.id = p.series_id {} GROUP BY p.series_id ORDER BY watch_s DESC LIMIT {most}",
            w.with("p.item_type = 'Episode' AND p.series_id IS NOT NULL")
        ),
        &w.args,
    )
}

fn shows(c: &Connection, w: &Window) -> Result<Vec<Value>> {
    let rows = show_list(c, w, SHOWS)?;
    let ids = ids(&rows);
    let cal = if ids.is_empty() {
        HashMap::new()
    } else {
        let (wh, args) = within(w, "p.item_type = 'Episode'", "p.series_id", &ids);
        calendar(c, w, &format!("SELECT p.series_id, {DAY}, {MONTH}, COUNT(*) FROM visible_playbacks p {wh} GROUP BY 1, 2"), &args)?
    };
    Ok(rows
        .into_iter()
        .map(|mut r| {
            let id = r.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            let (days, months) = cal.get(&id).cloned().unwrap_or_default();
            r.insert("months".into(), json!(months));
            r.insert("best_month".into(), best_month(&months));
            r.insert("first_day".into(), first_day(&days));
            r.insert("days".into(), json!(days.len()));
            r.insert("weeks_in_a_row".into(), json!(weeks_in_a_row(&days)));
            Value::Object(r)
        })
        .collect())
}

fn movies(c: &Connection, w: &Window) -> Result<Vec<Value>> {
    Ok(rows_json(
        c,
        &format!(
            "SELECT p.item_id AS id, COALESCE(i.name, MAX(p.item_name)) AS name, CAST(i.production_year AS TEXT) AS sub, p.item_id AS image_item_id,
                    COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s, MIN(p.started_at) AS first_at, i.runtime_s AS runtime_s
             FROM visible_playbacks p LEFT JOIN items i ON i.id = p.item_id {} GROUP BY p.item_id ORDER BY watch_s DESC LIMIT {MOVIES}",
            w.with("p.item_type = 'Movie'")
        ),
        &w.args,
    )?
    .into_iter()
    .map(Value::Object)
    .collect())
}

/// The title of these that was watched longest, as `{id, name, image_item_id}`, or null.
fn top_title(c: &Connection, w: &Window, extra: &str, extra_args: Vec<SqlValue>) -> Result<Value> {
    let mut args = w.args.clone();
    args.extend(extra_args);
    Ok(one_json(
        c,
        &format!(
            "SELECT {TITLE_ID} AS id, COALESCE(i.name, MAX(p.series_name), MAX(p.item_name)) AS name, {TITLE_ID} AS image_item_id
             FROM visible_playbacks p LEFT JOIN items i ON i.id = {TITLE_ID} {} GROUP BY 1 ORDER BY SUM(p.duration_s) DESC LIMIT 1",
            w.with(extra)
        ),
        &args,
    )?
    .map_or(Value::Null, Value::Object))
}

/// Every actor of the window, counted once.
fn people_count(c: &Connection, w: &Window) -> Result<i64> {
    Ok(c.query_row(&people_count_sql(w), params_from_iter(w.args.iter()), |r| r.get(0))?)
}

/// The statement `people_count` runs, over the window's own arguments.
fn people_count_sql(w: &Window) -> String {
    format!("SELECT COUNT(DISTINCT ip.person_id) AS n FROM ({}) t CROSS JOIN item_people ip ON ip.item_id = t.item_id AND ip.kind = 'Actor'", titles_sql(w))
}

/// The actors watched longest in the window.
fn people_list(c: &Connection, w: &Window) -> Result<Vec<Map<String, Value>>> {
    rows_json(c, &people_list_sql(w), &w.args)
}

/// The statement `people_list` runs, over the window's own arguments.
fn people_list_sql(w: &Window) -> String {
    format!(
        "SELECT ip.person_id AS id, MAX(ip.name) AS name, MAX(ip.has_image) AS has_image, SUM(t.plays) AS plays, SUM(t.watch_s) AS watch_s, COUNT(*) AS titles
             FROM ({}) t CROSS JOIN item_people ip ON ip.item_id = t.item_id AND ip.kind = 'Actor' GROUP BY ip.person_id ORDER BY watch_s DESC LIMIT {PEOPLE}",
        titles_sql(w)
    )
}

fn people(c: &Connection, w: &Window, user: Option<&str>, min_play_s: i64) -> Result<Vec<Value>> {
    let rows = people_list(c, w)?;
    let ids = ids(&rows);
    let cal = if ids.is_empty() {
        HashMap::new()
    } else {
        let (sql, args) = people_calendar(w, &ids);
        calendar(c, w, &sql, &args)?
    };
    let mut out = vec![];
    for (i, mut r) in rows.into_iter().enumerate() {
        let id = r.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        let (days, months) = cal.get(&id).cloned().unwrap_or_default();
        r.insert("months".into(), json!(months.map(|s| s / 60)));
        if i < CARDS {
            r.insert("first_day".into(), first_day(&days));
            r.insert("days".into(), json!(days.len()));
            r.insert("weeks_in_a_row".into(), json!(weeks_in_a_row(&days)));
            let theirs = format!("{TITLE_ID} IN (SELECT item_id FROM item_people WHERE person_id = ? AND kind = 'Actor')");
            r.insert("top_title".into(), top_title(c, w, &theirs, vec![id.clone().into()])?);
            r.insert("place".into(), match user {
                Some(u) => place(c, w, &id, u, min_play_s)?,
                None => Value::Null,
            });
        }
        out.push(Value::Object(r));
    }
    Ok(out)
}

/// The days and the minutes of these actors: the plays once, each looked up among the titles the twenty are in.
/// `CROSS JOIN` is the order, and holds on a database SQLite has never measured: left to choose, it began with the
/// actors and read every play on the server once per credit of theirs, over a minute of the server's year.
fn people_calendar(w: &Window, ids: &[String]) -> (String, Vec<SqlValue>) {
    let mut args: Vec<SqlValue> = ids.iter().map(|v| v.clone().into()).collect();
    args.extend(w.args.iter().cloned());
    let sql = format!(
        "WITH them AS MATERIALIZED (SELECT item_id, person_id FROM item_people WHERE kind = 'Actor' AND person_id IN ({}))
         SELECT ip.person_id, {DAY}, {MONTH}, COALESCE(SUM(p.duration_s), 0)
         FROM visible_playbacks p CROSS JOIN them ip ON ip.item_id = {TITLE_ID} {} GROUP BY 1, 2",
        marks(ids.len()), w.wh
    );
    (sql, args)
}

/// Everyone who watched an actor in a window, longest first: (actor, from, to, shortest play). From the actor's titles
/// to the plays of each, through the two indexes a title's plays have (an episode counts for its show, `TITLE_ID`):
/// nothing finds plays by when they began, so starting there walks the whole history of everybody.
fn place_sql() -> String {
    let of = |title: &str| {
        format!(
            "SELECT p.user_id, p.duration_s FROM item_people ip CROSS JOIN visible_playbacks p ON {title}
             WHERE ip.person_id = ?1 AND ip.kind = 'Actor' AND {NOT_LIVE_TV} AND +p.started_at >= ?2 AND +p.started_at < ?3 AND p.duration_s >= ?4"
        )
    };
    format!(
        "SELECT user_id FROM ({} UNION ALL {}) GROUP BY user_id ORDER BY SUM(duration_s) DESC",
        of("p.series_id = ip.item_id"),
        of("p.item_id = ip.item_id AND p.series_id IS NULL")
    )
}

/// Where this person stands among everyone here who watched this actor in the window: a place, never anybody's name.
/// Alone with them there is none.
fn place(c: &Connection, w: &Window, person: &str, user: &str, min_play_s: i64) -> Result<Value> {
    let mut stmt = c.prepare(&place_sql())?;
    let order: Vec<String> = stmt.query_map(crate::db::rusqlite::params![person, w.from, w.to, min_play_s], |x| x.get(0))?.collect::<Result<_, _>>()?;
    Ok(match order.iter().position(|x| x == user) {
        Some(p) if order.len() > 1 => json!({ "position": p + 1, "of": order.len() }),
        _ => Value::Null,
    })
}

fn genres(c: &Connection, w: &Window) -> Result<Vec<Value>> {
    let rows = crate::recap::genres(c, w, GENRES)?;
    let mut out = vec![];
    for mut r in rows {
        let name = r.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let of = format!("{TITLE_ID} IN (SELECT gi.id FROM items gi, json_each(gi.genres) g WHERE {REAL_GENRE} AND g.value = ?)");
        r.insert("top_title".into(), top_title(c, w, &of, vec![name.into()])?);
        out.push(Value::Object(r));
    }
    Ok(out)
}

/// The posters of the year's titles, the most watched first, for the countdown's wall.
fn wall(c: &Connection, w: &Window) -> Result<Vec<String>> {
    Ok(rows_json(
        c,
        &format!(
            "SELECT {TITLE_ID} AS id FROM visible_playbacks p JOIN items i ON i.id = {TITLE_ID} {} GROUP BY 1 ORDER BY SUM(p.duration_s) DESC LIMIT {WALL}",
            w.with("i.removed = 0 AND p.item_type IN ('Movie', 'Episode')")
        ),
        &w.args,
    )?
    .iter()
    .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_string))
    .collect())
}

/// When the titles came from: the year they were made, weighted by time watched, for the window and each half of it,
/// and the oldest title watched.
fn era(c: &Connection, w: &Window) -> Result<Value> {
    let from = format!("visible_playbacks p JOIN items i ON i.id = {TITLE_ID}");
    let made = "i.production_year > 1800 AND p.item_type IN ('Movie', 'Episode')";
    let avg = |extra: &str, more: Option<i64>| -> Result<Option<f64>> {
        let mut args = w.args.clone();
        args.extend(more.map(SqlValue::from));
        Ok(c.query_row(
            &format!("SELECT SUM(CAST(i.production_year AS REAL) * p.duration_s) / NULLIF(SUM(p.duration_s), 0) FROM {from} {}", w.with(&format!("{made}{extra}"))),
            params_from_iter(args.iter()),
            |r| r.get(0),
        )?)
    };
    let Some(all) = avg("", None)? else { return Ok(Value::Null) };
    let mid = w.from + (w.to - w.from) / 2;
    let half = |y: Option<f64>| y.map_or(Value::Null, |y| era_of(y.round() as i64));
    let oldest = one_json(
        c,
        &format!("SELECT i.id, i.name, i.production_year AS year, i.id AS image_item_id FROM {from} {} GROUP BY i.id ORDER BY i.production_year, SUM(p.duration_s) DESC LIMIT 1", w.with(made)),
        &w.args,
    )?;
    let mut out = era_of(all.round() as i64);
    out["from"] = half(avg(" AND p.started_at < ?", Some(mid))?);
    out["to"] = half(avg(" AND p.started_at >= ?", Some(mid))?);
    out["oldest"] = oldest.map_or(Value::Null, Value::Object);
    Ok(out)
}

/// The shows met for the first time in the window (judged against the whole history of this scope), the most watched
/// first.
fn new_shows(c: &Connection, w: &Window) -> Result<Vec<Value>> {
    let mut args = w.scope_args.clone();
    args.extend([w.from.into(), w.to.into()]);
    args.extend(w.args.iter().cloned());
    Ok(rows_json(
        c,
        &format!(
            "WITH firsts AS (SELECT p.series_id AS id, MIN(p.started_at) AS first_at FROM visible_playbacks p {} AND p.item_type = 'Episode' AND p.series_id IS NOT NULL GROUP BY 1)
             SELECT f.id, COALESCE(i.name, MAX(p.series_name)) AS name, f.id AS image_item_id, f.first_at, COALESCE(SUM(p.duration_s), 0) AS watch_s
             FROM firsts f JOIN visible_playbacks p ON p.series_id = f.id AND f.first_at >= ? AND f.first_at < ? LEFT JOIN items i ON i.id = f.id
             {} GROUP BY f.id ORDER BY watch_s DESC LIMIT {NEW_SHOWS}",
            w.scope_wh,
            w.with("p.item_type = 'Episode'")
        ),
        &args,
    )?
    .into_iter()
    .map(Value::Object)
    .collect())
}

/// The years before this one, oldest first, at most `PAST_YEARS` back: each one's time, its show and its film.
fn past(c: &Connection, w: &Window, year: i64) -> Result<Vec<Value>> {
    let years = rows_json(
        c,
        &format!(
            "SELECT CAST(strftime('%Y', p.started_at, 'unixepoch', 'localtime') AS INTEGER) AS y, COALESCE(SUM(p.duration_s), 0) AS watch_s
             FROM visible_playbacks p {} GROUP BY 1 ORDER BY 1 DESC",
            w.scope_wh
        ),
        &w.scope_args,
    )?;
    let midnight = |y: i64| -> Result<i64> { Ok(c.query_row(&format!("SELECT CAST(strftime('%s', '{y:04}-01-01', 'utc') AS INTEGER)"), [], |r| r.get(0))?) };
    let mut out = vec![];
    for r in years.iter().filter(|r| r["y"].as_i64().is_some_and(|y| y < year && y >= 1000)).take(PAST_YEARS) {
        let y = r["y"].as_i64().unwrap_or_default();
        let mut args = w.scope_args.clone();
        args.extend([midnight(y)?.into(), midnight(y + 1)?.into()]);
        let then = Window { wh: format!("{} AND p.started_at >= ? AND p.started_at < ?", w.scope_wh), args, scope_wh: w.scope_wh.clone(), scope_args: w.scope_args.clone(), from: 0, to: 0 };
        out.push(json!({
            "year": y, "watch_s": r["watch_s"],
            "show": show_list(c, &then, 1)?.into_iter().next().map_or(Value::Null, |mut s| { s.retain(|k, _| ["id", "name", "image_item_id", "watch_s", "episodes"].contains(&k.as_str())); Value::Object(s) }),
            "movie": movies(c, &then)?.into_iter().next().unwrap_or(Value::Null),
        }));
    }
    out.reverse();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recap::tests::{at, play, steps, year_db};

    fn story(c: &Connection, user: Option<&str>, year: &str) -> Value {
        let (_, y, w) = crate::recap::window(c, user, 0, year, None).unwrap();
        build(c, &w, user, y.as_i64(), 0).unwrap()
    }

    fn episode(c: &Connection, user: &str, series: &str, ep: &str, day: &str, secs: i64) {
        let id = play(c, user, ep, "Episode", day, secs, None);
        c.execute("UPDATE playbacks SET series_id = ?1, series_name = ?1 WHERE id = ?2", crate::db::rusqlite::params![series, id]).unwrap();
    }

    fn shows_db() -> Connection {
        let c = year_db();
        c.execute_batch(
            "INSERT INTO items(id, type, name, production_year, genres, updated_at) VALUES
               ('s1', 'Series', 'Low Orbit', 1982, '[\"Drama\"]', 1), ('s2', 'Series', 'Night Shift', 2015, '[\"Comedy\"]', 1);
             UPDATE items SET genres = '[\"Animation\"]' WHERE id = 'm1';
             INSERT INTO item_people(item_id, person_id, kind, name, sort, has_image) VALUES
               ('s1', 'pa', 'Actor', 'Ada', 0, 1), ('m1', 'pa', 'Actor', 'Ada', 0, 1), ('s2', 'pb', 'Actor', 'Ben', 0, 0);",
        )
        .unwrap();
        c
    }

    #[test]
    fn weeks_in_a_row_count_calendar_weeks() {
        let day = |s: &str| dates::day(s).unwrap();
        // Mon 2 Feb, Sun 8 Feb (same week), Mon 9 Feb, Wed 18 Feb: three weeks in a row; then a gap, then one.
        let days = ["2026-02-02", "2026-02-08", "2026-02-09", "2026-02-18", "2026-03-10"].iter().map(|d| day(d)).collect();
        assert_eq!(weeks_in_a_row(&days), 3);
        assert_eq!(weeks_in_a_row(&Default::default()), 0);
    }

    /// The page says an era in its own language: the server gives the decade and which part of it.
    #[test]
    fn an_era_is_a_decade_and_its_part() {
        assert_eq!(era_of(1982), json!({ "year": 1982, "decade": 1980, "part": "early" }));
        assert_eq!(era_of(1977), json!({ "year": 1977, "decade": 1970, "part": "late" }));
        assert_eq!(era_of(2015), json!({ "year": 2015, "decade": 2010, "part": "mid" }));
    }

    #[test]
    fn a_show_carries_its_months_its_days_and_its_weeks_in_a_row() {
        let c = shows_db();
        for (i, day) in ["2025-03-03", "2025-03-10", "2025-03-17", "2025-06-01"].iter().enumerate() {
            episode(&c, "ua", "s1", &format!("e{i}"), day, 3600);
        }
        episode(&c, "ua", "s2", "x1", "2025-04-01", 600);
        let s = story(&c, Some("ua"), "2025");
        let show = &s["shows"][0];
        assert_eq!(show["id"], "s1");
        assert_eq!(show["name"], "Low Orbit");
        assert_eq!(show["image_item_id"], "s1");
        assert_eq!(show["episodes"], 4);
        assert_eq!(show["months"][2], 3, "three plays in March");
        assert_eq!(show["months"][5], 1);
        assert_eq!(show["best_month"], 3);
        assert_eq!(show["first_day"], "2025-03-03");
        assert_eq!(show["days"], 4);
        assert_eq!(show["weeks_in_a_row"], 3);
        assert_eq!(s["shows"][1]["id"], "s2");
    }

    #[test]
    fn a_film_carries_when_it_was_first_watched() {
        let c = shows_db();
        play(&c, "ua", "m2", "Movie", "2025-05-02", 900, None);
        play(&c, "ua", "m1", "Movie", "2025-02-01", 600, None);
        play(&c, "ua", "m1", "Movie", "2025-07-01", 600, None);
        let s = story(&c, Some("ua"), "2025");
        let m = &s["movies"][0];
        assert_eq!(m["id"], "m1", "longest watched first");
        assert_eq!(m["plays"], 2);
        assert_eq!(m["sub"], "2008");
        assert_eq!(m["first_at"], at(&c, "2025-02-01"));
    }

    /// An actor's card: first seen, in how many titles, how many days, their title, and where this person stands among
    /// everyone here who watched them: a place, never anybody's name.
    #[test]
    fn an_actor_card_says_its_facts_and_a_place_among_viewers() {
        let c = shows_db();
        episode(&c, "ua", "s1", "e1", "2025-03-03", 3600);
        play(&c, "ua", "m1", "Movie", "2025-03-04", 600, None);
        episode(&c, "ub", "s1", "e1", "2025-03-05", 7200);
        let s = story(&c, Some("ua"), "2025");
        let ada = &s["people"][0];
        assert_eq!(ada["id"], "pa");
        assert_eq!(ada["watch_s"], 4200);
        assert_eq!(ada["titles"], 2);
        assert_eq!(ada["has_image"], true, "a portrait Jellyfin has is shown on the card");
        assert_eq!(ada["first_day"], "2025-03-03");
        assert_eq!(ada["days"], 2);
        assert_eq!(ada["top_title"]["id"], "s1");
        assert_eq!(ada["place"], json!({ "position": 2, "of": 2 }));
        assert_eq!(ada["months"][2], 70, "minutes in March");
        assert_eq!(s["people_count"], 1, "every actor of the year, counted once");
        // Alone with an actor there is no place to tell.
        let ben = story(&c, Some("ub"), "2025");
        assert_eq!(ben["people"][0]["place"], json!({ "position": 1, "of": 2 }));
        episode(&c, "uc", "s2", "x1", "2025-03-05", 600);
        assert_eq!(story(&c, Some("uc"), "2025")["people"][0]["place"], Value::Null);
    }

    #[test]
    fn a_genre_has_a_title_to_show_it() {
        let c = shows_db();
        episode(&c, "ua", "s1", "e1", "2025-03-03", 3600);
        play(&c, "ua", "m1", "Movie", "2025-03-04", 600, None);
        let s = story(&c, Some("ua"), "2025");
        assert_eq!(s["genres"][0]["name"], "Drama");
        assert_eq!(s["genres"][0]["top_title"]["id"], "s1");
        assert_eq!(s["genres"][1]["top_title"]["id"], "m1");
        assert_eq!(s["genres_count"], 2);
    }

    #[test]
    fn the_wall_is_the_posters_of_the_year_and_the_era_is_weighted_by_time() {
        let c = shows_db();
        episode(&c, "ua", "s1", "e1", "2025-03-03", 3 * 3600);
        episode(&c, "ua", "s2", "x1", "2025-09-03", 3600);
        let s = story(&c, Some("ua"), "2025");
        assert_eq!(s["wall"], json!(["s1", "s2"]));
        // (1982 * 3 + 2015 * 1) / 4 = 1990.25
        assert_eq!(s["era"]["year"], 1990);
        assert_eq!(s["era"]["part"], "early");
        assert_eq!(s["era"]["from"]["year"], 1982, "the first half was all Low Orbit");
        assert_eq!(s["era"]["to"]["year"], 2015);
        assert_eq!(s["era"]["oldest"]["id"], "s1");
        assert_eq!(s["era"]["oldest"]["year"], 1982);
    }

    #[test]
    fn new_shows_are_the_ones_met_for_the_first_time() {
        let c = shows_db();
        episode(&c, "ua", "s1", "e0", "2024-05-01", 600);
        episode(&c, "ua", "s1", "e1", "2025-03-03", 3600);
        episode(&c, "ua", "s2", "x1", "2025-04-03", 600);
        let s = story(&c, Some("ua"), "2025");
        let ids: Vec<&str> = s["new_shows"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["s2"]);
        assert_eq!(s["new_shows"][0]["first_at"], at(&c, "2025-04-03"));
    }

    #[test]
    fn the_years_before_are_told_oldest_first_with_their_show_and_film() {
        let c = shows_db();
        episode(&c, "ua", "s1", "e0", "2023-05-01", 600);
        play(&c, "ua", "m2", "Movie", "2024-05-01", 900, None);
        episode(&c, "ua", "s2", "x0", "2024-06-01", 300);
        episode(&c, "ua", "s1", "e1", "2025-03-03", 3600);
        let s = story(&c, Some("ua"), "2025");
        let past = s["past"].as_array().unwrap();
        assert_eq!(past.iter().map(|p| p["year"].as_i64().unwrap()).collect::<Vec<_>>(), [2023, 2024]);
        assert_eq!(past[1]["watch_s"], 1200);
        assert_eq!(past[1]["show"]["id"], "s2");
        assert_eq!(past[1]["movie"]["id"], "m2");
        assert_eq!(past[0]["movie"], Value::Null);
        // The last twelve months have no years before them.
        assert_eq!(story(&c, Some("ua"), "last12")["past"], json!([]));
    }

    #[test]
    fn the_whole_server_story_has_no_places() {
        let c = shows_db();
        episode(&c, "ua", "s1", "e1", "2025-03-03", 3600);
        episode(&c, "ub", "s1", "e1", "2025-03-05", 7200);
        let s = story(&c, None, "2025");
        assert_eq!(s["people"][0]["watch_s"], 10800);
        assert!(s["people"][0].get("place").is_none_or(Value::is_null));
    }

    /// The steps of a statement's plan, as SQLite takes them.
    fn plan(c: &Connection, sql: &str) -> Vec<String> {
        let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let holes = stmt.parameter_count();
        stmt.query_map(params_from_iter((0..holes).map(|_| "x")), |r| r.get(3)).unwrap().map(Result::unwrap).collect()
    }

    /// The same database as an install that never imported has it, and as one SQLite has measured: the plans below must
    /// hold on both, since nobody runs `ANALYZE` on the first.
    fn measured_and_not(check: impl Fn(&Connection, &str)) {
        let c = shows_db();
        for (i, user) in ["ua", "ub", "uc"].iter().cycle().take(600).enumerate() {
            episode(&c, user, if i % 3 == 0 { "s1" } else { "s2" }, &format!("e{}", i % 50), &format!("2025-{:02}-{:02}", i % 12 + 1, i % 28 + 1), 600);
        }
        check(&c, "never measured");
        c.execute_batch("ANALYZE").unwrap();
        check(&c, "measured");
    }

    /// The server's year took a minute where SQLite had no statistics: it began with the twenty actors and read every play
    /// on the server once per credit of theirs. The plays are read once, whatever SQLite knows about the tables.
    #[test]
    fn the_calendar_of_the_actors_reads_the_plays_once() {
        measured_and_not(|c, how| {
            let (_, _, w) = crate::recap::window(c, None, 0, "2025", None).unwrap();
            let steps = plan(c, &people_calendar(&w, &vec!["pa".to_string(); 20]).0);
            let plays = steps.iter().position(|s| s.contains("playbacks")).unwrap();
            let credits = steps.iter().position(|s| s.contains(" ip ") && !s.contains("SUBQUERY")).unwrap_or(usize::MAX);
            assert!(plays < credits, "{how}: every play is read again for each credit: {steps:?}");
        });
    }

    /// Where somebody stands among an actor's viewers is asked five times for one year, and each walked every play on
    /// the server: 2 s each of 764,000. It starts from the actor's titles and reads only their plays.
    #[test]
    fn an_actors_viewers_are_found_from_their_titles() {
        measured_and_not(|c, how| {
            let steps = plan(c, &place_sql());
            assert!(steps[..].iter().all(|s| !s.contains("SCAN playbacks") && !s.contains("ANY(")), "{how}: the whole history is walked: {steps:?}");
        });
    }

    /// A server's year is many plays of few titles. Its actors and genres are added up per title and not per play: a
    /// credit counted once for each of 250,000 plays was nine million rows to sort, and minutes.
    #[test]
    fn the_people_and_genres_of_a_busy_year_are_added_up_per_title() {
        let c = shows_db();
        let tx = c.unchecked_transaction().unwrap();
        for s in 0..20 {
            tx.execute("INSERT INTO items(id, type, name, genres, updated_at) VALUES (?1, 'Series', ?1, '[\"Drama\",\"Crime\",\"Family\"]', 1)", [format!("b{s}")]).unwrap();
            for a in 0..60 {
                tx.execute("INSERT INTO item_people(item_id, person_id, kind, name, sort, has_image) VALUES (?1, ?2, 'Actor', ?2, ?3, 0)",
                    crate::db::rusqlite::params![format!("b{s}"), format!("p{}", (s * 7 + a) % 90), a]).unwrap();
            }
        }
        let start = at(&c, "2025-05-01");
        for n in 0..8000 {
            tx.execute(
                "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s)
                 VALUES ('live', 'ua', 'ua', ?1, 'An episode', 'Episode', ?2, ?3, ?3 + 60, 60)",
                crate::db::rusqlite::params![format!("e{}", n % 200), format!("b{}", n % 20), start + n * 60],
            ).unwrap();
        }
        tx.commit().unwrap();
        let (_, _, w) = crate::recap::window(&c, None, 0, "2025", None).unwrap();
        // Measured in steps, not on a stopwatch (500 ms a question before), which says how busy the machine is: each
        // question costs little more than adding the plays up per title, and counted per play the cheapest (three genres
        // a title) was twice that, the actors over ten times.
        let (_, once) = steps(&c, &titles_sql(&w), &w.args);
        let of = |what: &str, sql: &str, args: &[SqlValue]| -> Value {
            let (rows, work) = steps(&c, sql, args);
            assert!(work < once * 3 / 2, "{what}: {work} steps, where adding the plays up per title is {once}: counted per play");
            json!(rows)
        };
        let (sql, args) = crate::recap::people_sql(&w, "Actor");
        let five = of("the five", &sql, &args);
        let list = of("the twenty", &people_list_sql(&w), &w.args);
        assert_eq!(of("how many", &people_count_sql(&w), &w.args)[0]["n"], 90);
        let genres = of("the genres", &crate::recap::genres_sql(&w, GENRES), &w.args);
        // The busiest actor is in 16 of the 20 shows, each of them 400 plays of a minute.
        assert_eq!(five[0]["titles"], 16);
        assert_eq!(five[0]["plays"], 16 * 400);
        assert_eq!(five[0]["watch_s"], 16 * 400 * 60);
        assert_eq!((list.as_array().unwrap().len(), &list[0]["watch_s"], &list[0]["plays"]), (20, &five[0]["watch_s"], &five[0]["plays"]));
        assert_eq!((genres.as_array().unwrap().len(), &genres[0]["plays"], &genres[0]["watch_s"]), (3, &json!(8000), &json!(480_000)));
    }

    /// "The last twelve months" begin with the first of this month a year ago, so the window holds thirteen months, two of
    /// one name. A bar has room for one: this year's, or a show was "most watched in" a month made of two.
    #[test]
    fn the_last_twelve_months_keep_this_month_and_its_namesake_apart() {
        let c = shows_db();
        let day = |sql: &str| -> String { c.query_row(&format!("SELECT date('now', 'localtime', {sql})"), [], |r| r.get(0)).unwrap() };
        let month = |d: &str| d[5..7].parse::<usize>().unwrap() - 1;
        let (namesake, before) = (day("'start of month', '-12 months', '+1 day'"), day("'start of month', '-1 month'"));
        for n in 0..3 {
            episode(&c, "ua", "s1", &format!("e{n}"), &namesake, 3600);
        }
        for n in 0..2 {
            episode(&c, "ua", "s1", &format!("f{n}"), &before, 3600);
        }
        episode(&c, "ua", "s1", "now", &before, 3600);
        c.execute("UPDATE playbacks SET started_at = ?1, ended_at = ?1 + 3600 WHERE item_id = 'now'", [crate::db::now()]).unwrap();
        let s = story(&c, Some("ua"), "last12");
        let show = &s["shows"][0];
        assert_eq!((&show["months"][month(&day("'+0 days'"))], &show["months"][month(&before)]), (&json!(1), &json!(2)), "{show}");
        assert_eq!(show["best_month"], json!(month(&before) + 1));
        assert_eq!((&show["plays"], &show["days"], &show["first_day"]), (&json!(6), &json!(3), &json!(namesake)), "the window itself is all of it");
        assert_eq!(s["people"][0]["months"][month(&namesake)], 60, "an actor's minutes the same");
        // A calendar year has each month once, its January with it.
        episode(&c, "ub", "s2", "x1", "2025-01-01", 3600);
        episode(&c, "ub", "s2", "x2", "2025-12-31", 3600);
        let s = story(&c, Some("ub"), "2025");
        assert_eq!((&s["shows"][0]["months"][0], &s["shows"][0]["months"][11]), (&json!(1), &json!(1)));
    }
}
