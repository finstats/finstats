//! Everything in one library, a page at a time: every film, show or album, not only what arrived lately. What a person is
//! listed is what Jellyfin lets them see (`access.rs`): a library they are kept out of lists nothing, and a title Jellyfin
//! hides from them is not listed. Nothing here is about plays. The people credited in the libraries are browsed the same
//! way (`people`, `/people`): everybody on a title the person asking may see.

use anyhow::Result;
use serde_json::{Value, json};

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;

use crate::access::Access;
use crate::auth::AuthUser;
use crate::db::rusqlite::{Connection, params_from_iter, types::Value as SqlValue};
use crate::state::{ApiResult, App};

/// Which titles a page lists.
#[derive(Debug, Clone, Default)]
pub struct Browse {
    pub library_id: String,
    pub kind: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
    pub dir: Option<String>,
    pub page: i64,
    /// What of the library the person asking may see.
    pub access: Access,
}

/// Titles in one page: enough to fill a screen of posters twice, so scrolling asks again rarely.
pub const PAGE_SIZE: i64 = 60;
/// What a library holds as titles of their own; episodes, seasons and tracks belong to one of these.
pub(crate) const TITLE_TYPES: &str = "'Movie', 'Series', 'MusicAlbum', 'MusicVideo', 'Video', 'Book', 'AudioBook'";
pub(crate) const SORTS: [(&str, &str); 4] = [("name", "t.name COLLATE NOCASE"), ("year", "t.production_year"), ("added", "t.date_created"), ("size", "weight")];

/// The WHERE over `items t`, with the type filter or without it.
fn filter(b: &Browse, with_kind: bool) -> (String, Vec<SqlValue>) {
    let mut sql = format!("t.library_id = ? AND t.removed = 0 AND t.type IN ({TITLE_TYPES})");
    let mut args: Vec<SqlValue> = vec![crate::db::norm_id(&b.library_id).into()];
    let (seen, seen_args) = b.access.items_sql("t");
    sql.push_str(&format!(" AND {seen}"));
    args.extend(seen_args);
    if let Some(k) = b.kind.as_deref().filter(|k| with_kind && !k.is_empty()) {
        sql.push_str(" AND t.type = ?");
        args.push(k.to_string().into());
    }
    for like in crate::stats::like_words(b.q.as_deref()) {
        sql.push_str(" AND t.name LIKE ? ESCAPE '\\'");
        args.push(like.into());
    }
    (sql, args)
}

/// One page of titles, in `order`.
fn titles_sql(b: &Browse, order: &str) -> (String, Vec<SqlValue>) {
    let (wh, wh_args) = filter(b, true);
    // A show has the episodes the person may see, and weighs what their files do.
    let (seen, seen_args) = b.access.items_sql("e");
    let mut args: Vec<SqlValue> = seen_args.iter().chain(&seen_args).cloned().chain(wh_args).collect();
    args.push(PAGE_SIZE.into());
    args.push(((crate::stats::page_number(Some(b.page)) - 1) * PAGE_SIZE).into());
    let sql = format!(
        "SELECT t.id, t.name, t.type, t.production_year, t.date_created, t.image_tag IS NOT NULL, t.runtime_s, t.album_artist,
                COALESCE(t.size_bytes, (SELECT CASE WHEN COUNT(e.size_bytes) > 0 THEN CAST(TOTAL(e.size_bytes) AS INTEGER) END FROM items e
                    WHERE e.series_id = t.id AND e.removed = 0 AND {seen})) AS weight,
                CASE WHEN t.type = 'Series' THEN (SELECT COUNT(*) FROM items e WHERE e.series_id = t.id AND e.type = 'Episode' AND e.removed = 0
                    AND (e.path IS NOT NULL OR e.size_bytes IS NOT NULL) AND COALESCE(e.parent_index_number, 1) > 0 AND {seen}) END
         FROM items t WHERE {wh} ORDER BY {order} LIMIT ? OFFSET ?"
    );
    (sql, args)
}

