//! Router, admin endpoints, image proxy and the embedded web UI.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::web;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, HOST, ORIGIN};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, delete, get, post, put};
use axum::{Extension, Json, Router};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};

use crate::artwork::{self, Picture};
use crate::audit::{self, Actor};
use crate::auth::{self, AuthUser, Historian, JellyfinAdmin, Manager};
use crate::state::{ApiError, ApiResult, App, Settings};
use crate::db::rusqlite::OptionalExtension;
use crate::{changelog, db, groups, i18n, import, pipeline, profile, recap, recent, security, services, stats, streamystats, sync, timeline};

pub fn router(app: App) -> Router {
    let api = Router::new()
        .route("/status", get(auth::status))
        .route("/setup/test", post(auth::setup_test))
        .route("/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/quick-connect", get(crate::quick_connect::offered).post(crate::quick_connect::start))
        .route("/auth/quick-connect/{id}", post(crate::quick_connect::ask).delete(crate::quick_connect::give_up))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/summary", get(stats::summary))
        .route("/now-playing", get(stats::now_playing))
        .route("/live", get(crate::live::connect))
        .route("/stats/overview", get(stats::overview))
        .route("/stats/top", get(stats::top_handler))
        .route("/stats/heatmap", get(stats::heatmap_handler))
        .route("/stats/playback", get(stats::playback))
        .route("/stats/insights", get(stats::insights))
        .route("/stats/split", get(stats::split))
        .route("/stats/spans", get(stats::spans_handler))
        .route("/stats/files", get(stats::file_signals))
        .route("/stats/groups", get(groups::groups))
        .route("/library/insights", get(stats::library_insights))
        .route("/library/recent", get(recent::recently_added))
        .route("/server", get(stats::server))
        .route("/jellyfin/jobs", get(crate::jobs::jobs))
        .route("/recap", get(recap::recap))
        .route("/recap/cards/{chapter}", get(story_card))
        .route("/recap/cards.zip", get(story_zip))
        .route("/changelog", get(changelog::changelog))
        .route("/licenses", get(crate::licenses::licenses))
        .route("/activity", get(stats::activity))
        .route("/activity/{id}", get(stats::activity_detail))
        .route("/activity/{id}", axum::routing::put(stats::activity_set_deleted))
        .route("/users", get(stats::users))
        .route("/users/{id}", get(stats::user_detail))
        .route("/users/{id}/shows", get(profile::shows))
        .route("/users/{id}/timeline", get(timeline::timeline))
        .route("/me/seen", post(profile::mark_seen))
        .route("/me/watchlist", get(crate::watchlist::list_mine).post(crate::watchlist::add_mine))
        .route("/me/watchlist/keys", get(crate::watchlist::keys_mine))
        .route("/me/watchlist/{id}", delete(crate::watchlist::remove_mine))
        .route("/me/recommendations", get(crate::recommend::http::get))
        .route("/me/recommendations/opened", post(crate::recommend::http::opened))
        .route("/me/recommendations/why/{item_id}", get(crate::recommend::http::why))
        .route("/me/recommendations/feedback/{item_id}", get(crate::recommend::http::get_feedback).put(crate::recommend::http::put_feedback))
        .route("/me/recommendations/blocks", get(crate::recommend::http::get_blocks).post(crate::recommend::http::add_block).delete(crate::recommend::http::remove_block))
        .route("/me/recommendations/blocks/preview", get(crate::recommend::http::preview_block))
        .route("/me/recommendations/preferences", get(crate::recommend::http::get_preferences).put(crate::recommend::http::put_preference))
        .route("/me/recommendations/settings", get(crate::recommend::http::get_settings).put(crate::recommend::http::put_settings))
        .route("/me/recommendations/features", get(crate::recommend::http::get_features))
        .route("/plugin/home", get(crate::recommend::http::plugin_home).post(crate::recommend::http::plugin_home_with))
        .route("/libraries", get(stats::libraries))
        .route("/libraries/{id}", get(stats::library_detail))
        .route("/libraries/{id}/titles", get(crate::browse::get_titles))
        .route("/items/{id}", get(stats::item_detail))
        .route("/people", get(crate::browse::get_people))
        .route("/people/{id}", get(stats::person_detail))
        .route("/search", get(stats::search))
        .route("/events", get(stats::events))
        .route("/audit", get(crate::audit::audit))
        .route("/me/public-profile", get(crate::public::get_mine).put(crate::public::put_mine))
        .route("/me/appearance", get(crate::appearance::get_mine).put(crate::appearance::put_mine))
        .route("/me/welcomed", put(crate::welcome::put_mine))
        .route("/me/public-profile/reset", post(crate::public::reset_mine))
        .route("/public-profiles", get(crate::public::list))
        .route("/public-profiles/{id}", delete(crate::public::take_down))
        // Read without an account: what one person published, to anyone holding the link, and nothing else.
        .route("/public/{token}", get(crate::public::read))
        .route("/public/{token}/img/{item_id}", get(public_item_image))
        .route("/public/{token}/avatar", get(public_avatar))
        .route("/keys", get(crate::keys::list).post(crate::keys::create))
        .route("/keys/permissions", get(crate::keys::permissions))
        .route("/keys/verify", get(crate::keys::verify))
        .route("/keys/templates", post(crate::keys::save_template))
        .route("/keys/templates/{id}", delete(crate::keys::remove_template))
        .route("/keys/{id}", put(crate::keys::update).delete(crate::keys::revoke))
        .route("/keys/{id}/roll", post(crate::keys::roll))
        .route("/openapi.json", get(crate::openapi::openapi))
        .route("/calendar.ics", get(crate::ical::feed))
        .route("/upcoming.ics", get(crate::ical::export))
        .route("/security", get(security::overview))
        .route("/security/alerts", get(security::alerts))
        .route("/security/alerts/resolve-all", post(security::resolve_all))
        .route("/security/alerts/{id}/resolve", post(security::resolve))
        .route("/security/alerts/{id}/reopen", post(security::reopen))
        .route("/security/database", post(security::download_database))
        .route("/img/item/{id}", get(item_image))
        .route("/theme/item/{id}", get(item_theme))
        .route("/img/user/{id}", get(user_image))
        .route("/img/arr/{service_id}/{media_id}", get(arr_image))
        .route("/upcoming", get(pipeline::upcoming))
        .route("/requests", get(pipeline::requests))
        .route("/requests/summary", get(pipeline::requests_summary))
        .route("/downloads", get(crate::downloads::downloads))
        .route("/downloads/history", get(pipeline::download_history))
        .route("/notifications", get(crate::notify::list))
        .route("/notifications/targets", post(crate::notify::create))
        .route("/notifications/targets/{id}", axum::routing::put(crate::notify::update).delete(crate::notify::remove))
        .route("/notifications/targets/{id}/test", post(crate::notify::test))
        .route("/notifications/history", get(crate::notify::history))
        .route("/settings", get(get_settings).put(put_settings))
        .route("/settings/public-ip", post(lookup_public_ip))
        .route("/outbound", get(crate::outbound::outbound))
        .route("/permissions", get(get_permissions))
        .route("/permissions/defaults", axum::routing::put(put_default_permissions))
        .route("/permissions/users/{id}", axum::routing::put(put_user_permissions))
        .route("/services", get(services::list).post(services::create))
        .route("/services/test", post(services::test_connection))
        .route("/services/{id}", axum::routing::put(services::update).delete(services::remove))
        .route("/tasks", get(get_tasks))
        .route("/tasks/{id}/run", post(run_task))
        .route("/tasks/{id}/triggers", axum::routing::put(put_triggers).delete(reset_triggers))
        // Backups run to hundreds of MB and are streamed to disk, never buffered.
        .route("/import/jellystat", post(import_jellystat).layer(DefaultBodyLimit::disable()))
        .route("/import/streamystats", post(import_streamystats).layer(DefaultBodyLimit::disable()))
        .route("/import/tautulli", get(tautulli_board).post(tautulli_upload).delete(tautulli_cancel).layer(DefaultBodyLimit::disable()))
        .route("/import/tautulli/run", post(tautulli_run))
        .route("/import/tautulli/misplaced", post(tautulli_misplaced))
        .route("/library/missing", get(library_missing))
        .route("/library/missing/{id}/candidates", get(missing_candidates))
        .route("/library/locate", post(locate_title))
        .route("/library/health", get(crate::health::get_summary))
        .route("/library/health/findings", get(crate::health::get_findings))
        .route("/library/health/dismiss", post(crate::health::post_dismiss))
        .route("/library/health/undismiss", post(crate::health::post_undismiss))
        .route("/server/capacity", get(crate::capacity::get_capacity))
        .route("/backups", get(list_backups).post(create_backup))
        .route("/backups/restore", post(restore_upload).layer(DefaultBodyLimit::disable()))
        .route("/backups/{name}", get(download_backup).put(set_backup_deleted))
        .route("/backups/{name}/restore", post(restore_stored))
        .fallback(|| async { ApiError::not_found("Endpoint") })
        .layer(middleware::from_fn_with_state(app.clone(), same_origin));

    // The same API once more, for the tools of the MCP server to ask in this process.
    let within = crate::mcp::Api(Router::new().nest("/api", api.clone()).with_state(app.clone()));

    Router::new()
        .nest("/api", api)
        .route("/mcp", any(crate::mcp::endpoint).layer(Extension(within)))
        // Where a client told 401 looks for a sign-in server. There is none, and the web UI's page is no answer to that.
        .route("/.well-known/{*path}", any(|| async { StatusCode::NOT_FOUND }))
        .route("/u/{token}", get(public_page))
        .route("/u/{token}/card.png", get(public_card))
        .route("/u/{token}/recap/{chapter}", get(public_story_card))
        .route("/u/{token}/recap.zip", get(public_story_zip))
        .fallback(static_handler)
        .layer(middleware::from_fn(security_headers))
        // The language the page reads in (Accept-Language), for whatever answers in words.
        .layer(middleware::from_fn(crate::i18n::middleware))
        // A backup is gzip already. Compressing it again gains nothing, and the doubly-encoded stream
        // broke off in browsers: downloads failed without a word.
        .layer(CompressionLayer::new().gzip(true).compress_when(compress_when()))
        .with_state(app)
}

/// What the compression layer compresses. A backup is gzip already: compressing it again gains nothing, and the doubly
/// encoded stream broke off in browsers, downloads failing without a word. A font is compressed already too. The web
/// UI's own files arrive compressed (`gzipped`), and an answer that says how it is encoded is left as it is.
fn compress_when() -> impl Predicate {
    DefaultPredicate::new().and(NotForContentType::new("application/gzip")).and(NotForContentType::new("font/"))
}

/// Whether an asset of this type gains anything from gzip: not a font or a picture, which are compressed already, but
/// an SVG, which is text.
fn worth_gzip(mime: &str) -> bool {
    !(mime.starts_with("font/") || mime.starts_with("image/") && mime != "image/svg+xml" || mime == "application/gzip" || mime.starts_with("application/octet-stream"))
}

/// A web UI file gzipped once and kept: they are the same until the next release, and were compressed again at every
/// request on the async threads (the world map alone is 450 KB).
fn gzipped(path: &str, etag: &str, data: &[u8]) -> std::sync::Arc<Vec<u8>> {
    /// Each file's ETag when it was compressed, and the compressed bytes.
    type Kept = std::collections::HashMap<String, (String, std::sync::Arc<Vec<u8>>)>;
    static KEPT: std::sync::OnceLock<std::sync::Mutex<Kept>> = std::sync::OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    if let Some((tag, gz)) = kept.lock().unwrap().get(path)
        && tag == etag
    {
        return gz.clone();
    }
    let mut enc = flate2::write::GzEncoder::new(Vec::with_capacity(data.len() / 3), flate2::Compression::best());
    let gz = std::sync::Arc::new(std::io::Write::write_all(&mut enc, data).and_then(|_| enc.finish()).unwrap_or_default());
    kept.lock().unwrap().insert(path.to_string(), (etag.to_string(), gz.clone()));
    gz
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers.get_all(axum::http::header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|e| {
        let mut parts = e.split(';');
        parts.next().is_some_and(|name| name.trim().eq_ignore_ascii_case("gzip")) && !parts.any(|q| q.trim().replace(' ', "") == "q=0")
    })
}

/// `spawn_blocking` in the request's language: an import, a restore or a Tautulli check run on a blocking thread says what
/// it says (progress, results, refusals) in the words of whoever started it.
fn blocking<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> tokio::task::JoinHandle<R> {
    let lang = crate::i18n::current();
    tokio::task::spawn_blocking(move || crate::i18n::within(lang, f))
}

// ---------------------------------------------------------------- middleware

/// Browsers attach `Origin` to cross-site writes. Refuse any write whose origin is not us.
/// (SameSite=Lax cookies already cover this; this is the second lock. A `Bearer` key needs neither:
/// no browser adds an `Authorization` header on its own.)
///
/// Behind a reverse proxy the browser's `Origin` is the public name while `Host` has been rewritten to
/// the internal one, so a proxy's `X-Forwarded-Host` is what the origin should match. But that header
/// is trusted **only** from a peer `FINSTATS_TRUST_PROXY` names, the same gate `client_ip` uses. Without a
/// trusted proxy a client sets `X-Forwarded-Host` itself, and honouring it would let any client vouch
/// for its own foreign `Origin` (`Origin: https://evil` + `X-Forwarded-Host: evil` sailed straight
/// through), which is the whole lock undone by one header.
async fn same_origin(State(app): State<App>, req: Request, next: Next) -> Response {
    let write = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if write && from_another_site(&app, &req) {
        return ApiError::new(StatusCode::FORBIDDEN, i18n::t("server.api.cross_site", &[])).into_response();
    }
    next.run(req).await
}

/// Whether a request comes from a page of another site ([`cross_site`]), told from its headers and who sent it.
pub(crate) fn from_another_site(app: &App, req: &Request) -> bool {
    let peer = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| c.0.ip());
    another_site(app, req.headers(), peer)
}

/// [`from_another_site`] for whoever holds the headers and the peer rather than the request (the live channel's
/// upgrade). The one place [`cross_site`]'s inputs are gathered: a write, a tool's call and the upgrade are judged by
/// the same reading of the same headers.
pub(crate) fn another_site(app: &App, h: &HeaderMap, peer: Option<std::net::IpAddr>) -> bool {
    let header = |name: &str| h.get(name).and_then(|v| v.to_str().ok());
    let from_proxy = peer.is_some_and(|ip| app.trust_proxy.trusts(ip));
    cross_site(header(ORIGIN.as_str()), header(HOST.as_str()), header("x-forwarded-host"), header("x-forwarded-proto"), from_proxy, &app.settings().public_url)
}

/// The same-origin decision, pulled out so it can be tested without a live request. A write is
/// cross-site when it carries both an `Origin` and a `Host` and the origin's host matches neither the
/// real `Host` nor (**only behind a trusted proxy**) the `X-Forwarded-Host`. A request with no
/// `Origin` (a native client, curl) is not judged here: it carries either the SameSite=Lax cookie, which a
/// browser attaches to a cross-site navigation only and never to a cross-site `fetch`, or a `Bearer` key,
/// which no browser adds on its own: a cross-site page cannot set `Authorization` without a CORS
/// preflight, and FinStats answers none.
///
/// Where FinStats is known to be reached by https, the page must be on https too: a believed proxy's `X-Forwarded-Proto`, or the
/// public address in Settings for a page on that address's own host. A page on plain http on the same host as FinStats
/// on https is another site.
fn cross_site(origin: Option<&str>, host: Option<&str>, forwarded: Option<&str>, forwarded_proto: Option<&str>, trust_proxy: bool, public_url: &str) -> bool {
    let (Some(origin), Some(host)) = (origin, host) else { return false };
    let (scheme, origin_host) = origin.split_once("://").unwrap_or(("", origin));
    // Some proxies pass the port on (`name:443`), which a browser leaves out of its `Origin` when it is the scheme's own.
    let own_port = if scheme.eq_ignore_ascii_case("https") { ":443" } else { ":80" };
    let bare = |h| str::strip_suffix(h, own_port).unwrap_or(h);
    // A client can set X-Forwarded-Host itself; only a trusted proxy's copy may vouch for the origin,
    // or `Origin: https://evil` + `X-Forwarded-Host: evil` would defeat the whole check.
    let forwarded = trust_proxy.then_some(forwarded).flatten().map(bare);
    if origin_host != bare(host) && Some(origin_host) != forwarded {
        return true;
    }
    let proxied = trust_proxy.then_some(forwarded_proto).flatten().and_then(|p| p.split(',').next()).map(str::trim).filter(|p| !p.is_empty());
    let public = public_url.trim().split_once("://").filter(|(_, rest)| rest.split('/').next().is_some_and(|h| h.eq_ignore_ascii_case(origin_host))).map(|(s, _)| s);
    // Only the weaker page is another site: an https page where a proxy says http is TLS that ended one proxy earlier.
    let https = crate::auth::means_https;
    !https(scheme) && (proxied.is_some_and(https) || public.is_some_and(https))
}

pub(crate) async fn security_headers(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let mut resp = next.run(req).await;
    harden(&path, resp.headers_mut());
    resp
}

/// The headers every answer carries. `same-origin` opener policy: a page that opened FinStats in a new tab cannot later
/// send that tab somewhere else, a sign-in page of its own included. The API is read by FinStats' own pages alone, so
/// another site may not load it (`Cross-Origin-Resource-Policy`), and an API answer that says nothing about caching is
/// kept by no cache: most are somebody's own viewing, and a public profile's must not outlive its link being reset.
fn harden(path: &str, h: &mut HeaderMap) {
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    h.insert("referrer-policy", HeaderValue::from_static("same-origin"));
    h.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin"));
    h.insert(
        "permissions-policy",
        HeaderValue::from_static(
            "camera=(), microphone=(), geolocation=(), payment=(), usb=(), serial=(), hid=(), bluetooth=(), midi=(), \
             display-capture=(), screen-wake-lock=(), accelerometer=(), gyroscope=(), magnetometer=(), browsing-topics=()",
        ),
    );
    h.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; \
             object-src 'none'; base-uri 'self'; frame-ancestors 'none'; form-action 'self'",
        ),
    );
    // FinUI's stylesheet is drawn in the asker's own preset (`appearance::of_request`): another site's page that loads it
    // must not be able to read who is signed in from it.
    if path == "/assets/finui.css" {
        h.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
    }
    if path.starts_with("/api/") || path == "/mcp" {
        h.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
        if !h.contains_key(CACHE_CONTROL) {
            h.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
    }
}

// ---------------------------------------------------------------- web UI

/// An asset and its ETag. What is sent `no-cache` (`web::kept`) a browser asks about at each load: one that already holds
/// this version is answered 304 and nothing else, or every stylesheet came down in full each time.
fn asset(headers: &HeaderMap, etag: &str, mime: &str, cache: &str, vary: Option<&str>, body: impl FnOnce() -> Body) -> Response {
    let mut r = Response::builder().header(CACHE_CONTROL, cache).header("etag", etag);
    if let Some(v) = vary {
        r = r.header("vary", v);
    }
    if artwork::not_modified(headers.get(axum::http::header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()), etag) {
        return r.status(StatusCode::NOT_MODIFIED).body(Body::empty()).unwrap();
    }
    r.header(CONTENT_TYPE, mime).body(body()).unwrap()
}

