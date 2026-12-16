//! Sonarr and Radarr: what is about to air or be released.
//!
//! Both answer camelCase JSON (unlike Jellyfin's PascalCase) and are only ever sent `GET`.
//! The calendar is small and answered in one piece, so a read either replaces everything FinStats knew
//! from that instance or, when it fails, nothing: a half-read calendar would look like cancelled episodes.
//!
//! An episode has a moment (`airDateUtc`). A film has days: Radarr reports `inCinemas`, `digitalRelease` and
//! `physicalRelease` as midnight UTC, and treating that as a moment would put every release on the evening
//! before for anyone west of Greenwich. `film_day` keeps the date and drops the time.

use anyhow::{Result, bail};
use serde_json::Value;

use crate::db::rusqlite::{Connection, params};
use crate::db;
use crate::i18n::t;
use crate::services::{self, Kind, Read, Service, id, text};
use crate::state::App;

/// How far back and ahead the calendar is kept, in days.
const BEHIND_D: i64 = 7;
const AHEAD_D: i64 = 90;

#[derive(Debug, Clone, PartialEq)]
pub struct Upcoming {
    pub kind: &'static str,
    pub external_id: i64,
    pub release: &'static str,
    pub at: Option<i64>,
    pub day: Option<String>,
    pub series_title: Option<String>,
    pub title: String,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub finale: Option<String>,
    pub year: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub imdb_id: Option<String>,
    pub arr_media_id: i64,
    pub has_file: bool,
}

/// `2026-10-03T00:00:00Z` → `2026-10-03`. Anything that is not a date is no day.
pub fn film_day(v: &Value) -> Option<String> {
    let day = v.as_str()?.get(..10)?;
    crate::dates::day(day).map(|_| day.to_string())
}

/// Sonarr's `/calendar?includeSeries=true`: one entry per episode.
pub fn episodes_from(calendar: &Value) -> Vec<Upcoming> {
    let Some(list) = calendar.as_array() else { return vec![] };
    list.iter()
        .filter_map(|e| {
            let series = &e["series"];
            Some(Upcoming {
                kind: "episode",
                external_id: id(&e["id"])?,
                release: "air",
                at: Some(e["airDateUtc"].as_str().and_then(db::parse_ts)?),
                day: None,
                series_title: text(&series["title"]),
                title: text(&e["title"]).unwrap_or_else(|| "TBA".into()),
                season: e["seasonNumber"].as_i64(),
                episode: e["episodeNumber"].as_i64(),
                finale: text(&e["finaleType"]),
                year: id(&series["year"]),
                tvdb_id: id(&series["tvdbId"]),
                tmdb_id: id(&series["tmdbId"]),
                imdb_id: text(&series["imdbId"]),
                arr_media_id: id(&e["seriesId"])?,
                has_file: e["hasFile"].as_bool().unwrap_or(false),
            })
        })
        .collect()
}

/// Radarr's `/calendar`: a film appears when *any* of its dates is in the window, so each date is checked again.
pub fn films_from(calendar: &Value, from_day: &str, to_day: &str) -> Vec<Upcoming> {
    let Some(list) = calendar.as_array() else { return vec![] };
    let mut out = vec![];
    for m in list {
        let (Some(movie_id), Some(title)) = (id(&m["id"]), text(&m["title"])) else { continue };
        for (field, release) in [("inCinemas", "cinema"), ("digitalRelease", "digital"), ("physicalRelease", "physical")] {
            let Some(day) = film_day(&m[field]).filter(|d| d.as_str() >= from_day && d.as_str() <= to_day) else { continue };
            out.push(Upcoming {
                kind: "movie",
                external_id: movie_id,
                release,
                at: None,
                day: Some(day),
                series_title: None,
                title: title.clone(),
                season: None,
                episode: None,
                finale: None,
                year: id(&m["year"]),
                tvdb_id: None,
                tmdb_id: id(&m["tmdbId"]),
                imdb_id: text(&m["imdbId"]),
                arr_media_id: movie_id,
                has_file: m["hasFile"].as_bool().unwrap_or(false),
            });
        }
    }
    out
}

async fn read_calendar(app: &App, svc: &Service) -> Result<Vec<Upcoming>> {
    let now = db::now();
    let (from, to) = (now - BEHIND_D * 86_400, now + AHEAD_D * 86_400);
    let iso = |at: i64| crate::dates::iso(at).unwrap_or_default();
    let day = |at: i64| crate::dates::utc(at, "%Y-%m-%d").unwrap_or_default();
    let mut query = vec![("start", iso(from)), ("end", iso(to)), ("unmonitored", "false".to_string())];
    if svc.kind == Kind::Sonarr {
        query.push(("includeSeries", "true".into()));
    }
    let calendar = services::get_json(app, svc, "/api/v3/calendar", &query).await?;
    if !calendar.is_array() {
        return Err(services::words("server.arr.not_calendar", vec![("url", svc.url.clone()), ("service", svc.kind.label().to_string())]));
    }
    Ok(match svc.kind {
        Kind::Sonarr => episodes_from(&calendar),
        _ => films_from(&calendar, &day(from), &day(to)),
    })
}

