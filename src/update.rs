//! The update screen ("Update screen" in DECISIONS.md). An update that rewrites the whole history (2.5.0 files every
//! play under its server, `servers::file_under`) takes minutes on a large database, and until now nothing answered
//! while it ran: a browser showed a refused connection, and whatever watches the container saw it as unhealthy and
//! might restart it half way. While such an update runs, FinStats listens already and answers every address with one
//! page that says where the update is; when it is done, the page opens FinStats by itself.
//!
//! What it answers is small on purpose: the page and its own files, `GET /api/update` (where the update is),
//! `POST /api/update/retry` (after it stopped) and `GET /api/status` (so a health check sees a server that is up).
//! Everything else of the API is 503 until FinStats itself is there. Nobody can sign in while the database is being
//! rewritten, so the screen is shown to anyone; how many plays there are and how large the database is are told only to
//! a browser that holds a session, read from the database as it was before the update (a reader sees that until the
//! update commits).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};

use crate::db::{self, Db};
use crate::servers::Step;

/// The share of the whole each step is: how wide its part of the bar is, and what the percentage and the time left
/// count by. Measured on a database of four million plays and 81,000 titles (5 GB, 2026-12-16, a fast disk, nothing in
/// memory at the start): preparing 1.7 s (the file read through once), the plays 15.1 s, the library 2.6 s, the indexes
/// 31.5 s and the check with the commit 7.5 s, of 59 s. The copy took 0.2 s there, where the disk shares blocks between
/// two files, and 8.8 s where it is written out; on a hard disk it is the size of the database at the speed of the
/// disk. It is given a tenth. Accounts took no time that could be measured and are given a sliver so they can be seen.
pub const WEIGHTS: [(Step, f64); 7] =
    [(Step::Copy, 0.10), (Step::Server, 0.03), (Step::Plays, 0.25), (Step::Library, 0.05), (Step::Accounts, 0.01), (Step::Indexes, 0.44), (Step::Check, 0.12)];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Waiting,
    Running,
    Done,
    Failed,
}

impl Phase {
    fn key(self) -> &'static str {
        match self {
            Phase::Waiting => "waiting",
            Phase::Running => "running",
            Phase::Done => "done",
            Phase::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy)]
struct Part {
    phase: Phase,
    done: u64,
    of: u64,
    began: Option<Instant>,
    took_s: f64,
}

/// Why an update stopped.
#[derive(Clone)]
struct Failure {
    /// The disk ran out of room, as opposed to anything else.
    disk: bool,
    /// The room the update asked for and what there was, when it was refused for it before it began.
    room: Option<(u64, u64)>,
    /// What the error said, for an administrator alone: it may name a folder.
    said: String,
}

struct Course {
    parts: [Part; 7],
    began: Instant,
    began_at: i64,
    ended: Option<(Instant, i64)>,
    failed: Option<Failure>,
    done: bool,
    /// The plays moved and when, a few seconds apart, for how fast they move.
    pace: Vec<(Instant, u64)>,
}

impl Course {
    fn new() -> Self {
        let part = Part { phase: Phase::Waiting, done: 0, of: 0, began: None, took_s: 0.0 };
        Course { parts: [part; 7], began: Instant::now(), began_at: db::now(), ended: None, failed: None, done: false, pace: vec![] }
    }
}

/// Where an update is, written by the update as it goes and read by the page.
pub struct Screen {
    course: Mutex<Course>,
    /// The version that last opened the database, the one opening it now, and how large the database is.
    from: Option<String>,
    to: &'static str,
    bytes: u64,
    path: PathBuf,
    /// Who was asked about already, by the hash of their session: (signed in, an administrator).
    viewers: Mutex<HashMap<String, (bool, bool)>>,
    retry: tokio::sync::Notify,
}