/// A page of a library's titles, with how many there are and which kinds the library holds (whatever the filter).
pub fn titles(conn: &Connection, b: &Browse) -> Result<Value> {
    let (wh, args) = filter(b, true);
    let total: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM items t WHERE {wh}"), params_from_iter(args.iter()), |r| r.get(0))?;
    let (all, args) = filter(&Browse { q: None, ..b.clone() }, false);
    let types: Vec<Value> = conn
        .prepare(&format!("SELECT t.type, COUNT(*) FROM items t WHERE {all} GROUP BY t.type ORDER BY 2 DESC, 1"))?
        .query_map(params_from_iter(args.iter()), |r| Ok(json!({ "type": r.get::<_, String>(0)?, "count": r.get::<_, i64>(1)? })))?
        .collect::<Result<_, _>>()?;
    let order = crate::stats::order_by(&SORTS, b.sort.as_deref(), b.dir.as_deref(), "t.name COLLATE NOCASE, t.id");
    let (sql, args) = titles_sql(b, &order);
    let items: Vec<Value> = conn
        .prepare(&sql)?
        .query_map(params_from_iter(args.iter()), |r| {
            let id: String = r.get(0)?;
            Ok(json!({
                "id": id, "name": r.get::<_, String>(1)?, "type": r.get::<_, String>(2)?, "year": r.get::<_, Option<i64>>(3)?,
                "date_created": r.get::<_, Option<i64>>(4)?, "has_image": r.get::<_, bool>(5)?, "image_item_id": id,
                "runtime_s": r.get::<_, Option<i64>>(6)?, "album_artist": r.get::<_, Option<String>>(7)?, "size_bytes": r.get::<_, Option<i64>>(8)?,
                "episodes": r.get::<_, Option<i64>>(9)?,
            }))
        })?
        .collect::<Result<_, _>>()?;
    Ok(json!({ "total": total, "page": crate::stats::page_number(Some(b.page)), "page_size": PAGE_SIZE, "types": types, "items": items }))
}

/// Which people a page lists: everybody credited on a title the person asking may see.
#[derive(Debug, Clone, Default)]
pub struct PeopleBrowse {
    /// `Actor` or `Director`: somebody with that credit on any of those titles.
    pub kind: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
    pub dir: Option<String>,
    pub page: i64,
    pub access: Access,
}

const PEOPLE_SORTS: [(&str, &str); 2] = [("name", "name COLLATE NOCASE"), ("titles", "titles")];
const CREDITS: [&str; 2] = ["Actor", "Director"];

/// The credits on titles the library still holds and the person asking may see, as `FROM … WHERE …` over `item_people ip`.
fn credits_from(b: &PeopleBrowse, with_q: bool) -> (String, Vec<SqlValue>) {
    let (seen, mut args) = b.access.items_sql("t");
    let mut sql = format!("FROM item_people ip JOIN items t ON t.id = ip.item_id WHERE t.removed = 0 AND {seen}");
    for like in crate::stats::like_words(b.q.as_deref().filter(|_| with_q)) {
        sql.push_str(" AND ip.name LIKE ? ESCAPE '\\'");
        args.push(like.into());
    }
    (sql, args)
}

/// Everybody credited on a title, one per person, as a table to select from.
fn people_sql(b: &PeopleBrowse) -> (String, Vec<SqlValue>) {
    let (from, mut args) = credits_from(b, true);
    let mut sql = format!(
        "SELECT ip.person_id AS id, MAX(ip.name) AS name, MAX(ip.has_image) AS has_image, COUNT(DISTINCT ip.item_id) AS titles,
                MAX(ip.kind = 'Actor') AS is_actor, MAX(ip.kind = 'Director') AS is_director {from} GROUP BY ip.person_id"
    );
    // A credit chosen keeps the person whole: somebody who acts and directs is counted on every title either way.
    if let Some(k) = b.kind.as_deref().filter(|k| CREDITS.contains(k)) {
        sql.push_str(" HAVING MAX(ip.kind = ?) = 1");
        args.push(k.to_string().into());
    }
    (sql, args)
}

