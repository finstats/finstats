//! What is coming in, read for the UI and joined with what was watched.
//!
//! The other modules (`arr.rs`, `seerr.rs`) write tables; this one reads them, under the same rule as every
//! statistic: without `see_everyone` a request is pinned to the caller (`stats::pinned_user`), and what other
//! people do is not even hinted at. On a server of five people a number is a name: "2 people are watching
//! this" tells a plain user who, so they get `you_follow` and nothing else.
//!
//! **Linking.** Sonarr, Radarr and Seerr know titles by TVDB/TMDB/IMDb id, the library knows them by the
//! same ids in `items.provider_ids`. `item_external` is that JSON turned into rows with an index. One id may
//! have several items (a film in an HD and a 4K library): joins go id → every matching item → plays, and
//! `item_id` on a row is only where a click should lead. (`relink.rs` refuses ambiguity because it rewrites
//! history. Nothing here rewrites anything.)

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use axum::Json;
use axum::extract::{Query, State};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth::AuthUser;
use crate::db::rusqlite::{Connection, params};
use crate::state::{ApiResult, App};
use crate::stats::pinned_user;

/// Someone who played an episode of a show this recently is following it.
pub const FOLLOW_DAYS: i64 = 120;

// ---------------------------------------------------------------- linking

/// `items.provider_ids` as rows. Cheap enough to redo whenever the library or a calendar changed.
pub fn rebuild_external(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM item_external", [])?;
    conn.execute(
        "INSERT OR REPLACE INTO item_external(item_id, source, value)
         SELECT i.id, j.key, CAST(j.value AS TEXT) FROM items i, json_each(i.provider_ids) j
         WHERE i.removed = 0 AND i.type IN ('Movie', 'Series') AND json_valid(i.provider_ids)
           AND j.key IN ('Tmdb', 'Tvdb', 'Imdb') AND j.type = 'text' AND j.value <> ''",
        [],
    )?;
    Ok(())
}

/// Point every row that came from a service at its title in the library, if it is there. The lowest item id
/// wins when there are several: any of them is a fine place to land, and it must not flip between runs.
pub fn link(conn: &Connection) -> Result<()> {
    rebuild_external(conn)?;
    let target = |source: &str, column: &str, item_type: &str| {
        format!(
            "(SELECT MIN(x.item_id) FROM item_external x JOIN items i ON i.id = x.item_id
              WHERE x.source = '{source}' AND x.value = CAST(upcoming.{column} AS TEXT) AND i.type = '{item_type}')"
        )
    };
    conn.execute(&format!("UPDATE upcoming SET item_id = COALESCE({}, {}) WHERE kind = 'episode'", target("Tvdb", "tvdb_id", "Series"), target("Imdb", "imdb_id", "Series")), [])?;
    conn.execute(&format!("UPDATE upcoming SET item_id = COALESCE({}, {}) WHERE kind = 'movie'", target("Tmdb", "tmdb_id", "Movie"), target("Imdb", "imdb_id", "Movie")), [])?;
    crate::seerr::link(conn)?;
    Ok(())
}

// ---------------------------------------------------------------- upcoming

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub service_id: i64,
    pub kind: String,
    pub release: String,
    pub day: String,
    pub at: Option<i64>,
    pub series_title: Option<String>,
    pub title: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub finale: Option<String>,
    pub year: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub arr_media_id: i64,
    pub has_file: bool,
    pub item_id: Option<String>,
    /// Sonarr's episode id, Radarr's movie id: with the service, kind and release, the row's own key.
    pub external_id: i64,
}

/// Two Sonarrs that both follow a show report its episode twice, and an HD and a 4K Radarr the same film.
/// That is one thing to look forward to: the first wins, and it is on disk if it is on disk anywhere.
pub fn fold(rows: Vec<Entry>) -> Vec<Entry> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Entry> = vec![];
    for r in rows {
        let key = match r.kind.as_str() {
            "episode" => format!("e:{}:{:?}:{:?}", r.tvdb_id.map(|t| t.to_string()).unwrap_or_else(|| r.series_title.clone().unwrap_or_default().to_lowercase()), r.season, r.episode),
            _ => format!("m:{}:{}", r.tmdb_id.map(|t| t.to_string()).unwrap_or_else(|| r.title.to_lowercase()), r.release),
        };
        match seen.get(&key) {
            Some(&i) => {
                out[i].has_file |= r.has_file;
                if out[i].item_id.is_none() {
                    out[i].item_id = r.item_id;
                }
            }
            None => {
                seen.insert(key, out.len());
                out.push(r);
            }
        }
    }
    out
}

/// A disc date for a film that is already on disk is no news: Radarr keeps reporting the physical release of a copy
/// that arrived weeks ago. Every other date still says something (a cinema or digital day is when it can be seen
/// elsewhere), and a film that is *not* here yet keeps its disc date, because that is when it will be.
fn still_to_come(e: &Entry) -> bool {
    !(e.kind == "movie" && e.release == "physical" && e.has_file)
}