async fn static_handler(State(app): State<App>, headers: HeaderMap, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    // FinUI's styles, every component's file in one answer: one request on the critical path, no build step, in the
    // look the asker chose in Settings → Appearance. Theirs alone, so private: no cache between may hand it to another.
    if path == "assets/finui.css" {
        return match crate::finui::served_with(&crate::appearance::of_request(&app, &headers).await) {
            Ok(worn) => asset(&headers, &worn.etag, "text/css; charset=utf-8", "private, no-cache", Some("Cookie"), || Body::from(worn.body())),
            Err(e) => {
                tracing::error!("finui.css: {e:#}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        };
    }
    // FinMotion's styles, the same way: its springs and every part's file in one answer. The same for everybody.
    if path == "assets/finmotion.css" {
        return match crate::finmotion::served() {
            Ok((css, etag)) => asset(&headers, &etag, "text/css; charset=utf-8", "no-cache", None, || Body::from(css.as_str().to_owned())),
            Err(e) => {
                tracing::error!("finmotion.css: {e:#}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        };
    }
    // The public page is a template with holes in it; it is only ever served filled, from `/u/{token}`.
    if let Some(file) = web::file(path).filter(|_| !path.is_empty() && path != "public.html") {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        let cache = web::kept(path);
        let etag = file.etag;
        if !worth_gzip(mime.as_ref()) || file.data.len() < 256 {
            return asset(&headers, &etag, mime.as_ref(), cache, None, || Body::from(file.data.into_owned()));
        }
        let gzip = accepts_gzip(&headers);
        let mut r = asset(&headers, &etag, mime.as_ref(), cache, Some("Accept-Encoding"), || {
            if gzip { Body::from(gzipped(path, &etag, &file.data).as_ref().clone()) } else { Body::from(file.data.into_owned()) }
        });
        if gzip && r.status() == StatusCode::OK {
            r.headers_mut().insert(axum::http::header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        }
        return r;
    }
    if path.starts_with("assets/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Client-side routes: /users/abc, /settings, …
    match web::file("index.html") {
        Some(index) => Response::builder()
            .header(CONTENT_TYPE, "text/html; charset=utf-8")
            .header(CACHE_CONTROL, "no-cache")
            .body(Body::from(index.data.into_owned()))
            .unwrap(),
        None => (StatusCode::NOT_FOUND, "FinStats was built without its web UI").into_response(),
    }
}

// ---------------------------------------------------------------- images

const WIDTHS: [u32; 6] = [64, 96, 160, 300, 480, 1280];
const IMAGE_TTL: Duration = Duration::from_secs(7 * 86_400);
const MISSING_TTL: Duration = Duration::from_secs(86_400);

#[derive(Deserialize)]
struct ImageQuery {
    kind: Option<String>,
    w: Option<u32>,
}

fn sniff(bytes: &[u8]) -> &'static str {
    match bytes {
        [0xFF, 0xD8, ..] => "image/jpeg",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        [b'G', b'I', b'F', ..] => "image/gif",
        _ => "application/octet-stream",
    }
}

fn image_response(bytes: Vec<u8>) -> Response {
    Response::builder()
        .header(CONTENT_TYPE, sniff(&bytes))
        .header(CACHE_CONTROL, "private, max-age=604800")
        .body(Body::from(bytes))
        .unwrap()
}

/// Proxy + disk cache, so browsers never need to reach Jellyfin themselves (it is often
/// only reachable from the Docker network) and posters cost Jellyfin one resize each.
async fn cached_image(app: &App, cache_name: String, jf_path: String, width: u32) -> ApiResult<Response> {
    let jf = app.jellyfin();
    cached(app, cache_name, "Jellyfin", jf.map(|jf| async move { Ok(jf.image(&jf_path, width).await?.map(|(bytes, _)| bytes)) })).await
}

/// The disk cache around any image source: a fresh file is served as it is, a miss is remembered (as an empty
/// file) so grids of poster-less titles stay cheap, and when the source is down a stale poster beats a broken one.
/// `fetch` is `None` when there is nowhere to ask; it is only polled when the cache has no answer.
async fn cached<F>(app: &App, cache_name: String, source: &str, fetch: Option<F>) -> ApiResult<Response>
where
    F: std::future::Future<Output = anyhow::Result<Option<Vec<u8>>>>,
{
    let dir: PathBuf = app.data_dir.join("cache").join("img");
    let file = dir.join(&cache_name);
    if let Some(answer) = from_disk(&file).await {
        return answer;
    }
    let fetch = fetch.ok_or_else(|| ApiError::not_found("Image"))?;
    let failed = || -> ApiResult<Response> { Err(ApiError::new(StatusCode::BAD_GATEWAY, format!("Could not load the image from {source}"))) };
    // One request asks for a picture at a time; the others wait and are answered from the file it wrote.
    let flight = Fetches::one(&file);
    let _ours = flight.lock().await;
    if let Some(answer) = from_disk(&file).await {
        return answer;
    }
    if Fetches::failed_lately(&file) {
        return stale_or(&file, failed).await;
    }
    let fetched = fetch.await;
    tokio::fs::create_dir_all(&dir).await.ok();
    match fetched {
        Ok(Some(bytes)) => {
            write_whole(&file, &bytes).await;
            Ok(image_response(bytes))
        }
        Ok(None) => {
            write_whole(&file, b"").await;
            Err(ApiError::not_found("Image"))
        }
        Err(e) => {
            tracing::debug!("image fetch failed: {e:#}");
            Fetches::failed(&file);
            stale_or(&file, failed).await
        }
    }
}

/// What the disk cache answers by itself: a fresh picture, or a miss remembered. `None` when it has to be asked for.
async fn from_disk(file: &std::path::Path) -> Option<ApiResult<Response>> {
    let meta = tokio::fs::metadata(file).await.ok()?;
    let age = meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).unwrap_or(Duration::MAX);
    if meta.len() == 0 && age < MISSING_TTL {
        return Some(Err(ApiError::not_found("Image")));
    }
    if meta.len() > 0 && age < IMAGE_TTL {
        return tokio::fs::read(file).await.ok().map(|bytes| Ok(image_response(bytes)));
    }
    None
}

/// When the source is down, a stale poster beats a broken one.
async fn stale_or(file: &std::path::Path, otherwise: impl FnOnce() -> ApiResult<Response>) -> ApiResult<Response> {
    match tokio::fs::read(file).await {
        Ok(bytes) if !bytes.is_empty() => Ok(image_response(bytes)),
        _ => otherwise(),
    }
}

/// How long a picture the source failed to give is not asked for again: every repeat of a failing id went to Jellyfin.
const FAILED_TTL: Duration = Duration::from_secs(30);

/// The pictures being fetched now, one lock each, and those whose fetch failed a moment ago.
struct Fetches;

impl Fetches {
    fn flights() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, std::sync::Weak<tokio::sync::Mutex<()>>>> {
        static FLIGHTS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, std::sync::Weak<tokio::sync::Mutex<()>>>>> = std::sync::OnceLock::new();
        FLIGHTS.get_or_init(Default::default)
    }
    fn failures() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, std::time::Instant>> {
        static FAILED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, std::time::Instant>>> = std::sync::OnceLock::new();
        FAILED.get_or_init(Default::default)
    }
    /// The lock for one picture, shared with whoever is fetching it now; what nobody holds any more is forgotten.
    fn one(file: &std::path::Path) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        let mut flights = Self::flights().lock().unwrap();
        if let Some(lock) = flights.get(file).and_then(std::sync::Weak::upgrade) {
            return lock;
        }
        flights.retain(|_, w| w.strong_count() > 0);
        let lock = std::sync::Arc::new(tokio::sync::Mutex::new(()));
        flights.insert(file.to_path_buf(), std::sync::Arc::downgrade(&lock));
        lock
    }
    fn failed(file: &std::path::Path) {
        let mut failed = Self::failures().lock().unwrap();
        failed.retain(|_, at| at.elapsed() < FAILED_TTL);
        failed.insert(file.to_path_buf(), std::time::Instant::now());
    }
    fn failed_lately(file: &std::path::Path) -> bool {
        Self::failures().lock().unwrap().get(file).is_some_and(|at| at.elapsed() < FAILED_TTL)
    }
}

fn pick_width(w: Option<u32>) -> u32 {
    let want = w.unwrap_or(300);
    WIDTHS.iter().copied().find(|x| *x >= want).unwrap_or(1280)
}

fn valid_id(id: &str) -> Result<String, ApiError> {
    let id = crate::ids::asked(id);
    if crate::ids::is_jellyfins(&id) { Ok(id) } else { Err(ApiError::not_found("Image")) }
}

async fn item_image(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Query(q): Query<ImageQuery>, headers: axum::http::HeaderMap) -> ApiResult<Response> {
    let pic = if q.kind.as_deref() == Some("backdrop") { Picture::Backdrop } else { Picture::Primary };
    let id = valid_id(&id)?;
    // What Jellyfin hides from this person is not there, picture included (`access.rs`): the same 404 as an unknown id.
    let asked = id.clone();
    if !app.db.call(move |c| artwork::may_show(c, &crate::access::Access::for_user(c, &user)?, &asked)).await? {
        return Err(ApiError::not_found("Image"));
    }
    current_picture(&app, pic, id, pick_width(q.w), &headers).await
}

/// The theme songs held in memory at once, each up to `jellyfin::THEME_MAX`: a song stays until its reader has taken it, and
/// without a ceiling slow readers held one each for every connection there may be.
pub(crate) const THEMES_AT_ONCE: usize = 8;
/// How long a song waits for a place. The story plays its own score while it waits, and instead when there is none.
const THEME_WAIT: Duration = Duration::from_secs(10);

/// A theme song on its way to its reader, and the place it takes: both are let go when the last of it has been sent.
struct HeldSong(Vec<u8>, #[allow(dead_code)] tokio::sync::OwnedSemaphorePermit);

impl AsRef<[u8]> for HeldSong {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

/// A title's theme song, for the recap's story ("Play your year"): through FinStats, so Jellyfin's key never reaches the
/// browser and the page's own policy plays it. Only what Jellyfin lets this person open (`access.rs`), the same 404 as an
/// unknown id; a title without one is a 404 too, and the story plays its own score instead. Only an id FinStats holds is
/// asked about (`artwork::known`): the key Jellyfin is asked with reaches every library, those FinStats never reads included.
async fn item_theme(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Response> {
    let id = valid_id(&id).map_err(|_| ApiError::not_found("Theme song"))?;
    let asked = id.clone();
    if !app.db.call(move |c| Ok(artwork::known(c, Picture::Primary, &asked)? && artwork::may_show(c, &crate::access::Access::for_user(c, &user)?, &asked)?)).await? {
        return Err(ApiError::not_found("Theme song"));
    }
    let jf = app.jellyfin().ok_or_else(|| ApiError::not_found("Theme song"))?;
    let Ok(Ok(place)) = tokio::time::timeout(THEME_WAIT, app.theme_permits.clone().acquire_owned()).await else {
        return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Too many theme songs are playing just now".to_string()));
    };
    let song = jf.theme_song(&id).await.map_err(|e| {
        tracing::debug!("theme song fetch failed: {e:#}");
        ApiError::new(StatusCode::BAD_GATEWAY, "Could not load the theme song from Jellyfin".to_string())
    })?;
    let Some((bytes, ct)) = song else { return Err(ApiError::not_found("Theme song")) };
    let mut r = (StatusCode::OK, axum::body::Bytes::from_owner(HeldSong(bytes, place))).into_response();
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&ct) {
        h.insert(axum::http::header::CONTENT_TYPE, v);
    }
    h.insert(CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    Ok(r)
}

async fn user_image(State(app): State<App>, _user: AuthUser, Path(id): Path<String>, Query(q): Query<ImageQuery>, headers: axum::http::HeaderMap) -> ApiResult<Response> {
    current_picture(&app, Picture::User, valid_id(&id)?, pick_width(q.w.or(Some(96))), &headers).await
}

/// A picture through the cache, under the tag FinStats last read for it (`artwork`): a poster replaced in
/// Jellyfin has a new tag and so a new file. With a tag the browser is handed it as the ETag and asks again
/// every time (a 304, before anything is read, when nothing changed) instead of keeping whatever it had for a week.
async fn current_picture(app: &App, pic: Picture, id: String, width: u32, headers: &axum::http::HeaderMap) -> ApiResult<Response> {
    let asked = id.clone();
    if !app.db.call(move |c| artwork::known(c, pic, &asked)).await? {
        return Err(ApiError::not_found("Image"));
    }
    let tag = tag_of(app, pic, &id).await?;
    let Some(etag) = tag.as_deref().map(artwork::etag) else { return fetch_picture(app, pic, &id, width, None).await };
    let fresh = artwork::not_modified(headers.get(axum::http::header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()), &etag);
    let mut r = if fresh { StatusCode::NOT_MODIFIED.into_response() } else { fetch_picture(app, pic, &id, width, tag.as_deref()).await? };
    r.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    if let Ok(v) = HeaderValue::from_str(&etag) {
        r.headers_mut().insert(axum::http::header::ETAG, v);
    }
    Ok(r)
}

/// A picture from the cache or Jellyfin, under the tag FinStats knows for it.
async fn picture(app: &App, pic: Picture, id: String, width: u32) -> ApiResult<Response> {
    let tag = tag_of(app, pic, &id).await?;
    fetch_picture(app, pic, &id, width, tag.as_deref()).await
}

async fn tag_of(app: &App, pic: Picture, id: &str) -> ApiResult<Option<String>> {
    let id = id.to_string();
    Ok(app.db.call(move |c| artwork::tag_of(c, pic, &id)).await?)
}

async fn fetch_picture(app: &App, pic: Picture, id: &str, width: u32, tag: Option<&str>) -> ApiResult<Response> {
    // Jellyfin is asked by its own id; the file is named by the id FinStats keeps.
    let own = crate::ids::bare(id);
    let path = match pic {
        Picture::Primary => format!("/Items/{own}/Images/Primary"),
        Picture::Backdrop => format!("/Items/{own}/Images/Backdrop"),
        Picture::User => format!("/Users/{own}/Images/Primary"),
    };
    cached_image(app, artwork::cache_name(pic, id, width, tag), path, width).await
}

/// A poster on a published profile, for a reader without an account: only an item the page itself shows.
async fn public_item_image(State(app): State<App>, Path((token, id)): Path<(String, String)>, Query(q): Query<ImageQuery>) -> ApiResult<Response> {
    let id = valid_id(&id)?;
    let (_, a) = crate::public::resolve(&app, token).await?;
    if !app.db.call(move |c| crate::public::servable_images(c, &a)).await?.contains(&id) {
        return Err(ApiError::not_found("Image"));
    }
    public_image(picture(&app, Picture::Primary, id, pick_width(q.w)).await?)
}

/// The owner's picture, when they chose to show it.
async fn public_avatar(State(app): State<App>, Path(token): Path<String>) -> ApiResult<Response> {
    let (p, _) = crate::public::resolve(&app, token).await?;
    if !p.show_avatar {
        return Err(ApiError::not_found("Image"));
    }
    public_image(picture(&app, Picture::User, valid_id(&p.user_id)?, 96).await?)
}

/// Anyone may keep a published poster, but not for long: a profile taken down should stop showing soon.
fn public_image(mut r: Response) -> ApiResult<Response> {
    r.headers_mut().insert(CACHE_CONTROL, HeaderValue::from_static("public, max-age=3600"));
    Ok(crate::public::noindex(r))
}

/// `/u/{token}`: the published page. Its preview (the title and the card chat apps show) is filled in
/// here, because a link preview is read by a bot that runs no script.
async fn public_page(State(app): State<App>, Path(token): Path<String>) -> Response {
    let found = crate::public::resolve(&app, token.clone()).await;
    let page = web::text("public.html").ok();
    let (Ok((_, a)), Some(page)) = (found, page) else {
        let (title, text) = (crate::public::html_escape(&i18n::t("server.api.no_profile_title", &[])), crate::public::html_escape(&i18n::t("server.api.no_profile", &[])));
        let body = format!("<!doctype html><meta charset=utf-8><title>{title}</title><p>{text}</p>");
        return crate::public::noindex((StatusCode::NOT_FOUND, [(CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response());
    };
    let base = app.settings().public_url.trim_end_matches('/').to_string();
    let html = crate::public::fill_page(&page, &a, &base, &token);
    crate::public::noindex(([(CONTENT_TYPE, "text/html; charset=utf-8"), (CACHE_CONTROL, "no-cache")], html).into_response())
}

#[derive(Deserialize)]
struct CardQuery {
    kind: Option<String>,
}

/// `/u/{token}/card.png`: the published profile as a picture, for a link preview or to post.
async fn public_card(State(app): State<App>, Path(token): Path<String>, Query(q): Query<CardQuery>) -> ApiResult<Response> {
    let kind = crate::card::Kind::parse(q.kind.as_deref()).ok_or_else(crate::public::not_found)?;
    let png = i18n::speaking(PUBLIC_CARDS_IN, async move {
        let (_, a) = crate::public::resolve(&app, token.clone()).await?;
        if !kind.available(&a) {
            return Err(crate::public::not_found());
        }
        let key = crate::card::key(&token, kind, &a);
        let ids = crate::card::poster_ids(kind, &a);
        draw_in(&app, Lane::Public, key, ids, move |posters| crate::card::svg(kind, &a, posters)).await
    })
    .await?;
    Ok(public_png(&png))
}

/// A published card as it is sent: the same picture whoever asks, so a shared cache may keep it for everyone.
fn public_png(png: &[u8]) -> Response {
    let r = Response::builder().header(CONTENT_TYPE, "image/png").header(CACHE_CONTROL, "public, max-age=3600").body(Body::from(png.to_vec())).unwrap();
    crate::public::noindex(r)
}

/// How many cards may wait for one of the two drawing at once. A card is a second's work, and a recap's fourteen are
/// asked one after another, so a longer queue is somebody asking for far more than any page does.
const CARDS_WAITING: usize = 8;

/// Which cards a card waits with: those of people signed in, or those of published links. Each has its own cache, its own
/// permits and its own queue, so a stranger holding a link cannot keep the owners' recap cards waiting or push them out.
#[derive(Clone, Copy)]
enum Lane {
    Own,
    Public,
}

/// One lane's cards: those drawn and kept, the places to draw one in, and how many wait for a place now.
pub struct CardLane {
    cache: crate::card::Cache,
    permits: std::sync::Arc<tokio::sync::Semaphore>,
    queued: std::sync::atomic::AtomicUsize,
}

impl CardLane {
    fn drawing(at_once: usize) -> CardLane {
        CardLane { cache: Default::default(), permits: std::sync::Arc::new(tokio::sync::Semaphore::new(at_once)), queued: Default::default() }
    }
}

/// Both lanes (`AppState::cards`): two cards drawn at once for people signed in, one for published links.
pub struct CardLanes {
    own: CardLane,
    public: CardLane,
}

impl Default for CardLanes {
    fn default() -> Self {
        CardLanes { own: CardLane::drawing(2), public: CardLane::drawing(1) }
    }
}

impl CardLanes {
    fn of(&self, lane: Lane) -> &CardLane {
        match lane {
            Lane::Own => &self.own,
            Lane::Public => &self.public,
        }
    }
}

/// Published cards are said in one language, whoever asks: a link's cards are the same picture for everyone (and kept
/// by shared caches as one), and in every language a stranger asked for each was drawn again.
const PUBLIC_CARDS_IN: &str = i18n::DEFAULT;

/// A card from its lane's memory cache, or drawn: at most two at once for people signed in and one for published links
/// (`CardLanes`), its posters fetched through the image cache, rasterised off the async threads. Every card goes
/// through here (the published ones and the recap's story), so none of them can skip the limit. The place a card is
/// drawn in belongs to the drawing, and so does keeping it: both hold whether or not whoever asked is still there.
async fn draw_in<F>(app: &App, lane: Lane, key: String, poster_ids: Vec<String>, svg: F) -> ApiResult<std::sync::Arc<Vec<u8>>>
where
    F: FnOnce(&crate::card::Posters) -> String,
{
    draw_with(app, lane, key, poster_ids, svg, crate::card::render_png).await
}

/// [`draw_in`], with the step that turns the drawing into a picture handed in.
async fn draw_with<F>(app: &App, lane: Lane, key: String, poster_ids: Vec<String>, svg: F, render: impl FnOnce(&str) -> anyhow::Result<Vec<u8>> + Send + 'static) -> ApiResult<std::sync::Arc<Vec<u8>>>
where
    F: FnOnce(&crate::card::Posters) -> String,
{
    let CardLane { cache, permits, queued: queue } = app.cards.of(lane);
    if let Some(png) = cache.get(&key) {
        return Ok(png);
    }
    // At most `CARDS_WAITING` wait their turn; past that a card is refused at once rather than queued behind them.
    struct Queued<'a>(&'a std::sync::atomic::AtomicUsize);
    impl Drop for Queued<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    if queue.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= CARDS_WAITING {
        queue.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, i18n::t("server.api.cards_busy", &[])));
    }
    let queued = Queued(queue);
    let place = permits.clone().acquire_owned().await.map_err(anyhow::Error::from)?;
    drop(queued);
    if let Some(png) = cache.get(&key) {
        return Ok(png);
    }
    let mut posters = crate::card::Posters::new();
    for id in poster_ids {
        if let Some(bytes) = poster_bytes(app, &id).await {
            posters.insert(id, bytes);
        }
    }
    let svg = svg(&posters);
    let worker = app.clone();
    let drawn = blocking(move || {
        let png = worker.cards.of(lane).cache.put(key, render(&svg)?);
        drop(place);
        anyhow::Ok(png)
    });
    Ok(drawn.await.map_err(anyhow::Error::from)??)
}

/// The published year, one chapter at a time, to anyone holding the link, only when the year is published.
async fn public_story_card(State(app): State<App>, Path((token, chapter)): Path<(String, String)>) -> ApiResult<Response> {
    let ch = crate::story::Chapter::parse(&chapter).ok_or_else(crate::public::not_found)?;
    let png = i18n::speaking(PUBLIC_CARDS_IN, async move {
        let (_, a) = crate::public::resolve(&app, token).await?;
        let story = a.recap.filter(|y| y.chapters().contains(&ch)).ok_or_else(crate::public::not_found)?;
        draw_story_in(&app, Lane::Public, &story, ch).await
    })
    .await?;
    Ok(public_png(&png))
}

async fn public_story_zip(State(app): State<App>, Path(token): Path<String>) -> ApiResult<Response> {
    let (files, label) = i18n::speaking(PUBLIC_CARDS_IN, async move {
        let (_, a) = crate::public::resolve(&app, token).await?;
        let story = a.recap.ok_or_else(crate::public::not_found)?;
        Ok::<_, ApiError>((story_files_in(&app, Lane::Public, &story).await?, story.label))
    })
    .await?;
    let mut r = zip_response(&files, &label);
    r.headers_mut().remove("vary");
    Ok(crate::public::noindex(r))
}

/// One chapter of the caller's year as a 1080×1920 card, for the same people who may open that year.
async fn story_card(State(app): State<App>, user: AuthUser, Path(chapter): Path<String>, Query(q): Query<recap::RecapQuery>) -> ApiResult<Response> {
    let ch = crate::story::Chapter::parse(&chapter).ok_or_else(|| ApiError::not_found("Chapter"))?;
    let story = recap::story_for(&app, &user, &q).await?;
    if !story.chapters().contains(&ch) {
        return Err(ApiError::not_found("Chapter"));
    }
    let png = draw_story_in(&app, Lane::Own, &story, ch).await?;
    Ok(Response::builder()
        .header(CONTENT_TYPE, "image/png")
        .header(CACHE_CONTROL, "private, max-age=300")
        .header("vary", "Accept-Language, Cookie")
        .body(Body::from(png.as_ref().clone()))
        .unwrap())
}

/// Every chapter's card, in order, in one ZIP.
async fn story_zip(State(app): State<App>, user: AuthUser, Query(q): Query<recap::RecapQuery>) -> ApiResult<Response> {
    let story = recap::story_for(&app, &user, &q).await?;
    Ok(zip_response(&story_files_in(&app, Lane::Own, &story).await?, &story.label))
}

async fn story_files_in(app: &App, lane: Lane, story: &crate::story::StoryYear) -> ApiResult<Vec<(String, Vec<u8>)>> {
    let mut files = vec![];
    for (i, ch) in story.chapters().into_iter().enumerate() {
        files.push((format!("{:02}-{}.png", i + 1, ch.key()), draw_story_in(app, lane, story, ch).await?.as_ref().clone()));
    }
    Ok(files)
}

pub(crate) fn zip_response(files: &[(String, Vec<u8>)], label: &str) -> Response {
    let slug: String = label.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    Response::builder()
        .header(CONTENT_TYPE, "application/zip")
        .header("content-disposition", format!("attachment; filename=\"finstats-{}.zip\"", slug.trim_matches('-')))
        .header(CACHE_CONTROL, "private, max-age=300")
        .header("vary", "Accept-Language, Cookie")
        .body(Body::from(crate::card::zip(files)))
        .unwrap()
}

async fn draw_story_in(app: &App, lane: Lane, story: &crate::story::StoryYear, ch: crate::story::Chapter) -> ApiResult<std::sync::Arc<Vec<u8>>> {
    let key = story.cache_key(ch);
    let story = story.clone();
    draw_in(app, lane, key, story.poster_ids(ch), move |posters| crate::story::svg(ch, &story, posters)).await
}

/// A poster's bytes through the same cache the pages use; a card without one draws an empty frame.
async fn poster_bytes(app: &App, id: &str) -> Option<Vec<u8>> {
    let id = valid_id(id).ok()?;
    // Only what FinStats has, as for every picture: a card names titles by whatever id their play kept.
    let asked = id.clone();
    if !app.db.call(move |c| artwork::known(c, Picture::Primary, &asked)).await.ok()? {
        return None;
    }
    let r = picture(app, Picture::Primary, id, 480).await.ok()?;
    axum::body::to_bytes(r.into_body(), 16 << 20).await.ok().map(|b| b.to_vec())
}

/// The poster of a title that is not in the library yet: only Sonarr or Radarr has it. Both path segments
/// are numbers, the upstream path is a constant, and only posters of titles FinStats itself has listed are
/// served, so this is no window into everything Sonarr and Radarr know.
async fn arr_image(State(app): State<App>, user: AuthUser, Path((service_id, media_id)): Path<(i64, i64)>, Query(q): Query<ImageQuery>) -> ApiResult<Response> {
    let width = if q.w.unwrap_or(250) <= 250 { 250 } else { 500 };
    let svc = services::all(&app).iter().find(|s| s.id == service_id && s.enabled && s.kind.is_arr()).cloned().ok_or_else(|| ApiError::not_found("Image"))?;
    // Only posters of titles FinStats itself has listed: what is on the calendar, what somebody asked for, and
    // what is downloading now (for the people who may see that). Anything else and the proxy would be a way to
    // walk through the whole Arr library by counting upwards.
    let listed = media_id > 0
        && ((user.perms.see_downloads && crate::downloads::in_queue(&app, service_id, media_id))
            || app.db.call(move |c| pipeline::poster_is_listed(c, service_id, media_id, &user, &crate::access::Access::of(c, &user.id, user.is_admin)?)).await?);
    if !listed {
        return Err(ApiError::not_found("Image"));
    }
    let worker = app.clone();
    cached(&app, format!("arr-{service_id}-{media_id}-{width}"), svc.kind.label(), Some(async move {
        let bytes = services::get_bytes(&worker, &svc, &crate::arr::poster_path(media_id, width), 6 * 1024 * 1024).await?;
        // Whatever comes back is only passed on if it is an image.
        Ok(bytes.filter(|b| sniff(b) != "application/octet-stream"))
    }))
    .await
}

/// Drop cached images nobody has refreshed in a month.
pub async fn prune_image_cache(app: App) {
    loop {
        let dir = app.data_dir.join("cache").join("img");
        let _ = blocking(move || {
            let Ok(entries) = std::fs::read_dir(&dir) else { return };
            for e in entries.flatten() {
                let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|m| SystemTime::now().duration_since(m).ok()).is_some_and(|a| a > Duration::from_secs(30 * 86_400));
                if old {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        })
        .await;
        tokio::time::sleep(Duration::from_secs(86_400)).await;
    }
}

// ---------------------------------------------------------------- settings & tasks

fn settings_json(app: &App) -> Value {
    let cfg = app.config.read().unwrap().clone();
    let mut v = serde_json::to_value(app.settings()).unwrap_or_else(|_| json!({}));
    if let (Some(obj), Some(c)) = (v.as_object_mut(), cfg) {
        obj.insert("jellyfin_url".into(), json!(c.url));
        obj.insert("server_name".into(), json!(c.server_name));
        obj.insert("server_version".into(), json!(c.server_version));
        obj.insert("configured_by_env".into(), json!(c.from_env));
    }
    v
}

/// The settings plus what is only read: the home addresses FinStats knows, and who it would ask.
async fn settings_response(app: &App, user: &AuthUser) -> ApiResult {
    let mut v = settings_json(app);
    let known = app.db.call(|c| crate::network::list(c)).await?;
    if let Some(obj) = v.as_object_mut() {
        // The household's public address and the others called home are network details.
        if user.perms.see_network {
            obj.insert("known_home_addresses".into(), json!(known));
        } else {
            obj.remove("home_addresses");
        }
        // Hosts only: the address in FINSTATS_PUBLIC_IP_URL is the operator's, and may carry a token.
        obj.insert("public_ip_services".into(), json!(crate::network::services().iter().map(|u| crate::outbound::host_of(u)).collect::<Vec<_>>()));
        obj.insert("geoip".into(), security::status_json(app));
        // Where Jellyfin is on the network and where FinStats keeps its files: an administrator's, as the outbound list
        // keeps them.
        if !user.sees_connections() {
            obj.remove("jellyfin_url");
            if let Some(g) = obj.get_mut("geoip").and_then(Value::as_object_mut) {
                g.remove("folder");
            }
        }
    }
    Ok(Json(v))
}

async fn get_settings(State(app): State<App>, Manager(user): Manager) -> ApiResult {
    settings_response(&app, &user).await
}

/// Ask a public service for this network's address, now, because somebody pressed the button.
/// It is the only thing that asks after the first answer: there is no timer behind this.
async fn lookup_public_ip(State(app): State<App>, Manager(user): Manager) -> ApiResult {
    if !app.settings().public_ip_lookup {
        return Err(ApiError::bad_request(i18n::t("server.api.lookup_off", &[])));
    }
    // Each press is a request to a service elsewhere; once a minute is as often as an address changes for anybody.
    by_hand(&app, &user, "public_ip")?;
    crate::network::refresh(&app).await;
    settings_response(&app, &user).await
}

async fn put_settings(State(app): State<App>, Manager(user): Manager, Json(patch): Json<Value>) -> ApiResult {
    let Some(patch) = patch.as_object() else {
        return Err(ApiError::bad_request(i18n::t("server.api.expected_object", &[])));
    };
    // Who gets in and what everyone may see is an administrator's call: a manager must not be able to promote themselves.
    if ACCESS_KEYS.iter().any(|k| patch.contains_key(*k)) {
        if !user.is_admin {
            return Err(ApiError::forbidden());
        }
        // And only from a signed-in browser: opening sign-in or a public address outlives a key, which may be revoked.
        user.session_only()?;
    }
    // What watches for a leaked key (the alerts' rules, the users and activity-log reads) and the backups that would undo
    // what it did outlive the key too: changed, they need a signed-in browser. Sent unchanged, as a whole form is, they do not.
    // The schedules are replaced as a whole, so one left out is one changed back to the standard.
    let now = app.settings();
    let current = serde_json::to_value(&now).map_err(anyhow::Error::from)?;
    let watched = ADMIN_SETTINGS.iter().chain(SECURITY_SETTINGS.iter()).any(|k| patch.get(*k).is_some_and(|v| current.get(*k) != Some(v)));
    let watched_jobs = patch.get("schedules").is_some_and(|s| ADMIN_SCHEDULES.iter().any(|j| s.get(*j) != current["schedules"].get(*j)));
    if watched || watched_jobs {
        user.session_only()?;
    }
    // Switching the lookup on asks the service at once, and a new group window regroups the whole history: work started
    // by hand, which waits its minute like the button and the jobs. The minute is spent once the change is saved.
    let mut minutes = vec![];
    if patch.get("public_ip_lookup") == Some(&json!(true)) && !now.public_ip_lookup {
        minutes.push(Minute::take(&app, &user, "public_ip")?);
    }
    if patch.get("group_window_s").is_some_and(|w| *w != json!(now.group_window_s)) {
        minutes.push(Minute::take(&app, &user, "regroup")?);
    }
    let merge = |s: &mut Settings| {
        let mut merged = serde_json::to_value(&*s).map_err(anyhow::Error::from)?;
        let target = merged.as_object_mut().expect("the settings are an object");
        for (k, v) in patch {
            if target.contains_key(k) {
                target.insert(k.clone(), v.clone());
            }
        }
        let next: Settings = serde_json::from_value(merged).map_err(|e| ApiError::bad_request(i18n::t("server.api.invalid_settings", &[("error", e.to_string().into())])))?;
        if Changer::of(&user).refused(&serde_json::to_value(&*s).map_err(anyhow::Error::from)?, &serde_json::to_value(&next).map_err(anyhow::Error::from)?) {
            return Err(ApiError::forbidden());
        }
        *s = next;
        Ok(())
    };
    let actor = Actor::from(&user);
    let saved = |app, before, next| {
        minutes.into_iter().for_each(Minute::spent);
        settings_changed(app, actor, before, next)
    };
    app.update_settings_then(merge, saved).await?;
    settings_response(&app, &user).await
}

/// What a saved change to the settings brings with it. Run by `update_settings_then`, so a save whose connection closed
/// before it was answered is not left half done: stored, with the history still grouped by the old window.
async fn settings_changed(app: App, actor: Actor, before: Settings, next: Settings) -> Result<(), ApiError> {
    // What changed, for the audit log: the blob holds no secret, so the diff is the whole story.
    let changed = crate::audit::changed_keys(&serde_json::to_value(&before).unwrap_or_default(), &serde_json::to_value(&next).unwrap_or_default());
    let regroup = (next.group_window_s != before.group_window_s).then_some(next.group_window_s);
    let homes = (next.home_addresses != before.home_addresses).then(|| next.home_addresses.clone());
    let homes_changed = homes.is_some();
    let lookup_switched_on = next.public_ip_lookup && !before.public_ip_lookup;
    let rules_changed = (next.travel_speed_kmh, next.travel_min_km) != (before.travel_speed_kmh, before.travel_min_km);
    if regroup.is_some() || homes.is_some() {
        app.db
            .call(move |c| {
                // A different window means different groups, for the whole history.
                if let Some(window) = regroup {
                    groups::detect(c, window, None)?;
                }
                // Home addresses decide which plays were local, for the whole history.
                if let Some(list) = &homes {
                    crate::network::set_manual(c, list)?;
                    crate::network::reclassify(c)?;
                }
                Ok(())
            })
            .await?;
    }
    app.wake.notify_waiters();
    if lookup_switched_on {
        crate::network::refresh(&app).await;
    }
    if rules_changed || homes_changed {
        security::check(&app, None).await;
    }
    if !changed.is_empty() {
        crate::audit::record(&app, crate::audit::Entry::new("setting_changed", actor).detail(json!({ "changed": changed })));
    }
    Ok(())
}

async fn get_tasks(State(app): State<App>, Manager(user): Manager) -> ApiResult {
    let data_dir = app.data_dir.clone();
    // Plays and streams are counted as the status bar counts them: one's own without see_everyone.
    let whose = (!user.perms.see_everyone).then(|| user.id.clone());
    let dbinfo = app
        .db
        .call(move |c| {
            let (plays, oldest): (i64, Option<i64>) = match &whose {
                Some(u) => c.query_row("SELECT COUNT(*), MIN(started_at) FROM visible_playbacks WHERE user_id = ?1", [u], |r| Ok((r.get(0)?, r.get(1)?)))?,
                None => c.query_row("SELECT COUNT(*), MIN(started_at) FROM visible_playbacks", [], |r| Ok((r.get(0)?, r.get(1)?)))?,
            };
            let items: i64 = c.query_row("SELECT COUNT(*) FROM items WHERE removed = 0", [], |r| r.get(0))?;
            let size: u64 = ["finstats.db", "finstats.db-wal"].iter().filter_map(|f| std::fs::metadata(data_dir.join(f)).ok()).map(|m| m.len()).sum();
            Ok(json!({ "size_bytes": size, "plays": plays, "items": items, "oldest_play_at": oldest }))
        })
        .await?;
    let mut collector = app.collector.read().unwrap().clone();
    if !user.perms.see_everyone {
        collector.active_sessions = app.live.read().unwrap().iter().filter(|s| s["user_id"].as_str() == Some(user.id.as_str())).count();
    }
    let settings = app.settings();
    let tasks: Vec<Value> = app.tasks.snapshot().iter().map(|t| task_json(t, &settings, &user)).collect();
    Ok(Json(json!({ "tasks": tasks, "collector": collector, "db": dbinfo, "time_zone": time_zone() })))
}

/// One job as the Tasks section shows it: how it last went, and when it runs (`schedule`).
fn task_json(t: &crate::state::TaskState, settings: &Settings, user: &AuthUser) -> Value {
    use crate::schedule;
    let schedulable = schedule::SCHEDULED.contains(&t.id);
    let triggers = if schedulable { schedule::effective(t.id, settings) } else { vec![] };
    let mut v = serde_json::to_value(t).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.insert("schedulable".into(), json!(schedulable));
        o.insert("next_at".into(), json!(schedule::next_at(&triggers, db::now(), t.finished_at, &crate::dates::zone())));
        o.insert("triggers".into(), json!(triggers));
        o.insert("custom".into(), json!(settings.schedules.contains_key(t.id)));
        o.insert("runnable".into(), json!(may_run(user, t.id)));
        o.insert("can".into(), json!({ "after_scan": schedule::AFTER_SCAN.contains(&t.id), "limit": schedule::takes_limit(t.id) }));
    }
    v
}

/// The zone times of day are in: FinStats' own, which is the process's `TZ`.
fn time_zone() -> String {
    std::env::var("TZ").ok().filter(|z| !z.trim().is_empty()).unwrap_or_else(|| crate::dates::said(db::now(), &crate::dates::zone(), "UTC%:z").unwrap_or_default())
}

/// `PUT /api/tasks/{id}/triggers` with `{"triggers": [...]}`: the job's own schedule. An empty list means by hand only.
async fn put_triggers(State(app): State<App>, Manager(user): Manager, Path(id): Path<String>, Json(body): Json<Value>) -> ApiResult {
    let Some(id) = crate::state::TASK_IDS.into_iter().find(|t| *t == id) else { return Err(ApiError::not_found("Task")) };
    watched_schedule(&user, id)?;
    let triggers: Vec<crate::schedule::Trigger> =
        serde_json::from_value(body["triggers"].clone()).map_err(|e| ApiError::bad_request(i18n::t("server.api.invalid_triggers", &[("error", e.to_string().into())])))?;
    crate::schedule::validate(id, &triggers).map_err(ApiError::bad_request)?;
    let detail = json!({ "triggers": triggers });
    save_schedule(&app, &user, id, move |s| _ = s.schedules.insert(id.to_string(), triggers), detail).await
}

/// `DELETE /api/tasks/{id}/triggers`: back to the job's defaults.
async fn reset_triggers(State(app): State<App>, Manager(user): Manager, Path(id): Path<String>) -> ApiResult {
    let Some(id) = crate::state::TASK_IDS.into_iter().find(|t| *t == id) else { return Err(ApiError::not_found("Task")) };
    watched_schedule(&user, id)?;
    save_schedule(&app, &user, id, |s| _ = s.schedules.remove(id), json!({ "reset": true })).await
}

/// The schedule of a job that watches for misuse, or writes the backups: an administrator's, from a signed-in browser, since
/// a key that stopped it would leave it stopped after the key was revoked.
fn watched_schedule(user: &AuthUser, id: &str) -> Result<(), ApiError> {
    if !ADMIN_SCHEDULES.contains(&id) {
        return Ok(());
    }
    if !user.is_admin {
        return Err(ApiError::forbidden());
    }
    user.session_only()
}

async fn save_schedule(app: &App, user: &AuthUser, id: &'static str, change: impl FnOnce(&mut Settings), detail: Value) -> ApiResult {
    let actor = Actor::from(user);
    app.update_settings_then(
        |s| {
            change(s);
            Ok(())
        },
        move |app, _, _| async move {
            // The scheduler looks again now: a trigger due in the next minute should not wait for the one after.
            app.wake.notify_waiters();
            audit::record(&app, audit::Entry::new("task_schedule_changed", actor).target(id).detail(detail));
            Ok(())
        },
    )
    .await?;
    let settings = app.settings();
    let t = app.tasks.snapshot().into_iter().find(|t| t.id == id).ok_or_else(|| ApiError::not_found("Task"))?;
    Ok(Json(task_json(&t, &settings, user)))
}

/// Every task that can be started by hand. `Tasks::start` panics on an id it does not know, so a test
/// holds this list against `TASK_IDS`.
pub(crate) const RUNNABLE: [&str; 12] = ["sync_users", "sync_libraries", "sync_events", "sync_server", "sync_userdata", "sync_changes", "sync_upcoming", "sync_requests", "sync_grabs", "backup", "geoip", "people_images"];
/// The runnable jobs that are neither a Jellyfin read nor a service read.
#[cfg(test)]
const OWN_RUNNERS: [&str; 3] = ["backup", "geoip", "people_images"];
/// Jobs only an administrator starts: fetching missing portraits is the one thing FinStats writes to Jellyfin.
const ADMIN_RUNS: [&str; 1] = [crate::portraits::TASK];

/// Whether this person may press Run on a job.
fn may_run(user: &AuthUser, id: &str) -> bool {
    RUNNABLE.contains(&id) && (user.is_admin || !ADMIN_RUNS.contains(&id))
}

/// Whether `key` was last let through less than `gap_s` ago; if not, it is let through now and remembered.
#[cfg(test)]
fn too_soon<K: std::hash::Hash + Eq>(last: &std::sync::Mutex<std::collections::HashMap<K, i64>>, key: K, now: i64, gap_s: i64) -> bool {
    let_through(last, key, now, gap_s).is_none()
}

/// `key` let through now and remembered, unless it was last let through less than `gap_s` ago (`None`). When it had
/// been let through before that, for whoever gives the turn back.
fn let_through<K: std::hash::Hash + Eq>(last: &std::sync::Mutex<std::collections::HashMap<K, i64>>, key: K, now: i64, gap_s: i64) -> Option<Option<i64>> {
    let mut last = last.lock().unwrap();
    if last.get(&key).is_some_and(|at| now - at < gap_s) {
        return None;
    }
    Some(last.insert(key, now))
}

/// How long a manager waits between two runs of one job by hand. A run already going was the only thing that
/// stopped another, so a loop of requests read the whole library, or every connected service, back to back.
const MANUAL_GAP_S: i64 = 60;

fn too_soon_error() -> ApiError {
    ApiError::new(StatusCode::TOO_MANY_REQUESTS, i18n::t("server.api.too_soon", &[]))
}

/// The one gate for work started by hand (a job, the public-address lookup, a regroup): a manager starts each at most
/// once a minute, however it is asked for; an administrator is not held, so a manager cannot keep them from it. For
/// work that starts the moment it is let through; work that may still be refused takes a [`Minute`] first.
pub(crate) fn by_hand(app: &App, user: &AuthUser, what: &'static str) -> Result<(), ApiError> {
    Minute::take(app, user, what).map(Minute::spent)
}

/// A manager's minute for one kind of work (`AppState::ran_by_hand`), taken when the work is asked for, so that two
/// requests at once cannot both have it. What is asked for may still be refused (a setting that breaks a rule, a job
/// already going), and then nothing was started: dropped, the minute goes back as it was. `spent` keeps it, once the
/// work has begun.
pub(crate) struct Minute {
    app: App,
    what: &'static str,
    /// When it was taken, and when the work had last been started before that. `None`: an administrator, who has none.
    taken: Option<(i64, Option<i64>)>,
}

impl Minute {
    pub(crate) fn take(app: &App, user: &AuthUser, what: &'static str) -> Result<Minute, ApiError> {
        if user.is_admin {
            return Ok(Minute { app: app.clone(), what, taken: None });
        }
        let now = crate::db::now();
        let before = let_through(&app.ran_by_hand, what, now, MANUAL_GAP_S).ok_or_else(too_soon_error)?;
        Ok(Minute { app: app.clone(), what, taken: Some((now, before)) })
    }

    pub(crate) fn spent(mut self) {
        self.taken = None;
    }
}

impl Drop for Minute {
    fn drop(&mut self) {
        let Some((at, before)) = self.taken else { return };
        let mut ran = self.app.ran_by_hand.lock().unwrap();
        // Still this one's: nobody has started the work since.
        if ran.get(self.what) == Some(&at) {
            match before {
                Some(before) => ran.insert(self.what, before),
                None => ran.remove(self.what),
            };
        }
    }
}

async fn run_task(State(app): State<App>, Manager(user): Manager, Path(id): Path<String>) -> ApiResult<Response> {
    let Some(id) = RUNNABLE.into_iter().find(|t| *t == id) else { return Err(ApiError::not_found("Task")) };
    if !may_run(&user, id) {
        return Err(ApiError::forbidden());
    }
    let minute = Minute::take(&app, &user, id)?;
    let started = match id {
        // An administrator's backup counts toward what is kept; a manager's is kept apart and never pushes one out.
        "backup" => sync::run_backup(&app, Some(Actor::from(&user)), !user.is_admin),
        crate::portraits::TASK => crate::portraits::spawn(&app),
        "geoip" => {
            if std::env::var("FINSTATS_GEOIP_DB").is_ok_and(|p| !p.trim().is_empty()) {
                return Err(ApiError::bad_request(i18n::t("server.api.geoip_from_env", &[])));
            }
            crate::geo::spawn_download(&app)
        }
        // One way in: the Jellyfin reads, then the ones that read from connected services.
        _ => sync::spawn(&app, id) || services::spawn(&app, id),
    };
    if !started {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.task_running", &[])));
    }
    minute.spent();
    audit::record(&app, audit::Entry::new("task_run", Actor::from(&user)).target(id));
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response())
}

// ---------------------------------------------------------------- permissions

/// Settings only a Jellyfin administrator may write: who gets in, what everyone may see, the address
/// FinStats puts in the messages it sends, and whether anything may be read without an account.
const ACCESS_KEYS: [&str; 5] = ["allow_user_login", "default_permissions", "public_url", "public_profiles", "jellyfin_public_url"];

/// Settings only an administrator changes, though a manager may send them unchanged: how many backups are kept (one,
/// then a run of the job, unlinked every other), how often one is written (it is the backup's schedule while the job has
/// no triggers of its own, and 0 stops it) and the merge window (a day of rewatches merged into one play for good).
const ADMIN_SETTINGS: [&str; 3] = ["backup_keep", "backup_every_d", "merge_window_s"];
/// Jobs whose schedule only an administrator changes: the users read is how a disable or a demotion in Jellyfin reaches
/// FinStats' sessions and keys, the activity log is where failed and foreign sign-ins are seen, and the backups are the
/// administrator's own.
const ADMIN_SCHEDULES: [&str; 3] = ["sync_users", "sync_events", "backup"];
/// Settings that decide which security alerts are raised; changing them takes what reading those alerts takes.
const SECURITY_SETTINGS: [&str; 3] = ["home_addresses", "travel_speed_kmh", "travel_min_km"];

/// Who is changing the settings, as far as `refused` needs to know.
struct Changer {
    admin: bool,
    /// May read the Security page (`see_network` and `see_everyone`).
    security: bool,
}

impl Changer {
    fn of(user: &AuthUser) -> Self {
        Changer { admin: user.is_admin, security: user.perms.see_network && user.perms.see_everyone }
    }

    /// Whether going from `before` to `next` (both the whole settings blob) changes something this person may not.
    fn refused(&self, before: &Value, next: &Value) -> bool {
        if self.admin {
            return false;
        }
        let changed = |k: &str| before.get(k) != next.get(k);
        let schedule = |job: &str| before["schedules"].get(job) != next["schedules"].get(job);
        ADMIN_SETTINGS.iter().any(|k| changed(k)) || ADMIN_SCHEDULES.iter().any(|j| schedule(j)) || (!self.security && SECURITY_SETTINGS.iter().any(|k| changed(k)))
    }
}

const PERMISSION_INFO: [(&str, &str, &str); 7] = [
    ("sign_in", "Sign in", "May use FinStats and sees their own statistics and recap."),
    ("see_everyone", "See everyone's activity", "Other people's statistics and history, the Users page and every live stream."),
    ("see_network", "See network details", "IP addresses, device ids and whether a play was local or remote."),
    ("see_server", "See the server", "The Server page, the server log, failed sign-ins and file paths."),
    ("see_downloads", "See what is downloading", "The download queue with speeds, torrent names and which client. Without it, people still see how far their own request has got."),
    ("notify", "Be sent notifications", "May add destinations of their own (a webhook, Discord, ntfy or Gotify) and is sent what they are already allowed to see. Their destinations must point at a public address."),
    ("manage", "Manage FinStats", "Settings, tasks, the Jellystat import and deleting plays. Cannot change permissions."),
];

#[derive(Deserialize)]
struct PermissionsBody {
    #[serde(default)]
    permissions: Vec<String>,
}

fn clean_permissions(list: Vec<String>) -> Result<Vec<String>, ApiError> {
    if let Some(bad) = list.iter().find(|p| !auth::GRANTABLE.contains(&p.as_str())) {
        return Err(ApiError::bad_request(i18n::t("server.api.unknown_permission", &[("name", bad.into())])));
    }
    // Stored in a fixed order, without duplicates.
    Ok(auth::GRANTABLE.iter().filter(|g| list.iter().any(|p| p == *g)).map(|g| g.to_string()).collect())
}

fn defaults_as_keys(s: &Settings) -> Vec<String> {
    let mut out: Vec<String> = if s.allow_user_login { vec![auth::SIGN_IN.to_string()] } else { vec![] };
    out.extend(s.default_permissions.iter().cloned());
    out
}

async fn get_permissions(State(app): State<App>, JellyfinAdmin(_): JellyfinAdmin) -> ApiResult {
    let users = app
        .db
        .call(|c| {
            let mut stmt = c.prepare(
                "SELECT u.id, u.name, u.is_admin, u.is_disabled, u.removed, (u.image_tag IS NOT NULL), COALESCE(p.permissions, '[]')
                 FROM users u LEFT JOIN user_permissions p ON p.user_id = u.id
                 WHERE u.removed = 0 ORDER BY u.is_admin DESC, u.name COLLATE NOCASE",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    let raw: String = r.get(6)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "is_admin": r.get::<_, bool>(2)?,
                        "is_disabled": r.get::<_, bool>(3)?, "has_image": r.get::<_, bool>(5)?,
                        "permissions": serde_json::from_str::<Value>(&raw).unwrap_or_else(|_| json!([])),
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await?;
    let available: Vec<Value> = PERMISSION_INFO.iter().map(|(key, label, description)| json!({ "key": key, "label": label, "description": description })).collect();
    Ok(Json(json!({ "available": available, "defaults": defaults_as_keys(&app.settings()), "users": users })))
}

async fn put_default_permissions(State(app): State<App>, JellyfinAdmin(user): JellyfinAdmin, Json(body): Json<PermissionsBody>) -> ApiResult {
    // A grant outlives the key that made it: a leaked key must not hand out access that stays once it is revoked.
    user.session_only()?;
    let keys = clean_permissions(body.permissions)?;
    let actor = Actor::from(&user);
    let defaults = app
        .update_settings_then(
            |s| {
                s.allow_user_login = keys.iter().any(|k| k == auth::SIGN_IN);
                s.default_permissions = keys.into_iter().filter(|k| k != auth::SIGN_IN).collect();
                Ok(())
            },
            |app, _, next| async move {
                let defaults = defaults_as_keys(&next);
                audit::record(&app, audit::Entry::new("permissions_changed", actor).target("defaults").detail(json!({ "permissions": defaults })));
                Ok(defaults)
            },
        )
        .await?;
    Ok(Json(json!({ "defaults": defaults })))
}

async fn put_user_permissions(State(app): State<App>, JellyfinAdmin(user): JellyfinAdmin, Path(id): Path<String>, Json(body): Json<PermissionsBody>) -> ApiResult {
    user.session_only()?;
    let id = crate::ids::asked(&id);
    let keys = clean_permissions(body.permissions)?;
    let stored = keys.clone();
    let (actor, target, granted) = (Actor::from(&user), id.clone(), keys.clone());
    let found = app
        .db
        .call(move |c| {
            let is_admin: Option<bool> = c.query_row("SELECT is_admin FROM users WHERE id = ?1", [&id], |r| r.get(0)).optional()?;
            let Some(is_admin) = is_admin else { return Ok(None) };
            if is_admin {
                return Ok(Some(false));
            }
            if stored.is_empty() {
                c.execute("DELETE FROM user_permissions WHERE user_id = ?1", [&id])?;
            } else {
                c.execute(
                    "INSERT INTO user_permissions(user_id, permissions, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(user_id) DO UPDATE SET permissions = excluded.permissions, updated_at = excluded.updated_at",
                    db::rusqlite::params![id, serde_json::to_string(&stored)?, db::now()],
                )?;
            }
            Ok(Some(true))
        })
        .await?;
    match found {
        None => Err(ApiError::not_found("User")),
        Some(false) => Err(ApiError::bad_request(i18n::t("server.api.admins_have_all", &[]))),
        Some(true) => {
            app.live_feed.recheck_person(&target);
            audit::record(&app, audit::Entry::new("permissions_changed", actor).target(target).detail(json!({ "permissions": granted })));
            Ok(Json(json!({ "permissions": keys })))
        }
    }
}

// ---------------------------------------------------------------- backups
// Jellyfin administrators only: a backup is everyone's history, and restoring one can bring permissions back.

#[derive(Deserialize)]
struct RestoreQuery {
    /// Also restore settings and permissions (default: no, so a restore never brings a setting or a grant back unasked).
    settings: Option<bool>,
}

fn backup_path(app: &App, name: &str) -> ApiResult<PathBuf> {
    if !crate::backup::valid_name(name) {
        return Err(ApiError::not_found("Backup"));
    }
    let path = crate::backup::dir(&app.data_dir).join(name);
    if path.is_file() { Ok(path) } else { Err(ApiError::not_found("Backup")) }
}

async fn list_backups(State(app): State<App>, JellyfinAdmin(_): JellyfinAdmin) -> ApiResult {
    let dir = crate::backup::dir(&app.data_dir);
    let (backups, deleted) = blocking(move || (crate::backup::list(&dir), crate::backup::trashed(&dir))).await.map_err(anyhow::Error::from)?;
    let s = app.settings();
    // When the next one is written is the backup task's schedule (Settings → Tasks), measured from its last run.
    let triggers = crate::schedule::effective("backup", &s);
    let last = app.tasks.snapshot().into_iter().find(|t| t.id == "backup").and_then(|t| t.finished_at);
    let next_at = crate::schedule::next_at(&triggers, db::now(), last, &crate::dates::zone());
    Ok(Json(json!({ "backups": backups, "deleted": deleted, "scheduled": !triggers.is_empty(), "keep": s.backup_keep, "next_at": next_at })))
}

async fn create_backup(State(app): State<App>, JellyfinAdmin(user): JellyfinAdmin) -> ApiResult<Response> {
    if !sync::run_backup(&app, Some(Actor::from(&user)), false) {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.backup_running", &[])));
    }
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response())
}

async fn download_backup(State(app): State<App>, JellyfinAdmin(user): JellyfinAdmin, Path(name): Path<String>) -> ApiResult<Response> {
    let path = backup_path(&app, &name)?;
    // The whole history leaving: worth a line, though it is a read.
    audit::record(&app, audit::Entry::new("backup_downloaded", Actor::from(&user)).target(name.clone()));
    let file = tokio::fs::File::open(&path).await.map_err(anyhow::Error::from)?;
    let len = file.metadata().await.map_err(anyhow::Error::from)?.len();
    // Streamed from disk in 64 KB pieces: a large history never has to fit in memory.
    let stream = futures_util::stream::unfold(file, |mut f| async move {
        let mut buf = vec![0u8; 64 * 1024];
        match tokio::io::AsyncReadExt::read(&mut f, &mut buf).await {
            Ok(0) => None,
            Ok(n) => { buf.truncate(n); Some((Ok::<_, std::io::Error>(buf), f)) }
            Err(e) => Some((Err(e), f)),
        }
    });
    Ok(Response::builder()
        .header(CONTENT_TYPE, "application/gzip")
        .header("content-length", len)
        .header("content-disposition", format!("attachment; filename=\"{name}\""))
        .header(CACHE_CONTROL, "no-store")
        .body(Body::from_stream(stream))
        .unwrap())
}

#[derive(Deserialize)]
struct TrashBody {
    deleted: bool,
}

/// `PUT /api/backups/{name}` `{"deleted": true|false}`: a backup into the trash, or back out of it. Audited when it moved.
async fn set_backup_deleted(State(app): State<App>, JellyfinAdmin(user): JellyfinAdmin, Path(name): Path<String>, Json(body): Json<TrashBody>) -> ApiResult {
    use crate::backup::TrashError;
    // A backup in the trash is purged within a month: a key that put it there would have it gone after it was revoked.
    if body.deleted {
        user.session_only()?;
    }
    let dir = crate::backup::dir(&app.data_dir);
    let (n, deleted) = (name.clone(), body.deleted);
    let moved = blocking(move || if deleted { crate::backup::move_to_trash(&dir, &n, db::now()) } else { crate::backup::take_out_of_trash(&dir, &n) })
        .await
        .map_err(anyhow::Error::from)?;
    let at = match moved {
        Ok(at) => at,
        Err(TrashError::NotABackup | TrashError::NotFound) => return Err(ApiError::not_found("Backup")),
        Err(TrashError::Taken) => return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.backup_name_taken", &[]))),
        Err(TrashError::Io(e)) => return Err(anyhow::Error::from(e).into()),
    };
    let kind = if deleted { "backup_deleted" } else { "backup_undeleted" };
    audit::record(&app, audit::Entry::new(kind, Actor::from(&user)).target(name.clone()));
    let deleted_at = deleted.then_some(at);
    Ok(Json(json!({ "ok": true, "name": name, "deleted": deleted, "deleted_at": deleted_at, "purge_at": deleted_at.map(|at| at.saturating_add(crate::trash::KEEP_S)) })))
}

/// "Imported 12 plays (3 skipped)", in the words of whoever started the import.
fn imported(lang: &'static str, plays: u64, skipped: u64) -> String {
    i18n::say(lang, "server.api.imported", &[("count", plays.into()), ("skipped", skipped.into())])
}

/// How every import ends, on its worker thread: the file it read removed, the line in the audit log, the task saying
/// how it went (`said`, in the words of whoever started it) and the slot given back. `counts` are the plays imported,
/// those skipped and the rows that could not be read.
fn finish_import<R: serde::Serialize>(worker: &App, held: Running, actor: Actor, tracker: &str, outcome: anyhow::Result<R>, counts: fn(&R) -> (u64, u64, u64), said: impl FnOnce(&R) -> String) {
    if let Some(file) = &held.file {
        let _ = std::fs::remove_file(file);
    }
    import_finished(worker, actor, tracker, outcome.as_ref().map(counts).map_err(|e| format!("{e:#}")));
    held.finish(outcome.map(|r| (said(&r), serde_json::to_value(&r).ok())));
}

/// How an import ended, for the audit log; written from the worker thread.
fn import_finished(app: &App, actor: Actor, tracker: &str, outcome: Result<(u64, u64, u64), String>) {
    let Ok(c) = app.db.conn() else { return };
    let entry = match outcome {
        Ok((imported, skipped, unreadable)) => audit::Entry::new("import_finished", actor).target(tracker).detail(json!({ "plays_imported": imported, "plays_skipped": skipped, "unreadable_rows": unreadable })),
        Err(e) => audit::Entry::new("import_finished", actor).target(tracker).detail(json!({ "error": e })).outcome("failed"),
    };
    audit::record_quietly(&c, &entry);
}

/// Run a restore in the background, then load what it may have changed (the settings) into the running app.
fn spawn_restore(app: &App, held: Running, path: PathBuf, with_settings: bool, remove_after: bool, actor: Actor, source: String) {
    let (worker, lang) = (app.clone(), i18n::current());
    blocking(move || {
        // A restore that brings settings is a change to them like any other: nothing else may write the blob over
        // it, or hold the one it replaces in memory, until the restored one is the one in use.
        let _settings = with_settings.then(|| worker.settings_write.blocking_lock());
        let outcome = crate::backup::restore(&worker.db, &path, with_settings, Some((&worker.tasks, "restore")));
        if remove_after {
            let _ = std::fs::remove_file(&path);
        }
        if let Ok(c) = worker.db.conn() {
            let entry = match &outcome {
                Ok(r) => audit::Entry::new("backup_restored", actor).target(source).detail(json!({ "plays_imported": r.plays_imported, "plays_skipped": r.plays_skipped, "settings_restored": r.settings_restored })),
                Err(e) => audit::Entry::new("backup_restored", actor).target(source).detail(json!({ "error": format!("{e:#}") })).outcome("failed"),
            };
            audit::record_quietly(&c, &entry);
        }
        if outcome.is_ok() {
            if with_settings {
                match worker.db.conn().and_then(|c| Settings::load(&c)) {
                    Ok(loaded) => *worker.settings.write().unwrap() = loaded,
                    Err(e) => tracing::warn!("the restored settings could not be loaded; the ones in use stay until a restart: {e:#}"),
                }
            }
            worker.wake.notify_waiters();
            // A restore with settings rewrites who may see what: an open socket hears it now, not at its next re-read.
            worker.live_feed.recheck();
        }
        held.finish(outcome.map(|r| (i18n::say(lang, "server.api.restored", &[("count", r.plays_imported.into()), ("skipped", r.plays_skipped.into())]), serde_json::to_value(&r).ok())));
    });
}

async fn restore_stored(State(app): State<App>, JellyfinAdmin(user): JellyfinAdmin, Path(name): Path<String>, Query(q): Query<RestoreQuery>) -> ApiResult<Response> {
    // A restore can bring grants and settings back, which would outlive the key that asked for it.
    user.session_only()?;
    let path = backup_path(&app, &name)?;
    let Some(held) = Running::start(&app, "restore", &i18n::t("server.api.reading_backup", &[])) else {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.restore_running", &[])));
    };
    spawn_restore(&app, held, path, q.settings.unwrap_or(false), false, Actor::from(&user), name);
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response())
}

/// Where an import's or a restore's file waits while it arrives and is read.
const UPLOADS: [&str; 3] = ["jellystat-upload.tmp", "streamystats-upload.tmp", "restore-upload.tmp"];

/// Remove what an import or a restore killed half way left: a whole history, addresses and all, kept for good otherwise.
/// Only at start, when nothing is arriving. Answers how many went.
pub fn sweep_uploads(data_dir: &std::path::Path) -> usize {
    // With the rows an import keeps aside while it reads its file (`import::Spool`), named after the file.
    let spools = UPLOADS.map(|name| format!("{name}.rows"));
    UPLOADS.iter().copied().chain(spools.iter().map(String::as_str)).filter(|name| std::fs::remove_file(data_dir.join(name)).is_ok()).count()
}

/// A cached picture, written beside its name and renamed into place, so a reader sees the old one or the whole new one.
/// Written in place, a second request read it half written and served that, and the browser keeps a tagged picture as it
/// got it. Each write has a name of its own, since two requests may fetch the same picture at once.
async fn write_whole(file: &std::path::Path, bytes: &[u8]) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = file.with_file_name(format!("{}.{}-{n}.part", file.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(), std::process::id()));
    if tokio::fs::write(&part, bytes).await.is_err() || tokio::fs::rename(&part, file).await.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
}

async fn restore_upload(State(app): State<App>, JellyfinAdmin(user): JellyfinAdmin, Query(q): Query<RestoreQuery>, req: Request) -> ApiResult<Response> {
    user.session_only()?;
    let (path, held) = receive(&app, req, "restore", UPLOADS[2], "server.api.restore_running").await?;
    spawn_restore(&app, held, path, q.settings.unwrap_or(false), true, Actor::from(&user), "upload".into());
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response())
}

// ---------------------------------------------------------------- importing history

/// The three imports and the restore. Each holds the database in one long transaction: only one of them at a time.
const HISTORY_WRITERS: [&str; 4] = ["import", "import_streamystats", "import_tautulli", "restore"];

/// A history writer's slot: its run (`TaskRun`) and the file the work reads, held from the moment the slot is taken
/// until the work has said how it went. Dropped before that, whether because hyper dropped the handler when the
/// connection closed (mid-upload, or before the answer) or because the work panicked, it says the task was interrupted:
/// nothing else would ever give the slot back, and every import and every restore was refused until a restart.
///
/// The file (`with_file`) goes with a slot given up that way: the connection closing after the upload, while the
/// answer was on its way, left a whole history in the data folder until the next start.
struct Running {
    /// Until the work has said how it went.
    run: Option<crate::state::TaskRun>,
    file: Option<PathBuf>,
}

impl Running {
    fn start(app: &App, task: &'static str, message: &str) -> Option<Self> {
        app.tasks.start_alone(task, message, &HISTORY_WRITERS).map(|run| Running { run: Some(run), file: None })
    }

    /// The file the work will read, removed if the slot is given up before the work said how it went.
    fn with_file(mut self, file: PathBuf) -> Self {
        self.file = Some(file);
        self
    }

    /// The work said how it went: nothing left to give back, and its file is its own to remove.
    fn finish(mut self, outcome: anyhow::Result<(String, Option<Value>)>) {
        if let Some(run) = self.run.take() {
            run.finish(outcome);
        }
    }

    /// The work never began (an upload that was refused): its file goes, and the task says why.
    fn fail(mut self, e: anyhow::Error) {
        self.give_up(e);
    }

    fn give_up(&mut self, e: anyhow::Error) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
        if let Some(run) = self.run.take() {
            run.finish(Err(e));
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // A history writer changes nothing until its one transaction commits, so one let go of says so.
        if self.run.is_some() {
            self.give_up(anyhow::anyhow!(i18n::t("server.api.interrupted", &[])));
        }
    }
}

async fn import_jellystat(State(app): State<App>, Historian(user): Historian, req: Request) -> ApiResult<Response> {
    let (path, held) = receive(&app, req, "import", UPLOADS[0], "server.api.import_running").await?;
    let actor = Actor::from(&user);
    audit::record_now(&app, audit::Entry::new("import_started", actor.clone()).target("jellystat")).await;
    let (worker, lang) = (app.clone(), i18n::current());
    blocking(move || {
        let outcome = import::run(&worker.db, &path, Some(&worker.tasks));
        finish_import(&worker, held, actor, "jellystat", outcome, |r| (r.plays_imported, r.plays_skipped, r.unreadable_rows), |r| imported(lang, r.plays_imported, r.plays_skipped));
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response())
}

async fn import_streamystats(State(app): State<App>, Historian(user): Historian, req: Request) -> ApiResult<Response> {
    let (path, held) = receive(&app, req, "import_streamystats", UPLOADS[1], "server.api.import_running").await?;
    let actor = Actor::from(&user);
    audit::record_now(&app, audit::Entry::new("import_started", actor.clone()).target("streamystats")).await;
    let (worker, lang) = (app.clone(), i18n::current());
    blocking(move || {
        let outcome = streamystats::run(&worker.db, &path, Some(&worker.tasks));
        finish_import(&worker, held, actor, "streamystats", outcome, |r| (r.plays_imported, r.plays_skipped, r.unreadable_rows), |r| {
            if r.marked_watched > 0 {
                i18n::say(lang, "server.api.imported_marked", &[("count", r.plays_imported.into()), ("skipped", r.plays_skipped.into()), ("marked", r.marked_watched.into())])
            } else {
                imported(lang, r.plays_imported, r.plays_skipped)
            }
        });
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response())
}

/// `GET /api/library/missing`: every film, video and episode plays point at that the library does not have, each with
/// the three titles it most likely is.
/// Titles the library lost are listed from everybody's plays of them: somebody else's viewing is see_everyone's, on top
/// of the manage that locating them takes.
async fn library_missing(State(app): State<App>, Historian(_): Historian) -> ApiResult {
    let missing = app
        .db
        .call(|c| {
            let lib = crate::locate::Library::load(c)?;
            Ok(crate::locate::missing(c)?
                .into_iter()
                .map(|m| {
                    let suggestions = crate::locate::candidates(&lib, &m, None, 3);
                    let mut v = serde_json::to_value(&m).unwrap_or_default();
                    v["suggestions"] = json!(suggestions);
                    v
                })
                .collect::<Vec<_>>())
        })
        .await?;
    Ok(Json(json!({ "missing": missing })))
}

#[derive(Deserialize)]
struct CandidatesQuery {
    q: Option<String>,
}

/// `GET /api/library/missing/{id}/candidates?q=`: up to eight titles a missing one might be: by its names, or by `q`.
async fn missing_candidates(State(app): State<App>, Historian(_): Historian, Path(id): Path<String>, Query(q): Query<CandidatesQuery>) -> ApiResult {
    let id = crate::ids::asked(&id);
    let found = app
        .db
        .call(move |c| {
            let Some(m) = crate::locate::missing(c)?.into_iter().find(|m| m.id == id) else { return Ok(None) };
            Ok(Some(crate::locate::candidates(&crate::locate::Library::load(c)?, &m, q.q.as_deref(), 8)))
        })
        .await?;
    let candidates = found.ok_or_else(|| ApiError::not_found("Missing title"))?;
    Ok(Json(json!({ "candidates": candidates })))
}

#[derive(Deserialize)]
struct LocateBody {
    from: String,
    to: String,
}

/// `POST /api/library/locate` with `{"from", "to"}`: the plays of a missing title are of `to`. They move, the choice
/// is kept for a re-import, and the title's groups are worked out again.
async fn locate_title(State(app): State<App>, Historian(user): Historian, Json(body): Json<LocateBody>) -> ApiResult {
    let (window, group_window) = { let s = app.settings(); (s.merge_window_s, s.group_window_s) };
    // As the page was given them, or as a script from before ids carried a server would write them.
    let body = LocateBody { from: crate::ids::asked(&body.from), to: crate::ids::asked(&body.to) };
    let (from, to, by) = (body.from.clone(), body.to.clone(), user.id.clone());
    let done = app
        .db
        .call(move |c| {
            let tx = c.transaction()?;
            let done = crate::locate::locate(&tx, &from, &to, &by, window)?;
            tx.commit()?;
            if done.is_ok() {
                groups::detect(c, group_window, Some(&to))?;
            }
            Ok(done)
        })
        .await?;
    let moved = done.map_err(|why| match why {
        crate::locate::Refused::NotMissing => ApiError::not_found("Missing title"),
        crate::locate::Refused::NoSuchTitle => ApiError::not_found("Title"),
        crate::locate::Refused::WrongKind => ApiError::bad_request(i18n::t("server.api.locate_wrong_kind", &[])),
    })?;
    audit::record(&app, audit::Entry::new("title_located", Actor::from(&user)).target(body.from).detail(json!({ "to": body.to, "plays": moved })));
    Ok(Json(json!({ "moved": moved })))
}

/// A history import or a restore is going: nothing may start another, and nothing may swap the file one is reading.
fn history_being_written(app: &App) -> bool {
    app.tasks.snapshot().iter().any(|t| HISTORY_WRITERS.contains(&t.id) && t.state == "running")
}

/// `GET /api/import/tautulli`: the wiring board of a Tautulli backup waiting for its wires, or `null`.
async fn tautulli_board(State(app): State<App>, Historian(_): Historian) -> ApiResult {
    let path = app.data_dir.join(crate::tautulli::UPLOAD);
    let misplaced = app.db.call(|c| crate::tautulli::misplaced(c)).await?;
    if !path.exists() {
        return Ok(Json(json!({ "board": null, "misplaced": misplaced })));
    }
    let db = app.db.clone();
    let board = blocking(move || crate::tautulli::board(&db, &path)).await.map_err(anyhow::Error::from)?;
    Ok(Json(json!({ "board": board.ok(), "misplaced": misplaced })))
}

#[derive(Deserialize)]
pub struct MisplacedBody {
    trash: bool,
}

/// `POST /api/import/tautulli/misplaced` `{"trash": true|false}`: what becomes of the last import's viewings that somebody
/// else has too, from an import with another wire: into the trash, or left as they are.
async fn tautulli_misplaced(State(app): State<App>, Historian(user): Historian, Json(body): Json<MisplacedBody>) -> ApiResult {
    let window = app.settings().group_window_s;
    let moved = app.db.call(move |c| crate::tautulli::settle_misplaced(c, body.trash, db::now(), window)).await?;
    if moved > 0 {
        audit::record(&app, audit::Entry::new("plays_deleted", Actor::from(&user)).target("tautulli").detail(json!({ "count": moved })));
    }
    Ok(Json(json!({ "ok": true, "moved": moved })))
}

/// The turn of the one Tautulli backup arriving and being unpacked (`AppState::tautulli_arriving`), given back however the
/// upload ends (a dropped connection drops it too).
struct TautulliArriving(App);

impl TautulliArriving {
    fn take(app: &App) -> Option<Self> {
        (!app.tautulli_arriving.swap(true, std::sync::atomic::Ordering::SeqCst)).then(|| TautulliArriving(app.clone()))
    }
}

impl Drop for TautulliArriving {
    fn drop(&mut self) {
        self.0.tautulli_arriving.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// `POST /api/import/tautulli`: the backup (`.db`, or the zip Tautulli's download gives) as the raw body. Nothing is
/// imported yet: the backup waits for its wires, and the answer is the board to draw them on.
async fn tautulli_upload(State(app): State<App>, Historian(_): Historian, req: Request) -> ApiResult {
    if history_being_written(&app) {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.import_running", &[])));
    }
    // One at a time: each upload may be 4 GB and unpack to as much again, so several at once filled the disk.
    let Some(turn) = TautulliArriving::take(&app) else {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.upload_running", &[])));
    };
    let path = app.data_dir.join(crate::tautulli::UPLOAD);
    // A part of its own per upload: two at once wrote into one file, each over the other.
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let part = path.with_extension(format!("{}.part", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let received = store_upload(req, &part, UPLOAD_MAX).await;
    let fail = |msg: String| {
        let _ = std::fs::remove_file(&part);
        Err(ApiError::bad_request(msg))
    };
    match received {
        Ok(0) => return fail(i18n::t("server.api.upload_empty", &[])),
        Err(e) => return fail(format!("{e:#}")),
        Ok(total) => tracing::info!("received a Tautulli backup ({:.1} MB)", total as f64 / 1e6),
    }
    let (db, checked, gate) = (app.db.clone(), part.clone(), app.clone());
    let board = blocking(move || {
        let placed = (|| {
            crate::tautulli::unpack(&checked)?;
            crate::tautulli::open(&checked)?;
            // An import that began while this was arriving reads the backup that is there, and removes it when done.
            if history_being_written(&gate) {
                anyhow::bail!(i18n::t("server.api.import_running", &[]));
            }
            Ok(std::fs::rename(&checked, &path)?)
        })();
        // Here as well as in the handler, which is gone if its connection closed meanwhile.
        if placed.is_err() {
            let _ = std::fs::remove_file(&checked);
        }
        placed?;
        let board = crate::tautulli::board(&db, &path);
        // A backup with no board is refused, and holds every Plex user's tokens: it goes now, not when it is swept.
        if board.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        drop(turn);
        board
    })
    .await
    .map_err(anyhow::Error::from)?;
    match board {
        Ok(board) => Ok(Json(json!({ "board": board }))),
        Err(e) => fail(format!("{e:#}")),
    }
}

/// `DELETE /api/import/tautulli`: put a waiting board away without importing anything.
async fn tautulli_cancel(State(app): State<App>, Historian(_): Historian) -> ApiResult {
    if history_being_written(&app) {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.import_running", &[])));
    }
    crate::tautulli::sweep(&app.data_dir, std::time::Duration::ZERO);
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct TautulliWires {
    wires: Vec<crate::tautulli::Wire>,
}

/// `POST /api/import/tautulli/run` with `{"wires": [{"plex_user_id", "jellyfin_user_id"}]}`: import the wired Plex
/// users' history. The backup is removed afterwards, whatever the outcome: it holds every Plex user's tokens.
async fn tautulli_run(State(app): State<App>, Historian(user): Historian, Json(body): Json<TautulliWires>) -> ApiResult<Response> {
    let path = app.data_dir.join(crate::tautulli::UPLOAD);
    if !path.exists() {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.no_tautulli_backup", &[])));
    }
    let (db, at, wires) = (app.db.clone(), path.clone(), body.wires.clone());
    let wrong = blocking(move || crate::tautulli::check(&db, &at, &wires)).await.map_err(anyhow::Error::from)??;
    if let Err(why) = wrong {
        return Err(ApiError::bad_request(why));
    }
    let Some(held) = Running::start(&app, crate::tautulli::TASK, &i18n::t("server.api.importing", &[])) else {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t("server.api.import_running", &[])));
    };
    let actor = Actor::from(&user);
    audit::record_now(&app, audit::Entry::new("import_started", actor.clone()).target("tautulli").detail(json!({ "wires": body.wires.len() }))).await;
    let (worker, lang) = (app.clone(), i18n::current());
    blocking(move || {
        let outcome = crate::tautulli::run(&worker.db, &path, &body.wires, Some(&worker.tasks));
        // The backup and everything unpacked beside it, rather than the one file a `Running` takes with it.
        crate::tautulli::sweep(&worker.data_dir, std::time::Duration::ZERO);
        finish_import(&worker, held, actor, "tautulli", outcome, |r| (r.plays_imported, r.plays_skipped, r.unreadable_rows), |r| imported(lang, r.plays_imported, r.plays_skipped));
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response())
}

/// The most an upload may be. A real backup of a million plays is well under it; without one, anybody allowed to import
/// could fill the disk FinStats' own database lives on.
const UPLOAD_MAX: u64 = 4 << 30;

/// Write an upload's body to `path` as it arrives: how many bytes it was. One past `max` gives up and removes the file.
async fn store_upload(req: Request, path: &std::path::Path, max: u64) -> anyhow::Result<u64> {
    // Dropped half way (hyper drops a handler whose connection closed), nothing after the write runs: what was written
    // goes with the guard.
    struct Unfinished<'a>(Option<&'a std::path::Path>);
    impl Drop for Unfinished<'_> {
        fn drop(&mut self) {
            if let Some(path) = self.0 {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    let mut unfinished = Unfinished(Some(path));
    let stored = async {
        // A history, or a Plex user's tokens: for the user FinStats runs as alone. One left at that name is replaced.
        let _ = tokio::fs::remove_file(path).await;
        let mut file = tokio::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).await?;
        let mut stream = req.into_body().into_data_stream();
        let mut total = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| anyhow::anyhow!(i18n::t("server.api.upload_interrupted", &[("error", e.to_string().into())])))?;
            total += chunk.len() as u64;
            if total > max {
                anyhow::bail!(i18n::t("server.api.upload_too_large", &[]));
            }
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(total)
    }
    .await;
    if stored.is_ok() {
        unfinished.0 = None;
    }
    stored
}

/// Stream an uploaded export or backup to disk, for the history writer `task`: one at a time, whichever it is, and
/// `busy` is what is said (a catalogue key) while another holds the slot. What an upload that is refused had written
/// goes with it: `store_upload` removes what broke off half way, and the slot (`Running::fail`) an empty file.
async fn receive(app: &App, req: Request, task: &'static str, name: &str, busy: &str) -> ApiResult<(std::path::PathBuf, Running)> {
    let Some(held) = Running::start(app, task, &i18n::t("server.api.receiving_backup", &[])) else {
        return Err(ApiError::new(StatusCode::CONFLICT, i18n::t(busy, &[])));
    };
    let path = app.data_dir.join(name);
    let held = held.with_file(path.clone());
    match store_upload(req, &path, UPLOAD_MAX).await {
        Ok(0) => {
            let msg = i18n::t("server.api.upload_empty", &[]);
            held.fail(anyhow::anyhow!(msg.clone()));
            Err(ApiError::bad_request(msg))
        }
        Ok(total) => {
            tracing::info!("received {} ({:.1} MB)", if task == "restore" { "a backup to restore" } else { "a history export" }, total as f64 / 1e6);
            Ok((path, held))
        }
        Err(e) => {
            let msg = format!("{e:#}");
            held.fail(e);
            Err(ApiError::bad_request(msg))
        }
    }
}

#[cfg(test)]
mod tests {
    /// A Jellyfin whose every title has a theme song, and the theme songs it was asked about.
    async fn jellyfin_with_themes(app: &super::App) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let count = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let (ct, body) = if String::from_utf8_lossy(&buf[..n]).contains("/ThemeSongs") {
                    count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    ("application/json", format!(r#"{{"Items":[{{"Id":"{}"}}]}}"#, "a".repeat(32)))
                } else {
                    ("audio/mpeg", "x".repeat(1000))
                };
                let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        *app.config.write().unwrap() = Some(crate::state::JfConfig { url, api_key: "k".into(), server_name: "Jellyfin".into(), server_version: String::new(), from_env: false });
        asked
    }

    fn theme_of(app: &super::App, id: &str) -> impl Future<Output = super::ApiResult<super::Response>> + use<> {
        let user = super::AuthUser { id: "boss".into(), name: "boss".into(), is_admin: true, perms: Default::default(), credential: Default::default(), ip: None };
        super::item_theme(super::State(app.clone()), user, super::Path(id.to_string()))
    }

    /// A theme song is asked for with the administrator's key, which reaches every library, those FinStats never reads
    /// included: as for a picture, only an id FinStats holds is asked about.
    #[tokio::test]
    async fn a_theme_song_is_asked_for_only_for_a_title_finstats_knows() {
        let app = crate::state::test_app();
        let asked = jellyfin_with_themes(&app).await;
        let (known, unknown) = (format!("1:{}", "1".repeat(32)), "f".repeat(32));
        let id = known.clone();
        app.db.call(move |c| Ok(c.execute("INSERT INTO items(id, type, name, updated_at) VALUES (?1, 'Movie', 'Big Buck Bunny', 0)", [id])?)).await.unwrap();
        assert_eq!(theme_of(&app, &unknown).await.expect_err("an id FinStats does not hold").0, super::StatusCode::NOT_FOUND);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0, "Jellyfin was asked about it");
        assert_eq!(theme_of(&app, &known).await.unwrap().status(), super::StatusCode::OK);
    }

    /// A theme song is held whole until its reader has taken it, so readers who take their time held as many as there were
    /// connections: 150 of them came to gigabytes. Only so many are held at once, and a place is free when its song is.
    #[tokio::test]
    async fn only_so_many_theme_songs_are_held_at_once() {
        let app = crate::state::test_app();
        jellyfin_with_themes(&app).await;
        let id = "1".repeat(32);
        let item = format!("1:{id}");
        app.db.call(move |c| Ok(c.execute("INSERT INTO items(id, type, name, updated_at) VALUES (?1, 'Movie', 'Big Buck Bunny', 0)", [item])?)).await.unwrap();
        let mut held = vec![];
        for _ in 0..super::THEMES_AT_ONCE {
            held.push(theme_of(&app, &id).await.unwrap());
        }
        let soon = std::time::Duration::from_millis(400);
        assert!(tokio::time::timeout(soon, theme_of(&app, &id)).await.is_err(), "a ninth song was held beside eight nobody had read");
        let read = axum::body::to_bytes(held.pop().unwrap().into_body(), 1 << 20).await.unwrap();
        assert_eq!(read.len(), 1000);
        drop(read);
        assert!(tokio::time::timeout(soon * 5, theme_of(&app, &id)).await.expect("a song read gives its place back").is_ok());
    }

    /// An upload is written to disk as it arrives and given up on, and its file removed, once it passes the most an upload
    /// may be: with no limit at all, anybody allowed to import could fill the disk FinStats' own database lives on.
    #[tokio::test]
    async fn an_upload_past_the_most_it_may_be_is_given_up_on_and_its_file_removed() {
        let dir = std::env::temp_dir().join(format!("finstats-upload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("upload.part");
        let req = |n: usize| axum::extract::Request::new(axum::body::Body::from(vec![7u8; n]));
        assert_eq!(super::store_upload(req(10), &path, 10).await.unwrap(), 10);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 10);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "an upload anybody on the machine may read");
        assert!(super::store_upload(req(11), &path, 10).await.is_err());
        assert!(!path.exists(), "what an upload past the limit left behind");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An upload whose connection closes half way is dropped by hyper in the middle of being written, and nothing after
    /// the write ran: the part stayed on disk, and the next upload began another. What a dropped upload wrote goes with it.
    #[tokio::test]
    async fn an_upload_dropped_half_way_takes_its_file_with_it() {
        let dir = std::env::temp_dir().join(format!("finstats-upload-dropped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("upload.part");
        let body = futures_util::stream::iter([Ok::<_, std::io::Error>(axum::body::Bytes::from(vec![7u8; 1000]))]).chain(futures_util::stream::pending());
        let req = axum::extract::Request::new(axum::body::Body::from_stream(body));
        let upload = super::store_upload(req, &path, 1 << 20);
        assert!(tokio::time::timeout(std::time::Duration::from_millis(200), upload).await.is_err(), "the upload ended by itself");
        assert!(!path.exists(), "a dropped upload left its file behind");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An import's or a restore's file waits for the work that reads it. A slot let go before the work began (the
    /// connection closed after the upload, while the answer was on its way) takes the file with it.
    #[tokio::test]
    async fn a_history_writer_let_go_before_its_work_takes_its_file_with_it() {
        let app = crate::state::test_app();
        let file = app.data_dir.join(format!("finstats-running-file-{}.tmp", std::process::id()));
        std::fs::write(&file, b"a whole history").unwrap();
        let held = Running::start(&app, "restore", "Receiving backup").expect("the slot is free").with_file(file.clone());
        drop(held);
        assert!(!file.exists(), "a restore that never ran left its file");
        std::fs::write(&file, b"a whole history").unwrap();
        Running::start(&app, "restore", "Receiving backup").unwrap().with_file(file.clone()).finish(Ok(("done".into(), None)));
        assert!(file.exists(), "the work's own file was taken from it");
        let _ = std::fs::remove_file(&file);
    }

    /// A restore uploaded with nothing in it is refused, and leaves nothing: no file, and the slot free for the next.
    #[tokio::test]
    async fn an_empty_restore_upload_frees_the_slot_and_leaves_no_file() {
        let dir = std::env::temp_dir().join(format!("finstats-restore-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = crate::state::test_app();
        std::sync::Arc::get_mut(&mut app).unwrap().data_dir = dir.clone();
        let admin = AuthUser { id: "boss".into(), name: "boss".into(), is_admin: true, perms: crate::auth::Perms::ALL, credential: crate::auth::Credential::Session, ip: None };
        let upload = |body: Body| restore_upload(State(app.clone()), JellyfinAdmin(admin.clone()), Query(RestoreQuery { settings: None }), Request::new(body));
        let refused = upload(Body::empty()).await.expect_err("an empty restore was taken");
        assert_eq!((refused.0, refused.1), (StatusCode::BAD_REQUEST, i18n::t("server.api.upload_empty", &[])));
        let restore = app.tasks.snapshot().into_iter().find(|t| t.id == "restore").unwrap();
        assert_eq!((restore.state, restore.error), ("error", Some(i18n::t("server.api.upload_empty", &[]))), "the task says why");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(left.is_empty(), "{left:?}");
        // While an import holds the slot a restore is told so, in its own words, and nothing is written.
        let import = Running::start(&app, "import", "Receiving backup").expect("the slot was given back");
        let busy = upload(Body::from("x")).await.expect_err("a restore beside an import");
        assert_eq!((busy.0, busy.1), (StatusCode::CONFLICT, i18n::t("server.api.restore_running", &[])));
        import.finish(Ok(("done".into(), None)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An import ends the same way whichever tracker it read: its file gone, a line in the audit log, the task saying how
    /// it went in the words of whoever started it, and the slot free for the next.
    #[tokio::test]
    async fn an_import_that_ends_removes_its_file_says_how_it_went_and_gives_the_slot_back() {
        let dir = std::env::temp_dir().join(format!("finstats-import-ends-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = crate::state::test_app();
        std::sync::Arc::get_mut(&mut app).unwrap().data_dir = dir.clone();
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, see_everyone: true, ..Default::default() },
        };
        let backup = concat!(
            r#"{"type":"table","table":"jf_users"}"#, "\n",
            r#"{"type":"row","data":{"Id":"AAAA-1111","Name":"alice","IsAdministrator":false}}"#, "\n",
            r#"{"type":"table","table":"jf_playback_activity"}"#, "\n",
            r#"{"type":"row","data":{"Id":"p1","UserId":"AAAA-1111","UserName":"alice","NowPlayingItemId":"FILM-1","NowPlayingItemName":"Big Buck Bunny","ActivityDateInserted":"2026-03-01T21:00:00.000Z","PlaybackDuration":"5400"}}"#, "\n",
        );
        let taken = import_jellystat(State(app.clone()), Historian(manager), Request::new(Body::from(backup))).await;
        assert_eq!(taken.map(|r| r.status()).map_err(|e| e.0), Ok(StatusCode::ACCEPTED));
        let began = std::time::Instant::now();
        let task = loop {
            let task = app.tasks.snapshot().into_iter().find(|t| t.id == "import").unwrap();
            if task.state != "running" {
                break task;
            }
            assert!(began.elapsed() < Duration::from_secs(30), "the import never ended");
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert_eq!((task.state, task.error), ("ok", None));
        assert_eq!(task.message, Some(i18n::t("server.api.imported", &[("count", 1.into()), ("skipped", 0.into())])));
        assert_eq!(task.result.unwrap()["plays_imported"], 1);
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(left.is_empty(), "{left:?}");
        let audited: (String, String) = app.db.call(|c| Ok(c.query_row("SELECT detail, outcome FROM audit WHERE kind = 'import_finished' AND target = 'jellystat'", [], |r| Ok((r.get(0)?, r.get(1)?)))?)).await.unwrap();
        assert_eq!((serde_json::from_str::<Value>(&audited.0).unwrap(), audited.1.as_str()), (json!({ "plays_imported": 1, "plays_skipped": 0, "unreadable_rows": 0 }), "ok"));
        Running::start(&app, "restore", "Receiving backup").expect("an import that ended kept the slot").finish(Ok(("done".into(), None)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Requests for one picture arriving together each asked Jellyfin, and a picture Jellyfin failed to give was asked
    /// for again at every request. One request asks while the others wait for its file, and a failure is remembered a
    /// little while.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_picture_is_asked_for_once_at_a_time_and_a_failure_is_not_asked_again_at_once() {
        let dir = std::env::temp_dir().join(format!("finstats-imgflight-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = crate::state::test_app();
        std::sync::Arc::get_mut(&mut app).unwrap().data_dir = dir.clone();
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ask = |name: &'static str, ok: bool| {
            let (app, asked) = (app.clone(), asked.clone());
            tokio::spawn(async move {
                let fetch = async move {
                    asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    if ok { Ok(Some(b"poster".to_vec())) } else { Err(anyhow::anyhow!("Jellyfin is down")) }
                };
                cached(&app, name.to_string(), "Jellyfin", Some(fetch)).await.map(|_| ()).map_err(|e| e.0)
            })
        };
        let together: Vec<_> = (0..8).map(|_| ask("item-flight-300", true)).collect();
        for t in together {
            assert!(t.await.unwrap().is_ok());
        }
        assert_eq!(asked.swap(0, std::sync::atomic::Ordering::SeqCst), 1, "eight requests at once asked Jellyfin more than once");
        assert_eq!(ask("item-failing-300", false).await.unwrap(), Err(StatusCode::BAD_GATEWAY));
        assert_eq!(ask("item-failing-300", false).await.unwrap(), Err(StatusCode::BAD_GATEWAY));
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "a failure was asked for again at once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every stylesheet, module, catalogue and the world map was gzipped again at each request, on the async threads,
    /// and the fonts (compressed already) with them. An asset is compressed once and kept, and a font is sent as it is.
    #[tokio::test]
    async fn an_asset_is_compressed_once_and_a_font_not_at_all() {
        let app = crate::state::test_app();
        let mut headers = HeaderMap::new();
        headers.insert(axum::http::header::ACCEPT_ENCODING, HeaderValue::from_static("gzip, br"));
        let r = static_handler(State(app.clone()), headers.clone(), Uri::from_static("/assets/js/main.js")).await;
        assert_eq!(r.headers().get("content-encoding").map(|v| v.to_str().unwrap()), Some("gzip"));
        assert!(r.headers().get("vary").is_some_and(|v| v.to_str().unwrap().contains("Accept-Encoding")));
        let sent = axum::body::to_bytes(r.into_body(), 1 << 24).await.unwrap();
        let mut plain = String::new();
        std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&sent[..]), &mut plain).unwrap();
        assert_eq!(plain.as_bytes(), &web::file("assets/js/main.js").unwrap().data[..]);
        let file = web::file("assets/js/main.js").unwrap();
        let etag = file.etag;
        assert!(std::sync::Arc::ptr_eq(&gzipped("assets/js/main.js", &etag, &file.data), &gzipped("assets/js/main.js", &etag, &file.data)), "compressed again");
        let plain_asked = static_handler(State(app), HeaderMap::new(), Uri::from_static("/assets/js/main.js")).await;
        assert!(plain_asked.headers().get("content-encoding").is_none(), "a browser that asked for no gzip was sent it");

        let font = Response::builder().header(CONTENT_TYPE, "font/woff2").body(Body::from(vec![0u8; 4096])).unwrap();
        assert!(!compress_when().should_compress(&font), "a font was compressed again");
        let json = Response::builder().header(CONTENT_TYPE, "application/json").body(Body::from(vec![b'1'; 4096])).unwrap();
        assert!(compress_when().should_compress(&json));
    }

    /// A chunk of the pages' script is named after what is in it, so it is fetched once and never asked about again; the file
    /// that names the chunks is asked about at every load.
    #[tokio::test]
    async fn a_chunk_is_kept_for_good_and_the_script_that_names_it_is_asked_about() {
        let app = crate::state::test_app();
        let chunk = web::WebAssets::iter().find(|f| f.starts_with("assets/js/chunks/")).expect("the script has no chunks");
        for (path, cache) in [(chunk.as_ref(), "public, max-age=31536000, immutable"), ("assets/js/main.js", "no-cache")] {
            let r = static_handler(State(app.clone()), HeaderMap::new(), format!("/{path}").parse().unwrap()).await;
            assert_eq!((r.status(), r.headers()[CACHE_CONTROL].to_str().unwrap()), (StatusCode::OK, cache), "{path}");
            assert!(r.headers()[CONTENT_TYPE].to_str().unwrap().contains("javascript"), "{path}");
            let mut holding = HeaderMap::new();
            holding.insert(axum::http::header::IF_NONE_MATCH, r.headers()["etag"].clone());
            assert_eq!(static_handler(State(app.clone()), holding, format!("/{path}").parse().unwrap()).await.status(), StatusCode::NOT_MODIFIED, "{path}");
        }
        let gone = static_handler(State(app), HeaderMap::new(), Uri::from_static("/assets/js/chunks/app-00000000.js")).await;
        assert_eq!(gone.status(), StatusCode::NOT_FOUND, "a chunk of another version");
    }

    /// FinUI's stylesheet is asked about at every page load: a browser that holds it is answered from its tag alone.
    #[tokio::test]
    async fn the_stylesheets_are_answered_from_their_tag_when_the_browser_holds_them() {
        let app = crate::state::test_app();
        for sheet in ["/assets/finui.css", "/assets/finmotion.css"] {
            let whole = static_handler(State(app.clone()), HeaderMap::new(), Uri::from_static(sheet)).await;
            assert_eq!((whole.status(), whole.headers()[CONTENT_TYPE].to_str().unwrap()), (StatusCode::OK, "text/css; charset=utf-8"), "{sheet}");
            let tag = whole.headers()["etag"].clone();
            assert!(axum::body::to_bytes(whole.into_body(), 1 << 24).await.unwrap().len() > 1000, "{sheet}");
            let mut holding = HeaderMap::new();
            holding.insert(axum::http::header::IF_NONE_MATCH, tag.clone());
            let held = static_handler(State(app.clone()), holding, Uri::from_static(sheet)).await;
            assert_eq!((held.status(), &held.headers()["etag"]), (StatusCode::NOT_MODIFIED, &tag), "{sheet}");
            assert!(axum::body::to_bytes(held.into_body(), 1 << 24).await.unwrap().is_empty(), "{sheet}");
        }
    }

    /// A cached picture is written beside its name and renamed into place: written in place, a second request read it
    /// half written and served that, and a tagged picture is then kept by the browser as it got it.
    #[tokio::test]
    async fn a_cached_picture_appears_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("finstats-imgcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("item-abc-300");
        std::fs::write(&file, b"the old picture").unwrap();
        let big = vec![7u8; 4_000_000];
        let reader = {
            let file = file.clone();
            tokio::task::spawn_blocking(move || (0..2_000).filter_map(|_| std::fs::read(&file).ok()).all(|b| b == b"the old picture" || b.len() == 4_000_000))
        };
        write_whole(&file, &big).await;
        assert!(reader.await.unwrap(), "a reader saw a picture half written");
        assert_eq!(std::fs::read(&file).unwrap().len(), 4_000_000);
        let names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["item-abc-300"], "something was left beside it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    /// A key stands in for its maker only while it lives, so nothing it does may outlast it: handing out permissions,
    /// opening sign-in or a public address, restoring a backup (grants and settings with it) or pointing a service
    /// elsewhere all take a signed-in browser, as minting a key does. A leaked administrator's key granted its holder's
    /// own account everything, and the grant stayed after the key was revoked.
    #[tokio::test]
    async fn a_key_cannot_do_what_outlives_it() {
        use crate::auth::{Credential, Perms};
        let app = crate::state::test_app();
        app.db.call(|c| Ok(c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u2', 'bob', 0, 1)")?)).await.unwrap();
        let key = AuthUser { id: "u1".into(), name: "alice".into(), is_admin: true, perms: Perms::ALL, credential: Credential::Key { id: 1, grant: crate::grants::KeyGrant::everything() }, ip: None };
        let forbidden = |e: Option<ApiError>| e.map(|e| e.0) == Some(StatusCode::FORBIDDEN);
        let body = || Json(PermissionsBody { permissions: vec!["sign_in".into(), "manage".into()] });
        assert!(forbidden(put_user_permissions(State(app.clone()), JellyfinAdmin(key.clone()), Path("u2".into()), body()).await.err()), "a person's grants");
        assert!(forbidden(put_default_permissions(State(app.clone()), JellyfinAdmin(key.clone()), body()).await.err()), "everybody's grants");
        for access in ["allow_user_login", "default_permissions", "public_url", "public_profiles", "jellyfin_public_url"] {
            let patch = json!({ access: serde_json::to_value(Settings::default()).unwrap()[access].clone() });
            assert!(forbidden(put_settings(State(app.clone()), Manager(key.clone()), Json(patch)).await.err()), "{access}, even unchanged");
        }
        assert!(put_settings(State(app.clone()), Manager(key.clone()), Json(json!({ "sync_interval_h": 12 }))).await.is_ok(), "an ordinary setting");
        // What watches for a leaked key, and the backups that undo what it did, are not switched off with that key.
        for watch in [json!({ "backup_keep": 1 }), json!({ "backup_every_d": 0 }), json!({ "merge_window_s": 3600 }), json!({ "home_addresses": ["203.0.113.66"] }), json!({ "travel_speed_kmh": 5000 }), json!({ "travel_min_km": 5000 })] {
            assert!(forbidden(put_settings(State(app.clone()), Manager(key.clone()), Json(watch.clone())).await.err()), "{watch}");
        }
        let current = serde_json::to_value(app.settings()).unwrap();
        assert!(put_settings(State(app.clone()), Manager(key.clone()), Json(json!({ "backup_keep": current["backup_keep"].clone() }))).await.is_ok(), "sent unchanged, as a whole form is");
        for job in ["sync_users", "sync_events", "backup"] {
            assert!(forbidden(put_triggers(State(app.clone()), Manager(key.clone()), Path(job.into()), Json(json!({ "triggers": [] }))).await.err()), "{job}'s schedule");
            assert!(forbidden(reset_triggers(State(app.clone()), Manager(key.clone()), Path(job.into())).await.err()), "{job}'s schedule reset");
        }
        assert!(put_triggers(State(app.clone()), Manager(key.clone()), Path("sync_libraries".into()), Json(json!({ "triggers": [] }))).await.is_ok(), "an ordinary schedule");
        app.db.call(|c| Ok(c.execute_batch("INSERT INTO security_alerts(id, kind, severity, user_id, user_name, at, dedupe, details, created_at) VALUES (1, 'impossible_travel', 'high', 'u2', 'bob', 1, 'd1', '{}', 1)")?)).await.unwrap();
        let mute = || Json(serde_json::from_value::<crate::security::ResolveBody>(json!({ "mute": true })).unwrap());
        assert!(forbidden(crate::security::resolve(State(app.clone()), Manager(key.clone()), Path(1), mute()).await.err()), "an alert muted for good");
        assert!(forbidden(crate::security::resolve_all(State(app.clone()), Manager(key.clone())).await.err()), "every alert resolved at once");
        assert!(forbidden(set_backup_deleted(State(app.clone()), JellyfinAdmin(key.clone()), Path("finstats-backup-20260101-000000.jsonl.gz".into()), Json(TrashBody { deleted: true })).await.err()), "a backup into the trash");
        app.db.call(|c| Ok(c.execute_batch("INSERT INTO notify_targets(id, name, kind, url, enabled, created_at) VALUES (7, 'Household', 'webhook', 'https://hooks.example.com/x', 1, 1)")?)).await.unwrap();
        assert!(forbidden(crate::notify::remove(State(app.clone()), key.clone(), Path(7)).await.err()), "a server destination removed");
        let restore = || Query(RestoreQuery { settings: None });
        assert!(forbidden(restore_stored(State(app.clone()), JellyfinAdmin(key.clone()), Path("finstats-backup.jsonl.gz".into()), restore()).await.err()));
        assert!(forbidden(restore_upload(State(app.clone()), JellyfinAdmin(key.clone()), restore(), Request::new(Body::empty())).await.err()));
        let service = || Json(serde_json::from_value::<services::ServiceBody>(json!({ "kind": "sonarr", "url": "http://192.168.1.10:8989", "secret": "x" })).unwrap());
        let refused = |r: crate::state::FormResult| r.err().map(|e| e.error.0) == Some(StatusCode::FORBIDDEN);
        assert!(refused(services::create(State(app.clone()), JellyfinAdmin(key.clone()), service()).await), "a new service");
        assert!(refused(services::update(State(app.clone()), JellyfinAdmin(key.clone()), Path(1), service()).await), "a service moved");
        assert!(refused(services::test_connection(State(app.clone()), JellyfinAdmin(key.clone()), service()).await), "a stored secret sent to a test");
        app.db.call(|c| Ok(c.execute_batch("INSERT INTO services(id, kind, name, url, secret, created_at) VALUES (1, 'sonarr', 'Sonarr', 'http://192.168.1.10:8989', 'x', 1)")?)).await.unwrap();
        services::reload(&app).await.unwrap();
        assert!(forbidden(services::remove(State(app.clone()), JellyfinAdmin(key.clone()), Path(1)).await.err()), "a service removed, its key and what was read from it with it");
        // A watched schedule left out of the list goes back to the standard one, which is a change like any other.
        let boss = AuthUser { credential: Credential::Session, ..key.clone() };
        assert!(put_triggers(State(app.clone()), Manager(boss), Path("backup".into()), Json(json!({ "triggers": [] }))).await.is_ok());
        let kept = serde_json::to_value(app.settings()).unwrap()["schedules"].clone();
        assert!(kept.get("backup").is_some());
        assert!(forbidden(put_settings(State(app.clone()), Manager(key.clone()), Json(json!({ "schedules": {} }))).await.err()), "every schedule put back at once");
        assert!(put_settings(State(app.clone()), Manager(key.clone()), Json(json!({ "schedules": kept }))).await.is_ok(), "sent unchanged");
    }

    /// Every answer keeps its tab to itself (a page that opened FinStats could later turn that tab into a sign-in page of
    /// its own), asks for no camera, microphone or place, and loads pictures from nowhere but itself and `data:`. An API
    /// answer is read by FinStats' own pages only, and none of them is kept by a cache unless it says so itself.
    #[test]
    fn every_answer_carries_the_headers_that_keep_it_to_itself() {
        let mut page = HeaderMap::new();
        harden("/u/abc", &mut page);
        assert_eq!(page["cross-origin-opener-policy"], "same-origin");
        let perms = page["permissions-policy"].to_str().unwrap();
        for denied in ["camera=()", "microphone=()", "geolocation=()"] {
            assert!(perms.contains(denied), "{perms}");
        }
        let csp = page["content-security-policy"].to_str().unwrap();
        assert!(csp.contains("img-src 'self' data:;") && !csp.contains("blob:"), "{csp}");
        assert!(page.get("cross-origin-resource-policy").is_none(), "a public card is shared to other sites");
        // The stylesheet is drawn in the asker's own preset, and signed out in the default: read from another site on the
        // same host, it told whether the visitor was signed in, and which preset they chose.
        let mut css = HeaderMap::new();
        harden("/assets/finui.css", &mut css);
        assert_eq!(css["cross-origin-resource-policy"], "same-origin");
        assert!(page.get(CACHE_CONTROL).is_none(), "a page says its own");

        let mut api = HeaderMap::new();
        harden("/api/public/abc", &mut api);
        assert_eq!(api["cross-origin-resource-policy"], "same-origin");
        assert_eq!(api[CACHE_CONTROL], "no-store", "an answer that says nothing of caching is kept by nobody");
        let mut mcp = HeaderMap::new();
        harden("/mcp", &mut mcp);
        assert_eq!((&mcp["cross-origin-resource-policy"], &mcp[CACHE_CONTROL]), (&api["cross-origin-resource-policy"], &api[CACHE_CONTROL]), "a tool's answer is the API's");
        let mut picture = HeaderMap::new();
        picture.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
        harden("/api/img/item/abc", &mut picture);
        assert_eq!(picture[CACHE_CONTROL], "private, no-cache", "an answer's own word on caching stands");
    }

    /// An import or a restore killed while its file was arriving left the file in the data folder for good: a whole
    /// history, addresses and all. Nothing is uploading when FinStats starts, so whatever is there is swept then.
    #[test]
    fn what_an_interrupted_upload_left_is_swept_at_start() {
        let dir = std::env::temp_dir().join(format!("finstats-uploads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["jellystat-upload.tmp", "streamystats-upload.tmp", "restore-upload.tmp", "jellystat-upload.tmp.rows", "streamystats-upload.tmp.rows", "finstats.db", "notes.tmp"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert_eq!(sweep_uploads(&dir), 5, "the rows an import kept aside went with it");
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["finstats.db", "notes.tmp"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FinStats draws both themes itself, so a browser extension that repaints pages dark (Dark Reader) is told to
    /// leave every page as it is: it inverted the light theme's paper into a muddy grey and fought the dark one.
    #[test]
    fn every_page_tells_dark_reader_to_leave_it_alone() {
        let pages: Vec<String> = web::WebAssets::iter().filter(|f| f.ends_with(".html")).map(|f| f.to_string()).collect();
        assert!(pages.len() >= 2, "{pages:?}");
        for page in pages {
            let html = web::text(&page).unwrap();
            assert!(html.contains(r#"<meta name="darkreader-lock">"#), "{page} has no darkreader-lock");
            assert!(html.contains(r#"<meta name="color-scheme" content="light dark">"#), "{page} does not say it has both themes");
        }
    }

    #[test]
    fn a_manager_changes_neither_what_keeps_the_history_safe_nor_what_watches_over_them() {
        // `manage` is not an administrator's: a manager could prune every backup (keep 1, then run the job), merge a day of
        // rewatches into one play for good, stop Jellyfin's disables and demotions reaching FinStats (the users read and the
        // activity log by hand only) or blind the alerts they may not even read (home addresses, travel rules).
        let base = serde_json::to_value(Settings::default()).unwrap();
        let with = |k: &str, v: Value| {
            let mut x = base.clone();
            x[k] = v;
            x
        };
        let (admin, security, manager) = (Changer { admin: true, security: true }, Changer { admin: false, security: true }, Changer { admin: false, security: false });
        for next in [with("backup_keep", json!(1)), with("backup_every_d", json!(0)), with("backup_every_d", json!(365)), with("merge_window_s", json!(3600)), with("schedules", json!({ "sync_users": [] })), with("schedules", json!({ "backup": [] })), with("schedules", json!({ "sync_events": [] }))] {
            assert!(manager.refused(&base, &next) && security.refused(&base, &next), "a manager changed {next}");
            assert!(!admin.refused(&base, &next));
        }
        for next in [with("home_addresses", json!(["203.0.113.9"])), with("travel_speed_kmh", json!(5000)), with("travel_min_km", json!(5000))] {
            assert!(manager.refused(&base, &next), "a manager without the Security page changed {next}");
            assert!(!security.refused(&base, &next) && !admin.refused(&base, &next));
        }
        // Everything else is a manager's, and sending a value unchanged is no change.
        for next in [with("min_play_s", json!(30)), with("schedules", json!({ "sync_libraries": [] })), base.clone()] {
            assert!(!manager.refused(&base, &next));
        }
    }

    #[tokio::test]
    async fn the_settings_name_the_households_addresses_only_with_see_network() {
        let app = crate::state::test_app();
        app.db.call(|c| crate::network::set_manual(c, &["203.0.113.9".to_string()])).await.unwrap();
        let reader = |see_network: bool| AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, see_network, ..Default::default() },
        };
        let without = settings_response(&app, &reader(false)).await.unwrap().0;
        assert!(without.get("known_home_addresses").is_none() && without.get("home_addresses").is_none(), "{without}");
        let with = settings_response(&app, &reader(true)).await.unwrap().0;
        assert!(with["known_home_addresses"].to_string().contains("203.0.113.9"), "{with}");
    }

    #[tokio::test]
    async fn an_import_whose_request_is_dropped_lets_the_next_one_run() {
        // hyper drops a handler when its connection closes, mid-body or before the answer; the slot an import took was
        // given back only by the blocking work, so every import and every restore was refused until a restart.
        let app = crate::state::test_app();
        let held = Running::start(&app, "import", "Receiving backup").expect("the slot is free");
        assert!(Running::start(&app, "restore", "Receiving backup").is_none(), "two history writers at once");
        drop(held);
        assert!(app.tasks.snapshot().iter().all(|t| t.state != "running"), "the import is still running");
        let next = Running::start(&app, "restore", "Receiving backup").expect("the restore was refused after a dropped import");
        // Work that finishes hands the slot over and is not marked failed after it.
        next.finish(Ok(("done".into(), None)));
        assert!(app.tasks.snapshot().iter().all(|t| t.id != "restore" || t.state != "error"));
    }

    #[tokio::test]
    async fn past_a_few_cards_waiting_another_is_refused_at_once() {
        // Two cards are drawn at a time; the rest waited in an unbounded queue, and a stranger with a public link asking
        // for every chapter in turn in five languages kept both busy and everybody's own cards behind them.
        let app = crate::state::test_app();
        let held = app.cards.own.permits.acquire_many(2).await.unwrap();
        let waiting: Vec<_> = (0..CARDS_WAITING)
            .map(|n| {
                let app = app.clone();
                tokio::spawn(async move { draw_in(&app, Lane::Own, format!("wait-{n}"), vec![], |_| String::new()).await.map(|_| ()) })
            })
            .collect();
        while app.cards.own.queued.load(std::sync::atomic::Ordering::SeqCst) < CARDS_WAITING {
            tokio::task::yield_now().await;
        }
        let refused = draw_in(&app, Lane::Own, "one-more".into(), vec![], |_| String::new()).await.expect_err("a card past the queue was let wait");
        assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
        drop(held);
        for w in waiting {
            let _ = w.await;
        }
        assert_eq!(app.cards.own.queued.load(std::sync::atomic::Ordering::SeqCst), 0, "a card that was drawn is still counted");
    }

    /// A card being drawn keeps its place until it is drawn, and is kept once it is, whether or not whoever asked for it
    /// is still there: the place was given back the moment the asker left, with the drawing still going on.
    #[tokio::test]
    async fn a_card_whose_asker_left_keeps_its_place_until_it_is_drawn() {
        let app = crate::state::test_app();
        let (began, has_begun) = tokio::sync::oneshot::channel::<()>();
        let (finish, may_finish) = std::sync::mpsc::channel::<()>();
        let render = move |_: &str| {
            let _ = began.send(());
            let _ = may_finish.recv();
            Ok(b"a card".to_vec())
        };
        let asker = tokio::spawn({
            let app = app.clone();
            async move { draw_with(&app, Lane::Own, "left-behind".into(), vec![], |_| String::new(), render).await.map(|_| ()) }
        });
        has_begun.await.expect("the card was never drawn");
        asker.abort();
        let _ = asker.await;
        assert_eq!(app.cards.own.permits.available_permits(), 1, "the asker left, and its card's place was given to another while it was still being drawn");
        finish.send(()).unwrap();
        let both = tokio::time::timeout(Duration::from_secs(30), app.cards.own.permits.acquire_many(2)).await.expect("a card that was drawn kept its place").unwrap();
        assert!(app.cards.own.cache.get("left-behind").is_some(), "the card was drawn, and is drawn again for the next to ask");
        drop(both);
    }

    /// A stranger holding a published link asked for its cards in one language after another: each was drawn again,
    /// kept in the cache the owners' own cards use, and queued for the same two drawing permits, so the owner's recap
    /// cards answered 503. Public cards are said in one language, and drawn in a lane of their own.
    #[tokio::test]
    async fn a_published_card_is_drawn_once_whatever_language_it_is_asked_in_and_beside_the_owners() {
        let app = crate::state::test_app();
        app.settings.write().unwrap().public_profiles = true;
        let token = app.db.call(|c| {
            c.execute("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('u-alice-0001', 'alice', 1, 1)", [])?;
            let e: crate::public::Edit = serde_json::from_value(serde_json::json!({ "published": true, "display_name": "Alice", "show_avatar": false,
                                                                                     "sections": { "totals": true } }))?;
            crate::public::save(c, "u-alice-0001", &e, 1_800_000_000)
        }).await.unwrap();
        // The owners' lane is busy: both its permits held.
        let held = app.cards.own.permits.acquire_many(2).await.unwrap();
        let card = |lang: &'static str| {
            let (app, token) = (app.clone(), token.clone());
            let asked = i18n::speaking(lang, async move { public_card(State(app), Path(token), Query(CardQuery { kind: None })).await });
            async move { tokio::time::timeout(std::time::Duration::from_secs(60), asked).await.expect("a public card waited behind the owners'") }
        };
        let body = |r: Response| async move { axum::body::to_bytes(r.into_body(), 1 << 24).await.unwrap() };
        let nb = card("nb-NO").await.unwrap();
        assert!(nb.headers().get("vary").is_none_or(|v| !v.to_str().unwrap().contains("Accept-Language")), "{:?}", nb.headers());
        let (nb, en) = (body(nb).await, body(card("en-GB").await.unwrap()).await);
        assert_eq!(nb, en, "the card was said in the language of whoever asked");
        drop(held);
    }

    /// Each Tautulli upload had a part of its own and none waited for another, so the 4 GB an upload may be, and the 4 GB
    /// its zip may unpack to, were as many times that as uploads at once: the disk FinStats' database is on, filled.
    #[test]
    fn one_tautulli_backup_arrives_at_a_time() {
        let app = crate::state::test_app();
        let first = TautulliArriving::take(&app).expect("nothing is arriving");
        assert!(TautulliArriving::take(&app).is_none(), "two arrived at once");
        drop(first);
        assert!(TautulliArriving::take(&app).is_some(), "an upload that ended, however it ended, gave its turn back");
    }

    /// The turn is one install's: held in the whole process, a test holding it made another test's upload answer 409,
    /// now and then.
    #[tokio::test]
    async fn the_turn_of_a_tautulli_upload_is_its_own_apps() {
        let _elsewhere = TautulliArriving::take(&crate::state::test_app()).expect("nothing is arriving");
        let app = crate::state::test_app();
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, see_everyone: true, ..Default::default() },
        };
        let got = tautulli_upload(State(app), Historian(manager), axum::extract::Request::new(axum::body::Body::empty())).await;
        assert_eq!(got.err().map(|e| e.0), Some(StatusCode::BAD_REQUEST), "an empty upload, refused as one: not as one waiting its turn");
    }

    /// A backup that passed every check but whose board could not be drawn is refused, and nothing of it stays: it holds
    /// every Plex user's tokens, and nothing would ever ask for it again.
    #[tokio::test]
    async fn a_tautulli_backup_whose_board_fails_is_not_kept() {
        let dir = std::env::temp_dir().join(format!("finstats-tautulli-board-fails-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let backup = dir.join("source.db");
        crate::db::rusqlite::Connection::open(&backup)
            .unwrap()
            .execute_batch(
                "CREATE TABLE users (id INTEGER PRIMARY KEY, user_id INTEGER, user_token TEXT);
                 INSERT INTO users(user_id, user_token) VALUES (101, 'SECRET-TOKEN');
                 CREATE TABLE session_history (id INTEGER PRIMARY KEY, reference_id INTEGER, started INTEGER, stopped INTEGER, user_id INTEGER, user TEXT, media_type TEXT);
                 CREATE TABLE session_history_metadata (id INTEGER PRIMARY KEY, title TEXT);",
            )
            .unwrap();
        let bytes = std::fs::read(&backup).unwrap();
        std::fs::remove_file(&backup).unwrap();
        let mut app = crate::state::test_app();
        std::sync::Arc::get_mut(&mut app).unwrap().data_dir = dir.clone();
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, see_everyone: true, ..Default::default() },
        };
        let answer = tautulli_upload(State(app.clone()), Historian(manager), axum::extract::Request::new(axum::body::Body::from(bytes))).await;
        assert_eq!(answer.err().map(|e| e.0), Some(StatusCode::BAD_REQUEST));
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An import writes other people's history (their stats, their recap, a day later their public profile), the
    /// Tautulli board lists every Jellyfin user, and a lost title is listed from everybody's plays of it: all of it is
    /// see_everyone's on top of manage (`auth::Historian`), on every route that works on everybody's history.
    #[tokio::test]
    async fn every_route_into_everybodys_history_needs_see_everyone_as_well_as_manage() {
        use tower_service::Service;
        let app = crate::state::test_app();
        let holds = async |held: Value| {
            app.db.call(move |c| Ok(c.execute("INSERT OR REPLACE INTO user_permissions(user_id, permissions, updated_at) VALUES ('m', ?1, 1)", [held.to_string()])?)).await.unwrap();
        };
        app.db
            .call(|c| {
                c.execute_batch("INSERT INTO users(id, name, is_admin, updated_at) VALUES ('m', 'mallory', 0, 1)")?;
                c.execute("INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES (?1, 'm', 'mallory', 0, 1, 9999999999)", [crate::auth::hash_token("mallory-cookie")])?;
                Ok(())
            })
            .await
            .unwrap();
        let mut router = router(app.clone());
        let mut asked = async |method: &str, path: &str| {
            let req = Request::builder().method(method).uri(path).header("cookie", "finstats_session=mallory-cookie").header(CONTENT_TYPE, "application/json").body(Body::from("{}")).unwrap();
            let r = router.call(req).await.unwrap();
            let status = r.status();
            let said: Value = serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap_or_default();
            (status, said["error"].as_str().unwrap_or_default().to_string())
        };
        let routes = [
            ("POST", "/api/import/jellystat"), ("POST", "/api/import/streamystats"),
            ("GET", "/api/import/tautulli"), ("POST", "/api/import/tautulli"), ("DELETE", "/api/import/tautulli"), ("POST", "/api/import/tautulli/run"), ("POST", "/api/import/tautulli/misplaced"),
            ("GET", "/api/library/missing"), ("GET", "/api/library/missing/abc/candidates"), ("POST", "/api/library/locate"),
        ];
        holds(json!(["sign_in", "manage"])).await;
        for (method, path) in routes {
            assert_eq!(asked(method, path).await, (StatusCode::FORBIDDEN, ApiError::not_permitted("see other people's statistics").1), "{method} {path}");
        }
        assert!(app.tasks.snapshot().iter().all(|t| t.state != "running"), "a refused import took the slot");
        holds(json!(["sign_in", "see_everyone"])).await;
        for (method, path) in routes {
            assert_eq!(asked(method, path).await, (StatusCode::FORBIDDEN, ApiError::not_permitted("manage FinStats").1), "{method} {path}");
        }
        // With both, the same person is let in: it was the two permissions that kept them out, and nothing else.
        holds(json!(["sign_in", "manage", "see_everyone"])).await;
        assert_eq!(asked("GET", "/api/library/missing").await.0, StatusCode::OK);
        assert_eq!(asked("GET", "/api/import/tautulli").await.0, StatusCode::OK);
    }

    /// A run by hand blocked only a run already going, so a loop of requests read the whole library, or Sonarr, Radarr
    /// and Seerr, back to back, and each press of the public-address button was a request to a service elsewhere.
    #[test]
    fn work_started_by_hand_waits_a_minute_before_it_is_started_again() {
        let last: std::sync::Mutex<std::collections::HashMap<&str, i64>> = Default::default();
        assert!(!too_soon(&last, "sync_libraries", 1_000, 60));
        assert!(too_soon(&last, "sync_libraries", 1_059, 60));
        assert!(!too_soon(&last, "sync_users", 1_059, 60), "another job has its own minute");
        assert!(!too_soon(&last, "sync_libraries", 1_060, 60));
    }

    /// A minute taken for work that was then refused goes back as it was, and one that was spent stays spent.
    #[test]
    fn a_minute_not_spent_is_given_back() {
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, ..Default::default() },
        };
        let (app, what) = (crate::state::test_app(), "regroup");
        let taken = Minute::take(&app, &manager, what).expect("nothing was started");
        assert!(Minute::take(&app, &manager, what).is_err(), "two at once both had the minute");
        drop(taken);
        Minute::take(&app, &manager, what).expect("a refused request kept the minute").spent();
        assert!(Minute::take(&app, &manager, what).is_err(), "work that began gave its minute back");
        assert!(Minute::take(&app, &AuthUser { is_admin: true, ..manager.clone() }, what).is_ok(), "an administrator is not held");
        // The minute is one server's: kept by the process, every test's server shared it, and two tests of the same
        // work within a minute of each other failed.
        assert!(Minute::take(&crate::state::test_app(), &manager, what).is_ok(), "another server's minute was spent with this one's");
    }

    #[tokio::test]
    async fn a_manager_runs_a_job_by_hand_once_a_minute() {
        let app = crate::state::test_app();
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, ..Default::default() },
        };
        let first = run_task(State(app.clone()), Manager(manager.clone()), Path("sync_upcoming".into())).await;
        assert_eq!(first.map(|r| r.status()).map_err(|e| e.0), Ok(StatusCode::ACCEPTED));
        let again = run_task(State(app), Manager(manager), Path("sync_upcoming".into())).await;
        assert_eq!(again.err().map(|e| e.0), Some(StatusCode::TOO_MANY_REQUESTS));
    }

    /// The minute is for work that was started. A run refused because the job was already going started nothing, and
    /// cost the manager the minute all the same: the next press, with the job done, was told to wait.
    #[tokio::test]
    async fn a_refused_run_does_not_cost_the_managers_minute() {
        let app = crate::state::test_app();
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, ..Default::default() },
        };
        let scheduled = app.tasks.start("sync_requests", "Reading requests").expect("the scheduler's own run");
        let refused = run_task(State(app.clone()), Manager(manager.clone()), Path("sync_requests".into())).await;
        assert_eq!(refused.err().map(|e| e.0), Some(StatusCode::CONFLICT), "already running");
        scheduled.finish(Ok(("done".into(), None)));
        let then = run_task(State(app), Manager(manager), Path("sync_requests".into())).await;
        assert_eq!(then.map(|r| r.status()).map_err(|e| e.0), Ok(StatusCode::ACCEPTED), "a run that never started cost the minute");
    }

    /// The waits for work started by hand could be stepped round: switching the public-address lookup off and on again
    /// asked the service each time, a manager pressing the button every minute kept the administrator from it, and a new
    /// group window regrouped the whole history at every save. Each is one minute's work for a manager, through one
    /// gate the administrator is not held by.
    #[tokio::test]
    async fn switching_work_on_by_hand_waits_its_minute_as_pressing_it_does() {
        let app = crate::state::test_app();
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, ..Default::default() },
        };
        let admin = AuthUser { is_admin: true, ..manager.clone() };
        let put = |who: &AuthUser, patch: Value| put_settings(State(app.clone()), Manager(who.clone()), Json(patch));
        // A change that is refused started nothing, and does not cost the minute: the corrected one is saved.
        assert_eq!(put(&manager, json!({ "group_window_s": 90, "min_play_s": -1 })).await.err().map(|e| e.0), Some(StatusCode::BAD_REQUEST));
        assert_eq!(put(&manager, json!({ "group_window_s": 90 })).await.err().map(|e| e.0), None, "a refused change cost the manager's minute");
        assert_eq!(put(&manager, json!({ "group_window_s": 60 })).await.err().map(|e| e.0), Some(StatusCode::TOO_MANY_REQUESTS));
        assert_eq!(app.settings().group_window_s, 90, "a refused change is not saved");
        assert!(put(&manager, json!({ "group_window_s": 90, "min_play_s": 5 })).await.is_ok(), "the same window is no regroup");
        assert!(put(&admin, json!({ "group_window_s": 60 })).await.is_ok());

        app.settings.write().unwrap().public_ip_lookup = false;
        assert!(by_hand(&app, &manager, "public_ip").is_ok(), "the button, pressed");
        assert_eq!(put(&manager, json!({ "public_ip_lookup": true })).await.err().map(|e| e.0), Some(StatusCode::TOO_MANY_REQUESTS));
        assert!(!app.settings().public_ip_lookup);
        assert!(by_hand(&app, &admin, "public_ip").is_ok(), "the administrator is not kept waiting by a manager");
    }

    /// A save whose connection closed before it was answered was stored, and what a save brings with it was not done:
    /// the home addresses it named were never put to use and the audit log never heard of it.
    #[tokio::test]
    async fn a_save_whose_caller_went_away_still_does_what_it_brings_with_it() {
        let app = crate::state::test_app();
        let admin = AuthUser { id: "boss".into(), name: "boss".into(), is_admin: true, perms: crate::auth::Perms::ALL, credential: crate::auth::Credential::Session, ip: None };
        let save = put_settings(State(app.clone()), Manager(admin), Json(json!({ "home_addresses": ["203.0.113.9"] })));
        // Begun, and dropped at the first thing it waits for.
        assert!(futures_util::FutureExt::now_or_never(save).is_none(), "the save was answered before its caller could leave");
        let began = std::time::Instant::now();
        loop {
            let (homes, audited) = app
                .db
                .call(|c| Ok((crate::network::list(c)?, c.query_row("SELECT COUNT(*) FROM audit WHERE kind = 'setting_changed'", [], |r| r.get::<_, i64>(0))?)))
                .await
                .unwrap();
            if json!(homes).to_string().contains("203.0.113.9") && audited == 1 {
                break;
            }
            assert!(began.elapsed() < Duration::from_secs(10), "the addresses in use: {homes:?}, audit lines: {audited}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// The Tasks section told any manager how many streams were playing and how many plays the history held, which the
    /// status bar keeps to their own without see_everyone.
    #[tokio::test]
    async fn the_tasks_section_counts_a_managers_own_plays_and_streams_without_see_everyone() {
        let app = crate::state::test_app();
        app.db.call(|c| Ok(c.execute_batch(
            "INSERT INTO playbacks(source, user_id, user_name, item_id, item_name, item_type, started_at, ended_at, duration_s) VALUES
               ('live', 'm', 'mallory', 'i1', 'Big Buck Bunny', 'Movie', 1000, 1600, 600),
               ('live', 'u2', 'bob', 'i1', 'Big Buck Bunny', 'Movie', 500, 1100, 600),
               ('live', 'u2', 'bob', 'i2', 'Sintel', 'Movie', 2000, 2600, 600);",
        )?)).await.unwrap();
        *app.live.write().unwrap() = vec![json!({ "user_id": "u2", "item_id": "i1" })];
        app.collector.write().unwrap().active_sessions = 1;
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, ..Default::default() },
        };
        let Json(mine) = get_tasks(State(app.clone()), Manager(manager.clone())).await.unwrap();
        assert_eq!((mine["db"]["plays"].clone(), mine["db"]["oldest_play_at"].clone(), mine["collector"]["active_sessions"].clone()), (json!(1), json!(1000), json!(0)));
        let everyone = AuthUser { perms: crate::auth::Perms { see_everyone: true, ..manager.perms }, ..manager };
        let Json(all) = get_tasks(State(app), Manager(everyone)).await.unwrap();
        assert_eq!((all["db"]["plays"].clone(), all["db"]["oldest_play_at"].clone(), all["collector"]["active_sessions"].clone()), (json!(3), json!(500), json!(1)));
    }

    /// Where Jellyfin is on the network and where FinStats keeps its files are an administrator's to know, as the
    /// outbound list keeps them; the settings told any manager both.
    #[tokio::test]
    async fn the_settings_name_jellyfins_address_and_the_data_folder_only_to_an_administrator() {
        let app = crate::state::test_app();
        *app.config.write().unwrap() = Some(crate::state::JfConfig {
            url: "http://192.168.1.10:8096".into(), api_key: "k".into(), server_name: "Jellyfin".into(), server_version: "10.10.0".into(), from_env: false,
        });
        let manager = AuthUser {
            id: "m".into(), name: "mallory".into(), is_admin: false, credential: crate::auth::Credential::Session, ip: None,
            perms: crate::auth::Perms { manage: true, see_network: true, see_server: true, see_everyone: true, ..Default::default() },
        };
        let Json(seen) = get_settings(State(app.clone()), Manager(manager.clone())).await.unwrap();
        assert!(seen.get("jellyfin_url").is_none() && seen["geoip"].get("folder").is_none(), "{seen}");
        assert_eq!(seen["server_name"], "Jellyfin");
        let Json(admin) = get_settings(State(app), Manager(AuthUser { is_admin: true, ..manager })).await.unwrap();
        assert_eq!(admin["jellyfin_url"], "http://192.168.1.10:8096");
        assert!(admin["geoip"]["folder"].is_string());
    }

    #[test]
    fn only_a_jellyfin_administrator_lets_profiles_be_public() {
        assert!(ACCESS_KEYS.contains(&"public_profiles"));
    }

    #[test]
    fn only_a_jellyfin_administrator_says_where_people_open_jellyfin() {
        // Every "Open in Jellyfin" button points there: a manager must not be able to send everyone elsewhere.
        assert!(ACCESS_KEYS.contains(&"jellyfin_public_url"));
    }

    #[test]
    fn both_ways_of_importing_history_and_the_restore_have_a_task_of_their_own() {
        // `Tasks::start` panics on an id it does not know, and these are started from their own
        // Settings cards rather than through `RUNNABLE`, so nothing else checks them.
        for id in HISTORY_WRITERS {
            assert!(crate::state::TASK_IDS.contains(&id), "`{id}` would panic in Tasks::start");
            let tasks = crate::state::Tasks::new();
            let _going = tasks.start_alone(id, "Receiving backup", &HISTORY_WRITERS).expect("nothing else is writing");
            assert!(tasks.start_alone(id, "Receiving backup", &HISTORY_WRITERS).is_none(), "`{id}` must refuse a second run");
            // Each one refuses while another is going: they write to the same tables.
            assert!(HISTORY_WRITERS.iter().all(|other| tasks.start_alone(other, "Receiving backup", &HISTORY_WRITERS).is_none()));
        }
    }

    #[test]
    fn only_an_administrator_starts_the_one_job_that_writes_to_jellyfin() {
        let id = crate::portraits::TASK;
        assert!(crate::state::TASK_IDS.contains(&id), "`{id}` would panic in Tasks::start");
        assert!(RUNNABLE.contains(&id), "`{id}` is started by pressing Run");
        assert!(ADMIN_RUNS.contains(&id), "`{id}` writes to Jellyfin");
        assert!(!crate::schedule::SCHEDULED.contains(&id), "`{id}` never runs by itself");
    }

    #[test]
    fn every_task_that_can_be_started_is_known_and_has_exactly_one_runner() {
        for id in RUNNABLE {
            assert!(crate::state::TASK_IDS.contains(&id), "`{id}` would panic in Tasks::start");
            assert_eq!(sync::TASKS.contains(&id) as u8 + services::TASKS.contains(&id) as u8 + OWN_RUNNERS.contains(&id) as u8, 1, "`{id}` needs one runner");
        }
        for id in sync::TASKS.iter().chain(services::TASKS.iter()) {
            assert!(RUNNABLE.contains(id), "`{id}` cannot be started by hand");
        }
        // As in Jellyfin, every job that runs by itself also runs when somebody presses Run.
        for id in crate::schedule::SCHEDULED {
            assert!(RUNNABLE.contains(&id), "`{id}` is scheduled but cannot be started by hand");
        }
    }

    #[test]
    fn a_write_is_cross_site_only_when_its_origin_is_not_us() {
        let us = "finstats.example";
        // Same origin: allowed. (`Host` carries no scheme; `Origin` does.)
        assert!(!cross_site(Some("https://finstats.example"), Some(us), None, None, false, ""));
        assert!(!cross_site(Some("http://finstats.example"), Some(us), None, None, false, ""));
        // No Origin at all (a native client): not judged here: a cookie a browser only attaches to a
        // navigation, or a Bearer key no browser adds on its own.
        assert!(!cross_site(None, Some(us), None, None, false, ""));
        // A foreign origin is refused.
        assert!(cross_site(Some("https://evil.example"), Some(us), None, None, false, ""));
    }

    #[test]
    fn a_client_supplied_forwarded_host_cannot_vouch_for_a_foreign_origin() {
        let us = "finstats.example";
        // The bug: without a trusted proxy, `Origin: evil` + `X-Forwarded-Host: evil` must still be
        // refused, because a client sets that header itself, so honouring it lets any origin vouch for itself.
        assert!(cross_site(Some("https://evil.example"), Some(us), Some("evil.example"), None, false, ""));
        // Behind a trusted proxy the browser's Origin is the public name and Host is the internal one,
        // so the proxy's X-Forwarded-Host is exactly what the origin should match: allowed.
        assert!(!cross_site(Some("https://finstats.example"), Some("127.0.0.1:8080"), Some("finstats.example"), None, true, ""));
        // …but even trusted, the forwarded host must actually match the origin.
        assert!(cross_site(Some("https://evil.example"), Some("127.0.0.1:8080"), Some("finstats.example"), None, true, ""));
    }

    /// Where the scheme FinStats is reached by is known, a page on the same host by another scheme is another site: a
    /// page served on plain http beside FinStats on https passed with every write that carries no body.
    #[test]
    fn where_the_scheme_is_known_another_scheme_is_another_site() {
        let us = "finstats.example";
        // Known from the public address set in Settings.
        assert!(cross_site(Some("http://finstats.example"), Some(us), None, None, false, "https://finstats.example/"));
        assert!(!cross_site(Some("https://finstats.example"), Some(us), None, None, false, "https://finstats.example/"));
        // …and only for that name: at home, by its address on plain http, FinStats is still itself.
        assert!(!cross_site(Some("http://192.168.1.10:8080"), Some("192.168.1.10:8080"), None, None, false, "https://finstats.example"));
        // Known from a believed proxy's X-Forwarded-Proto.
        assert!(cross_site(Some("http://finstats.example"), Some("127.0.0.1:8080"), Some(us), Some("https"), true, ""));
        assert!(!cross_site(Some("https://finstats.example"), Some("127.0.0.1:8080"), Some(us), Some("https"), true, ""));
        // TLS that ends one proxy earlier: the believed one says http of its own leg, and the page really is on https.
        assert!(!cross_site(Some("https://finstats.example"), Some(us), None, Some("http"), true, ""));
        assert!(!cross_site(Some("https://finstats.example"), Some(us), None, Some("http"), true, "https://finstats.example"));
        assert!(cross_site(Some("http://finstats.example"), Some(us), None, Some("http"), true, "https://finstats.example"), "what the public address says still holds");
        // A live channel's upgrade: some proxies (Traefik) name the socket's own scheme, `wss` for https and `ws` for http.
        assert!(!cross_site(Some("https://finstats.example"), Some(us), None, Some("wss"), true, ""));
        assert!(!cross_site(Some("https://finstats.example"), Some(us), None, Some("wss"), true, "https://finstats.example"));
        assert!(!cross_site(Some("http://finstats.example"), Some(us), None, Some("ws"), true, ""));
        assert!(cross_site(Some("http://finstats.example"), Some(us), None, Some("wss"), true, ""), "a plain http page on the https socket");
        // A proxy that passes the port on: the scheme's own port is no port, as the browser's Origin leaves it out.
        assert!(!cross_site(Some("https://finstats.example"), Some("finstats.example:443"), None, None, false, ""));
        assert!(!cross_site(Some("http://finstats.example"), Some("finstats.example:80"), None, None, false, ""));
        assert!(!cross_site(Some("https://finstats.example"), Some("127.0.0.1:8080"), Some("finstats.example:443"), None, true, ""));
        assert!(cross_site(Some("https://finstats.example"), Some("finstats.example:8443"), None, None, false, ""), "another port is another site");
        assert!(cross_site(Some("https://finstats.example"), Some("finstats.example:80"), None, None, false, ""));
        // A client's own X-Forwarded-Proto says nothing.
        assert!(!cross_site(Some("http://finstats.example"), Some(us), None, Some("https"), false, ""));
    }
}
