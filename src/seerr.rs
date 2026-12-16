//! Seerr (the merged Overseerr / Jellyseerr): who asked for what, and how it is going.
//!
//! Field names and numbers are Seerr's own (`server/entity/*.ts`; its API description leaves several out).
//! A request carries ids and no title: the title comes from the library when the thing is there, from
//! Sonarr or Radarr when they have it, and only then from Seerr's `/movie/{id}` or `/tv/{id}`, once.
//!
//! **Reading.** A pass begins by asking for a single row, newest-modified first: if that one `updatedAt` is no
//! newer than the cursor, nothing has been created or changed and the pass is over: about a kilobyte, rather
//! than the page of fifty a listing costs. When something has changed, the listing is read newest-modified first
//! and stops a little past the newest change already known (`OVERLAP_S`, measured on Seerr's clock, so ours does
//! not matter). That alone would miss a request whose *media* became available, because that does not always touch
//! the request. So every request FinStats believes to be open is looked at again (the ones a fresh
//! "pending/processing" listing returns anyway, the rest one by one), but only while something *is* open, and at
//! most every `OPEN_EVERY_S`: a title that has arrived is news within the quarter hour, not within the minute.
//! Once a day everything is listed, and only if that listing was complete does a request that is no longer there
//! get its `removed_at`.
//!
//! **Who.** A Seerr user is the Jellyfin user whose id Seerr reports (`jellyfinUserId`), failing that the one
//! with that Jellyfin user name. Never the display name or e-mail: those are typed by the person, and a
//! name of one's own choosing must not put requests on somebody else's page.

use std::collections::HashSet;

use anyhow::Result;
use serde_json::Value;

use crate::db::rusqlite::{Connection, params};
use crate::db::{self, norm_id};
use crate::i18n::t;
use crate::services::{self, Kind, Service, setting_i64, text};
use crate::state::App;

const PAGE: usize = 50;
/// What the listing of *what changed* asks for. It stops at the cursor, so a page of fifty is almost all rows the
/// pass is going to throw away: one request was made, not fifty.
const SMALL_PAGE: usize = 10;
/// A first read or a full listing stops here: 10,000 requests.
const MAX_PAGES: usize = 200;
/// One page of requests is a few hundred kilobytes; a page is read within this, not within what a whole library may be.
const PAGE_LIMITS: services::Limits = services::Limits { bytes: 8 << 20, items: 1_000, nodes: 500_000 };
/// More seasons than any show has, and more requests than any Seerr: what is past them is not kept.
const SEASONS_MAX: usize = 500;
const HELD_MAX: usize = 100_000;
const OVERLAP_S: i64 = 600;
const FULL_EVERY_S: i64 = 86_400;
/// How often the requests that are still on their way are looked at again.
const OPEN_EVERY_S: i64 = 900;
/// Open requests that the listings did not return are asked for one by one, this many per pass.
const RECHECK_MAX: usize = 60;
/// Titles looked up per pass, and how long one rests before FinStats looks again.
///
/// A request that is still moving is worth another look soon: Seerr creates it before Sonarr or Radarr have
/// been told about it, so the first look often finds nothing through no fault of anyone's. One that is
/// settled (declined, failed, or here) is not going to turn up in an Arr app now.
const LOOKUPS_PER_PASS: usize = 30;
const LOOKUP_REST_S: i64 = 30 * 60;
const LOOKUP_REST_SETTLED_S: i64 = 24 * 3600;

/// Is what was asked for here? About the row `$of` names, in Seerr's numbers (`server/constants/media.ts`). The media's
/// status is about the whole film or show (4 partly available, 5 available), so for a request for some seasons it waits
/// for every season there is. The request's own 5, "completed", is about the seasons asked for. It came later: Overseerr's
/// 1.x and Jellyseerr's up to 2.0 stop at 4.
macro_rules! arrived_sql {
    ($of:literal) => {
        concat!("(", $of, ".media_status = 5 OR (", $of, ".status = 5 AND ", $of, ".media_status = 4))")
    };
}
pub(crate) use arrived_sql;

/// Was here and is not, about the row `$of` names: the media is deleted or blocklisted (6 and 7, in either order by version),
/// or the request was completed and the title is not here now. An older Seerr says neither.
macro_rules! gone_sql {
    ($of:literal) => {
        concat!("(", $of, ".media_status >= 6 OR (", $of, ".status = 5 AND ", $of, ".media_status < 4))")
    };
}
pub(crate) use gone_sql;

/// Still on its way, about the row `$of` names: neither declined (3) nor failed (4), not here, and not gone, unless it has
/// been asked for again and waits for an answer (1) or part of it is here (4). The one statement of it in Seerr's numbers:
/// it is what `pipeline::STATE_SQL` calls by one of `pipeline::OPEN_STATES`, and a test holds the two together. Whether
/// Seerr still has the request (`removed_at`) is the caller's to ask.
macro_rules! open_sql {
    ($of:literal) => {
        concat!("(", $of, ".status NOT IN (3, 4) AND NOT ", $crate::seerr::arrived_sql!($of), " AND (", $of, ".media_status = 4 OR ", $of, ".status = 1 OR NOT ", $crate::seerr::gone_sql!($of), "))")
    };
}
pub(crate) use open_sql;

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: i64,
    pub media_type: String,
    pub tmdb_id: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    pub seasons: Vec<i64>,
    pub is_4k: bool,
    pub status: i64,
    pub media_status: i64,
    pub requested_at: i64,
    pub updated_at: i64,
    pub media_added_at: Option<i64>,
    pub seerr_user_id: Option<i64>,
    pub seerr_user_name: Option<String>,
    pub jellyfin_user_id: Option<String>,
    pub jellyfin_username: Option<String>,
    pub jellyfin_media_id: Option<String>,
}

/// One element of `results`. A 4K request is about the 4K copy: its state and its Jellyfin item are the `…4k` ones.
pub fn parse(v: &Value) -> Option<Request> {
    let media = &v["media"];
    let is_4k = v["is4k"].as_bool().unwrap_or(false);
    let pick = |plain: &str, uhd: &str| if is_4k && !media[uhd].is_null() { &media[uhd] } else { &media[plain] };
    let who = &v["requestedBy"];
    let media_type = match v["type"].as_str().or_else(|| media["mediaType"].as_str())? {
        "movie" => "movie",
        "tv" => "tv",
        _ => return None,
    };
    let mut seasons: Vec<i64> = v["seasons"].as_array().map(|a| a.iter().filter_map(|s| s["seasonNumber"].as_i64()).collect()).unwrap_or_default();
    seasons.sort_unstable();
    seasons.dedup();
    seasons.truncate(SEASONS_MAX);
    Some(Request {
        id: services::id(&v["id"])?,
        media_type: media_type.to_string(),
        tmdb_id: services::id(&media["tmdbId"]),
        tvdb_id: services::id(&media["tvdbId"]),
        imdb_id: text(&media["imdbId"]),
        seasons,
        is_4k,
        status: v["status"].as_i64()?,
        media_status: pick("status", "status4k").as_i64().unwrap_or(1),
        requested_at: v["createdAt"].as_str().and_then(db::parse_ts)?,
        updated_at: v["updatedAt"].as_str().and_then(db::parse_ts).or_else(|| v["createdAt"].as_str().and_then(db::parse_ts))?,
        media_added_at: media["mediaAddedAt"].as_str().and_then(db::parse_ts),
        seerr_user_id: services::id(&who["id"]),
        seerr_user_name: text(&who["displayName"]).or_else(|| text(&who["jellyfinUsername"])).or_else(|| text(&who["username"])),
        jellyfin_user_id: text(&who["jellyfinUserId"]).map(|s| norm_id(&s)).filter(|s| s.len() == 32),
        jellyfin_username: text(&who["jellyfinUsername"]),
        jellyfin_media_id: text(pick("jellyfinMediaId", "jellyfinMediaId4k")).map(|s| norm_id(&s)).filter(|s| s.len() == 32),
    })
}

/// When it arrived, from the best witness there is: Seerr's own note, else the file in the library, else the
/// moment FinStats first saw it become available (Seerr's last change to it, when it was available the first time it was read). Never before it was asked for (an "arrived after −3 days" helps nobody):
/// something that was already there when it was requested arrived at once.
///
/// For a show Seerr's note is the day the *series* came into the library, also when a season arrives years later. So a
/// show's witness is the first episode of a season asked for, and the note counts only for a series newer than the request.
pub fn available_at(a: &Arrival) -> Option<i64> {
    if !a.arrived {
        return None;
    }
    let witness = match a.show {
        false => a.media_added_at.or(a.item_added_at).or(a.seen_available_at),
        true => a.item_added_at.or(a.media_added_at.filter(|at| *at >= a.requested_at)).or(a.seen_available_at),
    };
    witness.map(|t| t.max(a.requested_at))
}

