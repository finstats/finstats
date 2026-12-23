//! `/api/me/recommendations*`: every endpoint acts on the caller and takes no `user_id`, like the watchlist. Nobody, an
//! administrator included, reads another person's recommendations or what they told them.

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use serde_json::json;

use super::Domain;
use super::features::Kind;
use super::serve::{self, Chance};
use crate::access::Access;
use crate::auth::{AuthUser, JellyfinAdmin};
use crate::db;
use crate::i18n::t;
use crate::ids;
use crate::state::{ApiError, ApiResult, App};

fn bad(key: &str) -> ApiError {
    ApiError::bad_request(t(&format!("server.recommend.{key}"), &[]))
}

fn domain(kind: &str) -> Result<Domain, ApiError> {
    Domain::parse(kind).ok_or_else(|| bad("bad_kind"))
}

fn server_chance(app: &App) -> Chance {
    let s = app.settings();
    Chance { randomness: s.recommend_randomness, wildcard_pct: s.recommend_wildcard_pct }
}

#[derive(Deserialize)]
pub struct DrawQuery {
    kind: String,
    count: Option<usize>,
    feature: Option<String>,
    /// `1`: what they already watched may be drawn too (marked `seen`).
    #[serde(default)]
    seen: Option<u8>,
    /// `0`: no collection cards, each film on its own.
    #[serde(default)]
    collections: Option<u8>,
    /// `1`: their best matches in order rather than a draw.
    #[serde(default)]
    best: Option<u8>,
}

/// `GET /api/me/recommendations?kind=movie|show[&count=10][&feature=genre:action][&seen=1][&collections=0][&best=1]`: a
/// new draw each time, or with `best=1` their best matches in order. Three or more of one Jellyfin collection among the
/// best matches come as one item of `type` `BoxSet` (as Jellyfin calls a collection), its films in `items`, unless
/// `collections=0`. Every item has `match`, 0 to 100.
pub async fn get(State(app): State<App>, user: AuthUser, Query(q): Query<DrawQuery>) -> ApiResult {
    let d = domain(&q.kind)?;
    if q.feature.as_deref().is_some_and(|f| Kind::of(f).is_none()) {
        return Err(bad("bad_target"));
    }
    let server = server_chance(&app);
    let (items, blocked, computed_at) = app
        .db
        .call(move |c| {
            let access = Access::for_user(c, &user)?;
            let (chance, ..) = serve::chance(c, &user.id, server)?;
            let ask = serve::Ask { domain: d, feature: q.feature.as_deref(), count: q.count.unwrap_or(10), seen: q.seen == Some(1), collections: q.collections != Some(0), best: q.best == Some(1) };
            let items = serve::draw(c, &user.id, &access, ask, chance, db::now(), rand::random::<f64>)?;
            // A filter on something they blocked: the page says so and offers to undo it, rather than showing nothing.
            let blocked = match &q.feature {
                Some(f) => c.query_row("SELECT EXISTS (SELECT 1 FROM rec_blocks WHERE user_id = ?1 AND target = ?2)", [&user.id, f], |r| r.get::<_, bool>(0))?,
                None => false,
            };
            let computed_at: Option<i64> = c.query_row("SELECT MAX(computed_at) FROM rec_scores WHERE user_id = ?1", [&user.id], |r| r.get(0))?;
            Ok((items, blocked, computed_at))
        })
        .await?;
    Ok(Json(json!({ "items": items, "feature_blocked": blocked, "computed_at": computed_at })))
}

/// `GET /api/plugin/home`: everybody's picks for the Jellyfin plugin (`export::home`), with a Jellyfin administrator's
/// key. The one place anybody but the person reads their picks: the plugin shows each person their own, in Jellyfin.
/// Row titles are in the language of `Accept-Language`, which the plugin sets to the Jellyfin server's.
pub async fn plugin_home(State(app): State<App>, admin: JellyfinAdmin) -> ApiResult {
    plugin_home_with(State(app), admin, Json(PluginAsk::default())).await
}

/// What the plugin may add to its question.
#[derive(Deserialize, Default)]
pub struct PluginAsk {
    #[serde(default)]
    seasons: Vec<super::export::Season>,
}