/// The update's steps said in the log, each once as it begins, and the plays at every tenth of them: what the screen
/// shows, for whoever reads the log instead (a command, or a start nobody has a browser open on).
pub fn logged(step: Step, done: u64, of: u64) {
    use std::sync::atomic::{AtomicU64, Ordering};
    // The last thing said: the step's place in the order, and for the plays the tenth they had reached.
    static SAID: AtomicU64 = AtomicU64::new(u64::MAX);
    let tenth = if step == Step::Plays && of > 0 { (done.saturating_mul(10) / of).min(10) } else { 0 };
    let now = index(step) as u64 * 100 + tenth;
    if SAID.swap(now, Ordering::Relaxed) == now {
        return;
    }
    match step {
        Step::Copy if done == 0 || done < of => tracing::info!("update: copying the database before anything is changed"),
        Step::Copy => {}
        Step::Server => tracing::info!("update: preparing the new structure"),
        Step::Plays if of == 0 => tracing::info!("update: no plays to move"),
        Step::Plays => tracing::info!("update: {done} of {of} plays moved to the new structure"),
        Step::Library => tracing::info!("update: moving titles and libraries to the new structure"),
        Step::Accounts => tracing::info!("update: moving accounts and what is theirs to the new structure"),
        Step::Indexes => tracing::info!("update: rebuilding the indexes of history"),
        Step::Check => tracing::info!("update: counting the plays again and checking that nothing was missed"),
    }
}

fn index(step: Step) -> usize {
    Step::ALL.iter().position(|s| *s == step).unwrap_or(0)
}

impl Screen {
    pub fn new(path: &Path, pending: &db::Pending) -> Self {
        Screen {
            course: Mutex::new(Course::new()),
            from: pending.from.clone(),
            to: env!("CARGO_PKG_VERSION"),
            bytes: pending.bytes,
            path: path.to_path_buf(),
            viewers: Mutex::default(),
            retry: tokio::sync::Notify::new(),
        }
    }

    /// The update says where it is. A step that is reported has begun, and every step before it is done.
    pub fn report(&self, step: Step, done: u64, of: u64) {
        logged(step, done, of);
        let mut c = self.course.lock().unwrap();
        let (now, at) = (Instant::now(), index(step));
        for (i, part) in c.parts.iter_mut().enumerate() {
            if i < at && part.phase != Phase::Done {
                part.took_s = part.began.map_or(0.0, |b| now.duration_since(b).as_secs_f64());
                part.phase = Phase::Done;
                part.done = part.of;
            }
        }
        let part = &mut c.parts[at];
        if part.phase == Phase::Waiting {
            part.began = Some(now);
        }
        part.phase = Phase::Running;
        (part.done, part.of) = (done.min(of), of);
        if step == Step::Plays && c.pace.last().is_none_or(|(at, _)| now.duration_since(*at).as_secs_f64() >= 1.0) {
            c.pace.push((now, done));
            let from = c.pace.len().saturating_sub(31);
            c.pace.drain(..from);
        }
    }

    /// The update is done: every step is.
    pub fn finished(&self) {
        let mut c = self.course.lock().unwrap();
        let now = Instant::now();
        for part in c.parts.iter_mut().filter(|p| p.phase != Phase::Done) {
            part.took_s = part.began.map_or(0.0, |b| now.duration_since(b).as_secs_f64());
            part.phase = Phase::Done;
            part.done = part.of;
        }
        c.done = true;
        c.ended = Some((now, db::now()));
    }

    /// The update stopped: the step it was in is the one that failed, and the ones after it never ran.
    pub fn failed(&self, e: &anyhow::Error) {
        let mut c = self.course.lock().unwrap();
        let at = c.parts.iter().position(|p| p.phase == Phase::Running).unwrap_or(0);
        c.parts[at].phase = Phase::Failed;
        c.failed = Some(Failure { disk: db::out_of_room(e), room: db::room_of(e), said: format!("{e:#}") });
        c.ended = Some((Instant::now(), db::now()));
    }

    /// Before another try: as if nothing had run.
    fn again(&self) {
        *self.course.lock().unwrap() = Course::new();
    }

    fn has_failed(&self) -> bool {
        self.course.lock().unwrap().failed.is_some()
    }