/// Read every connected Sonarr's and Radarr's calendar. One instance failing leaves its rows as they were.
pub async fn sync_upcoming(app: &App) -> Result<String> {
    const ROUND: services::Round = services::Round { task: "sync_upcoming", reading: "server.arr.reading", no_answer: "server.arr.no_answer", what: "calendar", counted: true };
    let list = services::enabled(app, Kind::is_arr);
    if list.is_empty() {
        return Ok(t("server.arr.none", &[]));
    }
    let (read, failed) = services::each(app, &ROUND, &list, |svc| async move {
        let rows = match read_calendar(app, &svc).await {
            Ok(rows) => rows,
            Err(e) => return Ok(Read::Failed(e)),
        };
        let (count, service_id, url) = (rows.len(), svc.id, svc.url.clone());
        app.db
            .call(move |c| {
                let tx = c.transaction()?;
                if !services::still_at(&tx, service_id, &url)? {
                    return Ok(()); // moved meanwhile: the next read is the new instance's
                }
                tx.execute("DELETE FROM upcoming WHERE service_id = ?1", [service_id])?;
                {
                    let mut stmt = tx.prepare(
                        "INSERT OR REPLACE INTO upcoming(service_id, kind, external_id, release, at, day, series_title, title, season, episode, finale, year, tvdb_id, tmdb_id, imdb_id, arr_media_id, has_file)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                    )?;
                    for r in &rows {
                        stmt.execute(params![service_id, r.kind, r.external_id, r.release, r.at, r.day, r.series_title, r.title, r.season, r.episode, r.finale, r.year, r.tvdb_id, r.tmdb_id, r.imdb_id, r.arr_media_id, r.has_file])?;
                    }
                }
                crate::pipeline::link(&tx)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        Ok(Read::Got(count))
    })
    .await?;
    let total: usize = read.iter().sum();
    Ok(match failed.is_empty() {
        true => t("server.arr.ahead", &[("count", total.into())]),
        false => t("server.arr.ahead_partly", &[("count", total.into()), ("names", failed.join(", ").into())]),
    })
}

pub struct Found {
    pub service_id: i64,
    pub media_id: i64,
    pub title: String,
    pub year: Option<i64>,
}

/// Does a connected Sonarr (by TVDB id) or Radarr (by TMDB id) have this title? It then also has its poster.
///
/// `Ok(None)` means they answered and do not have it; an error means nobody could be asked, which is a
/// different thing entirely, and the caller must not write that down as "looked for it and it is not there".
pub async fn find(app: &App, media_type: &str, tmdb: Option<i64>, tvdb: Option<i64>) -> Result<Option<Found>> {
    let (kind, path, key, id) = match (media_type, tmdb, tvdb) {
        ("movie", Some(id), _) => (Kind::Radarr, "/api/v3/movie", "tmdbId", id),
        ("movie", None, _) => return Ok(None),
        (_, _, Some(id)) => (Kind::Sonarr, "/api/v3/series", "tvdbId", id),
        _ => return Ok(None), // a show Seerr knows no TVDB number for: Sonarr cannot be asked about it
    };
    let list_of = services::enabled(app, |k| k == kind);
    let mut answered = list_of.is_empty(); // nothing to ask is not a failure to ask
    for svc in list_of {
        let list = match services::get_json(app, &svc, path, &[(key, id.to_string())]).await {
            Ok(list) => list,
            Err(e) => {
                tracing::debug!("{} could not be asked about {key}={id}: {e:#}", svc.name);
                continue;
            }
        };
        answered = true;
        // Older versions ignore the filter and answer with everything: take the one that matches, not the first.
        let hit = list.as_array().and_then(|a| a.iter().find(|m| m[key].as_i64() == Some(id)));
        if let Some(m) = hit
            && let (Some(media_id), Some(title)) = (services::id(&m["id"]), text(&m["title"]))
        {
            return Ok(Some(Found { service_id: svc.id, media_id, title, year: services::id(&m["year"]) }));
        }
    }
    if answered { Ok(None) } else { bail!("no {} answered", kind.label()) }
}

// ---------------------------------------------------------------- what came in

/// How far back a first read goes, and how many pages it may take to get there.
const HISTORY_DAYS: i64 = 365;
const HISTORY_PAGES: usize = 40;
const HISTORY_PAGE: usize = 250;
/// One page of history, its series or film included, is well under a megabyte.
const PAGE_LIMITS: services::Limits = services::Limits { bytes: 8 << 20, items: 1_000, nodes: 500_000 };
/// Written in pieces, so a long history never holds the write lock while the collector wants it.
const HISTORY_CHUNK: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct Grab {
    pub history_id: i64,
    pub event: &'static str,
    pub at: i64,
    pub media_type: &'static str,
    pub title: Option<String>,
    pub source: Option<String>,
    pub season: Option<i64>,
    pub tvdb_id: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub size_bytes: Option<i64>,
    pub quality: Option<String>,
    pub indexer: Option<String>,
    pub protocol: Option<String>,
    pub client: Option<String>,
    pub download_id: Option<String>,
}

/// Sonarr and Radarr name their events differently and number them differently again; the words are stable.
pub fn event_of(raw: &str) -> Option<&'static str> {
    match raw {
        "grabbed" => Some("grabbed"),
        "downloadFolderImported" | "seriesFolderImported" | "movieFolderImported" => Some("imported"),
        "downloadFailed" => Some("failed"),
        _ => None, // renames, deletions and ignores say nothing about what arrived
    }
}

/// `data` is a dictionary of strings, whatever the value looks like.
fn data_str(data: &Value, key: &str) -> Option<String> {
    data.get(key).and_then(|v| text(v).or_else(|| v.as_i64().map(|n| n.to_string())))
}

pub fn grab_from(kind: Kind, h: &Value) -> Option<Grab> {
    let data = &h["data"];
    let (series, movie) = (&h["series"], &h["movie"]);
    let tv = kind == Kind::Sonarr;
    Some(Grab {
        history_id: id(&h["id"])?,
        event: event_of(h["eventType"].as_str().unwrap_or(""))?,
        at: h["date"].as_str().and_then(db::parse_ts)?,
        media_type: if tv { "tv" } else { "movie" },
        title: text(if tv { &series["title"] } else { &movie["title"] }),
        source: text(&h["sourceTitle"]),
        season: tv.then(|| h["episode"]["seasonNumber"].as_i64()).flatten(),
        tvdb_id: tv.then(|| id(&series["tvdbId"])).flatten(),
        tmdb_id: if tv { id(&series["tmdbId"]) } else { id(&movie["tmdbId"]) },
        size_bytes: data_str(data, "size").and_then(|s| s.parse().ok()).filter(|n: &i64| (1..=crate::media::SIZE_MAX).contains(n)),
        quality: text(&h["quality"]["quality"]["name"]),
        indexer: data_str(data, "indexer"),
        protocol: data_str(data, "protocol").map(|p| match p.as_str() {
            "1" => "usenet".to_string(),
            "2" => "torrent".to_string(),
            other => other.to_ascii_lowercase(),
        }),
        client: data_str(data, "downloadClient").or_else(|| data_str(data, "downloadClientName")),
        download_id: text(&h["downloadId"]).map(|d| d.to_ascii_lowercase()),
    })
}

/// What a read of history went through: the events worth keeping, and the date of every record, kept or not. A rename or
/// a deletion is not kept, and the next read begins after it all the same.
#[derive(Default)]
struct History {
    grabs: Vec<Grab>,
    dates: Vec<i64>,
}

impl History {
    /// One record as it was read. Answers when it happened, if it says.
    fn take(&mut self, kind: Kind, h: &Value) -> Option<i64> {
        let at = h["date"].as_str().and_then(db::parse_ts);
        self.dates.extend(at);
        self.grabs.extend(grab_from(kind, h));
        at
    }
}

fn with_title(kind: Kind) -> &'static str {
    if kind == Kind::Sonarr { "includeSeries" } else { "includeMovie" }
}

/// Everything that happened since, in one answer: what every read after the first asks for.
async fn read_since(app: &App, svc: &Service, since: i64) -> Result<History> {
    let from = crate::dates::iso(since).unwrap_or_default();
    let body = services::get_json(app, svc, "/api/v3/history/since", &[("date", from), (with_title(svc.kind), "true".into())]).await?;
    let mut out = History::default();
    for h in body.as_array().into_iter().flatten() {
        out.take(svc.kind, h);
    }
    Ok(out)
}

/// The history in pages, newest first, back to `floor` and no further than `HISTORY_PAGES`.
async fn read_pages(app: &App, svc: &Service, floor: i64) -> Result<History> {
    let mut out = History::default();
    for page in 1..=HISTORY_PAGES {
        let query = [
            ("page", page.to_string()),
            ("pageSize", HISTORY_PAGE.to_string()),
            ("sortKey", "date".to_string()),
            ("sortDirection", "descending".to_string()),
            (with_title(svc.kind), "true".to_string()),
        ];
        let body = services::get_json_within(app, svc, "/api/v3/history", &query, PAGE_LIMITS).await?;
        let Some(records) = body["records"].as_array() else { break };
        let got = records.len();
        let mut old = false;
        for h in records.iter().take(HISTORY_PAGE) {
            let before = out.grabs.len();
            if out.take(svc.kind, h).unwrap_or(0) < floor {
                old = true;
                out.grabs.truncate(before);
            }
        }
        if old || got < HISTORY_PAGE {
            break;
        }
    }
    Ok(out)
}

/// Was the answer more than is read of one, or longer in coming than is waited for? Asked for again it would be the same
/// answer and more, so it is not asked for again.
fn more_than_one_answer(e: &anyhow::Error) -> bool {
    e.downcast_ref::<services::Words>().is_some_and(|w| matches!(w.key(), "server.services.decode" | "server.services.timeout"))
}

/// What has happened since `since`; for a first read, the year before `now`. After a mass rename, or weeks with FinStats
/// stopped, "everything since" is more than one answer holds: it is then read in pages back to where the last read ended,
/// which gives the newest `HISTORY_PAGES` of it instead of a read that fails for good.
async fn read_history(app: &App, svc: &Service, since: Option<i64>, now: i64) -> Result<History> {
    let floor = match since {
        Some(since) => match read_since(app, svc, since).await {
            Err(e) if more_than_one_answer(&e) => {
                tracing::info!("history of {} since the last read is more than one answer: reading it in pages", svc.name);
                since
            }
            read => return read,
        },
        None => first_floor(now),
    };
    read_pages(app, svc, floor).await
}

/// How far back a first read goes.
fn first_floor(now: i64) -> i64 {
    now - HISTORY_DAYS * 86_400
}

/// Where the next read goes on from: the newest record this one went through. A first read that went through none begins
/// again where it began, so that it is a first read done and not one made at every pass.
fn read_to(history: &History, since: Option<i64>, now: i64) -> Option<i64> {
    services::read_up_to(history.dates.iter().copied(), now).or(since.is_none().then(|| first_floor(now)))
}

/// Where the last read of this instance's history ended; if that is in the future, the newest event known that is not
/// (`services::cursor`).
fn grabs_since(conn: &Connection, sid: i64, key: &str, now: i64) -> Result<Option<i64>> {
    services::cursor(conn, key, now, "SELECT MAX(at) FROM grabs WHERE service_id = ?1 AND at <= ?2", sid)
}

/// Write a piece of history read at `url`, or answer false when the connection has been moved since.
fn keep_grabs(conn: &Connection, sid: i64, url: &str, rows: &[Grab]) -> Result<bool> {
    if !services::still_at(conn, sid, url)? {
        return Ok(false);
    }
    let mut stmt = conn.prepare_cached(
        "INSERT OR REPLACE INTO grabs(service_id, history_id, event, at, media_type, title, source, season, tvdb_id, tmdb_id, size_bytes, quality, indexer, protocol, client, download_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?;
    for g in rows {
        stmt.execute(params![sid, g.history_id, g.event, g.at, g.media_type, g.title, g.source, g.season, g.tvdb_id, g.tmdb_id, g.size_bytes, g.quality, g.indexer, g.protocol, g.client, g.download_id])?;
    }
    Ok(true)
}

/// How far the history at `url` has been read, less a second of overlap: an event written while the answer was on its way
/// is read again, not lost. Nothing when the connection has been moved since.
fn keep_since(conn: &Connection, sid: i64, url: &str, key: &str, newest: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO settings(key, value) SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM services WHERE id = ?3 AND url = ?4) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, (newest - 1).to_string(), sid, url],
    )?;
    Ok(())
}

