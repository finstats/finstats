//! The year in review: one endpoint that tells one person the story of their year. Your own, or,
//! for a Jellyfin administrator, any one user's.

use std::collections::BTreeSet;

use anyhow::{Context, Result};
use axum::Json;
use axum::extract::{Query, State};
use crate::dates::{self, Date};
use jiff::ToSpan;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::auth::AuthUser;
use crate::db::rusqlite::{Connection, params_from_iter};
use crate::db::{self, SqlValue};
use crate::playback::PLAY_FRAC;
use crate::state::{ApiError, ApiResult, App};
use crate::stats::{REAL_GENRE, one_json, rows_json};

#[derive(Deserialize)]
pub struct RecapQuery {
    year: Option<String>,
    /// Honoured for Jellyfin administrators only.
    user_id: Option<String>,
    /// `server`: the whole server's year, for Jellyfin administrators only.
    scope: Option<String>,
}

/// `WHERE` over `playbacks p` for the period and scope, plus its arguments.
pub(crate) struct Window {
    pub(crate) wh: String,
    pub(crate) args: Vec<SqlValue>,
    /// Same scope without the period: "first ever" questions need the full history.
    pub(crate) scope_wh: String,
    pub(crate) scope_args: Vec<SqlValue>,
    pub(crate) from: i64,
    pub(crate) to: i64,
}

impl Window {
    /// The plays of a scope that began in `[from, to)`.
    fn of(scope_wh: String, scope_args: Vec<SqlValue>, from: i64, to: i64) -> Window {
        let mut args = scope_args.clone();
        args.extend([from.into(), to.into()]);
        Window { wh: format!("{scope_wh} AND p.started_at >= ? AND p.started_at < ?"), args, scope_wh, scope_args, from, to }
    }

    /// The same scope over another period: the year before, or one of the years the story goes back to.
    pub(crate) fn period(&self, from: i64, to: i64) -> Window {
        Window::of(self.scope_wh.clone(), self.scope_args.clone(), from, to)
    }

    pub(crate) fn with(&self, extra: &str) -> String {
        format!("{} AND {extra}", self.wh)
    }
}

/// When a calendar year begins: its local midnight, in UTC seconds. A period's bounds are these, wherever one is read.
pub(crate) fn year_start(c: &Connection, year: i64) -> Result<i64> {
    Ok(c.query_row("SELECT CAST(strftime('%s', ?1, 'utc') AS INTEGER)", [format!("{year:04}-01-01")], |r| r.get(0))?)
}

pub(crate) const TITLE_ID: &str = "COALESCE(p.series_id, p.item_id)";
pub(crate) const NOT_LIVE_TV: &str = "p.item_type NOT IN ('TvChannel', 'LiveTvChannel', 'Program', 'LiveTvProgram')";
/// The same four, for what is folded in Rust (the group sessions).
const LIVE_TV: [&str; 4] = ["TvChannel", "LiveTvChannel", "Program", "LiveTvProgram"];

/// Whose year a request is about: `(scope_user, server)`. A recap is one person's year. Everyone gets
/// their own; only a Jellyfin administrator may open someone else's, or the whole server's (2.0), and
/// no permission widens that (through a key, one for everybody's data). An unknown scope is refused rather than guessed.
fn whose_year(user: &AuthUser, q: &RecapQuery) -> Result<(Option<String>, bool), ApiError> {
    let server = match q.scope.as_deref() {
        None | Some("") | Some("user") => false,
        Some("server") if user.admin_of_everyone() => true,
        Some("server") => return Err(ApiError::forbidden()),
        Some(_) => return Err(ApiError::bad_request(crate::i18n::t("server.recap.bad_scope", &[]))),
    };
    let requested_user = q.user_id.as_deref().map(crate::ids::asked).filter(|s| !s.is_empty());
    let scope_user = (!server).then(|| match requested_user {
        Some(other) if user.admin_of_everyone() => other,
        _ => user.id.clone(),
    });
    Ok((scope_user, server))
}

/// The year a request asks for, whole server's already stripped of anybody in it. `with_play`: with the story's own
/// data, which the page reads and no card does.
async fn year_for(app: &App, user: &AuthUser, q: &RecapQuery, with_play: bool) -> Result<(Value, bool, String), ApiError> {
    let (scope_user, server) = whose_year(user, q)?;
    let min_play_s = app.settings().min_play_s;
    let server_name = app.config.read().unwrap().as_ref().map(|c| c.server_name.clone()).unwrap_or_else(|| "Jellyfin".into());
    let requested = q.year.clone().unwrap_or_default();
    let name = server_name.clone();
    let out = app.db.call(move |c| year_in(c, scope_user, min_play_s, &name, &requested, with_play)).await?;
    let mut out = if server { server_edition(out) } else { out };
    if !server {
        out["rank"] = rank_for(out["rank"].take(), user.perms.see_everyone);
        if with_play {
            out["play"] = play_for(out["play"].take(), user.perms.see_everyone);
        }
    }
    // The year was read on a thread of the database's, where no request's language is: the persona says itself here.
    say_persona(&mut out["persona"]);
    // Which cards the year has: said here, so the page never works it out again and drifts.
    out["story"] = match crate::story::StoryYear::from_recap(&out, "") {
        Some(y) => json!(y.chapters().into_iter().map(|ch| ch.key()).collect::<Vec<_>>()),
        None => Value::Null,
    };
    Ok((out, server, server_name))
}

/// One year as the database tells it: the recap, and with `with_play` the full-screen story's own data beside it
/// ("Play your year"), for the app only: a published year never reads it. The cards ask without it: `StoryYear` has no
/// field for it, and it is most of what a year costs to read. Both are read in one window, worked out once: worked
/// out twice, across a midnight that turns the year, the recap and its story could be about different years.
fn year_in(c: &Connection, scope_user: Option<String>, min_play_s: i64, server_name: &str, requested: &str, with_play: bool) -> Result<Value> {
    let (mut out, year, w) = build_in(c, scope_user.clone(), min_play_s, server_name, requested, None)?;
    if with_play && !out["empty"].as_bool().unwrap_or(true) {
        out["play"] = crate::recap_play::build(c, &w, scope_user.as_deref(), year.as_i64(), min_play_s)?;
    }
    Ok(out)
}

pub async fn recap(State(app): State<App>, user: AuthUser, Query(q): Query<RecapQuery>) -> ApiResult {
    let (out, _, _) = year_for(&app, &user, &q, true).await?;
    Ok(Json(out))
}

/// The year as a story (2.0). In the app a card names nobody, not even its owner: a login name is half a
/// sign-in, and the name a person wants on a card is the one they chose for their public profile. The
/// server's year says the server's name.
pub(crate) async fn story_for(app: &App, user: &AuthUser, q: &RecapQuery) -> Result<crate::story::StoryYear, ApiError> {
    let (out, server, server_name) = year_for(app, user, q, false).await?;
    crate::story::StoryYear::from_recap(&out, if server { &server_name } else { "" }).ok_or_else(|| ApiError::not_found("Year"))
}