    /// Where the update is, as the page is told. `signed_in` adds the counts, `admin` what the error said.
    fn told(&self, signed_in: bool, admin: bool) -> Value {
        let c = self.course.lock().unwrap();
        let now = Instant::now();
        let fraction = |p: &Part| match p.phase {
            Phase::Done => 1.0,
            Phase::Waiting => 0.0,
            _ if p.of == 0 => 0.0,
            _ => p.done as f64 / p.of as f64,
        };
        // Done is the whole of it, said as that and not as seven shares added up.
        let share: f64 = if c.done { 1.0 } else { c.parts.iter().zip(WEIGHTS).map(|(p, (_, weight))| fraction(p) * weight).sum::<f64>().min(1.0) };
        // How fast the plays move: over the last half minute it has reports of.
        let rate = match (c.pace.first(), c.pace.last()) {
            (Some((t0, n0)), Some((t1, n1))) if t1.duration_since(*t0).as_secs_f64() >= 2.0 => Some((n1 - n0) as f64 / t1.duration_since(*t0).as_secs_f64()),
            _ => None,
        };
        let steps: Vec<Value> = c
            .parts
            .iter()
            .zip(Step::ALL)
            .map(|(p, step)| {
                let seconds = if p.phase == Phase::Running { p.began.map_or(0.0, |b| now.duration_since(b).as_secs_f64()) } else { p.took_s };
                let mut said = json!({ "key": step.key(), "state": p.phase.key(), "fraction": fraction(p), "seconds": seconds });
                if signed_in {
                    said["done"] = p.done.into();
                    said["of"] = p.of.into();
                    if step == Step::Plays && p.phase == Phase::Running {
                        said["rate"] = rate.into();
                    }
                }
                said
            })
            .collect();
        let state = if c.failed.is_some() { "failed" } else if c.done { "done" } else { "running" };
        let ended = c.ended.map(|(at, _)| at).unwrap_or(now);
        let mut out = json!({
            "state": state, "from": self.from, "to": self.to, "share": share, "steps": steps,
            "weights": WEIGHTS.map(|(_, weight)| weight),
            "started_at": c.began_at, "finished_at": c.ended.map(|(_, at)| at), "elapsed_s": ended.duration_since(c.began).as_secs_f64(),
        });
        if signed_in && c.done {
            out["plays"] = c.parts[index(Step::Plays)].of.into();
        }
        if let Some(f) = &c.failed {
            out["failed"] = json!({ "kind": if f.disk { "disk" } else { "other" } });
            if signed_in {
                // What it asked for and what there was, when it was refused before it began; else what such an update
                // is asked to have, since the disk filled half way.
                let (needs, free) = f.room.map_or((db::room_for_a_rewrite(self.bytes), None), |(needs, free)| (needs, Some(free)));
                out["failed"]["needs_bytes"] = needs.into();
                out["failed"]["free_bytes"] = free.into();
            }
            if admin {
                out["failed"]["said"] = f.said.clone().into();
            }
        }
        out
    }

    /// Whether this browser holds a session, and an administrator's: asked of the database as it was before the update,
    /// which is what a reader sees until the update commits, once for each session.
    fn viewer(&self, headers: &HeaderMap) -> (bool, bool) {
        let tokens: Vec<String> = [true, false].into_iter().filter_map(|https| crate::auth::cookie_token(headers, https)).collect();
        let mut best = (false, false);
        for token in tokens {
            let hash = crate::auth::hash_token(&token);
            let known = self.viewers.lock().unwrap().get(&hash).copied();
            let found = known.unwrap_or_else(|| {
                let found = self.read_session(&hash).unwrap_or((false, false));
                let mut viewers = self.viewers.lock().unwrap();
                // A stranger sending cookie after cookie is remembered only so far.
                if viewers.len() < 1000 {
                    viewers.insert(hash, found);
                }
                found
            });
            best = (best.0 || found.0, best.1 || found.1);
        }
        best
    }

    fn read_session(&self, hash: &str) -> Result<(bool, bool)> {
        use db::rusqlite::{Connection, OpenFlags, OptionalExtension};
        let c = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        c.busy_timeout(std::time::Duration::from_millis(500))?;
        let admin: Option<bool> = c
            .query_row(
                "SELECT COALESCE(u.is_admin, 0) FROM sessions s JOIN users u ON u.id = s.user_id
                 WHERE s.token_hash = ?1 AND s.expires_at > ?2 AND u.is_disabled = 0 AND u.removed = 0",
                db::rusqlite::params![hash, db::now()],
                |r| r.get(0),
            )
            .optional()?;
        Ok((admin.is_some(), admin == Some(true)))
    }
}