/// `POST /api/plugin/home`: the same, with the seasons of the plugin's settings (`export::Season`).
pub async fn plugin_home_with(State(app): State<App>, _admin: JellyfinAdmin, Json(ask): Json<PluginAsk>) -> ApiResult {
    let server = server_chance(&app);
    let now = db::now();
    let extra = super::export::Extra { trending: super::trending::current(&app, now).await, seasons: ask.seasons };
    let v = app.db.call(move |c| super::export::home(c, server, now, rand::random::<f64>, &extra)).await?;
    Ok(Json(v))
}

/// `GET /api/me/recommendations/why/{item_id}`: why a title is a match for the caller (`serve::why`).
pub async fn why(State(app): State<App>, user: AuthUser, Path(item): Path<String>) -> ApiResult {
    let item = ids::asked(&item);
    let found = app
        .db
        .call(move |c| {
            let access = Access::for_user(c, &user)?;
            serve::why(c, &user.id, &access, &item)
        })
        .await?;
    found.map(Json).ok_or_else(|| ApiError::not_found("Film or show"))
}

#[derive(Deserialize)]
pub struct ItemBody {
    item_id: String,
}

/// `POST /api/me/recommendations/opened`: the caller opened a title they were shown.
pub async fn opened(State(app): State<App>, user: AuthUser, Json(b): Json<ItemBody>) -> ApiResult {
    let item = ids::asked(&b.item_id);
    if !app.db.call(move |c| serve::opened(c, &user.id, &item, db::now())).await? {
        return Err(ApiError::not_found("Film or show"));
    }
    Ok(Json(json!({ "ok": true })))
}

/// `GET /api/me/recommendations/feedback/{item_id}`: the caller's thumb and rating for a title.
pub async fn get_feedback(State(app): State<App>, user: AuthUser, Path(item): Path<String>) -> ApiResult {
    let item = ids::asked(&item);
    match app.db.call(move |c| serve::feedback(c, &user.id, &item)).await? {
        Some((thumb, rating)) => Ok(Json(json!({ "thumb": thumb, "rating": rating }))),
        None => Err(ApiError::not_found("Film or show")),
    }
}

#[derive(Deserialize)]
pub struct FeedbackBody {
    thumb: i64,
    rating: Option<i64>,
}

/// `PUT /api/me/recommendations/feedback/{item_id}` with `{thumb: -1|0|1, rating: 1..5|null}`. Both empty forgets it.
pub async fn put_feedback(State(app): State<App>, user: AuthUser, Path(item): Path<String>, Json(b): Json<FeedbackBody>) -> ApiResult {
    let item = ids::asked(&item);
    if !(-1..=1).contains(&b.thumb) {
        return Err(bad("bad_thumb"));
    }
    if b.rating.is_some_and(|r| !(1..=5).contains(&r)) {
        return Err(bad("bad_rating"));
    }
    if !app.db.call(move |c| serve::set_feedback(c, &user.id, &item, b.thumb, b.rating, db::now())).await? {
        return Err(ApiError::not_found("Film or show"));
    }
    super::wake();
    Ok(Json(json!({ "thumb": b.thumb, "rating": b.rating })))
}

/// A target as somebody asked for it: a title's id as FinStats keeps it (`ids::asked`); a feature as the answers give it.
fn asked_target(raw: &str) -> String {
    match raw.strip_prefix("title:") {
        Some(id) => format!("title:{}", ids::asked(id)),
        None => raw.to_string(),
    }
}

#[derive(Deserialize)]
pub struct TargetQuery {
    target: String,
}

/// `GET /api/me/recommendations/blocks`: everything the caller asked never to be recommended.
pub async fn get_blocks(State(app): State<App>, user: AuthUser) -> ApiResult {
    let blocks = app.db.call(move |c| serve::blocks(c, &user.id)).await?;
    Ok(Json(json!({ "blocks": blocks })))
}

/// `GET /api/me/recommendations/blocks/preview?target=…`: what a block would hide, for the warning before it.
pub async fn preview_block(State(app): State<App>, _user: AuthUser, Query(q): Query<TargetQuery>) -> ApiResult {
    let target = asked_target(&q.target);
    match app.db.call(move |c| serve::target(c, &target)).await? {
        Some((target, label, movies, shows)) => Ok(Json(json!({ "target": target, "label": label, "movies": movies, "shows": shows }))),
        None => Err(bad("bad_target")),
    }
}