/// The period a request asks for and whose plays count in it: the years with plays, the year said back, and the window.
pub(crate) fn window(c: &Connection, scope_user: Option<&str>, min_play_s: i64, requested: &str, until: Option<i64>) -> Result<(Vec<i64>, Value, Window)> {
    // Live TV is left out of the recap altogether: a channel left on all evening says nothing about taste.
    let mut scope_wh = format!("WHERE {NOT_LIVE_TV}");
    let mut scope_args: Vec<SqlValue> = vec![];
    if let Some(u) = scope_user {
        scope_wh.push_str(" AND p.user_id = ?");
        scope_args.push(u.to_string().into());
    }
    if min_play_s > 0 {
        scope_wh.push_str(" AND p.duration_s >= ?");
        scope_args.push(min_play_s.into());
    }
    if let Some(t) = until {
        scope_wh.push_str(" AND p.active = 0 AND p.ended_at <= ?");
        scope_args.push(t.into());
    }

    let years: Vec<i64> = rows_json(
        c,
        &format!("SELECT DISTINCT CAST(strftime('%Y', p.started_at, 'unixepoch', 'localtime') AS INTEGER) AS y FROM visible_playbacks p {scope_wh} ORDER BY y DESC"),
        &scope_args,
    )?
    .iter()
    .filter_map(|r| r["y"].as_i64())
    .collect();

    // Period boundaries are local midnights, expressed in UTC seconds.
    let (year_json, from, to) = if requested == "last12" {
        let from = c.query_row("SELECT CAST(strftime('%s', date('now', 'localtime', 'start of month', '-12 months'), 'utc') AS INTEGER)", [], |r| r.get(0))?;
        (json!("last12"), from, db::now() + 1)
    } else {
        let (this_year, month): (i64, i64) = c.query_row(
            "SELECT CAST(strftime('%Y', 'now', 'localtime') AS INTEGER), CAST(strftime('%m', 'now', 'localtime') AS INTEGER)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // The year ends at midnight of the next one, which SQLite has to read: it reads four-digit years only.
        let y = requested.parse::<i64>().ok().filter(|y| (1990..=9998).contains(y)).unwrap_or_else(|| default_year(this_year, month, &years));
        (json!(y), year_start(c, y)?, year_start(c, y + 1)?)
    };

    Ok((years, year_json, Window::of(scope_wh, scope_args, from, to)))
}

/// `until`: count only plays that had ended by then, for a published recap, which must not move while
/// somebody is watching (`public::answer`).
pub(crate) fn build(c: &Connection, scope_user: Option<String>, min_play_s: i64, server_name: &str, requested: &str, until: Option<i64>) -> Result<Value> {
    Ok(build_in(c, scope_user, min_play_s, server_name, requested, until)?.0)
}

/// `build`, with the year it said back and the window it read in, for what is read beside it (`year_in`).
fn build_in(c: &Connection, scope_user: Option<String>, min_play_s: i64, server_name: &str, requested: &str, until: Option<i64>) -> Result<(Value, Value, Window)> {
    let (years, year_json, w) = window(c, scope_user.as_deref(), min_play_s, requested, until)?;
    let (from, to) = (w.from, w.to);

    let user_name: Option<String> = match &scope_user {
        Some(u) => c
            .query_row("SELECT COALESCE((SELECT name FROM users WHERE id = ?1), (SELECT user_name FROM visible_playbacks WHERE user_id = ?1 ORDER BY ended_at DESC LIMIT 1))", [u], |r| r.get(0))
            .unwrap_or(None),
        None => None,
    };

    // A calendar year that is still running is one so far; the last twelve months are whole whenever they are asked for.
    let this_year: i64 = c.query_row("SELECT CAST(strftime('%Y', 'now', 'localtime') AS INTEGER)", [], |r| r.get(0))?;
    let in_progress = year_json.as_i64() == Some(this_year);

    let totals = totals_in(c, &w.wh, &w.args)?;
    let empty = totals.get("plays").and_then(Value::as_i64).unwrap_or(0) == 0;

    let mut out = json!({
        "years": years, "year": year_json, "from": from, "to": to, "in_progress": in_progress,
        "scope": { "user_id": scope_user, "user_name": user_name, "server_name": server_name },
        "empty": empty, "totals": totals, "rank": null,
        "top_series": [], "top_movies": [], "top_tracks": [], "top_genres": [], "genres": null,
        "people": { "actors": [], "directors": [] }, "rewatch": null, "days": [],
        "months": [], "hours": [], "weekdays": [], "persona": null, "records": {},
        "discovery": { "new_series": 0, "one_and_done": [], "finished_movies": 0, "finished_episodes": 0 },
        "clients": [],
    });
    if empty {
        return Ok((out, year_json, w));
    }

    out["rank"] = rank(c, &w, scope_user.as_deref(), min_play_s)?;
    out["top_series"] = json!(top_titles(c, &w, "Episode")?);
    out["top_movies"] = json!(top_titles(c, &w, "Movie")?);
    out["top_tracks"] = json!(top_titles(c, &w, "Audio")?);
    out["top_genres"] = json!(genres(c, &w, 6)?);
    out["genres"] = json!(one_json(
        c,
        &format!(
            "WITH watched AS MATERIALIZED ({})
             SELECT (SELECT COUNT(DISTINCT g.value) FROM watched t CROSS JOIN items gi ON gi.id = t.item_id, json_each(gi.genres) g WHERE {REAL_GENRE}) AS count,
                    COALESCE(SUM(t.plays), 0) AS plays, COALESCE(SUM(t.watch_s), 0) AS watch_s
             FROM watched t CROSS JOIN items gi ON gi.id = t.item_id WHERE gi.genres IS NOT NULL",
            titles_sql(&w)
        ),
        &w.args,
    )?);
    out["people"] = json!({ "actors": people(c, &w, "Actor")?, "directors": people(c, &w, "Director")? });
    out["rewatch"] = rewatch(c, &w)?;
    out["days"] = json!(rows_json(
        c,
        &format!(
            "SELECT date(p.started_at, 'unixepoch', 'localtime') AS date, COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s
             FROM visible_playbacks p {} GROUP BY 1 ORDER BY 1",
            w.wh
        ),
        &w.args,
    )?);
    out["months"] = json!(months(c, &w)?);

    let (hours, weekdays) = rhythm(c, &w)?;
    out["persona"] = persona(&out["totals"], &hours, &weekdays);
    if let Some(t) = out["totals"].as_object_mut() {
        t.remove("user_days");
    }
    out["hours"] = json!(hours);
    out["weekdays"] = json!(weekdays);

    out["records"] = records(c, &w)?;
    out["discovery"] = discovery(c, &w)?;
    out["clients"] = json!(rows_json(
        c,
        &format!("SELECT p.client AS name, COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s FROM visible_playbacks p {} GROUP BY 1 ORDER BY watch_s DESC LIMIT 3", w.with("p.client IS NOT NULL")),
        &w.args,
    )?);
    let watch_s = out["totals"]["watch_s"].as_i64().unwrap_or(0);
    out["together"] = together(c, &w, scope_user.as_deref(), until, watch_s)?;
    out["requests"] = requests(c, &w, scope_user.as_deref(), until)?;
    out["finished"] = match &scope_user {
        Some(u) => finished(c, &w, u, until)?,
        None => Value::Null,
    };
    out["versus"] = match year_json.as_i64() {
        Some(y) => versus(c, &w, y)?,
        None => Value::Null,
    };
    Ok((out, year_json, w))
}

/// Who this person watched with, from the evenings the group fold found: how many, how long in
/// company (for each evening the shorter of their stay and the longest other one), the title that
/// brought people together most, and at most three companions, named here, in the app, and nowhere
/// that leaves it. The whole server's year counts evenings and people and names nobody.
fn together(c: &Connection, w: &Window, user: Option<&str>, until: Option<i64>, watch_s: i64) -> Result<Value> {
    let end = until.map_or(w.to, |u| u.min(w.to));
    let window = crate::groups::Window { since: Some(w.from), until: Some(end) };
    let people: Vec<String> = user.map(|u| vec![u.to_string()]).unwrap_or_default();
    // One person's year names only the people their own play ran beside, as the Together page tells it ("Groups" 8).
    let sessions = match user {
        Some(_) => crate::groups::sessions_met_by(c, &window, None, &people)?,
        None => crate::groups::sessions_for(c, &window, None, &people)?,
    };
    let mine: Vec<&crate::groups::Session> = sessions
        .iter()
        .filter(|s| user.is_none_or(|u| s.per_user.contains_key(u)))
        .filter(|s| !s.item["item_type"].as_str().is_some_and(|t| LIVE_TV.contains(&t)))
        .collect();
    if mine.is_empty() {
        return Ok(Value::Null);
    }
    let mut together_s = 0;
    let mut titles: std::collections::HashMap<&str, (&str, i64, i64)> = Default::default();
    let mut companions: std::collections::BTreeMap<&str, (&crate::groups::Member, i64, i64)> = Default::default();
    for s in &mine {
        let t = match user {
            Some(u) => {
                let me = s.per_user[u].duration_s;
                let others = s.per_user.iter().filter(|(id, _)| id.as_str() != u);
                let longest_other = others.clone().map(|(_, m)| m.duration_s).max().unwrap_or(0);
                for (id, m) in others {
                    let e = companions.entry(id.as_str()).or_insert((m, 0, 0));
                    e.1 += 1;
                    e.2 += me.min(m.duration_s);
                }
                me.min(longest_other)
            }
            None => s.together_s(),
        };
        together_s += t;
        let e = titles.entry(s.title_id.as_str()).or_insert((s.title_name.as_str(), 0, 0));
        e.1 += 1;
        e.2 += t;
    }
    let top_title = titles
        .iter()
        .max_by_key(|(id, (_, n, secs))| (*n, *secs, std::cmp::Reverse(**id)))
        .map(|(id, (name, n, _))| json!({ "id": id, "name": name, "image_item_id": id, "evenings": n }));
    let share = if watch_s > 0 { together_s as f64 / watch_s as f64 } else { 0.0 };
    let mut out = json!({ "evenings": mine.len(), "together_s": together_s, "share": share, "top_title": top_title });
    match user {
        Some(_) => {
            let mut list: Vec<_> = companions.into_iter().collect();
            list.sort_by_key(|(id, (_, n, secs))| (std::cmp::Reverse(*n), std::cmp::Reverse(*secs), *id));
            out["companions"] = json!(list.into_iter().take(3).map(|(id, (m, n, secs))| json!({
                "user_id": id, "user_name": m.name, "has_image": m.has_image, "evenings": n, "together_s": secs,
            })).collect::<Vec<_>>());
        }
        None => {
            let people: std::collections::BTreeSet<&str> = mine.iter().flat_map(|s| s.per_user.keys().map(String::as_str)).collect();
            out["people_in_company"] = json!(people.len());
        }
    }
    Ok(out)
}

/// What this person asked for through Seerr in the window, how much of it arrived, and how much of what
/// arrived they then watched (a play by them after it became available; watching it before does not count
/// as the request's doing). Nothing at all when no request was ever recorded: Seerr is not connected, or
/// nobody uses it. The whole server's year counts everybody's and names nobody.
fn requests(c: &Connection, w: &Window, user: Option<&str>, until: Option<i64>) -> Result<Value> {
    let any: bool = c.query_row("SELECT EXISTS (SELECT 1 FROM requests)", [], |r| r.get(0))?;
    if !any {
        return Ok(Value::Null);
    }
    let end = until.map_or(w.to, |u| u.min(w.to));
    let mut wh = "r.removed_at IS NULL AND r.requested_at >= ?1 AND r.requested_at < ?2".to_string();
    let mut args: Vec<SqlValue> = vec![w.from.into(), end.into()];
    if let Some(u) = user {
        wh.push_str(" AND r.user_id = ?3");
        args.push(u.to_string().into());
    }
    let watched_sql = "r.available_at IS NOT NULL AND r.item_id IS NOT NULL AND EXISTS (
        SELECT 1 FROM visible_playbacks p WHERE p.user_id = r.user_id AND (p.item_id = r.item_id OR p.series_id = r.item_id) AND p.started_at >= r.available_at AND p.ended_at <= ?2)";
    let (made, available, watched): (i64, i64, i64) = c.query_row(
        &format!("SELECT COUNT(*), COALESCE(SUM(r.available_at IS NOT NULL AND r.available_at < ?2), 0), COALESCE(SUM({watched_sql}), 0) FROM requests r WHERE {wh}"),
        params_from_iter(args.iter()),
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if made == 0 {
        return Ok(Value::Null);
    }
    let top = rows_json(
        c,
        &format!(
            "SELECT r.title, r.year, r.item_id, r.item_id AS image_item_id FROM requests r
             WHERE {wh} AND {watched_sql} ORDER BY r.available_at DESC LIMIT 5"
        ),
        &args,
    )?;
    Ok(json!({ "made": made, "available": available, "watched": watched, "top": top }))
}

/// In December the year is ready (`default_year` flips then): tell each person who watched in it, once.
pub fn announce_ready(c: &Connection, bus: &crate::notify::Fanout, today: Date, min_play_s: i64) -> Result<usize> {
    if today.month() != 12 {
        return Ok(0);
    }
    let year = today.year();
    let (from, to) = (year_start(c, i64::from(year))?, year_start(c, i64::from(year) + 1)?);
    let people: Vec<(String, String)> = c
        .prepare(&format!(
            "SELECT p.user_id, COALESCE(u.name, MAX(p.user_name)) FROM visible_playbacks p LEFT JOIN users u ON u.id = p.user_id
             WHERE p.started_at >= ?1 AND p.started_at < ?2 AND p.duration_s >= ?3 AND {NOT_LIVE_TV} GROUP BY p.user_id ORDER BY p.user_id"
        ))?
        // Plays the recap counts: somebody with only clicks under the minimum would be sent to an empty year.
        .query_map([from, to, min_play_s], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut told = 0;
    for (user_id, name) in people {
        let event = crate::notify::Event::new(
            crate::notify::Kind::RecapReady,
            format!("notify:recap:{year}:{user_id}"),
            format!("Your {year} in review is ready"),
            format!("Hours, top titles, the shows finished and the rest of {name}'s {year}, ready to look back on and to share."),
        )
        .field("Year", year.to_string())
        .link(format!("/recap?year={year}"))
        .about(user_id, name);
        told += usize::from(crate::notify::raise_in(c, bus, &event)?);
    }
    Ok(told)
}

/// The whole server's year, for Jellyfin administrators: every title and total, and nobody in it.
pub(crate) fn server_edition(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("rank");
        o.remove("clients");
        if let Some(t) = o.get_mut("together").and_then(Value::as_object_mut) {
            t.remove("companions");
        }
    }
    v["scope"]["kind"] = json!("server");
    v["scope"]["user_id"] = Value::Null;
    v["scope"]["user_name"] = Value::Null;
    v
}

/// A show counts as left behind when it was begun in the window, less than half of it is seen, and
/// nothing of it was played in this long before the window closed (or before now, in a year still
/// going): long enough that a show between seasons, or saved for the holidays, is not called dropped.
const DROPPED_QUIET_S: i64 = 60 * 86_400;

/// The shows this person finished in the window (every episode on the server seen, the last of them
/// inside it) and the ones they began and left, by the same reading of "seen" as the profile's
/// progress bars (`profile::episodes`).
fn finished(c: &Connection, w: &Window, user: &str, until: Option<i64>) -> Result<Value> {
    let end = w.to.min(until.unwrap_or_else(db::now));
    let within = |t: i64| t >= w.from && t < end;
    let eps = crate::profile::episodes(c, user, until)?;
    let day = |t: i64| -> Result<String> { Ok(c.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [t], |r| r.get(0))?) };
    let (mut done, mut dropped) = (vec![], vec![]);
    for show in eps.chunk_by(|a, b| a.series_id == b.series_id) {
        let first = &show[0];
        let total = show.len() as i64;
        let seen = show.iter().filter(|e| e.progress.is_seen()).count() as i64;
        let seen_last = show.iter().map(|e| e.seen_at).collect::<Option<Vec<i64>>>().and_then(|v| v.into_iter().max());
        if seen == total {
            if let Some(t) = seen_last.filter(|t| within(*t)) {
                done.push((t, json!({ "id": first.series_id, "name": first.series_name, "image_item_id": first.series_id, "episodes": total, "finished_on": day(t)? })));
            }
            continue;
        }
        let began = show.iter().filter_map(|e| e.first_at).min();
        let last = show.iter().filter_map(|e| e.last_at.max(e.seen_at)).max();
        if began.is_some_and(within) && seen * 2 < total && last.is_some_and(|l| l < end - DROPPED_QUIET_S) {
            dropped.push((began.unwrap_or(0), json!({ "id": first.series_id, "name": first.series_name, "image_item_id": first.series_id, "seen": seen, "total": total })));
        }
    }
    if done.is_empty() && dropped.is_empty() {
        return Ok(Value::Null);
    }
    done.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
    dropped.sort_by_key(|(t, _)| *t);
    let (count, dropped_count) = (done.len(), dropped.len());
    Ok(json!({
        "series": done.into_iter().map(|(_, v)| v).take(10).collect::<Vec<_>>(), "count": count,
        "dropped": dropped.into_iter().map(|(_, v)| v).take(10).collect::<Vec<_>>(), "dropped_count": dropped_count,
    }))
}