async fn told(State(screen): State<Arc<Screen>>, headers: HeaderMap) -> Json<Value> {
    let asked = screen.clone();
    let (signed_in, admin) = tokio::task::spawn_blocking(move || asked.viewer(&headers)).await.unwrap_or((false, false));
    Json(screen.told(signed_in, admin))
}

/// `POST /api/update/retry`: once it has stopped, try again. Anyone may ask: it is what a restart would do.
async fn retry(State(screen): State<Arc<Screen>>) -> Response {
    if !screen.has_failed() {
        return (StatusCode::CONFLICT, Json(json!({ "error": "The update has not stopped" }))).into_response();
    }
    screen.retry.notify_one();
    (StatusCode::ACCEPTED, Json(json!({ "ok": true }))).into_response()
}

/// `GET /api/status`: a server that is up, and updating. A health check that asks it finds FinStats well, which it is;
/// one that stopped is not, and says so.
async fn status(State(screen): State<Arc<Screen>>) -> Response {
    let failed = screen.has_failed();
    let said = Json(json!({ "updating": true, "failed": failed, "version": env!("CARGO_PKG_VERSION") }));
    (if failed { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::OK }, said).into_response()
}

async fn not_yet() -> Response {
    let mut r = (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "error": "FinStats is updating its database and will be back when it is done", "updating": true }))).into_response();
    r.headers_mut().insert("retry-after", HeaderValue::from_static("5"));
    r
}

/// The page, and the files it is made of: FinUI's stylesheet as it ships (nobody's own look can be read from a database
/// that is being rewritten), then anything of the web UI by its path. Every other address is the page.
async fn page(headers: HeaderMap, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let fresh = |etag: &str| crate::artwork::not_modified(headers.get(axum::http::header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()), etag);
    let file = |etag: &str, mime: &str, cache: &'static str, body: Vec<u8>| {
        let r = Response::builder().header(CACHE_CONTROL, cache).header("etag", etag);
        if fresh(etag) { r.status(StatusCode::NOT_MODIFIED).body(Body::empty()).unwrap() } else { r.header(CONTENT_TYPE, mime).body(Body::from(body)).unwrap() }
    };
    if path == "assets/finui.css" {
        return match crate::finui::served() {
            Ok((css, etag)) => file(&etag, "text/css; charset=utf-8", "no-cache", css.as_bytes().to_vec()),
            Err(e) => {
                tracing::error!("finui.css: {e:#}");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        };
    }
    if let Some(f) = crate::web::file(path).filter(|_| !path.is_empty() && !path.ends_with(".html")) {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        let cache = if path.starts_with("assets/fonts/") { "public, max-age=31536000, immutable" } else { "no-cache" };
        return file(&f.etag, mime.as_ref(), cache, f.data.into_owned());
    }
    if path.starts_with("assets/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    match crate::web::file("update.html") {
        // Never kept: the next load of the same address may be FinStats itself.
        Some(page) => Response::builder().header(CONTENT_TYPE, "text/html; charset=utf-8").header(CACHE_CONTROL, "no-store").body(Body::from(page.data.into_owned())).unwrap(),
        None => (StatusCode::SERVICE_UNAVAILABLE, "FinStats is updating its database").into_response(),
    }
}

pub fn router(screen: Arc<Screen>) -> Router {
    Router::new()
        .route("/api/update", get(told))
        .route("/api/update/retry", post(retry))
        .route("/api/status", get(status))
        .route("/api/{*rest}", axum::routing::any(not_yet))
        .route("/mcp", axum::routing::any(not_yet))
        .fallback(page)
        .layer(axum::middleware::from_fn(crate::api::security_headers))
        .with_state(screen)
}