/// `POST /api/me/recommendations/blocks` with `{target}`: a title (`title:<id>`) or a feature (`genre:horror`).
pub async fn add_block(State(app): State<App>, user: AuthUser, Json(q): Json<TargetQuery>) -> ApiResult {
    let target = asked_target(&q.target);
    if !app.db.call(move |c| serve::block(c, &user.id, &target, db::now())).await? {
        return Err(bad("bad_target"));
    }
    super::wake();
    Ok(Json(json!({ "ok": true })))
}

/// `DELETE /api/me/recommendations/blocks?target=…`: undo a block.
pub async fn remove_block(State(app): State<App>, user: AuthUser, Query(q): Query<TargetQuery>) -> ApiResult {
    let target = asked_target(&q.target);
    app.db.call(move |c| serve::unblock(c, &user.id, &target)).await?;
    super::wake();
    Ok(Json(json!({ "ok": true })))
}

/// `GET /api/me/recommendations/preferences`.
pub async fn get_preferences(State(app): State<App>, user: AuthUser) -> ApiResult {
    let prefs = app.db.call(move |c| serve::preferences(c, &user.id)).await?;
    Ok(Json(json!({ "preferences": prefs })))
}

#[derive(Deserialize)]
pub struct PreferenceBody {
    feature: String,
    level: i64,
}

/// `PUT /api/me/recommendations/preferences` with `{feature, level}`: love 2, like 1, dislike -1, avoid -2, 0 forgets.
pub async fn put_preference(State(app): State<App>, user: AuthUser, Json(b): Json<PreferenceBody>) -> ApiResult {
    if !(-2..=2).contains(&b.level) {
        return Err(bad("bad_level"));
    }
    if !app.db.call(move |c| serve::set_preference(c, &user.id, &b.feature, b.level, db::now())).await? {
        return Err(bad("bad_target"));
    }
    super::wake();
    Ok(Json(json!({ "ok": true })))
}

/// `GET /api/me/recommendations/settings`: the caller's randomness and wildcard share, their own and the server's.
pub async fn get_settings(State(app): State<App>, user: AuthUser) -> ApiResult {
    let server = server_chance(&app);
    let (used, own_r, own_w) = app.db.call(move |c| serve::chance(c, &user.id, server)).await?;
    Ok(Json(json!({
        "randomness": used.randomness, "wildcard_pct": used.wildcard_pct,
        "own_randomness": own_r, "own_wildcard_pct": own_w,
        "server_randomness": server.randomness, "server_wildcard_pct": server.wildcard_pct,
    })))
}

#[derive(Deserialize)]
pub struct ChanceBody {
    randomness: Option<i64>,
    wildcard_pct: Option<i64>,
}

/// `PUT /api/me/recommendations/settings` with `{randomness: 0..100|null, wildcard_pct: 0..50|null}`; null is the server's.
pub async fn put_settings(State(app): State<App>, user: AuthUser, Json(b): Json<ChanceBody>) -> ApiResult {
    if b.randomness.is_some_and(|r| !(0..=100).contains(&r)) {
        return Err(bad("bad_randomness"));
    }
    if b.wildcard_pct.is_some_and(|w| !(0..=50).contains(&w)) {
        return Err(bad("bad_wildcards"));
    }
    app.db.call(move |c| serve::set_chance(c, &user.id, b.randomness, b.wildcard_pct, db::now())).await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct FeaturesQuery {
    kind: Option<String>,
    of: Option<String>,
    q: Option<String>,
}

/// `GET /api/me/recommendations/features?[kind=movie|show][&of=genre][&q=…]`: what can be filtered on, preferred or
/// blocked, the most common first.
pub async fn get_features(State(app): State<App>, _user: AuthUser, Query(q): Query<FeaturesQuery>) -> ApiResult {
    let d = q.kind.as_deref().map(domain).transpose()?;
    let of = match q.of.as_deref() {
        None => None,
        Some(code) => Some(Kind::ALL.into_iter().find(|k| k.code() == code).ok_or_else(|| bad("bad_target"))?),
    };
    let query = q.q.unwrap_or_default();
    if query.chars().count() > 100 {
        return Err(bad("bad_target"));
    }
    let found = app.db.call(move |c| serve::features(c, d, of, &query, 50)).await?;
    Ok(Json(json!({ "features": found })))
}