/// The same headline numbers for the calendar year before, when there was one.
fn versus(c: &Connection, w: &Window, year: i64) -> Result<Value> {
    let before = w.period(year_start(c, year - 1)?, w.from);
    let t = totals_in(c, &before.wh, &before.args)?;
    if t.get("plays").and_then(Value::as_i64).unwrap_or(0) == 0 {
        return Ok(Value::Null);
    }
    Ok(json!({ "year": year - 1, "plays": t["plays"], "watch_s": t["watch_s"], "active_days": t["active_days"] }))
}

/// A year's recap is "ready" in its December and stays the default until the next December.
/// Falls back to the newest year with plays when the ready year has none (a new install).
fn default_year(this_year: i64, month: i64, years_with_plays: &[i64]) -> i64 {
    let ready = if month == 12 { this_year } else { this_year - 1 };
    if years_with_plays.contains(&ready) { ready } else { years_with_plays.first().copied().unwrap_or(ready) }
}

/// A period's headline numbers over any WHERE clause on `playbacks p`: the year asked for, or the one
/// before it for the comparison.
fn totals_in(c: &Connection, wh: &str, args: &[SqlValue]) -> Result<Map<String, Value>> {
    Ok(one_json(
        c,
        &format!(
            "SELECT COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s, COUNT(DISTINCT p.item_id) AS distinct_items,
                    COALESCE(SUM(p.item_type = 'Movie'), 0) AS movies, COALESCE(SUM(p.item_type = 'Episode'), 0) AS episodes,
                    COALESCE(SUM(p.item_type = 'Audio'), 0) AS tracks,
                    COALESCE(SUM(CASE WHEN p.item_type = 'Movie' THEN p.duration_s END), 0) AS movie_watch_s,
                    COALESCE(SUM(CASE WHEN p.item_type = 'Episode' THEN p.duration_s END), 0) AS episode_watch_s,
                    COALESCE(SUM(CASE WHEN p.item_type = 'Audio' THEN p.duration_s END), 0) AS track_watch_s,
                    COUNT(DISTINCT CASE WHEN p.item_type = 'Episode' THEN COALESCE(p.series_id, p.series_name) END) AS series_count,
                    COUNT(DISTINCT date(p.started_at, 'unixepoch', 'localtime')) AS active_days,
                    COUNT(DISTINCT date(p.started_at, 'unixepoch', 'localtime') || p.user_id) AS user_days
             FROM visible_playbacks p {}",
            wh
        ),
        args,
    )?
    .unwrap_or_default())
}

/// The rank as somebody is told it: only with see_everyone. The share of everybody's time is, with the caller's own
/// total, everybody else's; a rank among two says how the other's year compares; and a position watched while one's
/// own total grows tells each other person's year to within the step.
fn rank_for(rank: Value, sees_everyone: bool) -> Value {
    if sees_everyone { rank } else { Value::Null }
}

/// The story's data as somebody is told it: an actor card's place among other viewers says how their years compare,
/// as the rank does, so it goes with the rank's permission.
fn play_for(mut play: Value, sees_everyone: bool) -> Value {
    if !sees_everyone && let Some(people) = play["people"].as_array_mut() {
        for p in people.iter_mut().filter_map(Value::as_object_mut) {
            if p.contains_key("place") {
                p.insert("place".into(), Value::Null);
            }
        }
    }
    play
}

fn rank(c: &Connection, w: &Window, user: Option<&str>, min_play_s: i64) -> Result<Value> {
    let Some(user) = user else { return Ok(Value::Null) };
    let rows = rows_json(
        c,
        &format!(
            "SELECT p.user_id, SUM(p.duration_s) AS watch_s FROM visible_playbacks p
         WHERE p.started_at >= ?1 AND p.started_at < ?2 AND p.duration_s >= ?3 AND {NOT_LIVE_TV} GROUP BY p.user_id ORDER BY watch_s DESC"
        ),
        &[w.from.into(), w.to.into(), min_play_s.into()],
    )?;
    let total: i64 = rows.iter().filter_map(|r| r["watch_s"].as_i64()).sum();
    let Some(pos) = rows.iter().position(|r| r["user_id"].as_str() == Some(user)) else { return Ok(Value::Null) };
    let mine = rows[pos]["watch_s"].as_i64().unwrap_or(0);
    Ok(json!({ "position": pos + 1, "of": rows.len(), "share": if total > 0 { (mine as f64 / total as f64 * 1000.0).round() / 1000.0 } else { 0.0 } }))
}

fn top_titles(c: &Connection, w: &Window, item_type: &str) -> Result<Vec<Map<String, Value>>> {
    let is_series = item_type == "Episode";
    let (id, name, sub, episodes) = if is_series {
        ("p.series_id", "COALESCE(i.name, MAX(p.series_name), 'Unknown series')", "CAST(i.production_year AS TEXT)", "COUNT(DISTINCT p.item_id)")
    } else if item_type == "Audio" {
        ("p.item_id", "COALESCE(i.name, MAX(p.item_name))", "COALESCE(i.album_artist, i.album, MAX(p.series_name))", "NULL")
    } else {
        ("p.item_id", "COALESCE(i.name, MAX(p.item_name))", "CAST(i.production_year AS TEXT)", "NULL")
    };
    let group = if is_series { "COALESCE(p.series_id, p.series_name)" } else { "p.item_id" };
    let mut args = w.args.clone();
    args.push(item_type.to_string().into());
    rows_json(
        c,
        &format!(
            "SELECT {id} AS id, {name} AS name, {sub} AS sub, {id} AS image_item_id, COUNT(*) AS plays,
                    COALESCE(SUM(p.duration_s), 0) AS watch_s, {episodes} AS episodes, (i.id IS NOT NULL AND i.removed = 0) AS item_exists
             FROM visible_playbacks p LEFT JOIN items i ON i.id = {id} {} AND p.item_type = ? GROUP BY {group} ORDER BY watch_s DESC LIMIT 5",
            w.wh
        ),
        &args,
    )
}

/// The window's plays added up per title, an episode for its show: `(item_id, plays, watch_s)`. What people and genres
/// are counted from: every title has some forty credits, so counted per play a server's year was millions of rows to
/// sort where its titles are thousands.
pub(crate) fn titles_sql(w: &Window) -> String {
    format!("SELECT {TITLE_ID} AS item_id, COUNT(*) AS plays, SUM(p.duration_s) AS watch_s FROM visible_playbacks p {} GROUP BY 1", w.wh)
}

/// The genres watched longest. A title counts for each of its own.
pub(crate) fn genres(c: &Connection, w: &Window, most: i64) -> Result<Vec<Map<String, Value>>> {
    rows_json(c, &genres_sql(w, most), &w.args)
}

/// The statement `genres` runs, over the window's own arguments.
pub(crate) fn genres_sql(w: &Window, most: i64) -> String {
    format!(
        "SELECT g.value AS name, SUM(t.plays) AS plays, SUM(t.watch_s) AS watch_s
             FROM ({}) t CROSS JOIN items gi ON gi.id = t.item_id, json_each(gi.genres) g WHERE {REAL_GENRE} GROUP BY 1 ORDER BY watch_s DESC LIMIT {most}",
        titles_sql(w)
    )
}

/// The people seen (or, for directors, watched) the most: watch time across every title they are in.
pub(crate) fn people(c: &Connection, w: &Window, kind: &str) -> Result<Vec<Map<String, Value>>> {
    let (sql, args) = people_sql(w, kind);
    rows_json(c, &sql, &args)
}

/// The statement `people` runs, and its arguments.
pub(crate) fn people_sql(w: &Window, kind: &str) -> (String, Vec<SqlValue>) {
    // How long each title was watched, added up once; the five; and each one's title out of those sums. Asked the way it
    // reads ("which of their titles was watched most", for everybody in the year), it walked every title of theirs in
    // the library against every play of the year: 132 ms of a real recap, and seconds in a big one.
    let mut args = w.args.clone();
    args.push(kind.to_string().into());
    args.push(kind.to_string().into());
    let sql = format!(
        "WITH watched AS MATERIALIZED ({titles}),
             five AS (
                SELECT ip.person_id AS id, MAX(ip.name) AS name, MAX(ip.has_image) AS has_image, SUM(t.plays) AS plays,
                       SUM(t.watch_s) AS watch_s, COUNT(*) AS titles
                FROM watched t CROSS JOIN item_people ip ON ip.item_id = t.item_id AND ip.kind = ?
                GROUP BY ip.person_id ORDER BY watch_s DESC LIMIT 5)
             SELECT five.*,
                    (SELECT COALESCE(i.name, 'Unknown title') FROM items i WHERE i.id = (
                        SELECT t.item_id FROM watched t JOIN item_people ip2 ON ip2.item_id = t.item_id AND ip2.person_id = five.id AND ip2.kind = ?
                        ORDER BY t.watch_s DESC LIMIT 1)) AS top_title
             FROM five ORDER BY watch_s DESC",
        titles = titles_sql(w)
    );
    (sql, args)
}

/// A rewatch is one person's film or episode coming back on a later day. Picking a play up again the same day is not one,
/// and neither, on the server's year, is somebody else watching it.
fn rewatch(c: &Connection, w: &Window) -> Result<Value> {
    let (sittings, items): (i64, i64) = c.query_row(
        &format!(
            "SELECT COALESCE(SUM(days), 0), COUNT(*) FROM (
                SELECT COUNT(DISTINCT date(p.started_at, 'unixepoch', 'localtime')) AS days FROM visible_playbacks p {} GROUP BY p.user_id, p.item_id)",
            w.with("p.item_type IN ('Movie', 'Episode') AND p.duration_s >= 300")
        ),
        params_from_iter(w.args.iter()),
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if sittings == 0 {
        return Ok(Value::Null);
    }
    let again = sittings - items;
    Ok(json!({ "sittings": sittings, "rewatches": again, "share": (again as f64 / sittings as f64 * 1000.0).round() / 1000.0 }))
}