/// Open the database behind the screen: the update runs, the screen says where it is, and one that stops waits to be
/// tried again (or for the process to be stopped) with the screen saying why. Answers the database once it is open.
pub async fn open(path: &Path, screen: Arc<Screen>) -> Db {
    loop {
        let (at, told) = (path.to_path_buf(), screen.clone());
        let opened = tokio::task::spawn_blocking(move || Db::open_reporting(&at, &|step, done, of| told.report(step, done, of))).await;
        match opened.map_err(|e| anyhow::anyhow!("the update panicked: {e}")).and_then(|r| r) {
            Ok(db) => {
                screen.finished();
                return db;
            }
            Err(e) => {
                tracing::error!("the update stopped, and nothing of it was kept: {e:#}\nThe database is as it was. It is tried again when somebody presses Try again on the page, or at the next start.");
                screen.failed(&e);
                screen.retry.notified().await;
                tracing::info!("trying the update again");
                screen.again();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Screen {
        Screen::new(Path::new("/nonexistent/finstats.db"), &db::Pending { from: Some("2.4.1".into()), bytes: 1_000_000 })
    }

    #[test]
    fn the_weights_are_of_every_step_in_order_and_make_one_whole() {
        assert_eq!(WEIGHTS.map(|(step, _)| step), Step::ALL);
        assert!((WEIGHTS.iter().map(|(_, w)| w).sum::<f64>() - 1.0).abs() < 1e-9);
        assert!(WEIGHTS.iter().all(|(_, w)| *w > 0.0));
    }

    #[test]
    fn a_step_that_is_reported_has_begun_and_the_ones_before_it_are_done() {
        let s = screen();
        let states = |s: &Screen| -> Vec<String> { s.told(true, true)["steps"].as_array().unwrap().iter().map(|p| p["state"].as_str().unwrap().to_string()).collect() };
        assert_eq!(states(&s), ["waiting"; 7]);
        s.report(Step::Copy, 250_000, 1_000_000);
        assert_eq!(states(&s)[..2], ["running", "waiting"]);
        // The plays begin: the copy and the server's own row are behind it, whether or not their last report was heard.
        s.report(Step::Plays, 0, 4000);
        assert_eq!(states(&s), ["done", "done", "running", "waiting", "waiting", "waiting", "waiting"]);
        s.report(Step::Plays, 1000, 4000);
        let told = s.told(true, false);
        assert_eq!((told["state"].as_str(), told["steps"][2]["done"].as_u64(), told["steps"][2]["of"].as_u64(), told["steps"][2]["fraction"].as_f64()), (Some("running"), Some(1000), Some(4000), Some(0.25)));
        let share = told["share"].as_f64().unwrap();
        assert!((share - (0.10 + 0.03 + 0.25 * 0.25)).abs() < 1e-9, "the whole is each step's share of the work: {share}");
        s.finished();
        let told = s.told(true, false);
        assert_eq!((told["state"].as_str(), told["share"].as_f64(), told["plays"].as_u64()), (Some("done"), Some(1.0), Some(4000)));
        assert_eq!(states(&s), ["done"; 7]);
    }

    #[test]
    fn counts_are_for_somebody_signed_in_and_the_errors_words_for_an_administrator() {
        let s = screen();
        s.report(Step::Copy, 1_000_000, 1_000_000);
        s.report(Step::Plays, 1000, 4000);
        let anyone = s.told(false, false);
        assert!(anyone["steps"][2].get("done").is_none() && anyone["steps"][2].get("of").is_none() && anyone["steps"][0].get("of").is_none(), "{anyone}");
        assert_eq!(anyone["steps"][2]["fraction"].as_f64(), Some(0.25), "how far it is, without how much there is");
        assert_eq!((anyone["from"].as_str(), anyone["to"].as_str()), (Some("2.4.1"), Some(env!("CARGO_PKG_VERSION"))));
        s.failed(&anyhow::anyhow!("could not write /data/finstats.db-wal"));
        let (anyone, signed_in, admin) = (s.told(false, false), s.told(true, false), s.told(true, true));
        assert_eq!((anyone["state"].as_str(), anyone["failed"]["kind"].as_str()), (Some("failed"), Some("other")));
        assert!(!anyone.to_string().contains("/data") && !signed_in.to_string().contains("/data"), "a folder's name is not for everybody");
        assert!(anyone["failed"].get("needs_bytes").is_none() && anyone.get("plays").is_none());
        assert_eq!(signed_in["failed"]["needs_bytes"].as_u64(), Some(db::room_for_a_rewrite(1_000_000)));
        assert!(signed_in["failed"]["free_bytes"].is_null(), "what was free is said when the update was refused for it, not when it stopped for something else");
        assert!(admin["failed"]["said"].as_str().unwrap().contains("/data/finstats.db-wal"));
        assert_eq!(admin["steps"][2]["state"].as_str(), Some("failed"), "the step it was in is the one that stopped");
        assert_eq!(admin["steps"][3]["state"].as_str(), Some("waiting"));
        s.again();
        assert_eq!(s.told(false, false)["state"].as_str(), Some("running"), "tried again, it is running as if for the first time");
    }

    #[test]
    fn a_full_disk_is_told_from_everything_else() {
        let full = anyhow::Error::from(std::io::Error::from_raw_os_error(28)).context("copying the database");
        let too_large = anyhow::Error::from(std::io::Error::from_raw_os_error(27));
        let sqlite = anyhow::Error::from(db::rusqlite::Error::SqliteFailure(db::rusqlite::ffi::Error::new(13), None)).context("applying a migration");
        assert!(db::out_of_room(&full) && db::out_of_room(&too_large) && db::out_of_room(&sqlite));
        assert!(!db::out_of_room(&anyhow::anyhow!("anything else")));
        assert!(!db::out_of_room(&anyhow::Error::from(std::io::Error::from_raw_os_error(13))), "a file it may not write is not a full disk");
        let s = screen();
        s.report(Step::Copy, 1, 2);
        s.failed(&full);
        assert_eq!(s.told(false, false)["failed"]["kind"].as_str(), Some("disk"));
        // Refused before it began, it says what it needs and what there is, to somebody signed in.
        let s = screen();
        s.failed(&anyhow::Error::from(db::NoRoom { needs: 5_000, free: 1_200 }).context("before the update"));
        let (anyone, signed_in) = (s.told(false, false), s.told(true, false));
        assert_eq!((signed_in["failed"]["kind"].as_str(), signed_in["failed"]["needs_bytes"].as_u64(), signed_in["failed"]["free_bytes"].as_u64()), (Some("disk"), Some(5_000), Some(1_200)));
        assert!(anyone["failed"].get("needs_bytes").is_none() && anyone["failed"].get("free_bytes").is_none());
    }

    /// The page asks who it is talking to with the cookie it has: a session that is in the database as the update found
    /// it, of somebody still enabled, and nothing else.
    #[test]
    fn a_session_is_read_from_the_database_as_it_was() {
        let dir = std::env::temp_dir().join(format!("finstats-update-screen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("finstats.db");
        let now = db::now();
        {
            let c = db::rusqlite::Connection::open(&path).unwrap();
            for m in &db::MIGRATIONS[..46] {
                c.execute_batch(m).unwrap();
            }
            c.execute_batch(&format!(
                "INSERT INTO users(id, name, is_admin, is_disabled, updated_at) VALUES ('ua', 'alice', 1, 0, 1), ('ub', 'bob', 0, 0, 1), ('uc', 'carol', 1, 1, 1);
                 INSERT INTO sessions(token_hash, user_id, user_name, is_admin, created_at, expires_at) VALUES
                   ('{}', 'ua', 'alice', 1, 1, {later}), ('{}', 'ub', 'bob', 0, 1, {later}), ('{}', 'uc', 'carol', 1, 1, {later}), ('{}', 'ua', 'alice', 1, 1, {earlier});",
                crate::auth::hash_token("palice"), crate::auth::hash_token("pbob"), crate::auth::hash_token("pcarol"), crate::auth::hash_token("pold"),
                later = now + 3600, earlier = now - 10,
            ))
            .unwrap();
        }
        let s = Screen::new(&path, &db::Pending { from: None, bytes: 1 });
        let with = |token: &str| {
            let mut h = HeaderMap::new();
            h.insert(axum::http::header::COOKIE, HeaderValue::from_str(&format!("finstats_session={token}")).unwrap());
            s.viewer(&h)
        };
        assert_eq!(with("palice"), (true, true));
        assert_eq!(with("pbob"), (true, false));
        assert_eq!(with("pcarol"), (false, false), "somebody disabled is nobody");
        assert_eq!(with("pold"), (false, false), "a session that ran out is none");
        assert_eq!(with("pnobody"), (false, false));
        assert_eq!(s.viewer(&HeaderMap::new()), (false, false));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