/// What `available_at` is worked out from, for one request.
pub struct Arrival {
    pub requested_at: i64,
    /// A show, whose witness is an episode; not a film.
    pub show: bool,
    /// Whether Seerr calls it here (`arrived_sql`).
    pub arrived: bool,
    /// Seerr's own note of when it was added.
    pub media_added_at: Option<i64>,
    /// When its file came into the library; for a show, the first episode of a season asked for.
    pub item_added_at: Option<i64>,
    /// When FinStats first saw it available.
    pub seen_available_at: Option<i64>,
}

/// Newest-modified first: once a request is older than what was known last time (less an overlap), the rest is too.
pub fn past_the_cursor(updated_at: i64, cursor: Option<i64>) -> bool {
    cursor.is_some_and(|c| updated_at < c - OVERLAP_S)
}

/// Has anything been created or changed since the last pass? `newest` is the one `updatedAt` the probe read.
/// No requests at all is not "something changed": the last one may have been deleted, but only a whole listing
/// may say that, and that is the daily listing's business rather than this pass's.
pub fn anything_changed(newest: Option<i64>, cursor: Option<i64>) -> bool {
    match (newest, cursor) {
        (Some(newest), Some(cursor)) => newest > cursor,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// Is it time to look at what is still on its way? Only while FinStats knows of something open: a request that
/// has just been made reaches it through the listing above, because making one does touch `updatedAt`.
pub fn recheck_open(now: i64, open: usize, open_at: Option<i64>) -> bool {
    open > 0 && now - open_at.unwrap_or(0) >= OPEN_EVERY_S
}

// ---------------------------------------------------------------- reading

struct Listing {
    rows: Vec<Request>,
    /// Every page answered, and as many results came as Seerr said there were.
    complete: bool,
}

/// One page of `/api/v1/request`, newest-modified first.
async fn page(app: &App, svc: &Service, filter: &str, take: usize, skip: usize) -> Result<(Vec<Value>, Option<u64>)> {
    let query = [("take", take.to_string()), ("skip", skip.to_string()), ("filter", filter.to_string()), ("sort", "modified".to_string()), ("sortDirection", "desc".to_string())];
    let mut body = services::get_json_within(app, svc, "/api/v1/request", &query, PAGE_LIMITS).await?;
    let total = body["pageInfo"]["results"].as_u64();
    let Some(results) = body.get_mut("results").and_then(Value::as_array_mut) else { return Err(services::words("server.seerr.not_requests", vec![("url", svc.url.clone())])) };
    Ok((std::mem::take(results), total))
}

/// The one question every pass starts with: when was anything last touched? One row, so the answer costs about a
/// kilobyte. Read straight out of the JSON rather than through `parse`, because a row this pass may not understand
/// (a kind of request FinStats has no word for) still says that *something* moved.
async fn newest_change(app: &App, svc: &Service) -> Result<Option<i64>> {
    let (results, _) = page(app, svc, "all", 1, 0).await?;
    Ok(results.first().and_then(|v| v["updatedAt"].as_str().or_else(|| v["createdAt"].as_str())).and_then(db::parse_ts))
}

/// One page's requests as FinStats reads them, and whether it read every one: a row it cannot read is still a request
/// Seerr has, so a listing that held one is not whole and may not say that anything is gone. Nor is one of more rows than
/// the `take` that were asked for, which is as many as are read.
fn read_page(results: &[Value], take: usize) -> (Vec<Request>, bool) {
    let rows: Vec<Request> = results.iter().take(take).filter_map(parse).collect();
    let whole = rows.len() == results.len();
    (rows, whole)
}

async fn list(app: &App, svc: &Service, filter: &str, stop_at: Option<i64>, take: usize) -> Result<Listing> {
    let mut rows = vec![];
    let mut total = None;
    let mut understood = true;
    for page_no in 0..MAX_PAGES {
        let (results, count) = page(app, svc, filter, take, page_no * take).await?;
        total = count.or(total);
        let got = results.len();
        let mut reached = false;
        let (read, whole) = read_page(&results, take);
        understood &= whole;
        for r in read {
            reached |= past_the_cursor(r.updated_at, stop_at);
            rows.push(r);
        }
        if got < take || reached {
            let complete = understood && !reached && total.is_none_or(|t| t as usize == (page_no * take + got));
            return Ok(Listing { rows, complete });
        }
    }
    Ok(Listing { rows, complete: false })
}

fn store(conn: &Connection, service_id: i64, r: &Request, now: i64) -> Result<()> {
    conn.prepare_cached(concat!(
        "INSERT INTO requests(service_id, request_id, media_type, tmdb_id, tvdb_id, imdb_id, seasons, is_4k, status, media_status, requested_at, updated_at, media_added_at,
                              seen_available_at, seerr_user_id, seerr_user_name, jellyfin_user_id, jellyfin_username, jellyfin_media_id)
         -- Already available the first time it is read: it became so some time before, not now. Seerr's own
         -- last change to it is the latest that can have been, and on a first read of Seerr that is history.
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, CASE WHEN ?10 = 5 OR (?9 = 5 AND ?10 = 4) THEN ?12 END, ?15, ?16, ?17, ?18, ?19)
         ON CONFLICT(service_id, request_id) DO UPDATE SET
            media_type = excluded.media_type, tmdb_id = excluded.tmdb_id, tvdb_id = excluded.tvdb_id, imdb_id = excluded.imdb_id, seasons = excluded.seasons, is_4k = excluded.is_4k,
            status = excluded.status, media_status = excluded.media_status, requested_at = excluded.requested_at, updated_at = excluded.updated_at, media_added_at = excluded.media_added_at,
            -- the first time it is seen available, and only then. A row that already said so before FinStats could read it
            -- (\"completed\" once meant nothing to it) arrived some time before: history, as on a first read.
            seen_available_at = CASE WHEN ", arrived_sql!("excluded"), " THEN COALESCE(requests.seen_available_at, CASE WHEN ", arrived_sql!("requests"), " THEN excluded.updated_at ELSE ?14 END)
                                     -- it did arrive: that it has been deleted since does not change when
                                     WHEN ", gone_sql!("excluded"), " THEN requests.seen_available_at END,
            seerr_user_id = excluded.seerr_user_id, seerr_user_name = excluded.seerr_user_name, jellyfin_user_id = excluded.jellyfin_user_id,
            jellyfin_username = excluded.jellyfin_username, jellyfin_media_id = excluded.jellyfin_media_id, removed_at = NULL",
    ))?
    .execute(params![
        service_id, r.id, r.media_type, r.tmdb_id, r.tvdb_id, r.imdb_id, serde_json::to_string(&r.seasons)?, r.is_4k, r.status, r.media_status, r.requested_at, r.updated_at, r.media_added_at,
        now, r.seerr_user_id, r.seerr_user_name, r.jellyfin_user_id, r.jellyfin_username, r.jellyfin_media_id
    ])?;
    Ok(())
}

/// Write what was read, and answer how many were written: no new one past `most` held for this Seerr.
fn store_all(conn: &Connection, sid: i64, rows: &[Request], now: i64, most: usize) -> Result<usize> {
    let mut held = conn.query_row("SELECT COUNT(*) FROM requests WHERE service_id = ?1", [sid], |r| r.get::<_, i64>(0))? as usize;
    let mut known = conn.prepare_cached("SELECT 1 FROM requests WHERE service_id = ?1 AND request_id = ?2")?;
    let mut written = 0;
    for r in rows {
        let new = !known.exists(params![sid, r.id])?;
        if new && held >= most {
            continue;
        }
        store(conn, sid, r, now)?;
        held += usize::from(new);
        written += 1;
    }
    Ok(written)
}

/// The day's full listing is done. Only one that was `whole` may say that what it did not name is gone; either way the
/// next is a day away. Answers how many are gone.
fn after_full(conn: &Connection, sid: i64, listed: &HashSet<i64>, whole: bool, now: i64) -> Result<usize> {
    let mut removed = 0;
    if whole {
        let ids: Vec<i64> = conn.prepare("SELECT request_id FROM requests WHERE service_id = ?1 AND removed_at IS NULL")?.query_map([sid], |r| r.get(0))?.collect::<Result<_, _>>()?;
        for id in ids.into_iter().filter(|id| !listed.contains(id)) {
            removed += conn.execute("UPDATE requests SET removed_at = ?1 WHERE service_id = ?2 AND request_id = ?3", params![now, sid, id])?;
        }
    }
    db::set_setting(conn, &format!("service:{sid}:requests_full_at"), &now.to_string())?;
    Ok(removed)
}

/// The newest change already known, on Seerr's clock. One kept in the future (a request dated ahead) is passed over for the
/// newest that is not (`services::cursor`), or nothing asked for since would be read until the day's full listing.
fn known_up_to(conn: &Connection, sid: i64, key: &str, now: i64) -> Result<Option<i64>> {
    services::cursor(conn, key, now, "SELECT MAX(updated_at) FROM requests WHERE service_id = ?1 AND updated_at <= ?2", sid)
}

/// The ids a request finds its title in the library by, best first: (what Seerr calls the kind, the library's type for it,
/// whose id, the request's own value for it as `item_external` holds one, with `{r}` for the row). A film by its TMDB
/// number, else its IMDb one; a show by its TVDB number, else its TMDB one. Where a click on a request leads (`link`) and
/// whose plays count as watching it (`pipeline::watched_cte`) are both built from this list, so neither knows a match the
/// other does not.
pub(crate) const REQUEST_MATCHES: [(&str, &str, &str, &str); 4] = [
    ("movie", "Movie", "Tmdb", "CAST({r}.tmdb_id AS TEXT)"),
    ("movie", "Movie", "Imdb", "{r}.imdb_id"),
    ("tv", "Series", "Tvdb", "CAST({r}.tvdb_id AS TEXT)"),
    ("tv", "Series", "Tmdb", "CAST({r}.tmdb_id AS TEXT)"),
];

/// Whose request, which title, and when it arrived: everything that is derived, for every request. Cheap, and
/// run again after each read of Seerr and of the library, so that nothing depends on the order things happened in.
pub fn link(conn: &Connection) -> Result<()> {
    let by_id: Vec<String> = REQUEST_MATCHES
        .iter()
        .map(|(media_type, item_type, source, value)| {
            let value = value.replace("{r}", "requests");
            format!("(SELECT MIN(x.item_id) FROM item_external x JOIN items i ON i.id = x.item_id AND i.type = '{item_type}' WHERE requests.media_type = '{media_type}' AND x.source = '{source}' AND x.value = {value})")
        })
        .collect();
    // The Jellyfin user: by the id Seerr gives, else by exactly one user of that Jellyfin name.
    conn.execute_batch(&format!(
        "UPDATE requests SET user_id = COALESCE(
            (SELECT u.id FROM users u WHERE u.id = requests.jellyfin_user_id),
            (SELECT CASE WHEN COUNT(*) = 1 THEN MIN(u.id) END FROM users u WHERE requests.jellyfin_username IS NOT NULL AND u.name = requests.jellyfin_username COLLATE NOCASE));
         -- The title in the library: the item Seerr names, else by id (the lowest of several copies, always the same one).
         UPDATE requests SET item_id = COALESCE(
            (SELECT i.id FROM items i WHERE i.id = requests.jellyfin_media_id AND i.removed = 0),
            {});
         -- A title that is in the library is called what the library calls it.
         UPDATE requests SET title = (SELECT i.name FROM items i WHERE i.id = requests.item_id), year = COALESCE((SELECT i.production_year FROM items i WHERE i.id = requests.item_id), year)
         WHERE item_id IS NOT NULL AND EXISTS (SELECT 1 FROM items i WHERE i.id = requests.item_id);",
        by_id.join(",\n            ")
    ))?;
    // When it arrived. For a show: when the first episode of a requested season was added.
    let rows: Vec<(i64, i64, Arrival)> = conn
        .prepare(concat!(
            "SELECT r.service_id, r.request_id, r.requested_at, r.media_type = 'tv' AS show, ", arrived_sql!("r"), " AS arrived, r.media_added_at, r.seen_available_at,
                    CASE r.media_type
                      WHEN 'movie' THEN (SELECT MIN(i.date_created) FROM items i WHERE i.id = r.item_id)
                      ELSE (SELECT MIN(e.date_created) FROM items e WHERE e.series_id = r.item_id AND e.type = 'Episode' AND e.removed = 0
                              AND (r.seasons = '[]' OR e.parent_index_number IN (SELECT value FROM json_each(r.seasons))))
                    END AS item_added_at
             FROM requests r
             -- What is gone keeps the day it arrived.
             WHERE NOT ", gone_sql!("r")
        ))?
        .query_map([], |r| {
            let arrival = Arrival {
                requested_at: r.get("requested_at")?, show: r.get("show")?, arrived: r.get("arrived")?,
                media_added_at: r.get("media_added_at")?, item_added_at: r.get("item_added_at")?, seen_available_at: r.get("seen_available_at")?,
            };
            Ok((r.get("service_id")?, r.get("request_id")?, arrival))
        })?
        .collect::<Result<_, _>>()?;
    let mut stmt = conn.prepare_cached("UPDATE requests SET available_at = ?1 WHERE service_id = ?2 AND request_id = ?3 AND available_at IS NOT ?1")?;
    for (service_id, request_id, arrival) in rows {
        stmt.execute(params![available_at(&arrival), service_id, request_id])?;
    }
    Ok(())
}