/// A page of everybody in the library, with how many there are and how many have each credit (whatever the filter).
pub fn people(conn: &Connection, b: &PeopleBrowse) -> Result<Value> {
    let (all, args) = people_sql(b);
    let total: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM ({all})"), params_from_iter(args.iter()), |r| r.get(0))?;
    let (from, kind_args) = credits_from(b, false);
    let kinds: Vec<Value> = conn
        .prepare(&format!("SELECT ip.kind, COUNT(DISTINCT ip.person_id) {from} AND ip.kind IN ('Actor', 'Director') GROUP BY ip.kind ORDER BY ip.kind"))?
        .query_map(params_from_iter(kind_args.iter()), |r| Ok(json!({ "kind": r.get::<_, String>(0)?, "count": r.get::<_, i64>(1)? })))?
        .collect::<Result<_, _>>()?;
    let order = crate::stats::order_by(&PEOPLE_SORTS, b.sort.as_deref(), b.dir.as_deref(), "name COLLATE NOCASE, id");
    let page = crate::stats::page_number(Some(b.page));
    let mut args = args;
    args.push(PAGE_SIZE.into());
    args.push(((page - 1).saturating_mul(PAGE_SIZE)).into());
    let items: Vec<Value> = conn
        .prepare(&format!("SELECT id, name, has_image, titles, is_actor, is_director FROM ({all}) ORDER BY {order} LIMIT ? OFFSET ?"))?
        .query_map(params_from_iter(args.iter()), |r| {
            Ok(json!({
                "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "has_image": r.get::<_, bool>(2)?, "titles": r.get::<_, i64>(3)?,
                "is_actor": r.get::<_, bool>(4)?, "is_director": r.get::<_, bool>(5)?,
            }))
        })?
        .collect::<Result<_, _>>()?;
    Ok(json!({ "total": total, "page": page, "page_size": PAGE_SIZE, "kinds": kinds, "items": items }))
}

#[derive(Deserialize)]
pub struct PeopleQuery {
    kind: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    dir: Option<String>,
    page: Option<i64>,
}

/// `GET /api/people?kind=&q=&sort=&dir=&page=`: everybody credited in the libraries, a page at a time.
pub async fn get_people(State(app): State<App>, user: AuthUser, Query(q): Query<PeopleQuery>) -> ApiResult {
    let answer = app
        .db
        .call(move |c| {
            let access = Access::for_user(c, &user)?;
            people(c, &PeopleBrowse { kind: q.kind, q: q.q, sort: q.sort, dir: q.dir, page: q.page.unwrap_or(1), access })
        })
        .await?;
    Ok(Json(answer))
}

#[derive(Deserialize)]
pub struct TitlesQuery {
    #[serde(rename = "type")]
    kind: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    dir: Option<String>,
    page: Option<i64>,
}

/// `GET /api/libraries/{id}/titles?type=&q=&sort=&dir=&page=`: every title in a library, a page at a time.
pub async fn get_titles(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Query(q): Query<TitlesQuery>) -> ApiResult {
    let answer = app
        .db
        .call(move |c| {
            let access = Access::for_user(c, &user)?;
            // A library Jellyfin keeps this person out of is not there, as one that does not exist is not.
            if !access.may_see_library(&crate::db::norm_id(&id)) {
                return Ok(None);
            }
            let b = Browse { library_id: id, kind: q.kind, q: q.q, sort: q.sort, dir: q.dir, page: q.page.unwrap_or(1), access };
            titles(c, &b).map(Some)
        })
        .await?;
    Ok(Json(answer.ok_or_else(|| crate::state::ApiError::not_found("Library"))?))
}

#[cfg(test)]
mod tests {
    /// A page number from the address is held to what `stats::page_number` allows: multiplied out as it came, a large
    /// one overflowed (a panic in a debug build, and in a release build a negative offset SQLite reads as the first page).
    #[test]
    fn a_page_far_past_the_end_is_an_empty_page_never_a_panic() {
        let b = super::Browse { page: i64::MAX, ..Default::default() };
        let (_, args) = super::titles_sql(&b, "t.name");
        assert!(matches!(args.last(), Some(crate::db::rusqlite::types::Value::Integer(n)) if *n > 0));
    }

    use super::*;
    use serde_json::json;