fn entries(conn: &Connection, days: i64, only_item: Option<&str>) -> Result<Vec<Entry>> {
    // Days are local days, like every "per day" number in FinStats; a film already carries its day.
    let sql = format!(
        "SELECT u.service_id, u.kind, u.release, COALESCE(u.day, date(u.at, 'unixepoch', 'localtime')) AS local_day, u.at, u.series_title, u.title,
                u.season, u.episode, u.finale, u.year, u.tvdb_id, u.tmdb_id, u.arr_media_id, u.has_file, u.item_id, u.external_id
         FROM upcoming u JOIN services s ON s.id = u.service_id AND s.enabled = 1
         WHERE local_day >= date('now', 'localtime') AND local_day < date('now', 'localtime', ?1) {}
         ORDER BY local_day, u.at IS NULL, u.at, u.series_title, u.season, u.episode, u.title, u.service_id",
        if only_item.is_some() { "AND u.item_id IN (SELECT x2.item_id FROM item_external x1 JOIN item_external x2 ON x2.source = x1.source AND x2.value = x1.value WHERE x1.item_id = ?2)" } else { "AND ?2 IS NULL" }
    );
    let rows = conn
        .prepare(&sql)?
        .query_map(params![format!("+{days} days"), only_item], |r| {
            Ok(Entry {
                service_id: r.get(0)?, kind: r.get(1)?, release: r.get(2)?, day: r.get(3)?, at: r.get(4)?, series_title: r.get(5)?, title: r.get(6)?, season: r.get(7)?,
                episode: r.get(8)?, finale: r.get(9)?, year: r.get(10)?, tvdb_id: r.get(11)?, tmdb_id: r.get(12)?, arr_media_id: r.get(13)?, has_file: r.get(14)?, item_id: r.get(15)?,
                external_id: r.get(16)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    // After folding, so "on disk anywhere" is what decides it.
    Ok(fold(rows).into_iter().filter(still_to_come).collect())
}

/// TVDB id of a show → who played an episode of it lately (any of its items: the HD and the 4K copy are one show).
pub const FOLLOWERS_SQL: &str = "SELECT x.value, p.user_id, COALESCE(u.name, MAX(p.user_name))
     FROM item_external x JOIN visible_playbacks p ON p.series_id = x.item_id LEFT JOIN users u ON u.id = p.user_id
     WHERE x.source = 'Tvdb' AND p.ended_at >= ?1 AND x.value IN (SELECT DISTINCT CAST(tvdb_id AS TEXT) FROM upcoming WHERE kind = 'episode' AND tvdb_id IS NOT NULL)
     GROUP BY x.value, p.user_id";

fn followers(conn: &Connection) -> Result<HashMap<i64, BTreeMap<String, String>>> {
    let since = crate::db::now() - FOLLOW_DAYS * 86_400;
    let mut out: HashMap<i64, BTreeMap<String, String>> = HashMap::new();
    let mut stmt = conn.prepare_cached(FOLLOWERS_SQL)?;
    let rows = stmt.query_map([since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    for row in rows {
        let (tvdb, user_id, name) = row?;
        if let Ok(tvdb) = tvdb.parse::<i64>() {
            out.entry(tvdb).or_default().insert(user_id, name);
        }
    }
    Ok(out)
}

/// Where a title's picture comes from: the library when the title is there (`item`); until then Sonarr or Radarr, by the
/// connection and their own number for it (`arr`); and where nobody has one, nowhere.
pub(crate) fn poster_json(item: Option<&str>, arr: Option<(i64, i64)>) -> Value {
    match (item, arr) {
        (Some(id), _) => json!({ "item_id": id }),
        (None, Some((service_id, media_id))) => json!({ "service_id": service_id, "media_id": media_id }),
        (None, None) => Value::Null,
    }
}

fn entry_json(e: &Entry) -> Value {
    let poster = poster_json(e.item_id.as_deref(), Some((e.service_id, e.arr_media_id)));
    json!({
        "kind": e.kind, "release": e.release, "day": e.day, "at": e.at, "series_title": e.series_title, "title": e.title, "season": e.season, "episode": e.episode,
        "finale": e.finale, "year": e.year, "has_file": e.has_file, "item_id": e.item_id, "poster": poster,
        // What the title is known by where it is not in the library yet: a watchlist holds it by these.
        "tvdb_id": e.tvdb_id, "tmdb_id": e.tmdb_id,
    })
}

/// Whether an entry may be on the agenda of somebody with `access` (`access.rs`): not one for a title in the library that
/// Jellyfin hides from them. A title not in the library yet belongs to no library, and is Sonarr's or Radarr's to tell.
fn seen_by(conn: &Connection, access: &crate::access::Access, e: &Entry) -> Result<bool> {
    match &e.item_id {
        Some(id) => access.may_see_item(conn, id),
        None => Ok(true),
    }
}

/// The agenda for one viewer, of what `access` may see. `subject` is whose shows "you follow" refers to; `everyone` adds
/// who else does.
pub fn upcoming_json(conn: &Connection, days: i64, subject: &str, everyone: bool, mine: bool, access: &crate::access::Access) -> Result<Vec<Value>> {
    let follows = followers(conn)?;
    let mut out = vec![];
    for e in entries(conn, days, None)? {
        if !seen_by(conn, access, &e)? {
            continue;
        }
        let who = e.tvdb_id.filter(|_| e.kind == "episode").and_then(|t| follows.get(&t));
        let you = who.is_some_and(|w| w.contains_key(subject));
        if mine && !you {
            continue;
        }
        let mut v = entry_json(&e);
        v["you_follow"] = json!(you);
        if everyone {
            let mut names: Vec<&String> = who.map(|w| w.values().collect()).unwrap_or_default();
            names.sort_by_key(|n| n.to_lowercase());
            v["followers"] = json!(names.len());
            v["follower_names"] = json!(names);
        }
        out.push(v);
    }
    Ok(out)
}

/// The agenda for a calendar feed: each entry `access` may see and whether `subject` follows its show, and nothing
/// about anybody else by construction, because a subscribed calendar syncs through somebody's cloud, exactly the
/// place a household's names are kept out of. Whose access it is is asked for here, so no reader can forget to say.
pub fn entries_for(conn: &Connection, days: i64, subject: &str, mine: bool, access: &crate::access::Access) -> Result<Vec<(Entry, bool)>> {
    let follows = followers(conn)?;
    let mut out = vec![];
    for e in entries(conn, days, None)? {
        let you = e.tvdb_id.filter(|_| e.kind == "episode").and_then(|t| follows.get(&t)).is_some_and(|w| w.contains_key(subject));
        if (!mine || you) && seen_by(conn, access, &e)? {
            out.push((e, you));
        }
    }
    Ok(out)
}

/// The next episodes of one show, for its page. Says nothing about people.
pub fn upcoming_for_item(conn: &Connection, item_id: &str) -> Result<Vec<Value>> {
    Ok(entries(conn, 90, Some(item_id))?.iter().take(12).map(entry_json).collect())
}

#[derive(Deserialize)]
pub struct UpcomingQuery {
    pub(crate) days: Option<i64>,
    pub(crate) user_id: Option<String>,
    /// Only what the person follows.
    pub(crate) mine: Option<bool>,
}

pub async fn upcoming(State(app): State<App>, user: AuthUser, Query(q): Query<UpcomingQuery>) -> ApiResult {
    let days = q.days.unwrap_or(14).clamp(1, 90);
    // Whose shows: the caller's, or (with "see everyone") the person asked for.
    let subject = pinned_user(&user, q.user_id.as_deref()).unwrap_or_else(|| user.id.clone());
    let (everyone, mine) = (user.perms.see_everyone, q.mine.unwrap_or(false));
    let who = subject.clone();
    let list = app.db.call(move |c| upcoming_json(c, days, &who, everyone, mine, &crate::access::Access::for_user(c, &user)?)).await?;
    Ok(Json(json!({ "days": days, "user_id": subject, "entries": list })))
}

// ---------------------------------------------------------------- requests

/// Seerr's two numbers as one word. A request that vanished from Seerr stays "available" if it had arrived; one whose title
/// was deleted later is "removed" too, and is nobody's to wait for.
pub(crate) const STATE_SQL: &str = concat!("CASE WHEN r.removed_at IS NOT NULL AND NOT ", crate::seerr::arrived_sql!("r"), " THEN 'removed'
      WHEN r.status = 3 THEN 'declined' WHEN r.status = 4 THEN 'failed'
      WHEN ", crate::seerr::arrived_sql!("r"), " THEN 'available' WHEN r.media_status = 4 THEN 'partial'
      WHEN r.status = 1 THEN 'pending' WHEN ", crate::seerr::gone_sql!("r"), " THEN 'removed' WHEN r.media_status = 3 THEN 'processing' ELSE 'approved' END");

/// The words of `STATE_SQL` for a request that is still on its way. Where a query has no state, only Seerr's two numbers,
/// the same rule is `seerr::open_sql!`.
pub(crate) const OPEN_STATES: [&str; 4] = ["pending", "approved", "processing", "partial"];

/// `OPEN_STATES` as the inside of an SQL `IN (…)`.
pub(crate) fn open_states_sql() -> String {
    OPEN_STATES.map(|s| format!("'{s}'")).join(", ")
}

/// Every request with every copy of its title in the library (`ri`), and what was played of it *after* it was
/// asked for (`w`): by the requester and by anyone. Each branch is driven through an index: a TMDB number means
/// one thing for a film and another for a show, so the item's type is always part of the match, and a show
/// request only counts episodes of the seasons that were asked for. `?1` is the shortest play that counts.
/// The matches are `seerr::REQUEST_MATCHES`, the same ones a request's own title is found by.
fn watched_cte() -> String {
    let copies: Vec<String> = crate::seerr::REQUEST_MATCHES
        .iter()
        .map(|(media_type, item_type, source, value)| {
            let value = value.replace("{r}", "r");
            format!("SELECT r.service_id, r.request_id, x.item_id FROM requests r JOIN item_external x ON x.source = '{source}' AND x.value = {value} JOIN items i ON i.id = x.item_id AND i.type = '{item_type}' WHERE r.media_type = '{media_type}'")
        })
        .collect();
    format!(
        "WITH ri AS (
      {}
    ), plays AS (
      SELECT r.service_id, r.request_id, p.user_id = r.user_id AS mine, p.started_at
      FROM requests r JOIN ri ON ri.service_id = r.service_id AND ri.request_id = r.request_id JOIN visible_playbacks p ON p.item_id = ri.item_id
      WHERE r.media_type = 'movie' AND p.started_at >= r.requested_at AND p.duration_s >= ?1
      UNION ALL
      SELECT r.service_id, r.request_id, p.user_id = r.user_id, p.started_at
      FROM requests r JOIN ri ON ri.service_id = r.service_id AND ri.request_id = r.request_id JOIN visible_playbacks p ON p.series_id = ri.item_id
      WHERE r.media_type = 'tv' AND p.started_at >= r.requested_at AND p.duration_s >= ?1
        AND (r.seasons = '[]' OR p.season_number IN (SELECT value FROM json_each(r.seasons)))
    ), w AS (
      SELECT service_id, request_id, COALESCE(SUM(mine), 0) AS plays_mine, MIN(CASE WHEN mine THEN started_at END) AS first_mine, COUNT(*) AS plays_any, MIN(started_at) AS first_any
      FROM plays GROUP BY service_id, request_id
    )",
        copies.join("\n      UNION ")
    )
}

const REQUEST_SORTS: [(&str, &str); 6] = [
    ("when", "r.requested_at"),
    ("title", "COALESCE(r.title, '') COLLATE NOCASE"),
    ("user", "COALESCE(u.name, r.seerr_user_name) COLLATE NOCASE"),
    ("state", "state"),
    ("arrived", "r.available_at - r.requested_at"),
    ("watched", "w.first_mine"),
];

/// A play shorter than this is a click, not watching.
fn shortest_play(app: &App) -> i64 {
    app.settings().min_play_s.max(120)
}

struct Seen {
    everyone: bool,
    /// Whose requests: `Some` pins the list to one person (always, without "see everyone").
    who: Option<String>,
}

impl Seen {
    fn of(user: &AuthUser, asked: Option<&str>) -> Self {
        Seen { everyone: user.perms.see_everyone, who: pinned_user(user, asked) }
    }
    /// The `WHERE` that everything about requests goes through. A request nobody could be linked to has no
    /// `user_id`, so it can only ever match when nobody in particular is asked for, which needs "see everyone".
    fn clause(&self) -> &'static str {
        if self.who.is_some() { "r.user_id = ?2" } else { "?2 IS NULL" }
    }
}

/// One request as the list, a title's page and the figures above the list read it (`REQUEST_COLS` and its state): read
/// once from its row, and made into JSON only on its way out, for whoever is asking.
struct RequestRow {
    service_id: i64,
    request_id: i64,
    media_type: String,
    title: Option<String>,
    year: Option<i64>,
    tmdb_id: Option<i64>,
    tvdb_id: Option<i64>,
    /// As it is stored: a JSON list of season numbers.
    seasons: String,
    is_4k: bool,
    /// `STATE_SQL`'s word for it.
    state: String,
    requested_at: i64,
    available_at: Option<i64>,
    user_id: Option<String>,
    user_name: Option<String>,
    has_image: bool,
    item_id: Option<String>,
    /// The connection and its own number for the title, where Sonarr or Radarr has it.
    arr: Option<(i64, i64)>,
    /// Plays of it since it was asked for: by whoever asked, and by anybody.
    plays_mine: i64,
    first_mine: Option<i64>,
    plays_any: i64,
}

impl RequestRow {
    fn read(r: &crate::db::rusqlite::Row) -> crate::db::rusqlite::Result<RequestRow> {
        Ok(RequestRow {
            service_id: r.get("service_id")?,
            request_id: r.get("request_id")?,
            media_type: r.get("media_type")?,
            title: r.get("title")?,
            year: r.get("year")?,
            tmdb_id: r.get("tmdb_id")?,
            tvdb_id: r.get("tvdb_id")?,
            seasons: r.get("seasons")?,
            is_4k: r.get("is_4k")?,
            state: r.get("state")?,
            requested_at: r.get("requested_at")?,
            available_at: r.get("available_at")?,
            user_id: r.get("user_id")?,
            user_name: r.get("user_name")?,
            has_image: r.get::<_, Option<bool>>("has_image")?.unwrap_or(false),
            item_id: r.get("item_id")?,
            arr: r.get::<_, Option<i64>>("arr_service_id")?.zip(r.get::<_, Option<i64>>("arr_media_id")?),
            plays_mine: r.get::<_, Option<i64>>("plays_mine")?.unwrap_or(0),
            first_mine: r.get("first_mine")?,
            plays_any: r.get::<_, Option<i64>>("plays_any")?.unwrap_or(0),
        })
    }

    fn arrived_after_s(&self) -> Option<i64> {
        self.available_at.map(|a| (a - self.requested_at).max(0))
    }

    /// As it is answered. What anybody else played of it is in the answer only for somebody who may see `everyone`
    /// ("Pipeline" 17): there is no row to strip it from afterwards.
    fn json(&self, everyone: bool) -> Value {
        let mut v = json!({
            "id": format!("{}:{}", self.service_id, self.request_id), "media_type": self.media_type, "title": self.title, "year": self.year,
            "tmdb_id": self.tmdb_id, "seasons": serde_json::from_str::<Value>(&self.seasons).unwrap_or_else(|_| json!([])), "is_4k": self.is_4k,
            "tvdb_id": self.tvdb_id,
            "state": self.state, "requested_at": self.requested_at, "available_at": self.available_at, "arrived_after_s": self.arrived_after_s(),
            "user_id": self.user_id, "user_name": self.user_name, "has_image": self.has_image,
            "item_id": self.item_id, "poster": poster_json(self.item_id.as_deref(), self.arr),
            "watched": self.plays_mine > 0, "plays": self.plays_mine, "first_play_at": self.first_mine,
        });
        if everyone {
            v["watched_by_anyone"] = json!(self.plays_any > 0);
            v["plays_by_anyone"] = json!(self.plays_any);
        }
        v
    }
}

const REQUEST_COLS: &str = "r.service_id, r.request_id, r.media_type, r.title, r.year, r.tmdb_id, r.tvdb_id, r.seasons, r.is_4k, r.requested_at, r.available_at, r.user_id, r.item_id, r.arr_service_id, r.arr_media_id,
      COALESCE(u.name, r.seerr_user_name) AS user_name, (u.image_tag IS NOT NULL) AS has_image, w.plays_mine, w.first_mine, w.plays_any";

#[derive(Deserialize)]
pub struct RequestsQuery {
    /// open | arrived | declined | all (default)
    status: Option<String>,
    user_id: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    dir: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
}

/// The words the list's `status` may be, as `requests_page` reads them, for whatever offers them to a client.
pub(crate) const REQUEST_STATUSES: [&str; 3] = ["open", "arrived", "declined"];

fn requests_page(conn: &Connection, seen: &Seen, q: &RequestsQuery, min_play: i64) -> Result<Value> {
    let page = crate::stats::Page::of(q.page, q.per_page, 25, 100);
    let open = format!("state IN ({})", open_states_sql());
    let states = match q.status.as_deref() {
        Some("open") => open.as_str(),
        Some("arrived") => "state = 'available'",
        Some("declined") => "state IN ('declined', 'failed', 'removed')",
        _ => "1 = 1",
    };
    let needle = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| format!("%{}%", s.chars().take(80).collect::<String>().replace('%', "").replace('_', " ")));
    let from = format!(
        "FROM (SELECT r.*, {STATE_SQL} AS state FROM requests r) r LEFT JOIN users u ON u.id = r.user_id LEFT JOIN w ON w.service_id = r.service_id AND w.request_id = r.request_id
         WHERE {} AND {states} AND (?3 IS NULL OR r.title LIKE ?3)",
        seen.clause()
    );
    let args = params![min_play, seen.who, needle];
    let watched = watched_cte();
    let total: i64 = conn.query_row(&format!("{watched} SELECT COUNT(*) {from}"), args, |r| r.get(0))?;
    let order = crate::stats::order_by(&REQUEST_SORTS, q.sort.as_deref(), q.dir.as_deref(), "r.requested_at DESC, r.request_id DESC");
    let sql = format!("{watched} SELECT {REQUEST_COLS}, r.state {from} ORDER BY {order} LIMIT {} OFFSET {}", page.limit(), page.offset());
    let rows: Vec<Value> = conn.prepare(&sql)?.query_map(args, |r| Ok(RequestRow::read(r)?.json(seen.everyone)))?.collect::<Result<_, _>>()?;
    Ok(json!({ "rows": rows, "total": total, "page": page.number(), "per_page": page.limit() }))
}

pub async fn requests(State(app): State<App>, user: AuthUser, Query(q): Query<RequestsQuery>) -> ApiResult {
    let seen = Seen::of(&user, q.user_id.as_deref());
    let min_play = shortest_play(&app);
    let mut out = app.db.call(move |c| requests_page(c, &seen, &q, min_play)).await?;
    // How far along it is comes from the live queue, which is memory and not the database.
    if let Some(rows) = out["rows"].as_array_mut() {
        for row in rows {
            crate::downloads::attach_progress(&app, row);
        }
    }
    Ok(Json(out))
}

/// One title one person asked for, however many requests that took.
#[derive(Default)]
struct Wish {
    arrived: bool,
    /// By the person who asked, and by anybody.
    watched: bool,
    watched_by_anyone: bool,
    open: bool,
}

/// One person in the "who asks, who watches" list, and how many titles they asked for, got and watched.
struct Asker {
    name: String,
    user_id: Option<String>,
    requests: usize,
    arrived: usize,
    watched: usize,
}

fn median(mut v: Vec<i64>) -> Option<i64> {
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    let mid = v.len() / 2;
    Some(if v.len() % 2 == 1 { v[mid] } else { (v[mid - 1] + v[mid]) / 2 })
}

/// The figures above the list, from the same rows the list may show and no others.
fn summary(conn: &Connection, seen: &Seen, days: i64, min_play: i64) -> Result<Value> {
    let since = if days > 0 { crate::db::now() - days * 86_400 } else { 0 };
    let sql = format!(
        "{} SELECT {REQUEST_COLS}, r.state FROM (SELECT r.*, {STATE_SQL} AS state FROM requests r) r LEFT JOIN users u ON u.id = r.user_id
         LEFT JOIN w ON w.service_id = r.service_id AND w.request_id = r.request_id WHERE {} AND r.requested_at >= ?3 ORDER BY r.requested_at DESC",
        watched_cte(),
        seen.clause()
    );
    let rows: Vec<RequestRow> = conn.prepare(&sql)?.query_map(params![min_play, seen.who, since], RequestRow::read)?.collect::<Result<_, _>>()?;
    // Who asked: the Jellyfin user where there is one, else the name Seerr has.
    let asker = |r: &RequestRow| r.user_id.clone().or_else(|| r.user_name.clone()).unwrap_or_default();

    // The same film asked for in HD and in 4K is one wish: count titles per person, not rows.
    let mut titles: BTreeMap<(String, String, i64), Wish> = BTreeMap::new();
    for r in &rows {
        let t = titles.entry((asker(r), r.media_type.clone(), r.tmdb_id.unwrap_or(-r.requested_at))).or_default();
        // One deleted since arrived all the same: it keeps the day it did.
        t.arrived |= r.state == "available" || (r.state == "removed" && r.available_at.is_some());
        t.watched |= r.plays_mine > 0;
        t.watched_by_anyone |= r.plays_any > 0;
        t.open |= OPEN_STATES.contains(&r.state.as_str());
    }
    let count = |f: fn(&Wish) -> bool| titles.values().filter(|t| f(t)).count();
    let arrive: Vec<i64> = rows.iter().filter_map(RequestRow::arrived_after_s).collect();

    // Time to arrive, month by month (the month it was asked for in).
    let mut months: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let zone = crate::dates::zone();
    for r in &rows {
        if let Some(took) = r.arrived_after_s()
            && let Some(d) = crate::dates::local_date(r.requested_at, &zone)
        {
            months.entry(crate::dates::month_key(d)).or_default().push(took);
        }
    }
    let trend: Vec<Value> = months.into_iter().rev().take(12).collect::<Vec<_>>().into_iter().rev().map(|(m, v)| json!({ "month": m, "arrived": v.len(), "median_s": median(v) })).collect();

    // Arrived two weeks ago or more, and never played: by the person who asked, or (for those who may know) by anybody.
    let settled = crate::db::now() - 14 * 86_400;
    let mut listed: HashSet<(&str, i64)> = HashSet::new();
    let never: Vec<Value> = rows
        .iter()
        .filter(|r| r.state == "available" && r.available_at.is_some_and(|a| a <= settled))
        .filter(|r| if seen.everyone { r.plays_any == 0 } else { r.plays_mine == 0 })
        // One wish, one line: the same film asked for in HD and in 4K is not two disappointments.
        .filter(|r| listed.insert((r.media_type.as_str(), r.tmdb_id.unwrap_or(0))))
        .take(15)
        .map(|r| r.json(seen.everyone))
        .collect();

    let mut out = json!({
        "days": days,
        "totals": { "requests": rows.len(), "titles": titles.len(), "open": count(|t| t.open && !t.arrived), "arrived": count(|t| t.arrived), "watched": count(|t| t.arrived && t.watched) },
        "median_arrive_s": median(arrive), "trend": trend, "never_played": never,
    });
    if seen.everyone {
        out["totals"]["watched_by_anyone"] = json!(count(|t| t.arrived && t.watched_by_anyone));
    }
    // Who asks, and who watches what they asked for. Only ever for someone who may see everyone, looking at everyone.
    if seen.everyone && seen.who.is_none() {
        // Each asker's name and id: those of their newest request.
        let mut named: HashMap<String, &RequestRow> = HashMap::new();
        for r in &rows {
            named.entry(asker(r)).or_insert(r);
        }
        let mut people: BTreeMap<&str, Asker> = BTreeMap::new();
        for ((who, _, _), t) in &titles {
            let row = named.get(who);
            let e = people.entry(who.as_str()).or_insert_with(|| Asker { name: row.and_then(|r| r.user_name.clone()).unwrap_or_else(|| "Unknown".into()), user_id: row.and_then(|r| r.user_id.clone()), requests: 0, arrived: 0, watched: 0 });
            e.requests += 1;
            e.arrived += t.arrived as usize;
            e.watched += (t.arrived && t.watched) as usize;
        }
        let mut list: Vec<Asker> = people.into_values().collect();
        list.sort_by(|a, b| b.requests.cmp(&a.requests).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        out["people"] = list.into_iter().map(|a| json!({ "user_id": a.user_id, "user_name": a.name, "requests": a.requests, "arrived": a.arrived, "watched": a.watched })).collect();
    }
    Ok(out)
}

#[derive(Deserialize)]
pub struct SummaryQuery {
    days: Option<i64>,
    user_id: Option<String>,
}

pub async fn requests_summary(State(app): State<App>, user: AuthUser, Query(q): Query<SummaryQuery>) -> ApiResult {
    let seen = Seen::of(&user, q.user_id.as_deref());
    let (days, min_play) = (q.days.unwrap_or(0).clamp(0, 36_500), shortest_play(&app));
    Ok(Json(app.db.call(move |c| summary(c, &seen, days, min_play)).await?))
}

/// The one request behind a title's page, if it is the caller's to know about: their own, or anyone's with "see everyone".
pub fn request_for_item(conn: &Connection, item_id: &str, everyone: bool, caller: &str, min_play: i64) -> Result<Option<Value>> {
    let seen = Seen { everyone, who: if everyone { None } else { Some(caller.to_string()) } };
    let sql = format!(
        "{} SELECT {REQUEST_COLS}, r.state FROM (SELECT r.*, {STATE_SQL} AS state FROM requests r) r LEFT JOIN users u ON u.id = r.user_id
         LEFT JOIN w ON w.service_id = r.service_id AND w.request_id = r.request_id
         WHERE {} AND EXISTS (SELECT 1 FROM ri WHERE ri.service_id = r.service_id AND ri.request_id = r.request_id AND ri.item_id = ?3) ORDER BY r.requested_at LIMIT 1",
        watched_cte(),
        seen.clause()
    );
    Ok(conn.prepare(&sql)?.query_map(params![min_play, seen.who, item_id], |r| Ok(RequestRow::read(r)?.json(seen.everyone)))?.next().transpose()?)
}

// ---------------------------------------------------------------- what came in, over time

#[derive(Deserialize)]
pub struct HistoryQuery {
    days: Option<i64>,
}

/// Everything about the download history: how much arrived per day, what failed, and where it came from.
/// Behind `see_downloads`, like the live queue: indexer names and release titles are the same kind of thing.
pub async fn download_history(State(app): State<App>, crate::auth::DownloadsViewer(_): crate::auth::DownloadsViewer, Query(q): Query<HistoryQuery>) -> ApiResult {
    let days = q.days.unwrap_or(30).clamp(1, 3650);
    let out = app
        .db
        .call(move |c| {
            let since: i64 = c.query_row("SELECT CAST(strftime('%s', date('now', 'localtime', ?1), 'utc') AS INTEGER)", [format!("-{} days", days - 1)], |r| r.get(0))?;
            history(c, since, days)
        })
        .await?;
    Ok(Json(out))
}

fn history(c: &Connection, since: i64, days: i64) -> Result<Value> {
    // Sizes are added with TOTAL, which saturates where SUM fails ("Stats layer" 8): they are somebody else's numbers.
    let totals = crate::stats::one_json(
        c,
        "SELECT COALESCE(SUM(event = 'imported'), 0) AS imported, COALESCE(SUM(event = 'grabbed'), 0) AS grabbed, COALESCE(SUM(event = 'failed'), 0) AS failed,
                CAST(TOTAL(CASE WHEN event = 'imported' THEN size_bytes END) AS INTEGER) AS size_bytes
         FROM grabs WHERE at >= ?1",
        &[since.into()],
    )?
    .unwrap_or_default();
    // Gap-free days, like every other chart here.
    let rows = crate::stats::rows_json(
        c,
        "SELECT date(at, 'unixepoch', 'localtime') AS day, COALESCE(SUM(event = 'imported'), 0) AS imported,
                CAST(TOTAL(CASE WHEN event = 'imported' THEN size_bytes END) AS INTEGER) AS size_bytes, COALESCE(SUM(event = 'failed'), 0) AS failed
         FROM grabs WHERE at >= ?1 GROUP BY day",
        &[since.into()],
    )?;
    let found: HashMap<String, Value> = rows.into_iter().filter_map(|r| Some((r.get("day")?.as_str()?.to_string(), Value::Object(r)))).collect();
    let first: String = c.query_row("SELECT date(?1, 'unixepoch', 'localtime')", [since], |r| r.get(0))?;
    let mut daily = vec![];
    let mut day = crate::dates::day(&first).unwrap_or(crate::dates::EPOCH);
    let today: String = c.query_row("SELECT date('now', 'localtime')", [], |r| r.get(0))?;
    let last = crate::dates::day(&today).unwrap_or(crate::dates::EPOCH);
    while day <= last {
        let key = day.to_string();
        daily.push(found.get(&key).cloned().unwrap_or_else(|| json!({ "day": key, "imported": 0, "size_bytes": 0, "failed": 0 })));
        day += jiff::Span::new().days(1);
    }
    // Sonarr and Radarr name the indexer and the protocol only on the grab: an import's are its grab's.
    let of_grab = |col: &str| {
        format!("COALESCE(g.{col}, (SELECT x.{col} FROM grabs x WHERE x.service_id = g.service_id AND x.download_id = g.download_id AND x.event = 'grabbed' AND x.{col} IS NOT NULL LIMIT 1))")
    };
    let imports = format!(
        "SELECT g.size_bytes, g.quality, g.client, {} AS indexer, {} AS protocol FROM grabs g WHERE g.at >= ?1 AND g.event = 'imported'",
        of_grab("indexer"),
        of_grab("protocol")
    );
    let bucket = |expr: &str| -> Result<Vec<Value>> {
        Ok(crate::stats::rows_json(
            c,
            &format!(
                "SELECT {expr} AS name, COUNT(*) AS count, CAST(TOTAL(size_bytes) AS INTEGER) AS size_bytes FROM ({imports})
                 WHERE {expr} IS NOT NULL AND {expr} <> '' GROUP BY 1 ORDER BY count DESC, name LIMIT 12"
            ),
            &[since.into()],
        )?
        .into_iter()
        .map(Value::Object)
        .collect())
    };
    // Sonarr writes a record per episode: a season pack that failed is one failure, not one an episode.
    let failures = crate::stats::rows_json(
        c,
        &format!(
            "SELECT MAX(g.at) AS at, COALESCE(MAX(g.title), MAX(g.source)) AS title, MAX(g.source) AS source, MAX({}) AS indexer, MAX(g.media_type) AS media_type
             FROM grabs g WHERE g.at >= ?1 AND g.event = 'failed' GROUP BY g.service_id, COALESCE(g.download_id, 'h' || g.history_id) ORDER BY at DESC LIMIT 20",
            of_grab("indexer")
        ),
        &[since.into()],
    )?;
    Ok(json!({ "days": days, "totals": totals, "daily": daily,
               "indexers": bucket("indexer")?, "quality": bucket("quality")?, "clients": bucket("client")?, "protocols": bucket("protocol")?,
               "failures": failures.into_iter().map(Value::Object).collect::<Vec<_>>() }))
}

/// Is this poster one the caller could have been shown: on the calendar (which is everyone's), or on a request
/// they may see, and in either case not of a title Jellyfin hides from them (`access`)? Otherwise the proxy would let
/// anyone walk through everything Sonarr and Radarr know by counting upwards, or tell which hidden shows have dates.
pub fn poster_is_listed(conn: &Connection, service_id: i64, media_id: i64, user: &AuthUser, access: &crate::access::Access) -> Result<bool> {
    let shown = |item: Option<String>| -> Result<bool> { item.map_or(Ok(true), |id| access.may_see_item(conn, &id)) };
    let on_calendar: Vec<Option<String>> = conn
        .prepare_cached("SELECT item_id FROM upcoming WHERE service_id = ?1 AND arr_media_id = ?2")?
        .query_map(params![service_id, media_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for item in on_calendar {
        if shown(item)? {
            return Ok(true);
        }
    }
    let mine = (!user.perms.see_everyone).then(|| user.id.clone());
    let asked: Vec<Option<String>> = conn
        .prepare_cached("SELECT item_id FROM requests WHERE arr_service_id = ?1 AND arr_media_id = ?2 AND (?3 IS NULL OR user_id = ?3)")?
        .query_map(params![service_id, media_id, mine], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for item in asked {
        if shown(item)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = crate::db::test_conn();
        c.execute_batch(
            "INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'sonarr', 'Sonarr', 'http://nas:8989', 'k', 1), (2, 'sonarr', 'Sonarr anime', 'http://nas:8990', 'k', 1), (3, 'radarr', 'Radarr', 'http://nas:7878', 'k', 1), (4, 'radarr', 'Radarr 4K', 'http://nas:7879', 'k', 1);
             INSERT INTO users(id, name, is_admin, updated_at) VALUES ('1:ua', 'alice', 1, 1), ('1:ub', 'bob', 0, 1);
             INSERT INTO items(id, type, name, provider_ids, removed, updated_at) VALUES
                ('s-hd', 'Series', 'Low Orbit', '{\"Tvdb\":\"370001\",\"Imdb\":\"tt9900001\"}', 0, 1),
                ('s-4k', 'Series', 'Low Orbit', '{\"Tvdb\":\"370001\"}', 0, 1),
                ('s-gone', 'Series', 'Low Orbit', '{\"Tvdb\":\"370001\"}', 1, 1),
                ('m-1', 'Movie', 'Winterline', '{\"Tmdb\":\"990001\"}', 0, 1),
                ('e-1', 'Episode', 'Pilot', '{\"Tvdb\":\"370001\"}', 0, 1),
                ('broken', 'Series', 'Broken', 'not json', 0, 1);",
        )
        .unwrap();
        c
    }

    /// Sonarr and Radarr name the indexer and the protocol only on the grab, and Sonarr writes one record per
    /// episode: an import's indexer is its grab's, and a season pack that failed is one failure.
    #[test]
    fn the_history_names_where_imports_came_from_and_counts_a_failed_pack_once() {
        let c = conn();
        let now = crate::db::now();
        let mut n = 0;
        let mut grab = |event: &str, dl: &str, size: i64, indexer: Option<&str>, protocol: Option<&str>| {
            n += 1;
            c.execute(
                "INSERT INTO grabs(service_id, history_id, event, at, media_type, title, source, size_bytes, indexer, protocol, download_id)
                 VALUES (1, ?1, ?2, ?3, 'tv', 'Low Orbit', 'Low.Orbit.S03.1080p', ?4, ?5, ?6, ?7)",
                params![n, event, now - 3600, size, indexer, protocol, dl],
            )
            .unwrap();
        };
        for _ in 0..3 {
            grab("grabbed", "dl1", 3_300, Some("A Tracker"), Some("torrent"));
        }
        for size in [1_000, 1_100, 1_200] {
            grab("imported", "dl1", size, None, None);
        }
        for _ in 0..10 {
            grab("failed", "dl2", 5_000, None, None);
        }
        let h = history(&c, now - 86_400, 1).unwrap();
        let names = |k: &str| h[k].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["count"].as_i64().unwrap())).collect::<Vec<_>>();
        assert_eq!(names("indexers"), [("A Tracker".to_string(), 3)], "{h}");
        assert_eq!(names("protocols"), [("torrent".to_string(), 3)]);
        assert_eq!(h["failures"].as_array().unwrap().len(), 1, "one pack, one failure: {}", h["failures"]);
    }

    /// A size is somebody else's number. Two that add past what an integer holds made SQLite's `SUM` fail, and the whole
    /// history answered an error for as long as both were inside the window.
    #[test]
    fn a_history_of_impossible_sizes_still_adds_up() {
        let c = conn();
        let now = crate::db::now();
        for id in [1, 2] {
            c.execute("INSERT INTO grabs(service_id, history_id, event, at, media_type, size_bytes, indexer) VALUES (1, ?1, 'imported', ?2, 'tv', ?3, 'A Tracker')", params![id, now - 3600, i64::MAX]).unwrap();
        }
        let h = history(&c, now - 86_400, 1).unwrap_or_else(|e| panic!("the history could not be answered: {e:#}"));
        assert_eq!((&h["totals"]["imported"], &h["totals"]["size_bytes"]), (&json!(2), &json!(i64::MAX)), "as much as there can be");
        assert_eq!(h["daily"].as_array().unwrap().iter().filter_map(|d| d["size_bytes"].as_i64()).max(), Some(i64::MAX));
    }

    #[allow(clippy::too_many_arguments)]
    fn add(c: &Connection, service: i64, kind: &str, id: i64, release: &str, days_ahead: i64, tvdb: Option<i64>, tmdb: Option<i64>, has_file: bool) {
        let at = crate::db::now() + days_ahead * 86_400 + 3600;
        let day: Option<String> = (kind == "movie").then(|| c.query_row("SELECT date('now', 'localtime', ?1)", [format!("+{days_ahead} days")], |r| r.get(0)).unwrap());
        c.execute(
            "INSERT INTO upcoming(service_id, kind, external_id, release, at, day, series_title, title, season, episode, tvdb_id, tmdb_id, arr_media_id, has_file)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'A title', 2, ?3, ?8, ?9, 12, ?10)",
            params![service, kind, id, release, (kind == "episode").then_some(at), day, (kind == "episode").then_some("Low Orbit"), tvdb, tmdb, has_file],
        )
        .unwrap();
    }

    #[test]
    fn entries_for_never_carries_a_name() {
        // The feed's own reader: an entry and whether the subject follows its show; who else does is
        // not in the answer at all, so no filtering can ever forget to remove a name.
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        link(&c).unwrap();
        c.execute_batch(&format!(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s) VALUES
               ('live', '1:ua', 'alice', 'e-1', 'Pilot', 'Episode', 's-hd', {0}, {1}, 1500)", crate::db::now() - 4000, crate::db::now() - 2500)).unwrap();
        let alice = entries_for(&c, 14, "1:ua", false, &crate::access::Access::everything()).unwrap();
        assert_eq!(alice.len(), 1);
        assert!(alice[0].1, "alice played an episode lately");
        assert_eq!(alice[0].0.external_id, 5);
        let bob = entries_for(&c, 14, "1:ub", false, &crate::access::Access::everything()).unwrap();
        assert!(!bob[0].1);
        assert!(entries_for(&c, 14, "1:ub", true, &crate::access::Access::everything()).unwrap().is_empty(), "only what bob follows: nothing");
    }

    #[test]
    fn one_id_links_every_copy_in_the_library_and_nothing_that_is_gone() {
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        add(&c, 3, "movie", 7, "digital", 3, None, Some(990001), false);
        add(&c, 3, "movie", 8, "digital", 3, None, Some(123), false);
        link(&c).unwrap();
        let ext: Vec<(String, String)> = c.prepare("SELECT item_id, source FROM item_external ORDER BY 1, 2").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(ext, [("m-1".into(), "Tmdb".into()), ("s-4k".into(), "Tvdb".into()), ("s-hd".into(), "Imdb".into()), ("s-hd".into(), "Tvdb".into())], "episodes, removed items and broken JSON stay out");
        let linked: Vec<Option<String>> = c.prepare("SELECT item_id FROM upcoming ORDER BY external_id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(linked, [Some("s-4k".to_string()), Some("m-1".to_string()), None], "the lowest id, always the same one; an unknown film stays unlinked");
    }

    #[test]
    fn the_same_episode_from_two_instances_is_one_entry() {
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        add(&c, 2, "episode", 5, "air", 2, Some(370001), None, true);
        add(&c, 1, "episode", 6, "air", 9, Some(370001), None, false);
        add(&c, 3, "movie", 7, "digital", 3, None, Some(990001), false);
        add(&c, 3, "movie", 7, "physical", 40, None, Some(990001), false);
        add(&c, 1, "episode", 4, "air", -2, Some(370001), None, true);
        link(&c).unwrap();
        let week = entries(&c, 14, None).unwrap();
        assert_eq!(week.iter().map(|e| (e.kind.as_str(), e.episode, e.has_file)).collect::<Vec<_>>(), [("episode", Some(5), true), ("movie", Some(7), false), ("episode", Some(6), false)]);
        assert_eq!(entries(&c, 60, None).unwrap().len(), 4, "the physical release is further out; what aired two days ago is not upcoming");
        // A switched-off connection says nothing.
        c.execute("UPDATE services SET enabled = 0 WHERE id = 3", []).unwrap();
        assert!(entries(&c, 60, None).unwrap().iter().all(|e| e.kind == "episode"));
    }

    #[test]
    fn a_disc_date_for_a_film_that_is_already_here_is_not_listed() {
        let c = conn();
        // The same film in an HD and a 4K Radarr: only the 4K one is still waiting for it.
        add(&c, 3, "movie", 7, "physical", 5, None, Some(990001), true);
        add(&c, 4, "movie", 7, "physical", 5, None, Some(990001), false);
        add(&c, 3, "movie", 9, "physical", 6, None, Some(990002), false);
        add(&c, 3, "movie", 9, "digital", 4, None, Some(990002), true);
        link(&c).unwrap();
        let week = entries(&c, 14, None).unwrap();
        assert_eq!(
            week.iter().map(|e| (e.release.as_str(), e.tmdb_id)).collect::<Vec<_>>(),
            [("digital", Some(990002)), ("physical", Some(990002))],
            "the disc date of the film on disk is gone; the one still to come stays, and a digital day is never dropped"
        );
    }

    /// FinStats follows Jellyfin: what is coming for a title in a library Jellyfin keeps somebody out of is not on their
    /// agenda. What is not in the library yet belongs to no library, and stays.
    #[test]
    fn the_agenda_leaves_out_what_comes_for_a_title_jellyfin_hides_from_the_reader() {
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        add(&c, 3, "movie", 7, "digital", 3, None, Some(990001), false);
        add(&c, 3, "movie", 8, "digital", 4, None, Some(990099), false);
        link(&c).unwrap();
        c.execute_batch(
            "UPDATE items SET library_id = 'adult' WHERE type = 'Series';
             UPDATE items SET library_id = 'films' WHERE type = 'Movie';
             INSERT INTO users(id, name, is_admin, updated_at, access_all, access_libraries) VALUES ('kid', 'kid', 0, 0, 0, '[\"films\"]');",
        )
        .unwrap();
        let kid = crate::access::Access::of(&c, "kid", false).unwrap();
        let kinds = |a: &crate::access::Access| -> Vec<String> { upcoming_json(&c, 14, "kid", false, false, a).unwrap().iter().map(|e| e["kind"].as_str().unwrap().to_string()).collect() };
        assert_eq!(kinds(&crate::access::Access::everything()), ["episode", "movie", "movie"]);
        assert_eq!(kinds(&kid), ["movie", "movie"], "the show is in a library kept from them; a film not here yet is nobody's");
    }

    /// The calendar feed and the watchlist read the agenda here, and each had to leave out what Jellyfin hides from its
    /// reader by itself: a third reader that forgot told a hidden show's air dates.
    #[test]
    fn entries_for_leaves_out_what_access_hides() {
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        add(&c, 3, "movie", 7, "digital", 3, None, Some(990001), false);
        add(&c, 3, "movie", 8, "digital", 4, None, Some(990099), false);
        link(&c).unwrap();
        c.execute_batch(
            "UPDATE items SET library_id = 'adult' WHERE type = 'Series';
             UPDATE items SET library_id = 'films' WHERE type = 'Movie';
             INSERT INTO users(id, name, is_admin, updated_at, access_all, access_libraries) VALUES ('kid', 'kid', 0, 0, 0, '[\"films\"]');",
        )
        .unwrap();
        let kid = crate::access::Access::of(&c, "kid", false).unwrap();
        let kinds = |a: &crate::access::Access| -> Vec<String> { entries_for(&c, 14, "kid", false, a).unwrap().into_iter().map(|(e, _)| e.kind).collect() };
        assert_eq!(kinds(&crate::access::Access::everything()), ["episode", "movie", "movie"]);
        assert_eq!(kinds(&kid), ["movie", "movie"], "the show is in a library kept from them; a film not here yet is nobody's");
        assert!(kinds(&crate::access::Access::nothing()).iter().all(|k| k == "movie"), "nothing of the library, whoever forgot to say whose access it is");
    }

    #[test]
    fn an_entry_names_its_title_by_its_ids_so_a_watchlist_can_hold_one_not_here_yet() {
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        add(&c, 3, "movie", 7, "digital", 3, None, Some(990001), false);
        link(&c).unwrap();
        let list = upcoming_json(&c, 14, "1:ua", false, false, &crate::access::Access::everything()).unwrap();
        assert_eq!((list[0]["tvdb_id"].clone(), list[1]["tmdb_id"].clone(), list[1]["tvdb_id"].clone()), (json!(370001), json!(990001), Value::Null));
    }

    #[test]
    fn a_plain_user_learns_what_they_follow_and_nothing_about_anybody_else() {
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        add(&c, 3, "movie", 7, "digital", 3, None, Some(990001), false);
        link(&c).unwrap();
        let now = crate::db::now();
        // alice watches the 4K copy, bob watched the HD one last week; carol's play is from last year.
        c.execute_batch(&format!(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, started_at, ended_at, duration_s) VALUES
                ('live', '1:ua', 'alice', 'e-9', 'Episode 4', 'Episode', 's-4k', {recent}, {recent}, 1500),
                ('live', '1:ub', 'bob', 'e-8', 'Episode 3', 'Episode', 's-hd', {recent}, {recent}, 1500),
                ('live', 'uc', 'carol', 'e-8', 'Episode 3', 'Episode', 's-hd', {old}, {old}, 1500);",
            recent = now - 7 * 86_400,
            old = now - 400 * 86_400
        ))
        .unwrap();
        let admin = upcoming_json(&c, 14, "1:ua", true, false, &crate::access::Access::everything()).unwrap();
        assert_eq!((admin[0]["you_follow"].clone(), admin[0]["followers"].clone(), admin[0]["follower_names"].clone()), (json!(true), json!(2), json!(["alice", "bob"])));
        assert_eq!(admin[1]["followers"], json!(0), "nobody follows a film");

        let plain = upcoming_json(&c, 14, "1:ub", false, false, &crate::access::Access::everything()).unwrap();
        assert_eq!(plain[0]["you_follow"], json!(true));
        for e in &plain {
            assert!(e.get("followers").is_none() && e.get("follower_names").is_none(), "a count is a name on a small server: {e}");
            assert!(!e.to_string().contains("alice"));
        }
        assert_eq!(upcoming_json(&c, 14, "uc", false, true, &crate::access::Access::everything()).unwrap().len(), 0, "carol stopped watching long ago");
        assert_eq!(upcoming_json(&c, 14, "1:ub", false, true, &crate::access::Access::everything()).unwrap().len(), 1, "only what bob follows: no films");

        // The show's own page: its episodes through either copy, and never a word about people.
        let page = upcoming_for_item(&c, "s-hd").unwrap();
        assert_eq!(page.len(), 1);
        assert!(page[0].get("you_follow").is_none() && page[0].get("followers").is_none());
        assert!(upcoming_for_item(&c, "m-1").unwrap().len() == 1 && upcoming_for_item(&c, "nothing").unwrap().is_empty());
    }

    #[test]
    fn followers_are_found_through_indexes() {
        let c = conn();
        let plan: Vec<String> = c.prepare(&format!("EXPLAIN QUERY PLAN {FOLLOWERS_SQL}")).unwrap().query_map([0], |r| r.get::<_, String>(3)).unwrap().map(Result::unwrap).collect();
        let plan = plan.join(" | ");
        assert!(plan.contains("idx_item_external") || plan.contains("item_external USING"), "{plan}");
        assert!(plan.contains("idx_pb_series"), "plays must be reached by series: {plan}");
        assert!(!plan.contains("SCAN p"), "{plan}");
    }

    #[test]
    fn only_listed_posters_are_served() {
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        let bob = plain("1:ub");
        let all = crate::access::Access::everything();
        assert!(poster_is_listed(&c, 1, 12, &bob, &all).unwrap());
        assert!(!poster_is_listed(&c, 1, 13, &bob, &all).unwrap() && !poster_is_listed(&c, 2, 12, &bob, &all).unwrap());
    }

    /// A poster of a title Jellyfin hides from somebody is not theirs to see because Sonarr has a date for it: counting
    /// the services' ids upwards told which hidden shows were on the calendar.
    #[test]
    fn a_poster_of_a_title_jellyfin_hides_is_not_served() {
        let c = conn();
        add(&c, 1, "episode", 5, "air", 2, Some(370001), None, false);
        c.execute_batch(
            "INSERT INTO items(id, library_id, type, name, removed, updated_at) VALUES ('hidden', 'adult', 'Series', 'Low Orbit', 0, 1);
             UPDATE upcoming SET item_id = 'hidden';
             INSERT INTO users(id, name, is_admin, updated_at, access_all, access_libraries) VALUES ('kid', 'kid', 0, 0, 0, '[\"films\"]');",
        )
        .unwrap();
        let kid = crate::access::Access::of(&c, "kid", false).unwrap();
        assert!(!poster_is_listed(&c, 1, 12, &plain("kid"), &kid).unwrap());
        assert!(poster_is_listed(&c, 1, 12, &plain("1:ub"), &crate::access::Access::everything()).unwrap());
    }

    fn plain(id: &str) -> AuthUser {
        AuthUser { id: id.into(), name: id.into(), is_admin: false, perms: crate::auth::Perms::default(), credential: Default::default(), ip: None }
    }
    fn everyone(id: &str) -> AuthUser {
        AuthUser { id: id.into(), name: id.into(), is_admin: false, perms: crate::auth::Perms { see_everyone: true, ..Default::default() }, credential: Default::default(), ip: None }
    }

    /// alice asked for a film (HD and 4K) and season 2 of a show; bob asked for a film; someone Seerr cannot place asked for another.
    fn with_requests() -> Connection {
        let c = conn();
        let now = crate::db::now();
        c.execute_batch(&format!(
            "INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (9, 'seerr', 'Seerr', 'http://nas:5055', 'k', 1);
             INSERT INTO items(id, type, name, provider_ids, removed, updated_at) VALUES ('m-2', 'Movie', 'Glasshouse', '{{\"Tmdb\":\"370001\"}}', 0, 1);
             INSERT INTO requests(service_id, request_id, media_type, tmdb_id, tvdb_id, title, seasons, is_4k, status, media_status, requested_at, updated_at, media_added_at, jellyfin_user_id, seerr_user_name) VALUES
                (9, 1, 'movie', 990001, NULL, 'Winterline', '[]', 0, 2, 5, {t0}, {t0}, {t0} + 7200, '1:ua', 'alice'),
                (9, 2, 'movie', 990001, NULL, 'Winterline', '[]', 1, 2, 5, {t0}, {t0}, {t0} + 9000, '1:ua', 'alice'),
                (9, 3, 'tv', 370001, 370001, 'Low Orbit', '[2]', 0, 2, 5, {t0}, {t0}, {t0} + 3600, '1:ua', 'alice'),
                (9, 4, 'movie', 370001, NULL, 'Glasshouse', '[]', 0, 2, 5, {t0}, {t0}, {t0} + 600, '1:ub', 'bob'),
                (9, 5, 'movie', 555, NULL, 'Nobody Knows Who', '[]', 0, 1, 1, {t0}, {t0}, NULL, NULL, 'a stranger');
             INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, series_id, season_number, started_at, ended_at, duration_s) VALUES
                ('live', '1:ub', 'bob', 'm-1', 'Winterline', 'Movie', NULL, NULL, {t0} + 90000, {t0} + 95000, 5000),
                ('live', '1:ua', 'alice', 'e-1', 'S1 episode', 'Episode', 's-hd', 1, {t0} + 90000, {t0} + 92000, 2000),
                ('live', '1:ua', 'alice', 'e-2', 'S2 before asking', 'Episode', 's-4k', 2, {t0} - 5000, {t0} - 3000, 2000),
                ('live', '1:ua', 'alice', 'm-2', 'Glasshouse', 'Movie', NULL, NULL, {t0} + 90000, {t0} + 90030, 30);",
            t0 = now - 40 * 86_400
        ))
        .unwrap();
        link(&c).unwrap();
        c
    }

    /// A request finds its title by four ids (a film's TMDB or IMDb number, a show's TVDB or TMDB one), and the same four
    /// decide whose plays count as watching it. By each of them, the title a request leads to is one it is counted from:
    /// its page shows the request.
    #[test]
    fn the_title_a_request_links_to_is_among_those_its_plays_are_counted_from() {
        let c = conn();
        c.execute_batch(
            "INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (9, 'seerr', 'Seerr', 'http://nas:5055', 'k', 1);
             INSERT INTO items(id, type, name, provider_ids, removed, updated_at) VALUES
                ('m-i', 'Movie', 'Glasshouse', '{\"Imdb\":\"tt7700001\"}', 0, 1), ('s-t', 'Series', 'Tiny Giants', '{\"Tmdb\":\"880002\"}', 0, 1),
                ('s-m', 'Series', 'Not A Film', '{\"Tmdb\":\"990001\",\"Imdb\":\"tt7700001\"}', 0, 1), ('m-s', 'Movie', 'Not A Show', '{\"Tmdb\":\"880002\",\"Tvdb\":\"370001\"}', 0, 1);
             INSERT INTO requests(service_id, request_id, media_type, tmdb_id, tvdb_id, imdb_id, seasons, status, media_status, requested_at, updated_at, jellyfin_user_id) VALUES
                (9, 1, 'movie', 990001, NULL, NULL, '[]', 2, 5, 100, 100, '1:ua'), (9, 2, 'movie', 1, NULL, 'tt7700001', '[]', 2, 5, 100, 100, '1:ua'),
                (9, 3, 'tv', 2, 370001, NULL, '[]', 2, 5, 100, 100, '1:ua'), (9, 4, 'tv', 880002, NULL, NULL, '[]', 2, 5, 100, 100, '1:ua'),
                (9, 5, 'movie', 3, 370001, NULL, '[]', 2, 5, 100, 100, '1:ua');",
        )
        .unwrap();
        link(&c).unwrap();
        let linked: Vec<(i64, Option<String>)> = c.prepare("SELECT request_id, item_id FROM requests ORDER BY 1").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        let to = |id: &str| Some(id.to_string());
        assert_eq!(linked, [(1, to("m-1")), (2, to("m-i")), (3, to("s-4k")), (4, to("s-t")), (5, None)], "each by its own id, a film never to a show; a film is not found by a TVDB number");
        for (request, item) in linked.into_iter().filter_map(|(request, item)| Some((request, item?))) {
            let shown = request_for_item(&c, &item, true, "1:ua", 120).unwrap().unwrap_or_else(|| panic!("request {request} links to {item}, and no play of {item} would count for it"));
            assert_eq!(shown["id"], json!(format!("9:{request}")));
        }
    }

    /// A title's picture is the library's when the title is there; until then Sonarr's or Radarr's, by the connection and
    /// their own number for it; and where nobody has one, none. On the agenda and for a request alike.
    #[test]
    fn a_poster_is_the_librarys_where_the_title_is_there_and_sonarrs_or_radarrs_until_then() {
        let c = with_requests();
        add(&c, 3, "movie", 7, "digital", 3, None, Some(990001), false);
        add(&c, 3, "movie", 8, "digital", 4, None, Some(123), false);
        link(&c).unwrap();
        let agenda = upcoming_json(&c, 14, "1:ua", false, false, &crate::access::Access::everything()).unwrap();
        assert_eq!((&agenda[0]["poster"], &agenda[1]["poster"]), (&json!({ "item_id": "m-1" }), &json!({ "service_id": 3, "media_id": 12 })));

        let poster = |title: &str| {
            let all = requests_page(&c, &Seen::of(&everyone("1:ua"), None), &RequestsQuery { per_page: Some(100), ..query() }, 120).unwrap();
            all["rows"].as_array().unwrap().iter().find(|r| r["title"] == title && r["is_4k"] == false).unwrap()["poster"].clone()
        };
        assert_eq!((poster("Winterline"), poster("Nobody Knows Who")), (json!({ "item_id": "m-1" }), Value::Null));
        c.execute("UPDATE requests SET arr_service_id = 3, arr_media_id = 77", []).unwrap();
        assert_eq!((poster("Winterline"), poster("Nobody Knows Who")), (json!({ "item_id": "m-1" }), json!({ "service_id": 3, "media_id": 77 })));
        c.execute("UPDATE requests SET arr_service_id = NULL", []).unwrap();
        assert_eq!(poster("Nobody Knows Who"), Value::Null, "half an address is none");
    }

    fn query() -> RequestsQuery {
        RequestsQuery { status: None, user_id: None, q: None, sort: None, dir: None, page: None, per_page: None }
    }

    #[test]
    fn a_plain_user_sees_their_own_requests_and_not_a_trace_of_anyone_elses() {
        let c = with_requests();
        let bob = Seen::of(&plain("1:ub"), Some("ua"));
        assert_eq!(bob.who.as_deref(), Some("1:ub"), "asking about alice gets bob");
        let page = requests_page(&c, &bob, &query(), 120).unwrap();
        assert_eq!((page["total"].clone(), page["rows"][0]["title"].clone()), (json!(1), json!("Glasshouse")));
        let text = page.to_string() + &summary(&c, &bob, 0, 120).unwrap().to_string();
        for leak in ["alice", "Winterline", "Low Orbit", "a stranger", "watched_by_anyone", "plays_by_anyone", "people"] {
            assert!(!text.contains(leak), "`{leak}` reached a plain user: {text}");
        }
        assert_eq!(summary(&c, &bob, 0, 120).unwrap()["totals"]["requests"], json!(1));

        // The title's page: bob's own request is there, alice's is not, for him. For someone who may see everyone it is.
        assert_eq!(request_for_item(&c, "m-2", false, "1:ub", 120).unwrap().unwrap()["user_name"], json!("bob"));
        assert!(request_for_item(&c, "m-1", false, "1:ub", 120).unwrap().is_none(), "somebody else's request shows on a title page");
        assert_eq!(request_for_item(&c, "m-1", true, "1:ub", 120).unwrap().unwrap()["user_name"], json!("alice"));

        // A request nobody could be linked to belongs to nobody's page, and only shows where everyone does.
        let all = requests_page(&c, &Seen::of(&everyone("1:ua"), None), &query(), 120).unwrap();
        assert_eq!(all["total"], json!(5));
        assert_eq!(requests_page(&c, &Seen::of(&everyone("1:ua"), Some("ub")), &query(), 120).unwrap()["total"], json!(1));
    }

    #[test]
    fn watched_means_by_the_requester_after_asking_the_seasons_asked_for_and_more_than_a_click() {
        let c = with_requests();
        let all = requests_page(&c, &Seen::of(&everyone("1:ua"), None), &RequestsQuery { sort: Some("when".into()), per_page: Some(100), ..query() }, 120).unwrap();
        let row = |title: &str, is_4k: bool| all["rows"].as_array().unwrap().iter().find(|r| r["title"] == title && r["is_4k"] == is_4k).unwrap().clone();
        // bob watched alice's film; she did not.
        assert_eq!((row("Winterline", false)["watched"].clone(), row("Winterline", false)["watched_by_anyone"].clone()), (json!(false), json!(true)));
        // She asked for season 2: an episode of season 1 does not count, nor one of season 2 from before she asked.
        assert_eq!((row("Low Orbit", false)["watched"].clone(), row("Low Orbit", false)["plays_by_anyone"].clone()), (json!(false), json!(0)));
        // TMDB 370001 is bob's film *and* the show's TVDB number: a show's plays are not a film's. And 30 seconds is a click.
        assert_eq!((row("Glasshouse", false)["watched"].clone(), row("Glasshouse", false)["plays_by_anyone"].clone()), (json!(false), json!(0)));
        assert_eq!(row("Glasshouse", false)["arrived_after_s"], json!(600));

        let s = summary(&c, &Seen::of(&everyone("1:ua"), None), 0, 120).unwrap();
        assert_eq!(s["totals"], json!({ "requests": 5, "titles": 4, "open": 1, "arrived": 3, "watched": 0, "watched_by_anyone": 1 }), "HD and 4K of one film are one wish");
        assert_eq!(s["median_arrive_s"], json!(5400), "600, 3600, 7200 and 9000 seconds");
        assert_eq!(s["people"][0], json!({ "user_id": "1:ua", "user_name": "alice", "requests": 2, "arrived": 2, "watched": 0 }));
        let never: Vec<&str> = s["never_played"].as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap()).collect();
        assert!(never.contains(&"Low Orbit") && never.contains(&"Glasshouse") && !never.contains(&"Winterline"), "{never:?}");
        // Deleted since, it arrived all the same, as the recap counts it; it is not listed as waiting to be watched.
        c.execute("UPDATE requests SET media_status = 7 WHERE title = 'Glasshouse'", []).unwrap();
        let s = summary(&c, &Seen::of(&everyone("1:ua"), None), 0, 120).unwrap();
        assert_eq!((&s["totals"]["arrived"], &s["totals"]["open"]), (&json!(3), &json!(1)));
        assert!(s["never_played"].as_array().unwrap().iter().all(|r| r["title"] != "Glasshouse"));
        // Sorting only by known columns; anything else falls back to newest first.
        assert!(requests_page(&c, &Seen::of(&everyone("1:ua"), None), &RequestsQuery { sort: Some("r.secret; DROP TABLE requests".into()), ..query() }, 120).is_ok());
        assert_eq!(requests_page(&c, &Seen::of(&everyone("1:ua"), None), &RequestsQuery { status: Some("open".into()), ..query() }, 120).unwrap()["total"], json!(1));
        let of = |status: &str| requests_page(&c, &Seen::of(&everyone("1:ua"), None), &RequestsQuery { status: Some(status.into()), ..query() }, 120).unwrap()["total"].clone();
        assert_eq!((REQUEST_STATUSES.map(of), of("anything else")), ([json!(1), json!(3), json!(1)], json!(5)), "the words offered are the words read");
    }

    /// A request reads the same wherever it is listed: on the page, on its title's page and under "never played", key for
    /// key, and what anybody else played of it is in the row only for somebody who may see everyone.
    #[test]
    fn a_request_reads_the_same_in_the_list_and_in_the_summary() {
        let c = with_requests();
        let t0: i64 = c.query_row("SELECT requested_at FROM requests WHERE request_id = 4", [], |r| r.get(0)).unwrap();
        let glasshouse = json!({
            "id": "9:4", "media_type": "movie", "title": "Glasshouse", "year": null, "tmdb_id": 370001, "tvdb_id": null, "seasons": [], "is_4k": false,
            "state": "available", "requested_at": t0, "available_at": t0 + 600, "arrived_after_s": 600, "user_id": "1:ub", "user_name": "bob", "has_image": false,
            "item_id": "m-2", "poster": { "item_id": "m-2" }, "watched": false, "plays": 0, "first_play_at": null,
        });
        let with_everyone = { let mut row = glasshouse.clone(); row["watched_by_anyone"] = json!(false); row["plays_by_anyone"] = json!(0); row };
        for (seen, row) in [(Seen::of(&plain("1:ub"), None), &glasshouse), (Seen::of(&everyone("1:ua"), Some("ub")), &with_everyone)] {
            assert_eq!(&requests_page(&c, &seen, &query(), 120).unwrap()["rows"][0], row);
            assert_eq!(&summary(&c, &seen, 0, 120).unwrap()["never_played"], &json!([row]));
            assert_eq!(request_for_item(&c, "m-2", seen.everyone, "1:ub", 120).unwrap().as_ref(), Some(row));
        }
        // The figures above the list, whole: for one person, and who asks and who watches for everybody.
        assert_eq!(
            summary(&c, &Seen::of(&plain("1:ub"), None), 0, 120).unwrap(),
            json!({ "days": 0, "totals": { "requests": 1, "titles": 1, "open": 0, "arrived": 1, "watched": 0 }, "median_arrive_s": 600,
                    "trend": [{ "month": crate::dates::month_key(crate::dates::local_date(t0, &crate::dates::zone()).unwrap()), "arrived": 1, "median_s": 600 }], "never_played": [glasshouse] })
        );
        let all = summary(&c, &Seen::of(&everyone("1:ua"), None), 0, 120).unwrap();
        assert_eq!(all["people"], json!([
            { "user_id": "1:ua", "user_name": "alice", "requests": 2, "arrived": 2, "watched": 0 },
            { "user_id": null, "user_name": "a stranger", "requests": 1, "arrived": 0, "watched": 0 },
            { "user_id": "1:ub", "user_name": "bob", "requests": 1, "arrived": 1, "watched": 0 },
        ]), "most requests first, then by name");
        let mut never: Vec<(&str, &Value)> = all["never_played"].as_array().unwrap().iter().map(|r| (r["title"].as_str().unwrap(), &r["watched_by_anyone"])).collect();
        never.sort_by_key(|(title, _)| *title);
        assert_eq!(never, [("Glasshouse", &json!(false)), ("Low Orbit", &json!(false))], "one line a title, and not the film bob watched for alice");
    }

    #[test]
    fn a_poster_is_served_to_whoever_may_see_the_request_it_belongs_to() {
        let c = with_requests();
        c.execute("UPDATE requests SET arr_service_id = 3, arr_media_id = 77 WHERE request_id = 1", []).unwrap();
        let all = crate::access::Access::everything();
        assert!(poster_is_listed(&c, 3, 77, &plain("1:ua"), &all).unwrap() && poster_is_listed(&c, 3, 77, &everyone("1:ub"), &all).unwrap());
        assert!(!poster_is_listed(&c, 3, 77, &plain("1:ub"), &all).unwrap(), "bob would learn what alice asked for");
    }
}