fn months(c: &Connection, w: &Window) -> Result<Vec<Value>> {
    let sums = rows_json(
        c,
        &format!(
            "SELECT strftime('%Y-%m', p.started_at, 'unixepoch', 'localtime') AS month, COUNT(*) AS plays, COALESCE(SUM(p.duration_s), 0) AS watch_s
             FROM visible_playbacks p {} GROUP BY 1",
            w.wh
        ),
        &w.args,
    )?;
    // The title that owned each month: the most watched series or film.
    let tops = rows_json(
        c,
        &format!(
            "SELECT month, id, name, id AS image_item_id, watch_s FROM (
                SELECT strftime('%Y-%m', p.started_at, 'unixepoch', 'localtime') AS month, {TITLE_ID} AS id,
                       COALESCE(MAX(p.series_name), MAX(p.item_name)) AS name, SUM(p.duration_s) AS watch_s,
                       ROW_NUMBER() OVER (PARTITION BY strftime('%Y-%m', p.started_at, 'unixepoch', 'localtime') ORDER BY SUM(p.duration_s) DESC) AS rn
                FROM visible_playbacks p {} GROUP BY 1, 2
             ) WHERE rn = 1",
            w.with("p.item_type IN ('Movie', 'Episode')")
        ),
        &w.args,
    )?;
    let first: String = c.query_row("SELECT date(?1, 'unixepoch', 'localtime', 'start of month')", [w.from], |r| r.get(0))?;
    let last: String = c.query_row("SELECT date(MIN(?1 - 1, CAST(strftime('%s', 'now') AS INTEGER)), 'unixepoch', 'localtime', 'start of month')", [w.to], |r| r.get(0))?;
    let (mut cursor, last) = (dates::day(&first).context("the first month")?, dates::day(&last).context("the last month")?);
    let mut out = vec![];
    while cursor <= last && out.len() < 36 {
        let key = dates::month_key(cursor);
        let sum = sums.iter().find(|r| r["month"].as_str() == Some(&key));
        let top = tops.iter().find(|r| r["month"].as_str() == Some(&key)).map(|t| json!({ "id": t["id"], "name": t["name"], "image_item_id": t["image_item_id"], "watch_s": t["watch_s"] }));
        out.push(json!({
            "month": key,
            "watch_s": sum.and_then(|s| s["watch_s"].as_i64()).unwrap_or(0),
            "plays": sum.and_then(|s| s["plays"].as_i64()).unwrap_or(0),
            "top": top,
        }));
        cursor = cursor.saturating_add(1.month());
    }
    Ok(out)
}