/// What is still on its way, newest change first, and how many there are, which is what decides whether this
/// pass asks Seerr about open requests at all.
fn open_requests(conn: &Connection, sid: i64) -> Result<Vec<i64>> {
    Ok(conn
        .prepare(concat!("SELECT r.request_id FROM requests r WHERE r.service_id = ?1 AND r.removed_at IS NULL AND ", open_sql!("r"), " ORDER BY r.updated_at DESC"))?
        .query_map([sid], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

async fn read(app: &App, svc: &Service) -> Result<(usize, usize)> {
    let sid = svc.id;
    let (ck, fk, ok) = (format!("service:{sid}:requests_cursor"), format!("service:{sid}:requests_full_at"), format!("service:{sid}:requests_open_at"));
    let now = db::now();
    let (cursor, full_at, open_at, mut open) = app.db.call(move |c| Ok((known_up_to(c, sid, &ck, now)?, setting_i64(c, &fk)?, setting_i64(c, &ok)?, open_requests(c, sid)?))).await?;
    let full = cursor.is_none() || now - full_at.unwrap_or(0) >= FULL_EVERY_S;
    // One row tells a quiet pass that it is already done. A full listing is going to read everything anyway.
    let changed = full || anything_changed(newest_change(app, svc).await?, cursor);
    let recheck = !full && recheck_open(now, open.len(), open_at);
    if !changed && !recheck {
        return Ok((0, 0));
    }

    let mut listing = if changed { list(app, svc, "all", if full { None } else { cursor }, if full { PAGE } else { SMALL_PAGE }).await? } else { Listing { rows: vec![], complete: false } };
    let whole = listing.complete;
    let mut seen: HashSet<i64> = listing.rows.iter().map(|r| r.id).collect();
    if recheck {
        // What is open changes without the request noticing: read those listings whole.
        for filter in ["pending", "processing"] {
            // A whole listing is read to its end, so a full page costs nothing extra: `take` is a limit, not a padding.
            for r in list(app, svc, filter, None, PAGE).await?.rows {
                if seen.insert(r.id) {
                    listing.rows.push(r);
                }
            }
        }
        // And what FinStats believes to be open, but no listing returned, is asked for by name.
        open.retain(|id| !seen.contains(id));
        for id in open.into_iter().take(RECHECK_MAX) {
            if let Ok(v) = services::get_json(app, svc, &format!("/api/v1/request/{id}"), &[]).await
                && let Some(r) = parse(&v)
            {
                seen.insert(r.id);
                listing.rows.push(r);
            }
        }
    }

    let count = listing.rows.len();
    let pass = Pass { rows: listing.rows, listed: seen, full, whole, recheck, cursor, now };
    let url = svc.url.clone();
    let removed = app
        .db
        .call(move |c| {
            let tx = c.transaction()?;
            let removed = keep(&tx, sid, &url, &pass)?;
            tx.commit()?;
            Ok(removed)
        })
        .await?;
    Ok(removed.map_or((0, 0), |gone| (count, gone)))
}

/// What one pass read.
struct Pass {
    rows: Vec<Request>,
    /// The ids Seerr named in it.
    listed: HashSet<i64>,
    /// The day's full listing, and whether it was whole.
    full: bool,
    whole: bool,
    recheck: bool,
    cursor: Option<i64>,
    now: i64,
}

/// Write a pass down and answer how many requests are gone, or `None` when the connection has been moved since it was
/// read at `url`: the new instance's requests carry the same numbers and are other requests.
fn keep(conn: &Connection, sid: i64, url: &str, pass: &Pass) -> Result<Option<usize>> {
    if !services::still_at(conn, sid, url)? {
        return Ok(None);
    }
    store_all(conn, sid, &pass.rows, pass.now, HELD_MAX)?;
    let removed = if pass.full { after_full(conn, sid, &pass.listed, pass.whole, pass.now)? } else { 0 };
    if let Some(n) = services::read_up_to(pass.rows.iter().map(|r| r.updated_at), pass.now).max(pass.cursor) {
        db::set_setting(conn, &format!("service:{sid}:requests_cursor"), &n.to_string())?;
    }
    if pass.recheck {
        db::set_setting(conn, &format!("service:{sid}:requests_open_at"), &pass.now.to_string())?;
    }
    crate::pipeline::link(conn)?;
    Ok(Some(removed))
}

/// Titles for requests that are not in the library: Sonarr or Radarr first (they also have the poster), then Seerr.
async fn name_the_unnamed(app: &App, seerr: &Service) -> Result<usize> {
    let sid = seerr.id;
    let now = db::now();
    let todo: Vec<(i64, String, Option<i64>, Option<i64>)> = app
        .db
        .call(move |c| {
            Ok(c.prepare(concat!(
                "SELECT r.request_id, r.media_type, r.tmdb_id, r.tvdb_id FROM requests r
                 WHERE r.service_id = ?1 AND r.removed_at IS NULL AND r.item_id IS NULL AND (r.title IS NULL OR r.arr_media_id IS NULL)
                   AND COALESCE(r.looked_up_at, 0) < (CASE WHEN ", open_sql!("r"), " THEN ?3 ELSE ?2 END)
                 ORDER BY r.requested_at DESC LIMIT ?4",
            ))?
            .query_map(params![sid, now - LOOKUP_REST_SETTLED_S, now - LOOKUP_REST_S, LOOKUPS_PER_PASS as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?)
        })
        .await?;
    let mut named = 0;
    // The kinds of title (film, show) nobody could be asked about in this pass.
    let mut unasked: Vec<String> = vec![];
    for (request_id, media_type, tmdb, tvdb) in todo {
        // Could not ask: leave the row exactly as it was, so the next pass tries again in a few minutes
        // instead of writing off the title until tomorrow. And whoever could not be asked about one film is not
        // asked about the next thirty, each waiting out the same timeout.
        if unasked.contains(&media_type) {
            continue;
        }
        let found = match crate::arr::find(app, &media_type, tmdb, tvdb).await {
            Ok(found) => found,
            Err(e) => {
                tracing::debug!("looking up a title: {e:#}");
                unasked.push(media_type);
                continue;
            }
        };
        let (mut title, mut year) = (found.as_ref().map(|f| f.title.clone()), found.as_ref().and_then(|f| f.year));
        if title.is_none()
            && let Some(tmdb) = tmdb
            && let Ok(v) = services::get_json(app, seerr, &format!("/api/v1/{}/{tmdb}", if media_type == "movie" { "movie" } else { "tv" }), &[]).await
        {
            title = text(&v["title"]).or_else(|| text(&v["name"]));
            year = v["releaseDate"].as_str().or_else(|| v["firstAirDate"].as_str()).and_then(|d| d.get(..4)?.parse().ok());
        }
        named += title.is_some() as usize;
        let arr = found.map(|f| (f.service_id, f.media_id));
        app.db
            .call(move |c| {
                Ok(c.execute(
                    "UPDATE requests SET title = COALESCE(?1, title), year = COALESCE(?2, year), arr_service_id = COALESCE(?3, arr_service_id), arr_media_id = COALESCE(?4, arr_media_id), looked_up_at = ?5
                     WHERE service_id = ?6 AND request_id = ?7",
                    params![title, year, arr.map(|a| a.0), arr.map(|a| a.1), now, sid, request_id],
                )?)
            })
            .await?;
    }
    Ok(named)
}

pub async fn sync_requests(app: &App) -> Result<String> {
    const ROUND: services::Round = services::Round { task: "sync_requests", reading: "server.seerr.reading", no_answer: "server.seerr.no_answer", what: "requests", counted: false };
    let list = services::enabled(app, |k| k == Kind::Seerr);
    if list.is_empty() {
        return Ok(t("server.seerr.none", &[]));
    }
    let outcome = services::each(app, &ROUND, &list, |svc| async move {
        Ok(match read(app, &svc).await {
            Ok(counts) => services::Read::Got((svc, counts)),
            Err(e) => services::Read::Failed(e),
        })
    })
    .await;
    // What follows a read happens also when nobody answered: the titles of those that did, the wake, what has arrived.
    let answered = outcome.as_ref().map_or(&[][..], |(answered, _)| answered);
    let (mut total, mut gone) = (0usize, 0usize);
    for (svc, (n, removed)) in answered {
        total += n;
        gone += removed;
        app.tasks.update(ROUND.task, t("server.seerr.looking_up", &[]), None);
        if let Err(e) = name_the_unnamed(app, svc).await {
            tracing::debug!("titles for {}: {e}", svc.name);
        }
    }
    // Whose wish a download is may have changed. Kept until the queue's loop waits for it (`notify_one`).
    app.downloads_wake.notify_one();
    check_available(app).await;
    outcome?;
    if total == 0 && gone == 0 {
        // A pass that found nothing has read a single row to find that out, and stopped there.
        return Ok(t("server.seerr.nothing_new", &[]));
    }
    Ok(match gone {
        0 => t("server.seerr.read", &[("count", total.into())]),
        gone => t("server.seerr.read_gone", &[("count", total.into()), ("gone", gone.into())]),
    })
}

/// "The thing you asked for is watchable now": the one notification 1.3 was missing somewhere to say.
/// Only what arrived in the last few hours: anything older is history, and a first read of Seerr on an
/// install with years of requests must not become years of messages.
pub fn announce_available(conn: &Connection, bus: &crate::notify::Fanout) -> Result<usize> {
    /// (service, request, title, kind, when it became news, asked at, who it was, their name, the title in the library)
    type Arrived = (i64, i64, String, String, i64, i64, Option<String>, Option<String>, Option<String>);
    let cutoff = db::now() - crate::notify::HISTORIC_S;
    let rows: Vec<Arrived> = conn
        .prepare_cached(concat!(
            "SELECT r.service_id, r.request_id, COALESCE(r.title, 'Something you asked for'), r.media_type,
                    CASE WHEN r.available_at >= ?1 THEN r.available_at ELSE r.seen_available_at END AS news_at, r.requested_at,
                    r.user_id, COALESCE(u.name, r.jellyfin_username, r.seerr_user_name), r.item_id
             FROM requests r LEFT JOIN users u ON u.id = r.user_id
             WHERE r.available_at IS NOT NULL AND r.removed_at IS NULL AND ", arrived_sql!("r"), "
               AND (r.available_at >= ?1
                    -- a season that came week by week: it arrived with its first episode, and is news when it is complete. Only
                    -- one seen waiting (else the two are the same moment), and not one completed while nobody could read it
                    OR (r.media_type = 'tv' AND r.seen_available_at >= ?1 AND r.updated_at >= ?1 AND r.seen_available_at <> r.updated_at))
             ORDER BY news_at",
        ))?
        .query_map([cutoff], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut added = 0;
    for (service_id, request_id, title, media_type, available_at, requested_at, user_id, user_name, item_id) in rows {
        let who = user_name.clone().unwrap_or_else(|| "somebody".into());
        let waited = (available_at - requested_at).max(0);
        let days = waited / 86_400;
        let mut event = crate::notify::Event::new(
            crate::notify::Kind::RequestAvailable,
            format!("notify:request:{service_id}:{request_id}"),
            format!("Ready to watch: {title}"),
            format!("The {} {who} asked for is in the library now.", if media_type == "tv" { "show" } else { "film" }),
        )
        .at(available_at)
        .field("Title", title.clone())
        .field("Asked by", who.clone())
        .field("Waited", if days >= 1 { format!("{days} day{}", if days == 1 { "" } else { "s" }) } else { "less than a day".into() })
        .link(match &item_id {
            Some(id) => format!("/items/{id}"),
            None => "/pipeline".to_string(),
        });
        if let Some(id) = user_id {
            event = event.about(id, who);
        }
        added += usize::from(crate::notify::raise_in(conn, bus, &event)?);
    }
    Ok(added)
}

/// After a read of Seerr or of the library: has anything anybody asked for turned up?
pub async fn check_available(app: &App) {
    let bus_app = app.clone();
    let done = app.db.call(move |c| {
        let bus = crate::notify::Fanout::of(c, &bus_app)?;
        announce_available(c, &bus)
    }).await;
    match done {
        Ok(n) if n > 0 => app.notify_wake.notify_one(),
        Ok(_) => {}
        Err(e) => tracing::warn!("could not announce what arrived for people: {e:#}"),
    }
}

/// Is there anything to read at all? (The scheduler asks before starting the task.)
pub fn connected(app: &App) -> bool {
    !services::enabled(app, |k| k == Kind::Seerr).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({ "id": 41, "status": 2, "type": "tv", "is4k": false, "createdAt": "2026-09-01T10:00:00.000Z", "updatedAt": "2026-09-02T08:30:00.000Z",
            "seasons": [{ "seasonNumber": 2, "status": 2 }, { "seasonNumber": 1, "status": 2 }, { "seasonNumber": 2, "status": 2 }],
            "media": { "mediaType": "tv", "tmdbId": 880001, "tvdbId": 371002, "imdbId": null, "status": 3, "status4k": 1, "mediaAddedAt": null, "jellyfinMediaId": "F233952B-E918-EE70-35BC-326CB3684478" },
            "requestedBy": { "id": 3, "displayName": "Jonas the Great", "username": "jonas-local", "jellyfinUsername": "jonas", "jellyfinUserId": "E9E623EDC98A301673D2422D813F629D", "email": "j@example.invalid" } })
    }

    #[test]
    fn a_request_is_read_with_seerrs_own_names() {
        let r = parse(&sample()).unwrap();
        assert_eq!((r.id, r.media_type.as_str(), r.status, r.media_status), (41, "tv", 2, 3));
        assert_eq!(r.seasons, [1, 2], "each season once, in order");
        assert_eq!((r.tmdb_id, r.tvdb_id, r.imdb_id.clone()), (Some(880001), Some(371002), None));
        assert_eq!(r.jellyfin_user_id.as_deref(), Some("e9e623edc98a301673d2422d813f629d"));
        assert_eq!(r.jellyfin_media_id.as_deref(), Some("f233952be918ee7035bc326cb3684478"));
        assert_eq!(r.seerr_user_name.as_deref(), Some("Jonas the Great"));
        assert_eq!(r.requested_at, db::parse_ts("2026-09-01T10:00:00Z").unwrap());

        // A 4K request is about the 4K copy.
        let mut uhd = sample();
        uhd["is4k"] = json!(true);
        uhd["media"]["status4k"] = json!(5);
        uhd["media"]["jellyfinMediaId4k"] = json!("00000000000000000000000000000abc");
        let r = parse(&uhd).unwrap();
        assert_eq!((r.media_status, r.jellyfin_media_id.as_deref()), (5, Some("00000000000000000000000000000abc")));

        for broken in [json!({}), json!({ "id": 1, "status": 1, "type": "music", "createdAt": "2026-09-01T10:00:00Z" }), json!({ "id": 1, "type": "movie", "status": 1 })] {
            assert!(parse(&broken).is_none(), "{broken}");
        }

        // An id of 0 is Seerr's way of saying it knows none.
        let mut unknown = sample();
        unknown["media"]["tvdbId"] = json!(0);
        unknown["requestedBy"]["id"] = json!(0);
        let r = parse(&unknown).unwrap();
        assert_eq!((r.tvdb_id, r.seerr_user_id, r.tmdb_id), (None, None, Some(880001)));
        unknown["id"] = json!(0);
        assert!(parse(&unknown).is_none(), "a request without a number of its own is not one");
    }

    /// A row FinStats cannot read is still a request Seerr has. A listing that held one was counted whole by its length,
    /// and the daily full listing then marked every such request removed: a changed field name in a Seerr update would
    /// have taken every request out of the history.
    #[test]
    fn a_page_with_a_row_it_cannot_read_is_not_whole() {
        let mut odd = sample();
        odd.as_object_mut().unwrap().remove("createdAt");
        odd["id"] = json!(42);
        let (rows, whole) = read_page(&[sample(), odd], 50);
        assert_eq!((rows.len(), whole), (1, false));
        assert!(read_page(&[sample()], 50).1);
    }

    #[test]
    fn what_was_asked_for_is_here_by_either_of_seerrs_numbers() {
        let c = Connection::open_in_memory().unwrap();
        let says = |status: i64, media_status: i64| -> (bool, bool) {
            c.query_row(concat!("SELECT ", arrived_sql!("r"), ", ", gone_sql!("r"), " FROM (SELECT ?1 AS status, ?2 AS media_status) r"), [status, media_status], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };
        let (here, gone, neither) = ((true, false), (false, true), (false, false));
        assert_eq!(says(2, 5), here, "an older Overseerr or Jellyseerr, which has no \"completed\"");
        assert_eq!((says(5, 5), says(5, 4)), (here, here), "every season asked for, of a show with more");
        assert_eq!((says(2, 4), says(1, 4), says(2, 3)), (neither, neither, neither), "some of it, or on its way");
        assert_eq!((says(5, 7), says(5, 6), says(5, 3)), (gone, gone, gone), "completed once, and not here now");

        let open = |status: i64, media_status: i64| -> bool { c.query_row(concat!("SELECT ", open_sql!("r"), " FROM (SELECT ?1 AS status, ?2 AS media_status) r"), [status, media_status], |r| r.get(0)).unwrap() };
        assert!(open(1, 1) && open(2, 2) && open(2, 3) && open(2, 4), "waiting for an answer, approved, on its way, partly here");
        assert!(open(1, 7) && open(1, 6), "asked for again after it was deleted: waiting for an answer is open");
        assert!(!open(5, 4) && !open(2, 5) && !open(5, 5), "here");
        assert!(!open(3, 1) && !open(4, 3) && !open(2, 7) && !open(5, 3), "declined, failed, or gone");
    }

    /// "Still open" is said in Seerr's numbers where a query has only those (`open_sql`) and in a state's word where it has
    /// that (`OPEN_STATES`). They are one rule: whatever the two numbers, both say the same.
    #[test]
    fn a_request_is_open_by_its_numbers_exactly_when_its_state_is_an_open_one() {
        let c = Connection::open_in_memory().unwrap();
        let sql = format!("SELECT {}, {} FROM (SELECT ?1 AS status, ?2 AS media_status, NULL AS removed_at) r", open_sql!("r"), crate::pipeline::STATE_SQL);
        for status in 0..=6 {
            for media_status in 0..=8 {
                let (open, state): (bool, String) = c.query_row(&sql, [status, media_status], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
                assert_eq!(open, crate::pipeline::OPEN_STATES.contains(&state.as_str()), "request {status}, media {media_status}: {state}");
            }
        }
    }

    #[test]
    fn it_arrived_when_the_best_witness_says_and_never_before_it_was_asked_for() {
        let asked = 1_000_000;
        let available_at = |show: bool, arrived: bool, media_added_at: Option<i64>, item_added_at: Option<i64>, seen_available_at: Option<i64>| {
            available_at(&Arrival { requested_at: asked, show, arrived, media_added_at, item_added_at, seen_available_at })
        };
        assert_eq!(available_at(false, false, Some(asked + 50), Some(asked + 60), Some(asked + 70)), None, "not available yet");
        assert_eq!(available_at(false, true, Some(asked + 50), Some(asked + 60), Some(asked + 70)), Some(asked + 50), "Seerr's own note first");
        assert_eq!(available_at(false, true, None, Some(asked + 60), Some(asked + 70)), Some(asked + 60), "then the file in the library");
        assert_eq!(available_at(false, true, None, None, Some(asked + 70)), Some(asked + 70), "then the moment FinStats saw it");
        assert_eq!(available_at(false, true, Some(asked - 9_000), None, None), Some(asked), "it was there already: it arrived at once");
        assert_eq!(available_at(false, true, None, None, None), None);
        assert_eq!(available_at(true, true, Some(asked + 50), Some(asked + 60), Some(asked + 70)), Some(asked + 60), "a show: the episode asked for");
        assert_eq!(available_at(true, true, Some(asked + 50), None, Some(asked + 70)), Some(asked + 50), "a series that came after the request");
        assert_eq!(available_at(true, true, Some(asked - 9_000), None, Some(asked + 70)), Some(asked + 70), "a series that was there before it says nothing");
    }

    #[test]
    fn a_pass_with_nothing_to_read_asks_one_question_and_stops() {
        let cursor = Some(10_000);
        assert!(!anything_changed(Some(10_000), cursor), "the newest change is the one already known: nothing to read");
        assert!(anything_changed(Some(10_001), cursor), "something was created or edited");
        assert!(anything_changed(Some(500), None), "a first read has no cursor to compare against");
        assert!(!anything_changed(None, cursor), "no requests at all is for the daily listing to notice, not this pass");

        // What is open is asked about now and then, and only while something is open.
        let now = 100_000;
        assert!(recheck_open(now, 2, None), "never looked: look now");
        assert!(recheck_open(now, 2, Some(now - OPEN_EVERY_S)));
        assert!(!recheck_open(now, 2, Some(now - OPEN_EVERY_S + 1)), "looked a moment ago");
        assert!(!recheck_open(now, 0, None), "nothing is on its way: Seerr is left alone");
    }

    #[test]
    fn reading_stops_a_little_past_what_was_known() {
        assert!(!past_the_cursor(500, None), "a first read takes everything");
        assert!(!past_the_cursor(10_000, Some(10_000)) && !past_the_cursor(10_000 - OVERLAP_S, Some(10_000)), "the overlap is read again: reading twice changes nothing");
        assert!(past_the_cursor(10_000 - OVERLAP_S - 1, Some(10_000)));
    }

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            "INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'seerr', 'Seerr', 'http://nas:5055', 'k', 1);
             INSERT INTO users(id, name, is_admin, updated_at) VALUES ('e9e623edc98a301673d2422d813f629d', 'jonas', 0, 1), ('aaaa0000aaaa0000aaaa0000aaaa0000', 'Maria', 0, 1), ('bbbb0000bbbb0000bbbb0000bbbb0000', 'sam', 0, 1), ('cccc0000cccc0000cccc0000cccc0000', 'SAM', 0, 1);
             INSERT INTO items(id, type, name, production_year, provider_ids, date_created, removed, updated_at) VALUES
                ('f233952be918ee7035bc326cb3684478', 'Series', 'Low Orbit', 2021, '{\"Tvdb\":\"371002\"}', 100, 0, 1),
                ('m-hd', 'Movie', 'Winterline', 2026, '{\"Tmdb\":\"990001\"}', 5000, 0, 1), ('m-4k', 'Movie', 'Winterline', 2026, '{\"Tmdb\":\"990001\"}', 9000, 0, 1);
             INSERT INTO items(id, type, name, series_id, parent_index_number, date_created, removed, updated_at) VALUES
                ('ep-s1', 'Episode', 'Old', 'f233952be918ee7035bc326cb3684478', 1, 200, 0, 1), ('ep-s2', 'Episode', 'New', 'f233952be918ee7035bc326cb3684478', 2, 7000, 0, 1);",
        )
        .unwrap();
        c
    }

    /// Connecting Seerr for the first time reads years of requests. One that is already available with no
    /// witness to when (no `mediaAddedAt`, the film since deleted from the library) arrived some time
    /// before this read, not now: it is history, not "Ready to watch". One seen waiting and then
    /// available is news.
    #[test]
    fn a_first_read_does_not_announce_old_requests_as_arrivals() {
        use crate::notify::{Kind, tests::{bus, target}};
        let c = conn();
        let now = db::now();
        let long_ago = now - 2 * 365 * 86_400;
        let old = Request { id: 50, media_type: "movie".into(), tmdb_id: Some(123), tvdb_id: None, jellyfin_media_id: None, media_status: 5, media_added_at: None,
                            requested_at: long_ago, updated_at: long_ago + 86_400, seasons: vec![], ..parse(&sample()).unwrap() };
        let waiting = Request { id: 51, media_status: 3, requested_at: now - 3_600, updated_at: now - 3_600, ..old.clone() };
        store(&c, 1, &old, now).unwrap();
        store(&c, 1, &waiting, now).unwrap();
        crate::pipeline::link(&c).unwrap();
        let f = bus(&c, vec![target(1, None, &[Kind::RequestAvailable])]);
        assert_eq!(announce_available(&c, &f).unwrap(), 0, "a first read is not news");

        store(&c, 1, &Request { media_status: 5, ..waiting }, now + 60).unwrap();
        crate::pipeline::link(&c).unwrap();
        assert_eq!(announce_available(&c, &f).unwrap(), 1, "seen waiting, then seen available: that one is");
    }

    #[test]
    fn a_request_finds_its_person_its_title_and_the_day_it_arrived() {
        let c = conn();
        let mut tv = parse(&sample()).unwrap();
        tv.media_status = 5;
        tv.seasons = vec![2];
        tv.requested_at = 6000;
        store(&c, 1, &tv, 8000).unwrap();
        let film = Request { id: 42, media_type: "movie".into(), tmdb_id: Some(990001), tvdb_id: None, jellyfin_media_id: None, jellyfin_user_id: None, jellyfin_username: Some("maria".into()), media_status: 5, requested_at: 4000, seasons: vec![], ..tv.clone() };
        store(&c, 1, &film, 8000).unwrap();
        // Two Jellyfin users answer to "sam": nobody gets the request. And a display name never links anyone.
        let twins = Request { id: 43, jellyfin_user_id: None, jellyfin_username: Some("sam".into()), tmdb_id: Some(1), tvdb_id: None, jellyfin_media_id: None, media_status: 2, ..tv.clone() };
        store(&c, 1, &twins, 8000).unwrap();
        let named = Request { id: 44, jellyfin_user_id: None, jellyfin_username: None, seerr_user_name: Some("jonas".into()), tmdb_id: Some(2), tvdb_id: None, jellyfin_media_id: None, media_status: 2, ..tv.clone() };
        store(&c, 1, &named, 8000).unwrap();
        crate::pipeline::link(&c).unwrap();

        let row = |id: i64| -> (Option<String>, Option<String>, Option<String>, Option<i64>) {
            c.query_row("SELECT user_id, item_id, title, available_at FROM requests WHERE request_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap()
        };
        assert_eq!(row(41), (Some("e9e623edc98a301673d2422d813f629d".into()), Some("f233952be918ee7035bc326cb3684478".into()), Some("Low Orbit".into()), Some(7000)), "season 2 arrived with its first episode, not with season 1");
        assert_eq!(row(42), (Some("aaaa0000aaaa0000aaaa0000aaaa0000".into()), Some("m-4k".into()), Some("Winterline".into()), Some(9000)), "by Jellyfin name, whatever its case; the lowest of two copies");
        assert_eq!(row(43).0, None, "an ambiguous name links nobody");
        assert_eq!(row(44).0, None, "a display name is not an identity");

        // Seen again, still available: what the first sighting noted stays.
        let seen = || c.query_row("SELECT seen_available_at FROM requests WHERE request_id = 41", [], |r| r.get::<_, i64>(0)).unwrap();
        let first = seen();
        store(&c, 1, &tv, 99_999).unwrap();
        assert_eq!(seen(), first);
    }

    /// Seerr's own two numbers for the common request: some seasons of a longer show. The media's status is the whole
    /// show's and stays "partially available"; the request's becomes "completed" once every season asked for is there.
    #[test]
    fn some_seasons_of_a_longer_show_arrive_when_seerr_completes_the_request() {
        use crate::notify::{Kind, tests::{bus, target}};
        let c = conn();
        let now = db::now();
        c.execute("UPDATE items SET date_created = ?1 WHERE id = 'ep-s1'", [now - 600]).unwrap();
        let asked = Request { seasons: vec![1], requested_at: now - 3 * 86_400, updated_at: now - 3 * 86_400, media_status: 4, ..parse(&sample()).unwrap() };
        store(&c, 1, &asked, now - 1_000).unwrap();
        crate::pipeline::link(&c).unwrap();
        let row = || -> (String, Option<i64>) {
            c.query_row(&format!("SELECT {}, r.available_at FROM requests r", crate::pipeline::STATE_SQL), [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };
        let f = bus(&c, vec![target(1, None, &[Kind::RequestAvailable])]);
        assert_eq!(row(), ("partial".into(), None), "another season of it is here: what was asked for is not");
        assert_eq!(announce_available(&c, &f).unwrap(), 0);

        store(&c, 1, &Request { status: 5, updated_at: now, ..asked }, now).unwrap();
        crate::pipeline::link(&c).unwrap();
        assert_eq!(row(), ("available".into(), Some(now - 600)));
        assert_eq!((announce_available(&c, &f).unwrap(), announce_available(&c, &f).unwrap()), (1, 0), "said once");
    }

    /// A request already completed in a row written before FinStats read that number: it arrived at some time before
    /// this read, not now, so an update of FinStats is not a message for every season anybody ever asked for.
    #[test]
    fn a_completed_request_already_on_file_is_not_news() {
        use crate::notify::{Kind, tests::{bus, target}};
        let c = conn();
        let now = db::now();
        let old = Request { seasons: vec![7], requested_at: now - 90 * 86_400, updated_at: now - 80 * 86_400, media_status: 4, status: 5, ..parse(&sample()).unwrap() };
        store(&c, 1, &old, now - 80 * 86_400).unwrap();
        c.execute("UPDATE requests SET seen_available_at = NULL, available_at = NULL", []).unwrap();
        store(&c, 1, &old, now).unwrap();
        crate::pipeline::link(&c).unwrap();
        let f = bus(&c, vec![target(1, None, &[Kind::RequestAvailable])]);
        assert_eq!(announce_available(&c, &f).unwrap(), 0);
        assert_eq!(c.query_row("SELECT available_at FROM requests", [], |r| r.get::<_, Option<i64>>(0)).unwrap(), Some(now - 80 * 86_400));
    }

    /// Season 2 of a show that has been here for a year. Seerr's note for a show is the day the *series* came into
    /// Jellyfin (its scanner sends that for every new season), so it says nothing of when this season did.
    #[test]
    fn a_later_season_arrives_with_its_own_episodes_not_with_the_show() {
        use crate::notify::{Kind, tests::{bus, target}};
        let c = conn();
        let now = db::now();
        c.execute("UPDATE items SET date_created = ?1 WHERE id = 'ep-s2'", [now - 600]).unwrap();
        let asked = Request { seasons: vec![2], requested_at: now - 3 * 86_400, updated_at: now - 3 * 86_400, media_status: 4, media_added_at: Some(now - 365 * 86_400), ..parse(&sample()).unwrap() };
        store(&c, 1, &asked, now - 3_000).unwrap();
        store(&c, 1, &Request { media_status: 5, ..asked.clone() }, now).unwrap();
        crate::pipeline::link(&c).unwrap();
        let at = || c.query_row("SELECT available_at FROM requests", [], |r| r.get::<_, Option<i64>>(0)).unwrap();
        assert_eq!(at(), Some(now - 600), "its first episode");
        let f = bus(&c, vec![target(1, None, &[Kind::RequestAvailable])]);
        assert_eq!(announce_available(&c, &f).unwrap(), 1, "and that is news");

        // Its episodes came week by week, the first a month ago: the request is complete today, and that is the news.
        let weekly = Request { id: 77, requested_at: now - 60 * 86_400, updated_at: now - 60 * 86_400, ..asked.clone() };
        c.execute("UPDATE items SET date_created = ?1 WHERE id = 'ep-s2'", [now - 30 * 86_400]).unwrap();
        store(&c, 1, &weekly, now - 3_000).unwrap();
        crate::pipeline::link(&c).unwrap();
        assert_eq!(announce_available(&c, &f).unwrap(), 0, "still coming");
        store(&c, 1, &Request { status: 5, updated_at: now - 120, ..weekly.clone() }, now).unwrap();
        crate::pipeline::link(&c).unwrap();
        assert_eq!((announce_available(&c, &f).unwrap(), announce_available(&c, &f).unwrap()), (1, 0), "said once");
        // Completed while Seerr could not be read for days, or before FinStats first read it: history.
        let missed = Request { id: 78, ..weekly.clone() };
        store(&c, 1, &missed, now - 5 * 86_400).unwrap();
        store(&c, 1, &Request { status: 5, updated_at: now - 4 * 86_400, ..missed }, now).unwrap();
        store(&c, 1, &Request { id: 79, status: 5, updated_at: now - 120, ..weekly }, now).unwrap();
        crate::pipeline::link(&c).unwrap();
        assert_eq!(announce_available(&c, &f).unwrap(), 0);
        c.execute("DELETE FROM requests WHERE request_id >= 77", []).unwrap();

        // Its episodes are not in the library FinStats reads: the moment it was first seen here, not the show's year-old date.
        c.execute("UPDATE items SET removed = 1 WHERE id = 'ep-s2'", []).unwrap();
        link(&c).unwrap();
        assert_eq!(at(), Some(now));
    }

    /// Watched and then deleted: Seerr calls the media deleted (7; Overseerr's number is 6) and the request stays completed.
    /// That is neither open nor waiting, and the day it arrived is still the day it arrived.
    #[test]
    fn a_title_deleted_after_it_arrived_is_gone_and_not_open_again() {
        use crate::notify::{Kind, tests::{bus, target}};
        let c = conn();
        let now = db::now();
        let film = Request { id: 60, media_type: "movie".into(), tmdb_id: Some(5), tvdb_id: None, jellyfin_media_id: None, seasons: vec![], status: 5, media_status: 5, media_added_at: Some(now - 1_000),
                             requested_at: now - 9_000, updated_at: now - 900, ..parse(&sample()).unwrap() };
        store(&c, 1, &film, now - 800).unwrap();
        crate::pipeline::link(&c).unwrap();
        let row = || -> (String, Option<i64>, Option<i64>) {
            c.query_row(&format!("SELECT {}, r.available_at, r.seen_available_at FROM requests r", crate::pipeline::STATE_SQL), [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
        };
        assert_eq!(row(), ("available".into(), Some(now - 1_000), Some(now - 900)));
        let f = bus(&c, vec![target(1, None, &[Kind::RequestAvailable])]);
        // 7 and 6: deleted. 2 and 3: somebody else has asked for it again, and that request is the one that is open.
        for media_status in [7, 6, 2, 3] {
            store(&c, 1, &Request { media_status, media_added_at: None, ..film.clone() }, now).unwrap();
            crate::pipeline::link(&c).unwrap();
            assert_eq!(row(), ("removed".into(), Some(now - 1_000), Some(now - 900)), "media status {media_status}");
            assert_eq!(announce_available(&c, &f).unwrap(), 0, "nothing to watch");
        }

        // Asked for again and waiting for an answer is open, whatever became of the copy that was here.
        store(&c, 1, &Request { status: 1, media_status: 7, ..film.clone() }, now).unwrap();
        assert_eq!(row().0, "pending");
        assert_eq!(open_requests(&c, 1).unwrap(), [60], "and what is open is looked at again, or its answer is never read");
        // An older Seerr has no such numbers: approved and on its way is what it was.
        store(&c, 1, &Request { status: 2, media_status: 3, ..film }, now).unwrap();
        crate::pipeline::link(&c).unwrap();
        assert_eq!(row(), ("processing".into(), None, None));
    }

    /// Whose wish a download is may have changed with a read of Seerr, and the queue is told so, also when it is in the
    /// middle of reading Sonarr and Radarr: that wake waits for it.
    #[tokio::test]
    async fn a_read_of_seerr_wakes_the_queue_whenever_it_next_listens() {
        let app = crate::state::test_app();
        app.db.call(|c| Ok(c.execute("INSERT INTO services(kind, name, url, secret, created_at) VALUES ('seerr', 'Seerr', 'http://127.0.0.1:9', 'k', 1)", [])?)).await.unwrap();
        services::reload(&app).await.unwrap();
        assert!(sync_requests(&app).await.is_err(), "nothing answers there");
        assert!(futures_util::FutureExt::now_or_never(app.downloads_wake.notified()).is_some(), "the wake was lost");
    }

    /// A Radarr that cannot be asked about one title cannot be asked about the next either. Each of the thirty titles of a
    /// pass was tried all the same, and each waited out the timeout: seven minutes of a five-minute job, with "ready to
    /// watch" waiting behind it. Its other titles wait for the next pass, as the first one does.
    #[tokio::test]
    async fn a_service_that_cannot_be_asked_is_asked_once_a_pass() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let radarr = format!("http://{}", listener.local_addr().unwrap());
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        tokio::spawn({
            let asked = asked.clone();
            async move {
                while let Ok((mut sock, _)) = listener.accept().await {
                    asked.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 2048];
                    let _ = sock.read(&mut buf).await;
                    let _ = sock.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                }
            }
        });
        let app = crate::state::test_app();
        app.db
            .call(move |c| {
                c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'seerr', 'Seerr', 'http://127.0.0.1:9', 'k', 1), (2, 'radarr', 'Radarr', ?1, 'k', 1)", [radarr])?;
                Ok(c.execute_batch(
                    "INSERT INTO requests(service_id, request_id, media_type, tmdb_id, tvdb_id, seasons, status, media_status, requested_at, updated_at) VALUES
                        (1, 1, 'movie', 990001, NULL, '[]', 2, 3, 100, 100), (1, 2, 'movie', 990002, NULL, '[]', 2, 3, 200, 200), (1, 3, 'movie', 990003, NULL, '[]', 2, 3, 300, 300),
                        (1, 4, 'tv', 880001, NULL, '[]', 2, 3, 400, 400);",
                )?)
            })
            .await
            .unwrap();
        services::reload(&app).await.unwrap();
        let seerr = services::enabled(&app, |k| k == Kind::Seerr).remove(0);
        assert_eq!(name_the_unnamed(&app, &seerr).await.unwrap(), 0);
        assert_eq!(asked.load(Ordering::SeqCst), 1, "Radarr was asked about every film after it had not answered about the first");
        let looked_up: Vec<i64> = app.db.call(|c| Ok(c.prepare("SELECT request_id FROM requests WHERE looked_up_at IS NOT NULL ORDER BY 1")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)).await.unwrap();
        assert_eq!(looked_up, [4], "the films are tried again next pass; the show, which nobody had to be asked about, is done");
    }

    /// Two Seerrs, and one does not answer: the other is read, each one's state is noted on it, and the job fails only when
    /// neither answered.
    #[tokio::test]
    async fn one_seerr_not_answering_is_noted_and_the_other_is_still_read() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let body = json!({ "pageInfo": { "results": 1 }, "results": [sample()] }).to_string();
                let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        let app = crate::state::test_app();
        app.db.call(move |c| Ok(c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'seerr', 'Seerr', ?1, 'k', 1), (2, 'seerr', 'Seerr 4K', 'http://127.0.0.1:9', 'k', 1)", [url])?)).await.unwrap();
        services::reload(&app).await.unwrap();
        let health = |id: i64| {
            let h = app.service_health.read().unwrap().get(&id).cloned().unwrap_or_default();
            (h.last_ok_at.is_some(), h.last_error.is_some())
        };
        assert_eq!(sync_requests(&app).await.unwrap(), "1 request read");
        assert_eq!((health(1), health(2)), ((true, false), (false, true)));
        let looked_up: i64 = app.db.call(|c| Ok(c.query_row("SELECT COUNT(*) FROM requests WHERE service_id = 1 AND looked_up_at IS NOT NULL", [], |r| r.get(0))?)).await.unwrap();
        assert_eq!(looked_up, 1, "and its titles are looked up");

        app.db.call(|c| Ok(c.execute("UPDATE services SET url = 'http://127.0.0.1:9'", [])?)).await.unwrap();
        services::reload(&app).await.unwrap();
        assert_eq!(sync_requests(&app).await.err().map(|e| e.to_string()).as_deref(), Some("Seerr, Seerr 4K did not answer"));
    }

    /// Two hundred pages are kept at once, and a page within its own limits can be fifty names of 150 kB: three megabytes
    /// on the wire were a gigabyte and a half of memory, and of database. A name is kept as far as anybody reads it.
    #[test]
    fn a_request_is_kept_no_longer_than_it_is_ever_shown() {
        let mut v = sample();
        let long = "å".repeat(150_000);
        for field in ["displayName", "username", "jellyfinUsername", "jellyfinUserId"] {
            v["requestedBy"][field] = json!(long);
        }
        v["media"]["imdbId"] = json!(long);
        v["seasons"] = json!((0..1_000).map(|n| json!({ "seasonNumber": n })).collect::<Vec<_>>());
        let r = parse(&v).unwrap();
        for kept in [&r.seerr_user_name, &r.jellyfin_username, &r.imdb_id] {
            assert_eq!(kept.as_deref().unwrap().chars().count(), services::TEXT_MAX);
        }
        assert_eq!((r.jellyfin_user_id.clone(), r.seasons.len()), (None, SEASONS_MAX));
        // A page holds what was asked for and no more, whatever came; one that held more is not a whole listing.
        let (rows, whole) = read_page(&vec![sample(); 51], 50);
        assert_eq!((rows.len(), whole), (50, false));
    }

    /// A declined request dated three years ahead was the newest change known, and nothing after it was ever newer.
    #[test]
    fn a_request_from_the_future_does_not_stop_the_reading() {
        let c = conn();
        let now = db::now();
        let r = parse(&sample()).unwrap();
        store(&c, 1, &Request { id: 1, updated_at: now - 700, ..r.clone() }, now).unwrap();
        store(&c, 1, &Request { id: 2, updated_at: now + 3 * 365 * 86_400, ..r }, now).unwrap();
        db::set_setting(&c, "k", &(now + 3 * 365 * 86_400).to_string()).unwrap();
        let known = known_up_to(&c, 1, "k", now).unwrap();
        assert_eq!(known, Some(now - 700));
        assert!(anything_changed(Some(now + 3 * 365 * 86_400), known), "it hides whether something else changed: look");
    }

    /// The connection was pointed at another Seerr while the old one was still answering: its requests are forgotten, and
    /// what it said afterwards is not written under the new one's numbers, nor is how far it had been read.
    #[test]
    fn what_a_seerr_said_before_the_connection_was_moved_is_dropped() {
        let c = conn();
        let pass = Pass { rows: vec![parse(&sample()).unwrap()], listed: [41].into(), full: true, whole: true, recheck: false, cursor: None, now: db::now() };
        let held = |c: &Connection| (c.query_row("SELECT COUNT(*) FROM requests", [], |r| r.get::<_, i64>(0)).unwrap(), setting_i64(c, "service:1:requests_cursor").unwrap().is_some());
        c.execute("UPDATE services SET url = 'http://new-nas:5055'", []).unwrap();
        assert_eq!((keep(&c, 1, "http://nas:5055", &pass).unwrap(), held(&c)), (None, (0, false)));
        assert_eq!((keep(&c, 1, "http://new-nas:5055", &pass).unwrap(), held(&c)), (Some(0), (1, true)));
    }

    /// Invented requests, new ones at every read, are not a database that grows without end.
    #[test]
    fn no_more_requests_are_held_than_a_seerr_ever_has() {
        let c = conn();
        let r = parse(&sample()).unwrap();
        for id in 1..=3 {
            store(&c, 1, &Request { id, ..r.clone() }, 1).unwrap();
        }
        let rows: Vec<Request> = (3..=9).map(|id| Request { id, status: 5, ..r.clone() }).collect();
        assert_eq!(store_all(&c, 1, &rows, 2, 5).unwrap(), 3, "past the most held, only what is known already is kept up to date");
        let held: Vec<(i64, i64)> = c.prepare("SELECT request_id, status FROM requests ORDER BY 1").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(held, [(1, 2), (2, 2), (3, 5), (4, 5), (5, 5)]);
    }

    /// The daily listing is daily also where it cannot be whole (more requests than it reads, or one of a kind FinStats has
    /// no word for): every pass was a full one from then on, two hundred pages every five minutes.
    #[test]
    fn a_listing_that_was_not_whole_is_still_the_days() {
        let c = conn();
        let r = parse(&sample()).unwrap();
        for id in [41, 42] {
            store(&c, 1, &Request { id, ..r.clone() }, 1).unwrap();
        }
        let listed: HashSet<i64> = [41].into();
        assert_eq!(after_full(&c, 1, &listed, false, 5_000).unwrap(), 0, "it may not say that anything is gone");
        let full_at = |c: &Connection| setting_i64(c, "service:1:requests_full_at").unwrap();
        assert_eq!(full_at(&c), Some(5_000));
        assert_eq!(after_full(&c, 1, &listed, true, 9_000).unwrap(), 1);
        assert_eq!((full_at(&c), open_requests(&c, 1).unwrap()), (Some(9_000), vec![41]));
    }
}