pub async fn sync_grabs(app: &App) -> Result<String> {
    const ROUND: services::Round = services::Round { task: "sync_grabs", reading: "server.arr.reading_history", no_answer: "server.arr.no_answer", what: "history", counted: false };
    let list = services::enabled(app, Kind::is_arr);
    if list.is_empty() {
        return Ok(t("server.arr.none", &[]));
    }
    let (read, _) = services::each(app, &ROUND, &list, |svc| async move {
        let key = format!("service:{}:grabs_since", svc.id);
        let (k, sid) = (key.clone(), svc.id);
        let now = db::now();
        let since: Option<i64> = app.db.call(move |c| grabs_since(c, sid, &k, now)).await?;
        let history = match read_history(app, &svc, since, now).await {
            Ok(history) => history,
            Err(e) => return Ok(Read::Failed(e)),
        };
        let newest = read_to(&history, since, now);
        let rows = history.grabs;
        // In pieces: a year of history must not hold the write lock while a play is being recorded.
        for chunk in rows.chunks(HISTORY_CHUNK) {
            let (chunk, url) = (chunk.to_vec(), svc.url.clone());
            let kept = app
                .db
                .call(move |c| {
                    let tx = c.transaction()?;
                    let kept = keep_grabs(&tx, sid, &url, &chunk)?;
                    tx.commit()?;
                    Ok(kept)
                })
                .await?;
            if !kept {
                return Ok(Read::Moved); // to another instance, whose history the next read begins
            }
        }
        if let Some(newest) = newest {
            let url = svc.url.clone();
            app.db.call(move |c| keep_since(c, sid, &url, &key, newest)).await?;
        }
        Ok(Read::Got(rows.len()))
    })
    .await?;
    Ok(t("server.arr.events", &[("count", read.iter().sum::<usize>().into())]))
}

