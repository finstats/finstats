//! What is trending this week, for the Jellyfin plugin's "Trending" rows.
//!
//! From TMDB when the owner connected it (Settings → Connections, with a read access token), else from Seerr when
//! one is connected (Seerr asks TMDB itself, so nothing new is contacted). Nothing is sent but the token: the question
//! is the same for every server ("what is trending this week"), and the answer is a list of TMDB ids that the library
//! is then searched for, here.
//!
//! Kept in memory only, asked again at most every `REFRESH_S` (at once when another connection is the one to ask), and
//! only when the plugin fetches its rows: a FinStats without the plugin never asks. When asking fails, the last list stays and the next try waits `RETRY_S`.

use std::sync::Mutex;

use serde_json::Value;

use super::Domain;
use crate::services::{self, Kind, Said};
use crate::state::App;

/// How long a list is good for. TMDB's weekly list moves daily.
pub const REFRESH_S: i64 = 6 * 3600;
/// After a failure, the next try.
const RETRY_S: i64 = 1800;
/// Pages of twenty asked for, per kind from TMDB, mixed from Seerr: the hundred most talked about, of which a home
/// library has some.
const PAGES: u32 = 5;

/// The list, best first, as TMDB ids of each domain.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Trending {
    pub movies: Vec<String>,
    pub shows: Vec<String>,
}

impl Trending {
    pub fn of(&self, d: Domain) -> &[String] {
        match d {
            Domain::Movie => &self.movies,
            Domain::Show => &self.shows,
        }
    }

    fn push(&mut self, d: Domain, id: String) {
        let list = match d {
            Domain::Movie => &mut self.movies,
            Domain::Show => &mut self.shows,
        };
        if !list.contains(&id) {
            list.push(id);
        }
    }
}

/// The list, the connection it came from and when it is next asked for.
#[derive(Clone, Debug)]
struct Kept {
    from: i64,
    next: i64,
    list: Trending,
}
static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

/// The kept list, while it is good and was asked of this connection: one connected or chosen since is asked at once.
fn kept_for(kept: &Option<Kept>, from: i64, now: i64) -> Option<Trending> {
    kept.as_ref().filter(|k| k.from == from && now < k.next).map(|k| k.list.clone())
}

/// The ids of one page of TMDB's `/3/trending/{movie|tv}/week`.
pub fn parse_tmdb(v: &Value) -> Vec<String> {
    v["results"].as_array().into_iter().flatten().filter_map(|r| r["id"].as_i64()).filter(|id| *id > 0).map(|id| id.to_string()).collect()
}

/// One page of Seerr's `/api/v1/discover/trending`: films and shows mixed (and people, which are not titles).
pub fn parse_seerr(v: &Value) -> Vec<(Domain, String)> {
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let d = match r["mediaType"].as_str()? {
                "movie" => Domain::Movie,
                "tv" => Domain::Show,
                _ => return None,
            };
            r["id"].as_i64().filter(|id| *id > 0).map(|id| (d, id.to_string()))
        })
        .collect()
}

/// The list, asked for again when it is old. Empty when neither TMDB nor Seerr is connected.
pub async fn current(app: &App, now: i64) -> Trending {
    let tmdb = services::enabled(app, |k| k == Kind::Tmdb);
    let seerr = services::enabled(app, |k| k == Kind::Seerr);
    let Some(svc) = tmdb.first().or(seerr.first()).cloned() else {
        *KEPT.lock().unwrap() = None;
        return Trending::default();
    };
    if let Some(list) = kept_for(&KEPT.lock().unwrap(), svc.id, now) {
        return list;
    }
    let outcome = fetch(app, &svc).await;
    services::record(app, svc.id, outcome.as_ref().map(|_| None).map_err(Said::of)).await;
    let mut kept = KEPT.lock().unwrap();
    match outcome {
        Ok(list) => {
            *kept = Some(Kept { from: svc.id, next: now + REFRESH_S, list: list.clone() });
            list
        }
        Err(e) => {
            tracing::debug!("trending from {} ({}): {e:#}", svc.name, svc.kind.label());
            let old = kept.take().map(|k| k.list).unwrap_or_default();
            *kept = Some(Kept { from: svc.id, next: now + RETRY_S, list: old.clone() });
            old
        }
    }
}

async fn fetch(app: &App, svc: &services::Service) -> anyhow::Result<Trending> {
    let mut out = Trending::default();
    for page in 1..=PAGES {
        let query = [("page", page.to_string())];
        if svc.kind == Kind::Tmdb {
            for (d, path) in [(Domain::Movie, "/3/trending/movie/week"), (Domain::Show, "/3/trending/tv/week")] {
                for id in parse_tmdb(&services::get_json(app, svc, path, &query).await?) {
                    out.push(d, id);
                }
            }
        } else {
            for (d, id) in parse_seerr(&services::get_json(app, svc, "/api/v1/discover/trending", &query).await?) {
                out.push(d, id);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_kept_list_is_used_only_while_it_is_good_and_only_for_the_connection_it_came_from() {
        let list = Trending { movies: vec!["603".into()], shows: vec![] };
        let kept = Some(Kept { from: 2, next: 1_000, list: list.clone() });
        assert_eq!(kept_for(&kept, 2, 999), Some(list));
        assert_eq!(kept_for(&kept, 2, 1_000), None, "old");
        // Connected TMDB after the plugin asked Seerr, or changed which one: asked at once, not hours later.
        assert_eq!(kept_for(&kept, 5, 999), None, "another connection");
        assert_eq!(kept_for(&None, 2, 0), None);
    }

    #[test]
    fn tmdb_pages_give_ids_in_order_and_nothing_else() {
        let page = json!({ "page": 1, "results": [{ "id": 990001, "title": "Winterline" }, { "id": 0 }, { "title": "no id" }, { "id": 990002 }] });
        assert_eq!(parse_tmdb(&page), vec!["990001", "990002"]);
        assert!(parse_tmdb(&json!({ "status_message": "Invalid API key" })).is_empty());
    }

    #[test]
    fn seerr_mixes_films_and_shows_and_people_are_not_titles() {
        let page = json!({ "results": [
            { "id": 11, "mediaType": "tv" }, { "id": 12, "mediaType": "person" }, { "id": 13, "mediaType": "movie" }, { "mediaType": "movie" },
        ] });
        assert_eq!(parse_seerr(&page), vec![(Domain::Show, "11".to_string()), (Domain::Movie, "13".to_string())]);
    }

    #[test]
    fn a_title_on_two_pages_counts_once_at_its_best_place() {
        let mut t = Trending::default();
        for id in ["1", "2", "1"] {
            t.push(Domain::Movie, id.into());
        }
        assert_eq!(t.of(Domain::Movie), ["1", "2"]);
        assert!(t.of(Domain::Show).is_empty());
    }
}