fn rhythm(c: &Connection, w: &Window) -> Result<(Vec<i64>, Vec<i64>)> {
    let (mut hours, mut weekdays) = (vec![0i64; 24], vec![0i64; 7]);
    let sql = format!(
        "SELECT CAST(strftime('%w', p.started_at, 'unixepoch', 'localtime') AS INTEGER), CAST(strftime('%H', p.started_at, 'unixepoch', 'localtime') AS INTEGER),
                COALESCE(SUM(p.duration_s), 0) FROM visible_playbacks p {} GROUP BY 1, 2",
        w.wh
    );
    let mut stmt = c.prepare(&sql)?;
    let mut rows = stmt.query(params_from_iter(w.args.iter()))?;
    while let Some(r) = rows.next()? {
        let (dow, hour, secs): (i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
        hours[hour.clamp(0, 23) as usize] += secs;
        weekdays[((dow + 6) % 7) as usize] += secs;
    }
    Ok((hours, weekdays))
}

/// A label for how this year was watched. First rule that clearly applies wins; the
/// order goes from the most distinctive habit to the most common one.
fn persona(totals: &Value, hours: &[i64], weekdays: &[i64]) -> Value {
    let total: i64 = hours.iter().sum();
    if total == 0 {
        return Value::Null;
    }
    let share = |secs: i64| secs as f64 / total as f64;
    let pct = |f: f64| (f * 100.0).round() as i64;
    let night = share(hours[22..].iter().sum::<i64>() + hours[..4].iter().sum::<i64>());
    let morning = share(hours[5..10].iter().sum());
    let weekend = share(weekdays[5] + weekdays[6]);
    let n = |k: &str| totals[k].as_i64().unwrap_or(0) as f64;
    let plays = n("plays").max(1.0);
    // Per person: on a shared server ten people watching one episode each is not a binge.
    let per_day = n("episodes") / n("user_days").max(n("active_days")).max(1.0);
    // `n` is the number its line says: a share in percent, episodes a day, or the hour most of it started.
    let make = |key: &str, n: f64| {
        let mut p = json!({ "key": key, "n": n });
        say_persona(&mut p);
        p
    };

    if night >= 0.35 {
        make("night_owl", pct(night) as f64)
    } else if morning >= 0.30 {
        make("early_bird", pct(morning) as f64)
    } else if n("tracks") / plays >= 0.5 {
        make("music_lover", pct(n("tracks") / plays) as f64)
    } else if weekend >= 0.45 {
        make("weekend_warrior", pct(weekend) as f64)
    } else if per_day >= 4.0 {
        make("binge_watcher", (per_day * 10.0).round() / 10.0)
    } else if n("movies") / plays >= 0.4 {
        make("movie_buff", pct(n("movies") / plays) as f64)
    } else {
        let peak = hours.iter().enumerate().max_by_key(|(_, s)| **s).map(|(h, _)| h).unwrap_or(20);
        make("creature_of_habit", peak as f64)
    }
}

/// A persona's name and line, from its key and its number, in the language of the request. One without a number
/// keeps the words it has.
pub fn say_persona(p: &mut Value) {
    let (Some(key), Some(n)) = (p["key"].as_str().map(str::to_string), p["n"].as_f64()) else { return };
    let (title, line) = persona_words(crate::i18n::current(), &key, n);
    p["title"] = json!(title);
    p["line"] = json!(line);
}

/// A persona's name and line in `lang`: a card says them in the language it is drawn in, which is not always the page's.
pub fn persona_words(lang: &str, key: &str, n: f64) -> (String, String) {
    let value = match key {
        // Episodes a day keep their tenth, with the decimal mark of the language.
        "binge_watcher" => {
            let one = format!("{n:.1}");
            if crate::i18n::decimal_point(lang) { one } else { one.replace('.', ",") }
        }
        "creature_of_habit" => format!("{:02}:00", n as i64),
        _ => (n as i64).to_string(),
    };
    (crate::i18n::say(lang, &format!("server.recap.persona.{key}.title"), &[]), crate::i18n::say(lang, &format!("server.recap.persona.{key}.line"), &[("n", value.into())]))
}

fn records(c: &Connection, w: &Window) -> Result<Value> {
    let day = "date(p.started_at, 'unixepoch', 'localtime')";
    let biggest_day = one_json(
        c,
        &format!("SELECT {day} AS date, COALESCE(SUM(p.duration_s), 0) AS watch_s, COUNT(*) AS plays FROM visible_playbacks p {} GROUP BY 1 ORDER BY watch_s DESC LIMIT 1", w.wh),
        &w.args,
    )?;
    let biggest_binge = one_json(
        c,
        &format!(
            "SELECT {day} AS date, p.series_id, MAX(p.series_name) AS series_name, p.series_id AS image_item_id,
                    COUNT(DISTINCT p.item_id) AS episodes, COALESCE(SUM(p.duration_s), 0) AS watch_s
             FROM visible_playbacks p {} GROUP BY 1, COALESCE(p.series_id, p.series_name) HAVING episodes >= 3 ORDER BY episodes DESC, watch_s DESC LIMIT 1",
            w.with("p.item_type = 'Episode'")
        ),
        &w.args,
    )?;
    let longest_play = one_json(
        c,
        &format!(
            "SELECT p.item_id, CASE WHEN p.item_type = 'Episode' AND p.series_name IS NOT NULL THEN p.series_name || ' · ' || p.item_name ELSE p.item_name END AS name,
                    {TITLE_ID} AS image_item_id, p.duration_s, {day} AS date
             FROM visible_playbacks p LEFT JOIN items i ON i.id = p.item_id {} ORDER BY p.duration_s DESC LIMIT 1",
            // A session left open overnight is not a long play: the time must fit the runtime.
            w.with("p.duration_s <= COALESCE(p.runtime_s, i.runtime_s, p.duration_s) * 1.25")
        ),
        &w.args,
    )?;
    // One person's days with one title.
    let most_rewatched = one_json(
        c,
        &format!(
            "SELECT p.item_id AS id, CASE WHEN p.item_type = 'Episode' AND MAX(p.series_name) IS NOT NULL THEN MAX(p.series_name) || ' · ' || MAX(p.item_name) ELSE MAX(p.item_name) END AS name,
                    p.item_type AS type, {TITLE_ID} AS image_item_id, COUNT(DISTINCT {day}) AS plays
             FROM visible_playbacks p {} GROUP BY p.item_id, p.user_id HAVING plays >= 2 ORDER BY plays DESC, SUM(p.duration_s) DESC LIMIT 1",
            w.with("p.item_type IN ('Movie', 'Episode') AND p.duration_s >= 300")
        ),
        &w.args,
    )?;
    let first_play = one_json(
        c,
        &format!(
            "SELECT p.item_id, CASE WHEN p.item_type = 'Episode' AND p.series_name IS NOT NULL THEN p.series_name || ' · ' || p.item_name ELSE p.item_name END AS name,
                    {TITLE_ID} AS image_item_id, p.started_at AS at FROM visible_playbacks p {} ORDER BY p.started_at LIMIT 1",
            w.wh
        ),
        &w.args,
    )?;
    let oldest_title = one_json(
        c,
        &format!(
            "SELECT i.id, i.name, i.production_year AS year, i.id AS image_item_id
             FROM visible_playbacks p JOIN items i ON i.id = {TITLE_ID} {} GROUP BY i.id ORDER BY i.production_year, SUM(p.duration_s) DESC LIMIT 1",
            w.with("i.production_year > 1800 AND p.duration_s >= 300")
        ),
        &w.args,
    )?;

    // Longest run of consecutive local days with at least one play.
    let longest_streak = longest_run(&play_days(c, &w.wh, &w.args)?).filter(|(len, _, _)| *len >= 2).map(|(len, from, to)| json!({ "days": len, "from": from.to_string(), "to": to.to_string() }));

    Ok(json!({
        "biggest_day": biggest_day, "biggest_binge": biggest_binge, "longest_streak": longest_streak,
        "longest_play": longest_play, "most_rewatched": most_rewatched, "first_play": first_play, "oldest_title": oldest_title,
    }))
}

/// The local days with a play among `visible_playbacks p {wh}`: what a streak is counted from.
pub(crate) fn play_days(c: &Connection, wh: &str, args: &[SqlValue]) -> Result<BTreeSet<Date>> {
    let mut stmt = c.prepare(&format!("SELECT DISTINCT date(p.started_at, 'unixepoch', 'localtime') FROM visible_playbacks p {wh}"))?;
    let mut rows = stmt.query(params_from_iter(args.iter()))?;
    let mut days = BTreeSet::new();
    // A read that fails is an error, not a shorter streak. A time SQLite has no day for is no day.
    while let Some(r) = rows.next()? {
        days.extend(r.get::<_, Option<String>>(0)?.as_deref().and_then(dates::day));
    }
    Ok(days)
}

/// The longest run of consecutive days in a set: (length, first day, last day).
pub fn longest_run(days: &BTreeSet<Date>) -> Option<(i64, Date, Date)> {
    let mut best: Option<(i64, Date, Date)> = None;
    let mut run: Option<(Date, Date)> = None;
    for d in days {
        run = match run {
            Some((start, prev)) if prev.tomorrow().ok() == Some(*d) => Some((start, *d)),
            _ => Some((*d, *d)),
        };
        if let Some((start, end)) = run {
            let len = dates::days_between(start, end) + 1;
            if best.is_none_or(|(b, _, _)| len > b) {
                best = Some((len, start, end));
            }
        }
    }
    best
}

fn discovery(c: &Connection, w: &Window) -> Result<Value> {
    // "First ever" is judged against the whole history of this scope, not just the period.
    let mut args = w.scope_args.clone();
    args.extend([w.from.into(), w.to.into()]);
    let firsts = format!(
        "SELECT p.series_id AS id, MAX(p.series_name) AS name, MIN(p.started_at) AS first_at, COUNT(DISTINCT p.item_id) AS episodes
         FROM visible_playbacks p {} AND p.item_type = 'Episode' AND p.series_id IS NOT NULL GROUP BY p.series_id",
        w.scope_wh
    );
    let new_series: i64 = c.query_row(&format!("SELECT COUNT(*) FROM ({firsts}) WHERE first_at >= ? AND first_at < ?"), params_from_iter(args.iter()), |r| r.get(0))?;
    let one_and_done = rows_json(
        c,
        &format!("SELECT id, name, id AS image_item_id FROM ({firsts}) WHERE first_at >= ? AND first_at < ? AND episodes = 1 ORDER BY first_at DESC LIMIT 5"),
        &args,
    )?;
    let finished = one_json(
        c,
        &format!(
            "SELECT COALESCE(SUM(f AND t = 'Movie'), 0) AS finished_movies, COALESCE(SUM(f AND t = 'Episode'), 0) AS finished_episodes FROM (
                SELECT p.item_type AS t, MAX({PLAY_FRAC}) >= 0.9 AS f
                FROM visible_playbacks p LEFT JOIN items i ON i.id = p.item_id {} GROUP BY p.item_id, p.user_id)",
            w.with("p.item_type IN ('Movie', 'Episode') AND COALESCE(p.runtime_s, i.runtime_s, 0) > 0")
        ),
        &w.args,
    )?
    .unwrap_or_default();
    Ok(json!({
        "new_series": new_series, "one_and_done": one_and_done,
        "finished_movies": finished.get("finished_movies"), "finished_episodes": finished.get("finished_episodes"),
    }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // ---- the chapters 2.0 added: invented people and titles, on 2025 and 2024.

    /// Noon on a day, local time, as SQLite reads it: what the recap's local-midnight windows compare against.
    pub(crate) fn at(c: &Connection, day: &str) -> i64 {
        c.query_row("SELECT CAST(strftime('%s', ?1 || ' 12:00:00', 'utc') AS INTEGER)", [day], |r| r.get(0)).unwrap()
    }

    pub(crate) fn year_db() -> Connection {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO users(id, name, is_admin, updated_at) VALUES ('ua', 'alice', 0, 1), ('ub', 'bob', 0, 1), ('uc', 'carol', 0, 1);
             INSERT INTO items(id, type, name, production_year, runtime_s, updated_at) VALUES
               ('m1', 'Movie', 'Big Buck Bunny', 2008, 600, 1), ('m2', 'Movie', 'Sintel', 2010, 900, 1);",
        )
        .unwrap();
        c
    }

    pub(crate) fn play(c: &Connection, user: &str, item: &str, ty: &str, day: &str, secs: i64, group: Option<i64>) -> i64 {
        let start = at(c, day);
        c.execute(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s, position_s, group_id)
             VALUES ('live', ?1, ?1, ?2, COALESCE((SELECT name FROM items WHERE id = ?2), ?2), ?3, ?4, ?4 + ?5, ?5, ?5, ?6)",
            crate::db::rusqlite::params![user, item, ty, start, secs, group],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    /// What a statement answers and the steps SQLite's machine took to answer it: the work itself, the same on a slow
    /// machine and a fast one, where a stopwatch says how busy the machine was.
    pub(crate) fn steps(c: &Connection, sql: &str, args: &[SqlValue]) -> (Vec<Map<String, Value>>, i64) {
        let mut stmt = c.prepare(sql).unwrap();
        let rows = stmt.query_map(params_from_iter(args.iter()), |r| Ok(crate::stats::row_json(r))).unwrap().map(Result::unwrap).collect();
        (rows, i64::from(stmt.get_status(crate::db::rusqlite::StatementStatus::VmStep)))
    }

    fn year_of(c: &Connection, user: Option<&str>, year: &str) -> Value {
        build(c, user.map(str::to_string), 0, "", year, None).unwrap()
    }

    /// A card is drawn from `StoryYear`, which has no field for "Play your year": the year behind the fourteen cards and
    /// the ZIP is read without it, where the page's year has it, from the window the recap itself was read in.
    #[test]
    fn the_cards_year_is_built_without_play_your_year() {
        let c = year_db();
        show(&c, "s1", "Low Orbit", &["e1", "e2"]);
        episode(&c, "ua", "e1", "2025-03-01", 950);
        episode(&c, "ua", "e2", "2025-03-02", 950);
        let cards = year_in(&c, Some("ua".into()), 0, "", "2025", false).unwrap();
        assert!(cards.get("play").is_none(), "the cards read no play: {}", cards["play"]);
        assert_eq!(cards["top_series"][0]["name"], "Low Orbit", "the rest of the year is all there");
        let page = year_in(&c, Some("ua".into()), 0, "", "2025", true).unwrap();
        let shows = page["play"]["shows"].as_array().expect("the page's year tells the story");
        assert_eq!((&shows[0]["id"], &shows[0]["plays"]), (&page["top_series"][0]["id"], &page["top_series"][0]["plays"]));
        let day = |t: &Value| -> String { c.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [t.as_i64().unwrap()], |r| r.get(0)).unwrap() };
        let first = shows[0]["first_day"].as_str().unwrap();
        assert!(day(&page["from"]).as_str() <= first && first < day(&page["to"]).as_str(), "{first} is outside the recap's own year");
        let nothing = year_in(&c, Some("ub".into()), 0, "", "2025", true).unwrap();
        assert!(nothing["empty"] == true && nothing.get("play").is_none(), "an empty year has no story");
    }

    /// The cards and a published profile read the year through `StoryYear::from_recap`, which finds each figure in
    /// `build`'s answer by its name: a name changed on one side alone compiles, and a record or a whole chapter is
    /// gone from every card without a word. A year with something for every field, read back field by field.
    #[test]
    fn the_story_reads_everything_build_writes() {
        use crate::public::Title;
        use crate::story::{Asked, Chapter, Finished, Named, Records, StoryYear, Together, Totals, Versus};
        let c = year_db();
        c.execute("UPDATE items SET genres = '[\"Animation\"]' WHERE id = 'm1'", []).unwrap();
        // A show seen whole in one day (the binge, and finished), and one begun in February and left.
        show(&c, "s1", "Low Orbit", &["e1", "e2", "e3"]);
        show(&c, "s2", "Dropped Tales", &["f1", "f2", "f3", "f4"]);
        for ep in ["e1", "e2", "e3"] {
            episode(&c, "ua", ep, "2025-03-01", 950);
        }
        episode(&c, "ua", "f1", "2025-02-01", 950);
        c.execute("UPDATE playbacks SET series_name = (SELECT name FROM items WHERE id = playbacks.series_id) WHERE series_id IS NOT NULL", []).unwrap();
        // A film on the two days after (the rewatch, and three days in a row), and a song.
        play(&c, "ua", "m1", "Movie", "2025-03-02", 600, None);
        play(&c, "ua", "m1", "Movie", "2025-03-03", 600, None);
        play(&c, "ua", "a1", "Audio", "2025-03-03", 200, None);
        // A film asked for, arrived, and watched with bob; and a year before to hold this one against.
        c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (9, 'seerr', 'Seerr', 'http://nas:5055', 'k', 1)", []).unwrap();
        request(&c, 1, "ua", "Sintel", Some("m2"), "2025-04-01", Some("2025-04-20"));
        let a = play(&c, "ua", "m2", "Movie", "2025-05-01", 900, None);
        play(&c, "ub", "m2", "Movie", "2025-05-01", 900, Some(a));
        c.execute("UPDATE playbacks SET group_id = ?1 WHERE id = ?1", [a]).unwrap();
        play(&c, "ua", "m1", "Movie", "2024-06-01", 600, None);

        let y = StoryYear::from_recap(&year_of(&c, Some("ua"), "2025"), "Alice").expect("a year with plays has a story");
        assert_eq!((y.label.as_str(), y.year), ("2025", Some(2025)));
        assert_eq!(y.totals, Totals { plays: 8, watch_s: 6100, active_days: 5, titles: 7, movies: 3, episodes: 4, tracks: 1 });
        let title = |name: &str, sub: Option<&str>, plays: i64, watch_s: i64, image: Option<&str>| Title { name: name.into(), sub: sub.map(str::to_string), plays, watch_s, image: image.map(str::to_string) };
        assert_eq!(y.top_series, [title("Low Orbit", None, 3, 2850, Some("s1")), title("Dropped Tales", None, 1, 950, Some("s2"))]);
        assert_eq!(y.top_movies, [title("Big Buck Bunny", Some("2008"), 2, 1200, Some("m1")), title("Sintel", Some("2010"), 1, 900, Some("m2"))]);
        assert_eq!(y.top_tracks, [title("a1", None, 1, 200, None)], "a song the library lacks has no cover to show");
        assert_eq!(y.genres, [Named { name: "Animation".into(), watch_s: 1200 }]);
        let persona = y.persona.as_ref().expect("a year has a persona");
        assert!(persona.key.is_some() && persona.n.is_some() && !persona.title.is_empty() && !persona.line.is_empty(), "{persona:?}");
        assert_eq!((y.hours.len(), y.hours.iter().sum::<i64>(), y.weekdays.len(), y.weekdays.iter().sum::<i64>()), (24, 6100, 7, 6100));
        assert_eq!(y.days, [("2025-02-01".to_string(), 950), ("2025-03-01".into(), 2850), ("2025-03-02".into(), 600), ("2025-03-03".into(), 800), ("2025-05-01".into(), 900)]);
        assert_eq!(y.records, Records {
            longest_streak_days: Some(3),
            biggest_day: Some(("2025-03-01".into(), 2850)),
            biggest_binge: Some(("Low Orbit".into(), 3)),
            most_rewatched: Some(("Big Buck Bunny".into(), 2)),
            oldest: Some(("Big Buck Bunny".into(), 2008)),
        });
        assert_eq!(y.together, Some(Together { evenings: 1, together_s: 900, share: 900.0 / 6100.0, top_title: Some(title("Sintel", None, 1, 0, Some("m2"))) }));
        assert_eq!(y.finished, Some(Finished { count: 1, series: vec![title("Low Orbit", Some("2025-03-01"), 3, 0, Some("s1"))], dropped_count: 1 }));
        assert_eq!(y.asked, Some(Asked { made: 1, available: 1, watched: 1 }));
        assert_eq!(y.versus, Some(Versus { year: 2024, plays: 1, watch_s: 600 }));
        assert_eq!(y.chapters(), Chapter::ALL, "every chapter has something to say");
    }

    /// The year before and the years of the time machine are read in the window's own scope, over another period:
    /// whose plays, the minimum and the cut-off stay, and the bounds are said, where a window put together by hand for
    /// a past year said 0 and 0. A year begins at its local midnight, read in one place.
    #[test]
    fn a_window_for_another_period_keeps_its_scope_and_says_its_bounds() {
        let c = year_db();
        play(&c, "ua", "m1", "Movie", "2024-06-01", 600, None);
        play(&c, "ua", "m2", "Movie", "2025-06-01", 900, None);
        play(&c, "ub", "m2", "Movie", "2024-06-01", 900, None);
        play(&c, "ua", "m2", "Movie", "2024-07-01", 30, None);
        let (_, _, w) = window(&c, Some("ua"), 60, "2025", Some(at(&c, "2026-06-01"))).unwrap();
        assert_eq!((w.from, w.to), (year_start(&c, 2025).unwrap(), year_start(&c, 2026).unwrap()));
        assert_eq!(year_start(&c, 2025).unwrap(), at(&c, "2025-01-01") - 43_200, "local midnight, as SQLite reads it");
        let then = w.period(year_start(&c, 2024).unwrap(), w.from);
        assert_eq!((then.from, then.to), (year_start(&c, 2024).unwrap(), w.from));
        assert_eq!((&then.wh, &then.scope_wh, &then.scope_args), (&w.wh, &w.scope_wh, &w.scope_args));
        assert_eq!(then.args, [w.scope_args.clone(), vec![then.from.into(), then.to.into()]].concat());
        let plays = |w: &Window| totals_in(&c, &w.wh, &w.args).unwrap()["plays"].as_i64();
        assert_eq!((plays(&w), plays(&then)), (Some(1), Some(1)), "alice's own play of the year before, not bob's and not the click");
    }

    /// The days somebody played on, for the streaks of the recap, the profile and a published page: each day once, a
    /// play at a time SQLite has no day for left out, and a read that fails is an error, where two of the three copies
    /// went on with the days read so far and called a shorter run the longest.
    #[test]
    fn the_days_played_are_each_read_once_and_a_failed_read_is_an_error() {
        let c = year_db();
        for day in ["2025-03-01", "2025-03-01", "2025-03-02", "2025-03-05"] {
            play(&c, "ua", "m1", "Movie", day, 600, None);
        }
        let lost = play(&c, "ua", "m1", "Movie", "2025-03-03", 600, None);
        c.execute("UPDATE playbacks SET started_at = 900000000000000000 WHERE id = ?1", [lost]).unwrap();
        play(&c, "ub", "m1", "Movie", "2025-04-01", 600, None);
        let days = play_days(&c, "WHERE p.user_id = ?", &["ua".to_string().into()]).unwrap();
        assert_eq!(days.iter().map(|d| d.to_string()).collect::<Vec<_>>(), ["2025-03-01", "2025-03-02", "2025-03-05"]);
        assert_eq!(longest_run(&days).map(|(len, _, _)| len), Some(2));
        // A length SQLite cannot take the size of stops the read at its row.
        c.execute("UPDATE playbacks SET duration_s = ?1 WHERE user_id = 'ub'", [i64::MIN]).unwrap();
        assert!(play_days(&c, "WHERE abs(p.duration_s) >= 0", &[]).is_err(), "a read that stopped half way is no answer");
    }

    /// Somebody else's year and the server's are an administrator's, and through a key only when it is for everybody.
    #[test]
    fn an_administrators_key_for_their_own_data_opens_their_own_year_alone() {
        use crate::auth::Perms;
        let boss = AuthUser { id: "1:ua".into(), name: "alice".into(), is_admin: true, perms: Perms::ALL, credential: Default::default(), ip: None };
        let own = AuthUser { perms: Perms { see_everyone: false, ..Perms::ALL }, ..boss.clone() };
        let q = |scope: Option<&str>, user_id: Option<&str>| RecapQuery { year: None, user_id: user_id.map(str::to_string), scope: scope.map(str::to_string) };
        assert_eq!(whose_year(&boss, &q(None, Some("ub"))).unwrap(), (Some("1:ub".into()), false));
        assert_eq!(whose_year(&boss, &q(Some("server"), None)).unwrap(), (None, true));
        assert_eq!(whose_year(&own, &q(None, Some("ub"))).unwrap(), (Some("1:ua".into()), false));
        assert!(whose_year(&own, &q(Some("server"), None)).is_err());
    }

    /// A year too far ahead is answered as no year asked for, not with a server error: its end would be midnight of a
    /// year SQLite cannot read.
    #[test]
    fn a_year_too_far_ahead_is_answered_as_none_asked_for() {
        let c = year_db();
        assert_eq!(year_of(&c, Some("ua"), "9999")["year"], year_of(&c, Some("ua"), "")["year"]);
        assert_eq!(year_of(&c, Some("ua"), "9998")["year"], 9998);
    }

    /// The people of a year: who was watched longest, in how many titles, and in which most, counted per title, an
    /// episode for its show.
    #[test]
    fn the_people_of_a_year_are_the_ones_watched_longest_each_with_their_title() {
        let c = year_db();
        c.execute_batch(
            "INSERT INTO items(id, type, name, updated_at) VALUES ('s1', 'Series', 'Low Orbit', 1);
             INSERT INTO item_people(item_id, person_id, kind, name, sort, has_image) VALUES
               ('s1', 'pa', 'Actor', 'Ada', 0, 1), ('s1', 'pb', 'Actor', 'Ben', 1, 0),
               ('m1', 'pa', 'Actor', 'Ada', 0, 1), ('m1', 'pc', 'Actor', 'Cy', 1, 0), ('m2', 'pd', 'Director', 'Dee', 0, 0);",
        )
        .unwrap();
        for day in ["2025-03-01", "2025-03-02", "2025-03-03"] {
            let id = play(&c, "ua", "e1", "Episode", day, 3600, None);
            c.execute("UPDATE playbacks SET series_id = 's1' WHERE id = ?1", [id]).unwrap();
        }
        play(&c, "ua", "m1", "Movie", "2025-04-01", 2 * 3600, None);
        play(&c, "ua", "m2", "Movie", "2025-04-02", 1800, None);
        let y = year_of(&c, Some("ua"), "2025");
        let people = |kind: &str| -> Vec<(String, i64, i64, String, bool)> {
            y["people"][kind].as_array().unwrap().iter().map(|p| {
                (p["name"].as_str().unwrap().into(), p["watch_s"].as_i64().unwrap(), p["titles"].as_i64().unwrap(), p["top_title"].as_str().unwrap().into(), p["has_image"].as_bool().unwrap())
            }).collect()
        };
        assert_eq!(people("actors"), vec![
            ("Ada".into(), 5 * 3600, 2, "Low Orbit".into(), true),
            ("Ben".into(), 3 * 3600, 1, "Low Orbit".into(), false),
            ("Cy".into(), 2 * 3600, 1, "Big Buck Bunny".into(), false),
        ]);
        assert_eq!(people("directors"), vec![("Dee".into(), 1800, 1, "Sintel".into(), false)]);
    }

    /// A real year is shows: episodes counted for their show, which no index can find by, and hundreds of actors. The
    /// top five are found without looking up the favourite title of every one of them; that was a scan of the year
    /// per actor, and most of what a recap cost (132 ms of a real one, 4 ms without).
    #[test]
    fn a_year_of_shows_and_three_thousand_actors_finds_its_five_at_once() {
        let c = year_db();
        // Each actor is in their show and in forty films nobody played this year, as actors in a real library are.
        let tx = c.unchecked_transaction().unwrap();
        for s in 0..300 {
            tx.execute("INSERT INTO items(id, type, name, updated_at) VALUES (?1, 'Series', ?1, 1)", [format!("s{s}")]).unwrap();
            for a in 0..10 {
                let person = format!("p{s}-{a}");
                for title in std::iter::once(format!("s{s}")).chain((0..40).map(|f| format!("f{}", (s * 10 + a + f * 7) % 2000))) {
                    tx.execute("INSERT OR IGNORE INTO item_people(item_id, person_id, kind, name, sort, has_image) VALUES (?1, ?2, 'Actor', ?2, ?3, 0)",
                        crate::db::rusqlite::params![title, person, a]).unwrap();
                }
            }
        }
        tx.commit().unwrap();
        let start = at(&c, "2025-05-01");
        let tx = c.unchecked_transaction().unwrap();
        for s in 0..300 {
            for e in 0..10 {
                tx.execute(
                    "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s)
                     VALUES ('live', 'ua', 'ua', ?1, 'An episode', 'Episode', ?2, ?3, ?3 + 60, ?4)",
                    crate::db::rusqlite::params![format!("s{s}e{e}"), format!("s{s}"), start + s * 100 + e, 60 + s],
                ).unwrap();
            }
        }
        tx.commit().unwrap();
        let (_, _, w) = window(&c, None, 0, "2025", None).unwrap();
        let (sql, args) = people_sql(&w, "Actor");
        let (five, work) = steps(&c, &sql, &args);
        assert_eq!(five, people(&c, &w, "Actor").unwrap());
        assert_eq!(five.len(), 5);
        assert_eq!(five[0]["top_title"], "s299", "the longest-watched show's people come first");
        // Measured in steps: the five cost under three times adding the year's plays up per title, and the look per actor
        // nearly 250 times. A stopwatch (300 ms here before) says as much about the machine as about the statement.
        let (_, once) = steps(&c, &titles_sql(&w), &w.args);
        assert!(work < once * 10, "{work} steps, where adding the plays up per title is {once}: a look at the year per actor");
    }

    #[test]
    fn together_counts_evenings_in_company_and_names_at_most_three() {
        let c = year_db();
        // Two evenings of Big Buck Bunny with bob, one of Sintel with carol, and one film alone.
        for (day, g) in [("2025-03-01", 1), ("2025-04-01", 3)] {
            let a = play(&c, "ua", "m1", "Movie", day, 600, Some(g));
            play(&c, "ub", "m1", "Movie", day, 500, Some(g));
            c.execute("UPDATE playbacks SET group_id = ?1 WHERE id = ?1", [a]).unwrap();
            c.execute("UPDATE playbacks SET group_id = ?1 WHERE group_id = ?2", [a, g]).unwrap();
        }
        let a = play(&c, "ua", "m2", "Movie", "2025-05-01", 900, None);
        play(&c, "uc", "m2", "Movie", "2025-05-01", 900, Some(a));
        c.execute("UPDATE playbacks SET group_id = ?1 WHERE id = ?1", [a]).unwrap();
        play(&c, "ua", "m2", "Movie", "2025-06-01", 900, None);

        let t = &year_of(&c, Some("ua"), "2025")["together"];
        assert_eq!(t["evenings"], 3, "{t}");
        assert_eq!(t["together_s"], 500 + 500 + 900, "each evening counts the time she was in company");
        let share = t["share"].as_f64().unwrap();
        assert!((share - 1900.0 / 3000.0).abs() < 1e-9, "{share}");
        assert_eq!(t["top_title"]["name"], "Big Buck Bunny");
        assert_eq!(t["top_title"]["evenings"], 2);
        let names: Vec<&str> = t["companions"].as_array().unwrap().iter().map(|p| p["user_name"].as_str().unwrap()).collect();
        assert_eq!(names, ["bob", "carol"], "most evenings first");
        // Nobody else in the year: no chapter.
        assert!(year_of(&c, Some("ua"), "2024")["together"].is_null());
    }

    /// The recap names only the people whose own play ran beside the person's, as the Together page does: a group joined
    /// through somebody else named people their play never met, and gave that person's evening to them by name.
    #[test]
    fn together_names_only_who_the_persons_own_play_met() {
        let c = year_db();
        let a = play(&c, "ua", "m1", "Movie", "2025-03-01", 180, None);
        c.execute("UPDATE playbacks SET group_id = ?1 WHERE id = ?1", [a]).unwrap();
        let b = play(&c, "ub", "m1", "Movie", "2025-03-01", 5000, Some(a));
        let m = play(&c, "uc", "m1", "Movie", "2025-03-01", 5000, Some(a));
        c.execute("UPDATE playbacks SET started_at = started_at + 5, ended_at = ended_at + 5 WHERE id = ?1", [b]).unwrap();
        c.execute("UPDATE playbacks SET started_at = started_at + 64, ended_at = ended_at + 64 WHERE id = ?1", [m]).unwrap();
        let t = &year_of(&c, Some("ua"), "2025")["together"];
        let names: Vec<&str> = t["companions"].as_array().unwrap().iter().map(|p| p["user_name"].as_str().unwrap()).collect();
        assert_eq!(names, ["bob"], "carol's play ran beside alice's for 116 s, under the two minutes that make company: {t}");
    }

    fn show(c: &Connection, id: &str, name: &str, episodes: &[&str]) {
        c.execute("INSERT INTO items(id, type, name, updated_at) VALUES (?1, 'Series', ?2, 1)", [id, name]).unwrap();
        for (i, e) in episodes.iter().enumerate() {
            c.execute(
                "INSERT INTO items(id, type, name, series_id, parent_index_number, index_number, path, runtime_s, updated_at) VALUES (?1, 'Episode', ?1, ?2, 1, ?3, '/f/' || ?1, 1000, 1)",
                crate::db::rusqlite::params![e, id, i as i64 + 1],
            )
            .unwrap();
        }
    }

    fn episode(c: &Connection, user: &str, ep: &str, day: &str, secs: i64) {
        let series: String = c.query_row("SELECT series_id FROM items WHERE id = ?1", [ep], |r| r.get(0)).unwrap();
        let start = at(c, day);
        c.execute(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s, position_s, runtime_s)
             VALUES ('live', ?1, ?1, ?2, ?2, 'Episode', ?3, ?4, ?4 + ?5, ?5, ?5, 1000)",
            crate::db::rusqlite::params![user, ep, series, start, secs],
        )
        .unwrap();
    }

    /// A published year counts only what had ended a day before (`until`). Finished and dropped shows read
    /// every play there is, so pressing play on a dropped show took it off the list within seconds, so a
    /// stranger holding the link could see that somebody was watching now.
    #[test]
    fn a_published_year_does_not_move_when_somebody_presses_play_today() {
        let c = year_db();
        show(&c, "sa", "Dropped Tales", &["a1", "a2", "a3", "a4"]);
        show(&c, "sb", "Short Show", &["b1"]);
        episode(&c, "ua", "a1", "2025-03-10", 1000);
        episode(&c, "ua", "b1", "2025-06-10", 1000);
        let until = Some(db::now() - 86_400);
        let finished = |c: &Connection| build(c, Some("ua".into()), 0, "", "2025", until).unwrap()["finished"].clone();
        let before = finished(&c);
        assert_eq!(before["dropped_count"], 1, "{before}");
        let now = db::now();
        c.execute(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s, position_s, runtime_s, active)
             VALUES ('live', 'ua', 'ua', 'a2', 'a2', 'Episode', 'sa', ?1 - 60, ?1, 60, 60, 1000, 1)",
            [now],
        )
        .unwrap();
        c.execute("INSERT INTO manual_seen(user_id, item_id, created_at) VALUES ('ua', 'a3', ?1), ('ua', 'a4', ?1)", [now]).unwrap();
        assert_eq!(finished(&c), before, "what happened today is not in a year published a day late");
    }

    #[test]
    fn a_show_is_finished_in_the_year_its_last_episode_was_seen_and_one_barely_started_is_dropped() {
        let c = year_db();
        show(&c, "s1", "Sintel Stories", &["e1", "e2"]);
        episode(&c, "ua", "e1", "2025-03-01", 950);
        episode(&c, "ua", "e2", "2025-11-02", 950);
        show(&c, "s2", "Old Show", &["e3", "e4"]);
        episode(&c, "ua", "e3", "2024-03-01", 950);
        episode(&c, "ua", "e4", "2024-04-01", 950);
        // Seen by a play and by Jellyfin's own flag: the flag's date is when it was seen.
        show(&c, "s5", "Flagged", &["g1", "g2"]);
        episode(&c, "ua", "g1", "2025-01-10", 950);
        c.execute("INSERT INTO user_items(user_id, item_id, played, last_played_at) VALUES ('ua', 'g2', 1, ?1)", [at(&c, "2025-06-10")]).unwrap();
        // One episode of four in February and nothing since: dropped.
        show(&c, "s3", "Dropped Tales", &["f1", "f2", "f3", "f4"]);
        episode(&c, "ua", "f1", "2025-02-01", 950);
        // Half of it, but watched in December: still going, neither finished nor dropped.
        show(&c, "s4", "Half Done", &["h1", "h2"]);
        episode(&c, "ua", "h1", "2025-12-15", 950);

        let f = &year_of(&c, Some("ua"), "2025")["finished"];
        let names = |k: &str| f[k].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(names("series"), ["Sintel Stories", "Flagged"], "newest first: {f}");
        assert_eq!(f["series"][0]["finished_on"], "2025-11-02");
        assert_eq!(f["series"][1]["finished_on"], "2025-06-10");
        assert_eq!(f["series"][0]["episodes"], 2);
        assert_eq!(f["count"], 2);
        assert_eq!(names("dropped"), ["Dropped Tales"]);
        assert_eq!((f["dropped"][0]["seen"].as_i64(), f["dropped"][0]["total"].as_i64()), (Some(1), Some(4)));
        assert_eq!(f["dropped_count"], 1);
        assert_eq!(names_of(&year_of(&c, Some("ua"), "2024")["finished"]["series"]), ["Old Show"]);
        assert!(year_of(&c, Some("ub"), "2025")["finished"].is_null(), "bob touched no show");
    }

    fn names_of(v: &Value) -> Vec<String> {
        v.as_array().map(|a| a.iter().map(|s| s["name"].as_str().unwrap_or_default().to_string()).collect()).unwrap_or_default()
    }

    fn request(c: &Connection, id: i64, user: &str, title: &str, item: Option<&str>, asked: &str, arrived: Option<&str>) {
        let (asked, arrived) = (at(c, asked), arrived.map(|d| at(c, d)));
        c.execute(
            "INSERT INTO requests(service_id, request_id, media_type, title, status, media_status, requested_at, updated_at, available_at, user_id, item_id)
             VALUES (9, ?1, 'movie', ?2, 2, ?3, ?4, ?4, ?5, ?6, ?7)",
            crate::db::rusqlite::params![id, title, if arrived.is_some() { 5 } else { 3 }, asked, arrived, user, item],
        )
        .unwrap();
    }

    #[test]
    fn requests_count_what_became_watchable_and_what_was_watched() {
        let c = year_db();
        c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (9, 'seerr', 'Seerr', 'http://nas:5055', 'k', 1)", []).unwrap();
        assert!(year_of(&c, Some("ua"), "2025")["requests"].is_null(), "no request rows at all: no chapter");
        request(&c, 1, "ua", "Big Buck Bunny", Some("m1"), "2025-02-01", Some("2025-02-03"));
        play(&c, "ua", "m1", "Movie", "2025-02-04", 600, None);
        request(&c, 2, "ua", "Sintel", Some("m2"), "2025-03-01", Some("2025-03-05"));   // arrived, never watched
        request(&c, 3, "ua", "Tears of Steel", None, "2025-04-01", None);              // still waiting
        request(&c, 4, "ua", "Elephants Dream", None, "2024-04-01", None);             // another year
        request(&c, 5, "ub", "Cosmos Laundromat", None, "2025-04-01", None);           // somebody else's
        play(&c, "ua", "m2", "Movie", "2025-02-20", 900, None);                        // watched before it arrived: not because of it

        let r = &year_of(&c, Some("ua"), "2025")["requests"];
        assert_eq!((r["made"].as_i64(), r["available"].as_i64(), r["watched"].as_i64()), (Some(3), Some(2), Some(1)), "{r}");
        assert_eq!(names_of_titles(&r["top"]), ["Big Buck Bunny"]);
        let everyone = &year_of(&c, None, "2025")["requests"];
        assert_eq!(everyone["made"], 4, "the server's year counts everybody's: {everyone}");
        assert!(everyone.get("top").is_none_or(|t| t.as_array().is_some_and(|a| a.iter().all(|x| x.get("user_name").is_none()))));
    }

    /// A show's request points at the series; its plays point at episodes.
    #[test]
    fn a_requested_show_is_watched_when_one_of_its_episodes_is() {
        let c = year_db();
        c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (9, 'seerr', 'Seerr', 'http://nas:5055', 'k', 1)", []).unwrap();
        show(&c, "s1", "Sintel Stories", &["e1"]);
        request(&c, 1, "ua", "Sintel Stories", Some("s1"), "2025-02-01", Some("2025-02-03"));
        c.execute("UPDATE requests SET media_type = 'tv'", []).unwrap();
        episode(&c, "ua", "e1", "2025-02-04", 950);
        let r = &year_of(&c, Some("ua"), "2025")["requests"];
        assert_eq!(r["watched"], 1, "{r}");
        assert_eq!(names_of_titles(&r["top"]), ["Sintel Stories"]);
    }

    fn names_of_titles(v: &Value) -> Vec<String> {
        v.as_array().map(|a| a.iter().map(|s| s["title"].as_str().unwrap_or_default().to_string()).collect()).unwrap_or_default()
    }

    /// The recap leaves Live TV out, and its Together share is of the year it counts: a channel left on
    /// together must not become the evening's title, or more than the whole year.
    #[test]
    fn together_leaves_live_tv_out_like_the_rest_of_the_year() {
        let c = year_db();
        for day in ["2025-03-01", "2025-03-02"] {
            let a = play(&c, "ua", "tv1", "TvChannel", day, 10_800, None);
            play(&c, "ub", "tv1", "TvChannel", day, 10_800, Some(a));
            c.execute("UPDATE playbacks SET group_id = ?1 WHERE id = ?1", [a]).unwrap();
        }
        play(&c, "ua", "m1", "Movie", "2025-05-01", 600, None);
        assert!(year_of(&c, Some("ua"), "2025")["together"].is_null(), "a channel is the only company she had");
        assert!(year_of(&c, None, "2025")["together"].is_null());
    }

    /// The share of everybody's time is the caller's own total over everybody's: everybody else's year to the minute,
    /// and on a server of two, the other person's, which is the time alone the Together page withholds. The position
    /// alone, watched while one's own total grows an hour at a time, tells each other person's year to within the hour.
    #[test]
    fn the_rank_says_nobody_elses_time_to_who_may_see_only_themselves() {
        let rank = json!({ "position": 2, "of": 5, "share": 0.25 });
        assert_eq!(rank_for(rank.clone(), true), rank, "see_everyone sees it all");
        assert_eq!(rank_for(rank, false), Value::Null, "a position moves as one's own total passes somebody else's");
        assert_eq!(rank_for(json!({ "position": 2, "of": 2, "share": 0.4 }), false), Value::Null, "second of two says the other watched more");
        assert_eq!(rank_for(Value::Null, false), Value::Null);
    }

    /// An actor card's place among everyone who watched them tells, like the rank, how other people's years compare:
    /// it is told only with see_everyone. The rest of the story stays.
    #[test]
    fn the_story_places_people_only_for_see_everyone() {
        let play = json!({ "people": [{ "id": "pa", "watch_s": 60, "place": { "position": 2, "of": 3 } }, { "id": "pb" }], "shows": [{ "id": "s1" }] });
        assert_eq!(play_for(play.clone(), true), play);
        let told = play_for(play, false);
        assert_eq!(told["people"][0]["place"], Value::Null);
        assert_eq!(told["people"][0]["watch_s"], 60);
        assert_eq!(told["shows"][0]["id"], "s1");
    }

    #[test]
    fn the_server_edition_names_nobody_and_ranks_nobody() {
        let c = year_db();
        let a = play(&c, "ua", "m1", "Movie", "2025-03-01", 600, None);
        play(&c, "ub", "m1", "Movie", "2025-03-01", 500, Some(a));
        c.execute("UPDATE playbacks SET group_id = ?1 WHERE id = ?1", [a]).unwrap();
        c.execute("UPDATE playbacks SET client = 'Jellyfin Web'", []).unwrap();
        play(&c, "uc", "m2", "Movie", "2025-05-01", 900, None);
        let v = server_edition(year_of(&c, None, "2025"));
        let text = v.to_string();
        for name in ["alice", "bob", "carol", "ua", "ub", "uc", "Jellyfin Web"] {
            assert!(!text.contains(&format!("\"{name}\"")), "{name} is in the server's year: {text}");
        }
        assert!(v.get("rank").is_none() && v.get("clients").is_none(), "no ranking, no apps");
        assert_eq!(v["scope"]["kind"], "server");
        assert_eq!(v["together"]["people_in_company"], 2);
        assert_eq!(v["totals"]["plays"], 3, "everybody's year");
        assert!(v["persona"].is_object(), "the house has a habit too");
    }

    fn told(c: &Connection) -> Vec<(String, String)> {
        let mut stmt = c.prepare("SELECT dedupe, COALESCE(user_name, '') FROM notify_events WHERE kind = 'recap_ready' ORDER BY dedupe").unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap()
    }

    #[test]
    fn a_ready_year_is_announced_in_december_once_to_each_person_who_watched() {
        use crate::notify::{Kind, tests::{bus, target}};
        let c = year_db();
        play(&c, "ua", "m1", "Movie", "2025-03-01", 600, None);
        play(&c, "ub", "m2", "Movie", "2025-06-01", 900, None);
        play(&c, "uc", "m2", "Movie", "2024-06-01", 900, None);   // carol watched nothing in 2025
        play(&c, "ud", "m2", "Movie", "2025-06-01", 20, None);    // dave only clicked: shorter than a play counts
        let f = bus(&c, vec![target(1, None, &[Kind::RecapReady])]);
        let day = |d: &str| dates::day(d).unwrap();

        assert_eq!(announce_ready(&c, &f, day("2025-11-30"), 60).unwrap(), 0, "not before the year is ready");
        assert!(told(&c).is_empty());
        assert_eq!(announce_ready(&c, &f, day("2025-12-01"), 60).unwrap(), 2);
        assert_eq!(told(&c), [("notify:recap:2025:ua".into(), "alice".into()), ("notify:recap:2025:ub".into(), "bob".into())]);
        assert_eq!(announce_ready(&c, &f, day("2025-12-02"), 60).unwrap(), 0, "once a year, however often it is asked");
        assert_eq!(announce_ready(&c, &f, day("2026-01-05"), 60).unwrap(), 0, "January is not a second December");
        let (title, link): (String, String) = c.query_row("SELECT title, link FROM notify_events WHERE dedupe = 'notify:recap:2025:ua'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((title.as_str(), link.as_str()), ("Your 2025 in review is ready", "/recap?year=2025"));
    }

    #[test]
    fn versus_is_the_year_before_or_nothing() {
        let c = year_db();
        play(&c, "ua", "m1", "Movie", "2024-06-01", 600, None);
        play(&c, "ua", "m2", "Movie", "2025-06-01", 900, None);
        play(&c, "ua", "m2", "Movie", "2025-06-02", 900, None);
        let v = &year_of(&c, Some("ua"), "2025")["versus"];
        assert_eq!((v["year"].as_i64(), v["plays"].as_i64(), v["watch_s"].as_i64(), v["active_days"].as_i64()), (Some(2024), Some(1), Some(600), Some(1)), "{v}");
        assert!(year_of(&c, Some("ua"), "2024")["versus"].is_null(), "nothing in 2023");
        assert!(year_of(&c, Some("ua"), "last12")["versus"].is_null(), "only a calendar year has a year before");
    }

    #[test]
    fn the_default_recap_flips_in_december() {
        assert_eq!(default_year(2026, 9, &[2026, 2025]), 2025);
        assert_eq!(default_year(2026, 12, &[2026, 2025]), 2026);
        assert_eq!(default_year(2027, 1, &[2027, 2026, 2025]), 2026);
        assert_eq!(default_year(2027, 11, &[2027, 2026, 2025]), 2026);
        assert_eq!(default_year(2027, 12, &[2027, 2026, 2025]), 2027);
        // Brand new install: last year has nothing, so show what there is.
        assert_eq!(default_year(2026, 9, &[2026]), 2026);
        assert_eq!(default_year(2026, 9, &[]), 2025);
    }

    #[test]
    fn persona_prefers_the_most_distinctive_habit() {
        let mut hours = vec![0i64; 24];
        hours[23] = 50;
        hours[20] = 50;
        let weekdays = vec![10, 10, 10, 10, 10, 25, 25];
        let totals = json!({ "plays": 100, "episodes": 90, "movies": 10, "tracks": 0, "active_days": 60, "user_days": 60 });
        assert_eq!(persona(&totals, &hours, &weekdays)["key"], "night_owl");

        hours[23] = 0;
        hours[20] = 100;
        assert_eq!(persona(&totals, &hours, &weekdays)["key"], "weekend_warrior");
        assert!(persona(&totals, &[0; 24], &weekdays).is_null());
    }

    /// Every persona there is, each from a year that has its habit and none of the ones before it in the order.
    #[test]
    fn a_persona_s_tenth_is_written_with_the_language_s_decimal_mark() {
        assert!(persona_words("nb-NO", "binge_watcher", 2.5).1.contains("2,5"));
        for lang in ["en-GB", "ja-JP", "zh-CN", "hi-IN"] {
            assert!(persona_words(lang, "binge_watcher", 2.5).1.contains("2.5"), "{lang} writes 2.5, where 2,5 reads as 25");
        }
    }

    #[test]
    fn every_persona_is_reached_and_says_its_number() {
        let at = |pairs: &[(usize, i64)]| {
            let mut h = vec![0i64; 24];
            for (hour, s) in pairs {
                h[*hour] = *s;
            }
            h
        };
        let even = vec![10i64; 7];
        let evening = at(&[(20, 100)]);
        let year = |plays: i64, episodes: i64, movies: i64, tracks: i64, days: i64| json!({ "plays": plays, "episodes": episodes, "movies": movies, "tracks": tracks, "active_days": days, "user_days": days });
        let said = |totals: &Value, hours: &[i64], weekdays: &[i64]| {
            let p = persona(totals, hours, weekdays);
            (p["key"].as_str().unwrap().to_string(), p["line"].as_str().unwrap().to_string())
        };
        let (key, line) = said(&year(100, 10, 10, 0, 60), &at(&[(7, 40), (20, 60)]), &even);
        assert_eq!((key.as_str(), line.as_str()), ("early_bird", "40% of the watching happened before 10 in the morning"));
        let (key, line) = said(&year(100, 0, 0, 60, 60), &evening, &even);
        assert_eq!((key.as_str(), line.as_str()), ("music_lover", "60% of everything played was music"));
        // Four episodes a day each, not between them: twenty people watching one episode each is no binge.
        let (key, line) = said(&year(500, 450, 50, 0, 100), &evening, &even);
        assert_eq!((key.as_str(), line.as_str()), ("binge_watcher", "4.5 episodes on an average day of watching"));
        assert_ne!(said(&json!({ "plays": 500, "episodes": 450, "movies": 50, "tracks": 0, "active_days": 100, "user_days": 2000 }), &evening, &even).0, "binge_watcher");
        let (key, line) = said(&year(100, 20, 60, 0, 60), &evening, &even);
        assert_eq!((key.as_str(), line.as_str()), ("movie_buff", "60% of plays were films"));
        let (key, line) = said(&year(100, 20, 20, 0, 60), &at(&[(19, 30), (21, 70)]), &even);
        assert_eq!((key.as_str(), line.as_str()), ("creature_of_habit", "Most of the watching started around 21:00, week in, week out"));
        // The edges of the night are what the line says: 22:00 counts, 04:00 does not.
        assert_eq!(said(&year(100, 10, 10, 0, 60), &at(&[(22, 35), (12, 65)]), &even).0, "night_owl");
        assert_ne!(said(&year(100, 10, 10, 0, 60), &at(&[(4, 35), (12, 65)]), &even).0, "night_owl");
    }

    /// A rewatch is one person coming back to a title. On the server's year two people watching one film on two days read
    /// as one, and nearly everything on a shared server was "something they had already seen".
    #[test]
    fn two_people_watching_one_film_is_no_rewatch() {
        let c = year_db();
        play(&c, "ua", "m1", "Movie", "2025-03-01", 600, None);
        play(&c, "ub", "m1", "Movie", "2025-04-01", 600, None);
        let y = year_of(&c, None, "2025");
        assert_eq!(y["rewatch"], json!({ "sittings": 2, "rewatches": 0, "share": 0.0 }));
        assert_eq!(y["records"]["most_rewatched"], Value::Null);
        // The same evening beside each other is a sitting each; bob coming back twice is his alone.
        play(&c, "ua", "m2", "Movie", "2025-05-01", 900, None);
        play(&c, "ub", "m2", "Movie", "2025-05-01", 900, None);
        play(&c, "ub", "m2", "Movie", "2025-05-02", 900, None);
        play(&c, "ub", "m2", "Movie", "2025-05-03", 900, None);
        let y = year_of(&c, None, "2025");
        assert_eq!((&y["rewatch"]["sittings"], &y["rewatch"]["rewatches"]), (&json!(6), &json!(2)));
        assert_eq!((&y["records"]["most_rewatched"]["id"], &y["records"]["most_rewatched"]["plays"]), (&json!("m2"), &json!(3)));
        assert_eq!(year_of(&c, Some("ub"), "2025")["rewatch"]["rewatches"], 2, "one person's year counts as it did");
    }

    /// A year that is not over is told as one so far: the story's first and last words, which the pages have had all along
    /// and were never asked for.
    #[test]
    fn a_year_that_is_not_over_says_so() {
        let c = crate::db::test_conn();
        let this: i64 = c.query_row("SELECT CAST(strftime('%Y', 'now', 'localtime') AS INTEGER)", [], |r| r.get(0)).unwrap();
        let of = |year: &str| build(&c, None, 0, "Home Cinema", year, None).unwrap()["in_progress"].clone();
        assert_eq!(of(&this.to_string()), json!(true));
        assert_eq!(of(&(this - 1).to_string()), json!(false), "over");
        assert_eq!(of("last12"), json!(false), "twelve months are always twelve months");
    }
}