/// Where a title's poster lives in Sonarr or Radarr. A constant shape: nothing a caller sends ends up in it but a number.
pub fn poster_path(media_id: i64, width: u32) -> String {
    format!("/api/v3/mediacover/{media_id}/poster-{}.jpg", if width <= 250 { 250 } else { 500 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_episode_keeps_its_moment_and_its_series() {
        let cal = json!([
            { "id": 501, "seriesId": 12, "seasonNumber": 2, "episodeNumber": 5, "title": "The Long Way Down", "airDateUtc": "2026-09-25T19:00:00Z", "hasFile": false,
              "finaleType": "season", "series": { "title": "Low Orbit", "year": 2021, "tvdbId": 370001, "tmdbId": 0, "imdbId": "tt9900001" } },
            { "id": 502, "seriesId": 12, "seasonNumber": 2, "episodeNumber": 6, "airDateUtc": "2026-10-02T19:00:00Z", "hasFile": true, "series": { "title": "Low Orbit", "tvdbId": 370001 } },
            { "id": 503, "seriesId": 12, "title": "No air date yet" },
            { "seriesId": 12, "airDateUtc": "2026-10-02T19:00:00Z" }
        ]);
        let eps = episodes_from(&cal);
        assert_eq!(eps.len(), 2, "an episode without a date or an id is not upcoming");
        assert_eq!((eps[0].at, eps[0].day.clone()), (db::parse_ts("2026-09-25T19:00:00Z"), None));
        assert_eq!((eps[0].series_title.as_deref(), eps[0].season, eps[0].episode, eps[0].finale.as_deref()), (Some("Low Orbit"), Some(2), Some(5), Some("season")));
        assert_eq!((eps[0].tvdb_id, eps[0].tmdb_id, eps[0].arr_media_id), (Some(370001), None, 12), "0 means unknown");
        assert_eq!((eps[1].title.as_str(), eps[1].has_file), ("TBA", true));
        assert!(episodes_from(&json!({"error": "Unauthorized"})).is_empty());
    }

    #[test]
    fn a_film_has_days_not_moments_and_only_those_inside_the_window() {
        let cal = json!([{ "id": 7, "title": "Winterline", "year": 2026, "tmdbId": 990001, "imdbId": "tt9900002", "hasFile": false,
            "inCinemas": "2026-03-01T00:00:00Z", "digitalRelease": "2026-10-03T00:00:00Z", "physicalRelease": "2026-11-20T00:00:00Z" }]);
        let films = films_from(&cal, "2026-09-13", "2026-12-19");
        assert_eq!(films.iter().map(|f| (f.release, f.day.clone().unwrap())).collect::<Vec<_>>(), [("digital", "2026-10-03".to_string()), ("physical", "2026-11-20".to_string())]);
        assert!(films.iter().all(|f| f.at.is_none() && f.external_id == 7 && f.arr_media_id == 7 && f.tmdb_id == Some(990001)));
        // Midnight UTC is still the third of October in Los Angeles: the day is text, no zone can move it.
        assert_eq!(film_day(&json!("2026-10-03T00:00:00Z")).as_deref(), Some("2026-10-03"));
        assert_eq!(film_day(&json!("soon")), None);
        assert_eq!(film_day(&json!(null)), None);
    }

    #[test]
    fn a_history_event_says_what_arrived_and_where_it_came_from() {
        let h = json!({ "id": 9001, "eventType": "downloadFolderImported", "date": "2026-09-19T21:04:11Z", "sourceTitle": "Low.Orbit.S03E08.1080p.WEB-DL",
            "downloadId": "AABB11", "quality": { "quality": { "name": "WEBDL-1080p" } }, "episode": { "seasonNumber": 3 },
            "series": { "title": "Low Orbit", "tvdbId": 371002 }, "data": { "size": "2147483648", "indexer": "A Tracker", "protocol": "2", "downloadClient": "qBittorrent" } });
        let g = grab_from(Kind::Sonarr, &h).unwrap();
        assert_eq!((g.history_id, g.event, g.media_type, g.title.as_deref(), g.season), (9001, "imported", "tv", Some("Low Orbit"), Some(3)));
        assert_eq!((g.size_bytes, g.quality.as_deref(), g.indexer.as_deref(), g.protocol.as_deref(), g.download_id.as_deref()), (Some(2_147_483_648), Some("WEBDL-1080p"), Some("A Tracker"), Some("torrent"), Some("aabb11")));
        // Both apps' words for the same three things, and nothing else.
        for (raw, want) in [("grabbed", Some("grabbed")), ("downloadFolderImported", Some("imported")), ("movieFolderImported", Some("imported")), ("seriesFolderImported", Some("imported")), ("downloadFailed", Some("failed"))] {
            assert_eq!(event_of(raw), want, "{raw}");
        }
        for ignored in ["episodeFileRenamed", "movieFileDeleted", "downloadIgnored", "unknown", ""] {
            assert_eq!(event_of(ignored), None, "{ignored}");
        }
        assert!(grab_from(Kind::Radarr, &json!({ "id": 1, "eventType": "episodeFileRenamed", "date": "2026-09-19T21:04:11Z" })).is_none());
        assert!(grab_from(Kind::Radarr, &json!({ "id": 1, "eventType": "grabbed", "date": "not a date" })).is_none());
    }

    /// A size is read as `media::size` reads one: more than a pebibyte is no size, and never a number to add up.
    #[test]
    fn a_size_no_download_has_is_no_size() {
        let sized = |size: &str| grab_from(Kind::Radarr, &json!({ "id": 1, "eventType": "grabbed", "date": "2026-09-19T21:04:11Z", "data": { "size": size } })).unwrap().size_bytes;
        assert_eq!((sized("2147483648"), sized("1125899906842624")), (Some(2_147_483_648), Some(crate::media::SIZE_MAX)));
        assert_eq!((sized("1125899906842625"), sized("9223372036854775807"), sized("0"), sized("-5"), sized("big")), (None, None, None, None, None));
    }

    /// One event dated three years ahead was where every later read began: nothing that came in after it was ever read.
    #[test]
    fn an_event_from_the_future_does_not_stop_the_history() {
        let now = 1_800_000_000;
        let ahead = now + 3 * 365 * 86_400;
        assert_eq!(services::read_up_to([now - 90, ahead, now - 60].into_iter(), now), Some(now - 60));
        assert_eq!(services::read_up_to([ahead].into_iter(), now), Some(now), "our own clock is behind");
        assert_eq!(services::read_up_to([].into_iter(), now), None);

        let c = Connection::open_in_memory().unwrap();
        for m in db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(&format!(
            "INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'radarr', 'Radarr', 'http://nas:7878', 'k', 1);
             INSERT INTO grabs(service_id, history_id, event, at, media_type) VALUES (1, 1, 'grabbed', {now} - 500, 'movie'), (1, 2, 'grabbed', {ahead}, 'movie');"
        ))
        .unwrap();
        db::set_setting(&c, "k", &(ahead - 1).to_string()).unwrap();
        assert_eq!(grabs_since(&c, 1, "k", now).unwrap(), Some(now - 500), "an install it already happened to");
        db::set_setting(&c, "k", &(now - 100).to_string()).unwrap();
        assert_eq!(grabs_since(&c, 1, "k", now).unwrap(), Some(now - 100));
    }

    /// A year of history takes seconds to answer. The connection was moved meanwhile: the old instance's events were written
    /// under the new one after its own had been forgotten, and the new one was only asked for what came after them.
    #[test]
    fn what_an_instance_said_before_the_connection_was_moved_is_dropped() {
        let c = Connection::open_in_memory().unwrap();
        for m in db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'radarr', 'Radarr', 'http://new:7878', 'k', 1)", []).unwrap();
        let g = grab_from(Kind::Radarr, &json!({ "id": 1, "eventType": "grabbed", "date": "2026-09-19T21:04:11Z" })).unwrap();
        let held = || (c.query_row("SELECT COUNT(*) FROM grabs", [], |r| r.get::<_, i64>(0)).unwrap(), db::get_setting(&c, "k").unwrap());
        assert!(!keep_grabs(&c, 1, "http://old:7878", std::slice::from_ref(&g)).unwrap());
        keep_since(&c, 1, "http://old:7878", "k", 500).unwrap();
        assert_eq!(held(), (0, None));
        assert!(keep_grabs(&c, 1, "http://new:7878", &[g]).unwrap());
        keep_since(&c, 1, "http://new:7878", "k", 500).unwrap();
        assert_eq!(held(), (1, Some("499".into())));
    }

    /// Forty pages of history are kept at once, each within its own limits: cut where it is read, not where it is shown.
    #[test]
    fn a_history_event_is_kept_no_longer_than_it_is_ever_shown() {
        let long = "x".repeat(150_000);
        let h = json!({ "id": 1, "eventType": "grabbed", "date": "2026-09-19T21:04:11Z", "sourceTitle": long, "downloadId": long, "quality": { "quality": { "name": long } },
            "series": { "title": long }, "data": { "size": "1", "indexer": long, "protocol": long, "downloadClient": long } });
        let g = grab_from(Kind::Sonarr, &h).unwrap();
        for kept in [&g.title, &g.source, &g.quality, &g.indexer, &g.protocol, &g.client, &g.download_id] {
            assert_eq!(kept.as_deref().unwrap().len(), services::TEXT_MAX);
        }
    }

    /// A Sonarr that answers its history on a port of its own: everything since a date as `since`, and `pages` newest first.
    /// Its calendar holds one episode, tomorrow's.
    async fn sonarr_with_history(since: String, pages: Vec<Value>) -> App {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let (since, pages) = (since.clone(), pages.clone());
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let asked = String::from_utf8_lossy(&buf[..n]).to_string();
                    let line = asked.lines().next().unwrap_or("");
                    let body = if line.contains("/history/since") {
                        since
                    } else if line.contains("/calendar") {
                        json!([{ "id": 501, "seriesId": 12, "seasonNumber": 2, "episodeNumber": 5, "airDateUtc": crate::dates::iso(db::now() + 86_400).unwrap(), "series": { "title": "Low Orbit", "tvdbId": 370001 } }]).to_string()
                    } else {
                        let page: usize = line.split("?page=").nth(1).and_then(|p| p.split('&').next()).and_then(|p| p.parse().ok()).unwrap_or(1);
                        pages.get(page - 1).map_or_else(|| "{\"records\":[]}".to_string(), Value::to_string)
                    };
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(body.as_bytes()).await;
                });
            }
        });
        let app = crate::state::test_app();
        app.db.call(move |c| Ok(c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'sonarr', 'Sonarr', ?1, 'k', 1)", [format!("http://127.0.0.1:{port}")])?)).await.unwrap();
        services::reload(&app).await.unwrap();
        app
    }

    const SINCE_KEY: &str = "service:1:grabs_since";

    /// The events kept and where the next read goes on from, after one pass that began from `since`.
    async fn after_a_pass(app: &App, since: Option<i64>) -> (Result<String>, Vec<i64>, Option<i64>) {
        if let Some(since) = since {
            app.db.call(move |c| db::set_setting(c, SINCE_KEY, &since.to_string())).await.unwrap();
        }
        let said = sync_grabs(app).await;
        let (kept, next) = app
            .db
            .call(|c| {
                let kept: Vec<i64> = c.prepare("SELECT history_id FROM grabs ORDER BY 1")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
                Ok((kept, db::get_setting(c, SINCE_KEY)?.and_then(|v| v.parse::<i64>().ok())))
            })
            .await
            .unwrap();
        (said, kept, next)
    }

    fn event(id: i64, kind: &str, at: i64) -> Value {
        json!({ "id": id, "eventType": kind, "date": crate::dates::iso(at).unwrap(), "series": { "title": "Low Orbit", "tvdbId": 371002 } })
    }

    /// Everything since the last read comes as one answer. After a mass rename, or some weeks with FinStats stopped, that
    /// answer held more than is read of one, the read failed, the cursor stayed, and every later read asked for the same
    /// answer and more: the history was never read again. What one answer cannot hold is read in pages, newest first.
    #[tokio::test]
    async fn a_history_too_large_for_one_answer_is_read_in_pages() {
        let now = db::now();
        let record = format!("[{}0]", "0,".repeat(110));
        let too_much = format!("[{}{record}]", format!("{record},").repeat(19_999));
        assert!(services::parse_within(too_much.as_bytes(), services::Limits::READ).is_err(), "more values than one answer may hold");
        let pages = vec![json!({ "records": [event(3, "grabbed", now - 60), event(2, "downloadFolderImported", now - 300), event(1, "grabbed", now - 9_000)] })];
        let app = sonarr_with_history(too_much, pages).await;
        let (said, kept, next) = after_a_pass(&app, Some(now - 600)).await;
        assert!(said.is_ok(), "the read failed for good: {:?}", said.err().map(|e| e.to_string()));
        assert_eq!(kept, [2, 3], "what happened since, and nothing from before it");
        assert_eq!(next, Some(now - 61), "and the next read goes on from the newest of it");
    }

    /// A rename or a deletion is not kept, and it has happened all the same: the next read begins after it. The cursor moved
    /// only on what was kept, so a mass rename was asked for again at every read, and more with it each time.
    #[tokio::test]
    async fn events_that_are_not_kept_still_move_the_cursor() {
        let now = db::now();
        let since = json!([event(8, "episodeFileRenamed", now - 60), event(7, "episodeFileDeleted", now - 90)]).to_string();
        let app = sonarr_with_history(since, vec![]).await;
        let (said, kept, next) = after_a_pass(&app, Some(now - 600)).await;
        assert!(said.is_ok() && kept.is_empty());
        assert_eq!(next, Some(now - 61));
    }

    /// A first read that finds nothing to keep is a first read done: the next one asks what has happened since, rather than
    /// going through the pages again at every pass.
    #[tokio::test]
    async fn a_first_read_that_keeps_nothing_is_not_made_again() {
        let now = db::now();
        // Renames only, the newest a day old.
        let app = sonarr_with_history("[]".into(), vec![json!({ "records": [event(8, "episodeFileRenamed", now - 86_400)] })]).await;
        assert_eq!(after_a_pass(&app, None).await.2, Some(now - 86_401));
        // Nothing at all: the next read begins where this one did, a year back, which is still nothing.
        let app = sonarr_with_history("[]".into(), vec![]).await;
        let next = after_a_pass(&app, None).await.2.expect("no cursor: the first read is made again");
        assert!((first_floor(now) - 1..first_floor(db::now())).contains(&next), "{next}");
    }

    /// Two connections, and one does not answer: the other is read all the same, each one's state is noted on it, and the
    /// job says who was missing. It has failed only when nobody answered.
    #[tokio::test]
    async fn one_connection_not_answering_is_named_and_the_rest_is_still_read() {
        let now = db::now();
        let app = sonarr_with_history(json!([event(3, "grabbed", now - 60)]).to_string(), vec![]).await;
        let point_at_nothing = |id: i64| app.db.call(move |c| Ok(c.execute("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (?1, 'sonarr', 'Sonarr 4K', 'http://127.0.0.1:9', 'k', 1) ON CONFLICT(id) DO UPDATE SET url = excluded.url", [id])?));
        point_at_nothing(2).await.unwrap();
        services::reload(&app).await.unwrap();
        let health = |id: i64| {
            let h = app.service_health.read().unwrap().get(&id).cloned().unwrap_or_default();
            (h.last_ok_at.is_some(), h.last_error.is_some())
        };

        assert_eq!(sync_upcoming(&app).await.unwrap(), "1 release ahead; Sonarr 4K did not answer");
        assert_eq!((health(1), health(2)), ((true, false), (false, true)));
        assert_eq!(app.db.call(|c| Ok(c.query_row("SELECT COUNT(*) FROM upcoming WHERE service_id = 1", [], |r| r.get::<_, i64>(0))?)).await.unwrap(), 1);
        let (said, kept, _) = after_a_pass(&app, Some(now - 600)).await;
        assert_eq!((said.unwrap().as_str(), kept), ("1 event", vec![3]));
        assert_eq!((health(1), health(2)), ((true, false), (false, true)));

        point_at_nothing(1).await.unwrap();
        services::reload(&app).await.unwrap();
        for said in [sync_upcoming(&app).await, sync_grabs(&app).await] {
            assert_eq!(said.err().map(|e| e.to_string()).as_deref(), Some("Sonarr, Sonarr 4K did not answer"));
        }
        assert_eq!((health(1), health(2)), ((true, true), (false, true)), "the one that used to answer is noted as not answering now");
    }

    #[tokio::test]
    async fn a_question_nobody_could_answer_is_not_an_answer() {
        // No Sonarr or Radarr connected at all: there is nothing to ask, and nothing to wait for either.
        let app = crate::state::test_app();
        assert!(matches!(find(&app, "movie", Some(10991), None).await, Ok(None)));
        assert!(matches!(find(&app, "tv", None, Some(371002)).await, Ok(None)));
        // A show Seerr knows no TVDB number for: Sonarr cannot be asked, and that is an answer of sorts.
        assert!(matches!(find(&app, "tv", Some(880001), None).await, Ok(None)));
        // One that is connected but unreachable: an error, so the caller keeps the row for another try.
        let conn = app.db.conn().unwrap();
        conn.execute("INSERT INTO services(kind, name, url, secret, created_at) VALUES ('radarr', 'Radarr', 'http://127.0.0.1:9', 'k', 1)", []).unwrap();
        drop(conn);
        crate::services::reload(&app).await.unwrap();
        assert!(find(&app, "movie", Some(10991), None).await.is_err(), "an unreachable Radarr must not look like `not there`");
    }

    #[test]
    fn a_poster_path_is_made_of_a_number_and_nothing_else() {
        assert_eq!(poster_path(12, 160), "/api/v3/mediacover/12/poster-250.jpg");
        assert_eq!(poster_path(12, 480), "/api/v3/mediacover/12/poster-500.jpg");
    }
}