    fn library() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::db::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            "INSERT INTO items(id, library_id, type, name, production_year, date_created, size_bytes, runtime_s, image_tag, removed, updated_at) VALUES
               ('bbb', 'films', 'Movie', 'Big Buck Bunny', 2008, 300, 4000000000, 600, 'tag1', 0, 0),
               ('sin', 'films', 'Movie', 'sintel', 2010, 100, 2000000000, 888, NULL, 0, 0),
               ('tos', 'films', 'Movie', 'Tears of Steel', 2012, 200, 3000000000, 734, 'tag2', 0, 0),
               ('gone', 'films', 'Movie', 'Elephants Dream', 2006, 50, 1000, 600, NULL, 1, 0),
               ('lo', 'shows', 'Series', 'Low Orbit', 2020, 400, NULL, NULL, 'tag3', 0, 0),
               ('lo-s1', 'shows', 'Season', 'Season 1', 2020, 400, NULL, NULL, NULL, 0, 0),
               ('cos', 'films', 'Video', 'Cosmos Laundromat', 2015, 500, 500000000, 720, NULL, 0, 0);
             INSERT INTO items(id, library_id, type, name, series_id, parent_index_number, index_number, size_bytes, path, removed, updated_at) VALUES
               ('lo1', 'shows', 'Episode', 'One', 'lo', 1, 1, 700000000, '/s/1.mkv', 0, 0),
               ('lo2', 'shows', 'Episode', 'Two', 'lo', 1, 2, 800000000, '/s/2.mkv', 0, 0),
               ('lo3', 'shows', 'Episode', 'Three', 'lo', 1, 3, NULL, NULL, 0, 0);",
        )
        .unwrap();
        c
    }

    fn names(v: &Value) -> Vec<String> {
        v["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect()
    }

    fn of(library: &str) -> Browse {
        Browse { library_id: library.into(), page: 1, access: Access::everything(), ..Default::default() }
    }

    /// FinStats follows Jellyfin: a library a person is kept out of lists nothing to them, and a title Jellyfin hides from
    /// them (a rating cap, a tag) is not among a library's titles.
    #[test]
    fn a_person_is_listed_only_what_jellyfin_lets_them_see() {
        let mut c = library();
        c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('bob', 'bob', 0, 0), ('kid', 'kid', 0, 0);").unwrap();
        crate::access::store(&c, "bob", &crate::access::Policy { all: false, libraries: vec!["shows".into()], hides: None }).unwrap();
        let bob = Access::of(&c, "bob", false).unwrap();
        assert_eq!(names(&titles(&c, &Browse { access: bob.clone(), ..of("films") }).unwrap()), Vec::<String>::new());
        assert_eq!(names(&titles(&c, &Browse { access: bob, ..of("shows") }).unwrap()), ["Low Orbit"]);
        crate::access::store(&c, "kid", &crate::access::Policy { all: true, libraries: vec![], hides: Some("r".into()) }).unwrap();
        crate::access::store_visible(&mut c, "kid", "r", &["bbb".into(), "sin".into()]).unwrap();
        let kid = titles(&c, &Browse { access: Access::of(&c, "kid", false).unwrap(), ..of("films") }).unwrap();
        assert_eq!((names(&kid), kid["total"].as_i64()), (vec!["Big Buck Bunny".to_string(), "sintel".to_string()], Some(2)));
        assert_eq!(kid["types"], json!([{ "type": "Movie", "count": 2 }]), "nor counted among its kinds");
        assert_eq!(names(&titles(&c, &Browse { library_id: "films".into(), page: 1, ..Default::default() }).unwrap()), Vec::<String>::new(), "a browse that names nobody's access sees nothing");
    }

    /// A show is counted and weighed by the episodes of it they are listed: an episode hidden inside it does not show in
    /// the numbers on its card either.
    #[test]
    fn a_show_counts_only_the_episodes_they_may_see() {
        let mut c = library();
        c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('kid', 'kid', 0, 0);").unwrap();
        crate::access::store(&c, "kid", &crate::access::Policy { all: true, libraries: vec![], hides: Some("r".into()) }).unwrap();
        crate::access::store_visible(&mut c, "kid", "r", &["lo".into(), "lo1".into()]).unwrap();
        let shows = titles(&c, &Browse { access: Access::of(&c, "kid", false).unwrap(), sort: Some("size".into()), ..of("shows") }).unwrap();
        assert_eq!(names(&shows), ["Low Orbit"]);
        assert_eq!((shows["items"][0]["episodes"].as_i64(), shows["items"][0]["size_bytes"].as_i64()), (Some(1), Some(700_000_000)));
    }

    #[test]
    fn a_library_lists_its_titles_by_name_and_nothing_else() {
        let c = library();
        let v = titles(&c, &of("films")).unwrap();
        assert_eq!(names(&v), ["Big Buck Bunny", "Cosmos Laundromat", "sintel", "Tears of Steel"], "a title Jellyfin removed is not here, and case does not decide the order");
        assert_eq!(v["total"], 4);
        assert_eq!(v["types"], json!([{ "type": "Movie", "count": 3 }, { "type": "Video", "count": 1 }]));
        let shows = titles(&c, &of("shows")).unwrap();
        assert_eq!(names(&shows), ["Low Orbit"], "a show, not its seasons or episodes");
        let lo = &shows["items"][0];
        assert_eq!((lo["episodes"].as_i64(), lo["size_bytes"].as_i64()), (Some(2), Some(1_500_000_000)), "its episodes that are files, and what they weigh");
        let bbb = &v["items"][0];
        assert_eq!((bbb["id"].as_str(), bbb["year"].as_i64(), bbb["has_image"].as_bool(), bbb["image_item_id"].as_str()), (Some("bbb"), Some(2008), Some(true), Some("bbb")));
        assert_eq!(v["items"][2]["has_image"], false);
    }

    #[test]
    fn titles_are_sorted_filtered_and_paged_on_the_server() {
        let c = library();
        let sorted = |sort: &str, dir: &str| names(&titles(&c, &Browse { sort: Some(sort.into()), dir: Some(dir.into()), ..of("films") }).unwrap());
        assert_eq!(sorted("added", "desc"), ["Cosmos Laundromat", "Big Buck Bunny", "Tears of Steel", "sintel"]);
        assert_eq!(sorted("year", "asc"), ["Big Buck Bunny", "sintel", "Tears of Steel", "Cosmos Laundromat"]);
        assert_eq!(sorted("size", "desc"), ["Big Buck Bunny", "Tears of Steel", "sintel", "Cosmos Laundromat"]);
        assert_eq!(sorted("name", "desc"), ["Tears of Steel", "sintel", "Cosmos Laundromat", "Big Buck Bunny"]);
        assert_eq!(sorted("t.id; DROP TABLE items", "asc"), ["Big Buck Bunny", "Cosmos Laundromat", "sintel", "Tears of Steel"], "an unknown sort is by name");
        let found = titles(&c, &Browse { q: Some("of tears".into()), ..of("films") }).unwrap();
        assert_eq!((names(&found), found["total"].as_i64()), (vec!["Tears of Steel".to_string()], Some(1)), "every word, in any order");
        let videos = titles(&c, &Browse { kind: Some("Video".into()), ..of("films") }).unwrap();
        assert_eq!(names(&videos), ["Cosmos Laundromat"]);
        assert_eq!(videos["types"].as_array().unwrap().len(), 2, "the types a library holds, whatever the filter");
        let nothing = titles(&c, &Browse { kind: Some("Episode".into()), ..of("shows") }).unwrap();
        assert_eq!(nothing["total"], 0, "an episode is not a title of its own here");
    }

    #[test]
    fn a_page_is_sixty_titles_and_the_next_one_follows() {
        let c = library();
        let mut tx = String::from("INSERT INTO items(id, library_id, type, name, removed, updated_at) VALUES ");
        tx.push_str(&(0..130).map(|n| format!("('m{n:03}', 'big', 'Movie', 'Film {n:03}', 0, 0)")).collect::<Vec<_>>().join(", "));
        c.execute_batch(&tx).unwrap();
        let page = |p: i64| titles(&c, &Browse { page: p, ..of("big") }).unwrap();
        let (one, three) = (page(1), page(3));
        assert_eq!((one["total"].as_i64(), one["page_size"].as_i64(), one["items"].as_array().unwrap().len()), (Some(130), Some(PAGE_SIZE), 60));
        assert_eq!(names(&three), ["Film 120", "Film 121", "Film 122", "Film 123", "Film 124", "Film 125", "Film 126", "Film 127", "Film 128", "Film 129"]);
        assert_eq!(page(9)["items"].as_array().unwrap().len(), 0);
    }

    fn cast(c: &Connection) {
        c.execute_batch(
            "INSERT INTO item_people(item_id, person_id, kind, name, sort, has_image) VALUES
               ('bbb', 'ada', 'Actor', 'Ada Lovelace', 0, 1), ('sin', 'ada', 'Actor', 'Ada Lovelace', 0, 1),
               ('lo', 'ada', 'Actor', 'Ada Lovelace', 0, 1), ('tos', 'bo', 'Director', 'bo Diddley', 0, 0),
               ('tos', 'cy', 'Actor', 'Cy Young', 1, 0), ('tos', 'cy', 'Director', 'Cy Young', 0, 0),
               ('gone', 'dee', 'Actor', 'Dee Gone', 0, 1);",
        )
        .unwrap();
    }

    fn everybody() -> PeopleBrowse {
        PeopleBrowse { page: 1, access: Access::everything(), ..Default::default() }
    }

    /// Everybody credited on a title the library still holds, once, by name; somebody only in a removed title is gone.
    #[test]
    fn everybody_in_the_library_is_listed_once_by_name() {
        let c = library();
        cast(&c);
        let v = people(&c, &everybody()).unwrap();
        assert_eq!(names(&v), ["Ada Lovelace", "bo Diddley", "Cy Young"]);
        assert_eq!(v["total"], 3);
        let ada = &v["items"][0];
        assert_eq!((ada["id"].as_str(), ada["titles"].as_i64(), ada["has_image"].as_bool(), ada["is_actor"].as_bool(), ada["is_director"].as_bool()), (Some("ada"), Some(3), Some(true), Some(true), Some(false)));
        let cy = &v["items"][2];
        assert_eq!((cy["titles"].as_i64(), cy["is_actor"].as_bool(), cy["is_director"].as_bool()), (Some(1), Some(true), Some(true)), "acting in and directing one title is one title");
        assert_eq!(v["kinds"], json!([{ "kind": "Actor", "count": 2 }, { "kind": "Director", "count": 2 }]));
    }

    #[test]
    fn people_are_searched_filtered_sorted_and_paged_on_the_server() {
        let c = library();
        cast(&c);
        let get = |b: PeopleBrowse| names(&people(&c, &b).unwrap());
        assert_eq!(get(PeopleBrowse { kind: Some("Director".into()), ..everybody() }), ["bo Diddley", "Cy Young"]);
        assert_eq!(get(PeopleBrowse { q: Some("young".into()), ..everybody() }), ["Cy Young"]);
        assert_eq!(get(PeopleBrowse { sort: Some("titles".into()), dir: Some("desc".into()), ..everybody() }), ["Ada Lovelace", "bo Diddley", "Cy Young"]);
        assert_eq!(get(PeopleBrowse { sort: Some("name".into()), dir: Some("desc".into()), ..everybody() }), ["Cy Young", "bo Diddley", "Ada Lovelace"]);
        assert_eq!(get(PeopleBrowse { sort: Some("p.id; DROP TABLE items".into()), ..everybody() }), ["Ada Lovelace", "bo Diddley", "Cy Young"], "an unknown sort is by name");
        assert_eq!(people(&c, &PeopleBrowse { page: i64::MAX, ..everybody() }).unwrap()["items"], json!([]), "a page far past the end is empty");
    }

    /// Somebody is listed only for titles Jellyfin lets the person asking see, and counted on those alone.
    #[test]
    fn a_person_is_shown_only_the_people_in_what_jellyfin_lets_them_see() {
        let c = library();
        cast(&c);
        c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('bob', 'bob', 0, 0);").unwrap();
        crate::access::store(&c, "bob", &crate::access::Policy { all: false, libraries: vec!["shows".into()], hides: None }).unwrap();
        let v = people(&c, &PeopleBrowse { access: Access::of(&c, "bob", false).unwrap(), ..everybody() }).unwrap();
        assert_eq!((names(&v), v["items"][0]["titles"].as_i64()), (vec!["Ada Lovelace".to_string()], Some(1)));
        assert_eq!(names(&people(&c, &PeopleBrowse { page: 1, ..Default::default() }).unwrap()), Vec::<String>::new(), "a browse that names nobody's access sees nothing");
    }

    #[test]
    fn a_library_is_read_by_its_index() {
        let c = library();
        let (sql, args) = titles_sql(&of("films"), "t.name COLLATE NOCASE");
        let plan: String = c
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(crate::db::rusqlite::params_from_iter(args.iter()), |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(plan.contains("idx_items_library"), "{plan}");
    }
}
