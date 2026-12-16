//! Sign in with Quick Connect: a six-digit code approved in Jellyfin instead of a password typed here.
//!
//! The browser asks for a code, the person types it where they are signed in to Jellyfin already, and the browser's next
//! question finds it approved. What follows is [`auth::let_in`], the same for a password.
//!
//! Three things are kept apart. Jellyfin's **secret**, which is as good as the person's password for ten minutes, never
//! leaves this process: not in an answer, not in an error, not in the log. The browser holds an **id** of FinStats' own,
//! which says nothing, and a **cookie** no page can read, without which the id opens nothing: an id that leaks finishes
//! nobody's sign-in, and one that is planted in somebody's page signs them in as nobody else. The **code** is the only
//! part a person sees.
//!
//! Anybody who reaches the sign-in page can ask for a code, so everything here is bounded: codes per address and at once,
//! one question a second to Jellyfin about each, one remembered answer to whether Jellyfin offers it at all.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use rand::Rng;
use serde_json::json;

use crate::auth::{self, Attempts};
use crate::db;
use crate::i18n::t;
use crate::jellyfin::{Jellyfin, QuickError};
use crate::state::{ApiError, ApiResult, App};

/// How long Jellyfin keeps a code (`QuickConnectManager.Timeout`, 10.10 to 12). Counted from before it was asked for, so a
/// code shown as good is one Jellyfin still takes.
const LIFE: Duration = Duration::from_secs(600);
/// The most codes waiting at once: for one address (an IPv6 /64), for one IPv6 /48, and in all. Past them a new one is
/// refused, never an old one dropped, which would let anybody end everybody else's. A question a second about each is the
/// most Jellyfin can be asked.
const PENDING_PER_ADDRESS: usize = 5;
const PENDING_PER_SITE: usize = 15;
const PENDING: usize = 60;
/// Jellyfin is asked about one attempt this often at most, whoever asks and however often; in between the last answer stands.
const ASK_EVERY: Duration = Duration::from_secs(1);
/// And an attempt is asked about this many times in all: a page asks every two seconds, 300 times in a code's life.
const ASKED_AT_MOST: u32 = 1_500;
/// How long Jellyfin's word on whether it offers Quick Connect stands, and how long its silence does.
const OFFERED_FOR: Duration = Duration::from_secs(60);
const SILENT_FOR: Duration = Duration::from_secs(10);

/// What ties an attempt to the browser that began it. `__Host-` on https, as the session's: only this host may set it.
const COOKIE: &str = "finstats_quick";
const HOST_COOKIE: &str = "__Host-finstats_quick";

/// One code being waited on. No `Debug`: it holds Jellyfin's secret.
struct Attempt {
    /// The cookie's hash, and whether it was set under the `__Host-` name, the only one taken then.
    browser: String,
    https: bool,
    from: IpAddr,
    began: Instant,
    /// The Jellyfin that gave the code, and the only one its secret is sent to.
    base: String,
    /// `None` while Jellyfin is being asked for the code.
    secret: Option<String>,
    /// The last moment (unix) nobody had approved it yet: what Jellyfin then says of the person is no older than this.
    unapproved_at: i64,
    /// When Jellyfin was last asked about it, and whether it is being asked now.
    asked: Option<Instant>,
    asking: bool,
    times: u32,
    /// Whether the log says already that Jellyfin could not be asked about it.
    warned: bool,
}

#[derive(Default)]
struct Book {
    attempts: HashMap<String, Attempt>,
    /// Codes asked for, and ids guessed at, per address: the sign-in limiter's windows, kept apart from the passwords'.
    starts: Attempts,
}

struct Offered {
    base: String,
    at: Instant,
    /// `None`: Jellyfin could not say.
    answer: Option<bool>,
}

#[derive(Default)]
pub struct QuickConnect {
    book: Mutex<Book>,
    offered: Arc<tokio::sync::Mutex<Option<Offered>>>,
}

/// What a question about an attempt comes to.
enum Next {
    /// No such attempt, or not this browser's, or over: told apart for nobody.
    Unknown,
    Wait,
    Ask { secret: String, from: IpAddr, https: bool, unapproved_at: i64 },
}

/// Which browser a request comes from, by the cookies it sent: the hashes of the few that could be ours. A `Cookie` header
/// has room for hundreds, and each attempt is held against every one kept here.
struct Browser {
    plain: Vec<String>,
    host: Vec<String>,
}

impl Browser {
    fn of(headers: &HeaderMap) -> Self {
        let hashes = |name| auth::cookies_named(headers, name).iter().take(4).map(|c| auth::hash_token(c)).collect();
        Browser { plain: hashes(COOKIE), host: hashes(HOST_COOKIE) }
    }

    fn began(&self, a: &Attempt) -> bool {
        (if a.https { &self.host } else { &self.plain }).contains(&a.browser)
    }
}

impl Book {
    fn forget_old(&mut self, now: Instant) {
        self.attempts.retain(|_, a| now.duration_since(a.began) < LIFE);
    }

    /// A place for one more code, or the refusal. The browser's own attempt gives way to its new one.
    fn open(&mut self, browser: &Browser, attempt: Attempt, now: Instant) -> Result<String, ApiError> {
        self.forget_old(now);
        self.attempts.retain(|_, a| !browser.began(a));
        let held = |same: &dyn Fn(IpAddr) -> bool| self.attempts.values().filter(|a| same(a.from)).count();
        let (bucket, site) = (auth::attempt_bucket(attempt.from), auth::wide_bucket(attempt.from));
        if self.attempts.len() >= PENDING
            || held(&|ip| auth::attempt_bucket(ip) == bucket) >= PENDING_PER_ADDRESS
            || site.is_some() && held(&|ip| auth::wide_bucket(ip) == site) >= PENDING_PER_SITE
        {
            return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, t("server.auth.quick_busy", &[])));
        }
        self.starts.take(attempt.from, db::now())?;
        let id = random(16);
        self.attempts.insert(id.clone(), attempt);
        Ok(id)
    }

    /// What to do about a question on `id`, while FinStats reads the Jellyfin at `base`. An attempt Jellyfin is to be asked
    /// about is marked as being asked.
    fn next(&mut self, id: &str, browser: &Browser, base: &str, now: Instant) -> Next {
        self.forget_old(now);
        let Some(a) = self.attempts.get_mut(id).filter(|a| browser.began(a)) else { return Next::Unknown };
        let Some(secret) = a.secret.clone().filter(|_| a.base == base && a.times < ASKED_AT_MOST) else {
            self.attempts.remove(id);
            return Next::Unknown;
        };
        a.times += 1;
        if a.asking || a.asked.is_some_and(|t| now.duration_since(t) < ASK_EVERY) {
            return Next::Wait;
        }
        (a.asking, a.asked) = (true, Some(now));
        Next::Ask { secret, from: a.from, https: a.https, unapproved_at: a.unapproved_at }
    }
}

impl QuickConnect {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    fn pending(&self) -> usize {
        self.book().attempts.len()
    }
    #[cfg(test)]
    fn forget_when_asked(&self) {
        self.book().attempts.values_mut().for_each(|a| a.asked = None);
    }
    #[cfg(test)]
    fn age(&self, by: Duration) {
        self.book().attempts.values_mut().for_each(|a| a.began -= by);
    }
}

/// An attempt's place while Jellyfin is asked for its code or about it, put right when this is dropped, a browser that hung
/// up included: a place that never got its code is given back, and one being asked about may be asked about again.
struct Held<'a> {
    app: &'a App,
    id: &'a str,
}

impl Held<'_> {
    fn change(&self, f: impl FnOnce(&mut Attempt)) {
        if let Some(a) = self.app.quick_connect.book().attempts.get_mut(self.id) {
            f(a);
        }
    }
    fn over(&self) {
        self.app.quick_connect.book().attempts.remove(self.id);
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut book = self.app.quick_connect.book();
        if let Some(a) = book.attempts.get_mut(self.id) {
            a.asking = false;
            if a.secret.is_none() {
                book.attempts.remove(self.id);
            }
        }
    }
}

fn random(bytes: usize) -> String {
    let mut raw = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut raw);
    hex::encode(raw)
}

fn cookie(value: &str, max_age: u64, https: bool) -> HeaderValue {
    let (name, secure) = if https { (HOST_COOKIE, "; Secure") } else { (COOKIE, "") };
    HeaderValue::from_str(&format!("{name}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}")).expect("cookie is ascii")
}

/// The Jellyfin FinStats reads, asked as nobody and as a device of its own. Approving a code signs that device in, and
/// ending a Jellyfin session ends every session of its device, whoever's: FinStats' own live connection is one. One id for
/// every attempt rather than a new one each: Jellyfin keeps a device per id, an approval nobody came back for would leave
/// one behind for good, and an administrator who allows somebody only some devices can allow this one. Two attempts do not
/// disturb each other: the second approval ends the first's Jellyfin session, which FinStats was about to end itself.
fn jellyfin(app: &App) -> Result<Jellyfin, ApiError> {
    let jf = app.jellyfin().ok_or_else(|| ApiError::new(StatusCode::CONFLICT, t("server.auth.not_connected", &[])))?;
    Ok(Jellyfin::new(app.http.clone(), jf.base(), None, &format!("{}-quick-connect", app.device_id)))
}

fn gone() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, t("server.auth.quick_gone", &[]))
}

fn switched_off() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, t("server.auth.quick_off", &[]))
}

/// Whether Jellyfin offers Quick Connect; `None` when it cannot say. One question at a time, whose answer stands for
/// everybody a while; it is asked on a task of its own, so whoever hangs up meanwhile does not have it asked again.
async fn is_offered(app: &App, jf: &Jellyfin) -> Option<bool> {
    let mut kept = app.quick_connect.offered.clone().lock_owned().await;
    if let Some(o) = kept.as_ref().filter(|o| o.base == jf.base() && o.at.elapsed() < if o.answer.is_some() { OFFERED_FOR } else { SILENT_FOR }) {
        return o.answer;
    }
    let jf = jf.clone();
    tokio::spawn(async move {
        let answer = match jf.quick_connect_enabled().await {
            Ok(on) => Some(on),
            Err(e) => {
                tracing::debug!("Jellyfin could not say whether it offers Quick Connect: {e}");
                None
            }
        };
        *kept = Some(Offered { base: jf.base().to_string(), at: Instant::now(), answer });
        answer
    })
    .await
    .unwrap_or(None)
}

/// Jellyfin said, asked something else, that Quick Connect is off.
async fn it_is_off(app: &App, jf: &Jellyfin) -> ApiError {
    *app.quick_connect.offered.lock().await = Some(Offered { base: jf.base().to_string(), at: Instant::now(), answer: Some(false) });
    switched_off()
}

/// `GET /api/auth/quick-connect`: whether the sign-in page offers it. Off when Jellyfin cannot say.
pub async fn offered(State(app): State<App>) -> ApiResult {
    let jf = jellyfin(&app)?;
    Ok(Json(json!({ "enabled": is_offered(&app, &jf).await == Some(true) })))
}

/// `POST /api/auth/quick-connect`: a code for this browser to show, and the cookie that says it is this browser's.
pub async fn start(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap) -> ApiResult<Response> {
    let jf = jellyfin(&app)?;
    match is_offered(&app, &jf).await {
        Some(true) => {}
        Some(false) => return Err(switched_off()),
        None => return Err(auth::jellyfin_unreachable()),
    }
    let (https, token) = (auth::is_https(&app, &headers), random(32));
    let (now, began) = (db::now(), Instant::now());
    let attempt = Attempt {
        browser: auth::hash_token(&token),
        https,
        from: auth::client_ip(&app, &headers, peer),
        began,
        base: jf.base().to_string(),
        secret: None,
        unapproved_at: now,
        asked: None,
        asking: false,
        times: 0,
        warned: false,
    };
    let id = app.quick_connect.book().open(&Browser::of(&headers), attempt, began)?;
    let held = Held { app: &app, id: &id };
    let given = match jf.quick_connect_begin().await {
        Ok(given) => given,
        Err(QuickError::Off) => return Err(it_is_off(&app, &jf).await),
        Err(QuickError::Gone) => return Err(auth::jellyfin_unreachable()),
        Err(QuickError::Other(e)) => {
            tracing::warn!("Jellyfin gave no Quick Connect code: {e}");
            return Err(auth::jellyfin_unreachable());
        }
    };
    held.change(|a| a.secret = Some(given.secret));
    let mut resp = Json(json!({ "id": id, "code": given.code, "expires_at": now + LIFE.as_secs() as i64 })).into_response();
    resp.headers_mut().append(SET_COOKIE, cookie(&token, LIFE.as_secs(), https));
    Ok(resp)
}

/// `POST /api/auth/quick-connect/{id}`: `{"state": "waiting"}`, or, once the code is approved, what `POST /auth/login`
/// answers. 404 when the code is over, was never this browser's, or never was.
pub async fn ask(State(app): State<App>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Path(id): Path<String>) -> ApiResult<Response> {
    let jf = jellyfin(&app)?;
    let waiting = || Ok(Json(json!({ "state": "waiting" })).into_response());
    let browser = Browser::of(&headers);
    let (secret, from, https, unapproved_at) = {
        let mut book = app.quick_connect.book();
        match book.next(&id, &browser, jf.base(), Instant::now()) {
            Next::Ask { secret, from, https, unapproved_at } => (secret, from, https, unapproved_at),
            Next::Wait => return waiting(),
            // An id that is nobody's counts as a code asked for, so ids are not guessed at for free.
            Next::Unknown => {
                book.starts.take(auth::client_ip(&app, &headers, peer), db::now())?;
                return Err(gone());
            }
        }
    };
    let held = Held { app: &app, id: &id };
    let asked = db::now();
    let said = match jf.quick_connect_approved(&secret).await {
        Ok(false) => {
            held.change(|a| (a.unapproved_at, a.warned) = (asked, false));
            return waiting();
        }
        Ok(true) => jf.authenticate_with_quick_connect(&secret).await,
        Err(e) => Err(e),
    };
    let person = match said {
        Ok(person) => person,
        Err(QuickError::Off) => {
            held.over();
            return Err(it_is_off(&app, &jf).await);
        }
        Err(QuickError::Gone) => {
            held.over();
            return Err(gone());
        }
        Err(QuickError::Other(e)) => {
            // Once until it answers again: the page goes on asking every two seconds.
            held.change(|a| {
                if !std::mem::replace(&mut a.warned, true) {
                    tracing::warn!("a Quick Connect code could not be checked against Jellyfin: {e}");
                }
            });
            return Err(auth::jellyfin_unreachable());
        }
    };
    // Used, whatever comes of it.
    held.over();
    let mut resp = auth::let_in(&app, &headers, peer, jf, person, unapproved_at, json!({ "via": "quick_connect" })).await?;
    app.quick_connect.book().starts.give_back(from);
    resp.headers_mut().append(SET_COOKIE, cookie("", 0, https));
    Ok(resp)
}

/// `DELETE /api/auth/quick-connect/{id}`: the browser no longer waits. The same answer whether there was anything to end.
pub async fn give_up(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>) -> ApiResult<Response> {
    let browser = Browser::of(&headers);
    let mut book = app.quick_connect.book();
    if book.attempts.get(&id).is_some_and(|a| browser.began(a)) {
        book.attempts.remove(&id);
    }
    Ok(Json(json!({ "ok": true })).into_response())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};

    use axum::Json;
    use axum::body::{Body, to_bytes};
    use axum::extract::Query;
    use axum::http::Request;
    use axum::http::header::{AUTHORIZATION, SET_COOKIE};
    use axum::routing::{get, post};
    use serde_json::{Value, json};

    use super::*;
    use crate::db::rusqlite::OptionalExtension;

    const SECRET: &str = "5ECRE70F0NEA77EMP7";

    /// A Jellyfin with Quick Connect: what it is asked, in order, and the switches a test turns.
    struct Pretend {
        asked: Mutex<Vec<(String, String)>>,
        on: AtomicBool,
        approved: AtomicBool,
        /// Answered to everything instead, when not 0.
        broken: AtomicU16,
        codes: AtomicU16,
        /// Who approves.
        user: Mutex<Value>,
        /// Takes a moment over its answers.
        slow: AtomicBool,
        /// Keeps its answer to whether it offers Quick Connect until let go.
        held: AtomicBool,
    }

    impl Pretend {
        fn count(&self, path: &str) -> usize {
            self.asked.lock().unwrap().iter().filter(|(p, _)| p.starts_with(path)).count()
        }
    }

    type Jf = std::sync::Arc<Pretend>;

    async fn jellyfin() -> (App, Jf) {
        let jf: Jf = std::sync::Arc::new(Pretend {
            asked: Mutex::new(vec![]),
            on: AtomicBool::new(true),
            approved: AtomicBool::new(false),
            broken: AtomicU16::new(0),
            codes: AtomicU16::new(0),
            user: Mutex::new(json!({ "Id": "a1b2c3d4-0000-0000-0000-000000000001", "Name": "alice", "Policy": { "IsAdministrator": true, "EnableAllFolders": true } })),
            slow: AtomicBool::new(false),
            held: AtomicBool::new(false),
        });
        let answer = |jf: &Jf, v: Value| match jf.broken.load(Ordering::SeqCst) {
            0 if !jf.on.load(Ordering::SeqCst) => (StatusCode::UNAUTHORIZED, Json(json!("Quick connect is disabled"))),
            0 => (StatusCode::OK, Json(v)),
            s => (StatusCode::from_u16(s).unwrap(), Json(json!("upstream words"))),
        };
        let router = axum::Router::new()
            .route("/QuickConnect/Enabled", get(|State(jf): State<Jf>| async move {
                let on = jf.on.load(Ordering::SeqCst);
                if jf.slow.load(Ordering::SeqCst) {
                    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                }
                while jf.held.load(Ordering::SeqCst) {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
                match jf.broken.load(Ordering::SeqCst) {
                    0 => (StatusCode::OK, Json(json!(on))),
                    s => (StatusCode::from_u16(s).unwrap(), Json(json!("upstream words"))),
                }
            }))
            .route("/QuickConnect/Initiate", post(move |State(jf): State<Jf>| async move {
                let n = jf.codes.fetch_add(1, Ordering::SeqCst);
                answer(&jf, json!({ "Secret": format!("{SECRET}{n}"), "Code": format!("{}", 100_000 + n as u32), "Authenticated": false }))
            }))
            .route("/QuickConnect/Connect", get(move |State(jf): State<Jf>, Query(q): Query<std::collections::HashMap<String, String>>| async move {
                if jf.slow.load(Ordering::SeqCst) {
                    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                }
                if !q["secret"].starts_with(SECRET) {
                    return (StatusCode::NOT_FOUND, Json(json!("Unknown secret")));
                }
                answer(&jf, json!({ "Authenticated": jf.approved.load(Ordering::SeqCst), "Secret": q["secret"], "Code": "100000" }))
            }))
            .route("/Users/AuthenticateWithQuickConnect", post(move |State(jf): State<Jf>, Json(b): Json<Value>| async move {
                let user = jf.user.lock().unwrap().clone();
                assert!(b["Secret"].as_str().unwrap().starts_with(SECRET));
                answer(&jf, json!({ "User": user, "AccessToken": "jellyfins-own-token" }))
            }))
            .route("/Sessions/Logout", post(|| async { StatusCode::NO_CONTENT }))
            .layer(axum::middleware::from_fn_with_state(jf.clone(), |State(jf): State<Jf>, req: Request<Body>, next: axum::middleware::Next| async move {
                let auth = req.headers().get(AUTHORIZATION).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
                jf.asked.lock().unwrap().push((req.uri().path().to_string(), auth));
                next.run(req).await
            }))
            .with_state(jf.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await });
        let app = crate::state::test_app();
        *app.config.write().unwrap() = Some(crate::state::JfConfig { url, api_key: "the-api-key".into(), server_name: "Jellyfin".into(), server_version: "12.4".into(), from_env: false });
        (app, jf)
    }

    fn at(ip: &str) -> ConnectInfo<SocketAddr> {
        ConnectInfo(format!("{ip}:5000").parse().unwrap())
    }

    /// Status, body and the cookies set, of an answer or a refusal.
    async fn read(r: ApiResult<Response>) -> (u16, Value, Vec<String>) {
        let r = axum::response::IntoResponse::into_response(r);
        let (parts, body) = r.into_parts();
        let set = parts.headers.get_all(SET_COOKIE).iter().map(|v| v.to_str().unwrap().to_string()).collect();
        (parts.status.as_u16(), serde_json::from_slice(&to_bytes(body, 1 << 20).await.unwrap()).unwrap_or(Value::Null), set)
    }

    /// A code asked for from `ip`: its id, and the headers the browser that asked sends from then on.
    async fn begin(app: &App, ip: &str) -> (String, HeaderMap) {
        let (status, v, set) = read(start(State(app.clone()), at(ip), HeaderMap::new()).await).await;
        assert_eq!(status, 200, "{v}");
        let mut h = HeaderMap::new();
        h.insert("cookie", set[0].split(';').next().unwrap().parse().unwrap());
        (v["id"].as_str().unwrap().to_string(), h)
    }

    async fn poll(app: &App, ip: &str, h: &HeaderMap, id: &str) -> (u16, Value, Vec<String>) {
        read(ask(State(app.clone()), at(ip), h.clone(), Path(id.to_string())).await).await
    }

    /// Wait for what a task nobody waits for does (an audit row, Jellyfin's session ended): looked at every 10 ms, and
    /// given up on after five seconds. A fixed sleep before the look failed whenever the task took longer than the sleep.
    async fn eventually(what: &str, mut holds: impl AsyncFnMut() -> bool) {
        for _ in 0..500 {
            if holds().await {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("not within five seconds: {what}");
    }

    /// The next question to Jellyfin about an attempt may be put at once, without a test waiting a second for it.
    fn let_a_second_pass(app: &App) {
        app.quick_connect.forget_when_asked();
    }

    #[tokio::test]
    async fn a_code_approved_in_jellyfin_signs_the_browser_that_showed_it_in() {
        let (app, jf) = jellyfin().await;
        let before = crate::db::now();
        let (status, v, set) = read(start(State(app.clone()), at("192.168.1.10"), HeaderMap::new()).await).await;
        assert_eq!((status, v["code"].as_str()), (200, Some("100000")));
        let expires = v["expires_at"].as_i64().unwrap();
        assert!((before + 595..=before + 601).contains(&expires), "a code lives ten minutes in Jellyfin: {}", expires - before);
        assert!(set[0].contains("HttpOnly") && set[0].contains("SameSite=Strict") && !set[0].contains("Secure"), "{set:?}");
        let mut h = HeaderMap::new();
        h.insert("cookie", set[0].split(';').next().unwrap().parse().unwrap());
        let id = v["id"].as_str().unwrap().to_string();

        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.1, json!({ "state": "waiting" }));
        jf.approved.store(true, Ordering::SeqCst);
        let_a_second_pass(&app);
        let (status, v, set) = poll(&app, "192.168.1.10", &h, &id).await;
        assert_eq!((status, v["user"]["name"].as_str(), v["user"]["is_admin"].as_bool()), (200, Some("alice"), Some(true)), "{v}");
        assert!(set.iter().any(|c| c.starts_with("finstats_session=p")), "{set:?}");
        assert!(set.iter().any(|c| c.starts_with("finstats_quick=;") && c.contains("Max-Age=0")), "the attempt's cookie goes with it: {set:?}");
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 404, "used once");
        // Both are written by tasks nobody waits for.
        let said = async || app.db.call(|c| Ok(c.query_row("SELECT kind, detail, user_name FROM audit WHERE kind = 'sign_in'", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).optional()?)).await.unwrap();
        eventually("the sign-in is in the audit log", async || said().await.is_some()).await;
        assert_eq!(said().await, Some(("sign_in".into(), r#"{"via":"quick_connect"}"#.into(), "alice".into())));
        eventually("Jellyfin's own session is ended at once", async || jf.count("/Sessions/Logout") == 1).await;
        let ids: std::collections::HashSet<String> = jf.asked.lock().unwrap().iter().map(|(_, a)| a.split("DeviceId=\"").nth(1).unwrap().split('"').next().unwrap().to_string()).collect();
        assert_eq!(ids, ["test-quick-connect".to_string()].into(), "a device of its own: ending it never ends FinStats' own sessions");
    }

    #[tokio::test]
    async fn an_attempt_is_the_browsers_that_began_it() {
        let (app, jf) = jellyfin().await;
        let (id, mine) = begin(&app, "192.168.1.10").await;
        let (other_id, theirs) = begin(&app, "192.168.1.11").await;
        jf.approved.store(true, Ordering::SeqCst);
        let asked = jf.count("/QuickConnect/Connect");
        let gone = poll(&app, "192.168.1.10", &mine, "0000").await;
        assert_eq!(gone.0, 404);
        for (what, h) in [("no cookie", HeaderMap::new()), ("another browser's cookie", theirs.clone())] {
            let got = poll(&app, "192.168.1.12", &h, &id).await;
            assert_eq!((got.0, &got.1, got.2.len()), (404, &gone.1, 0), "{what}: told what an id nobody has is told");
        }
        assert_eq!(read(give_up(State(app.clone()), theirs.clone(), Path(id.clone())).await).await.0, 200, "giving up says nothing either");
        assert_eq!(jf.count("/QuickConnect/Connect"), asked, "and Jellyfin was not asked");
        assert_eq!(poll(&app, "192.168.1.10", &mine, &id).await.0, 200, "its own browser still signs in");
        assert_eq!(read(give_up(State(app.clone()), theirs.clone(), Path(other_id.clone())).await).await.0, 200);
        assert_eq!(poll(&app, "192.168.1.11", &theirs, &other_id).await.0, 404, "given up");
    }

    /// The browser that began on https holds a `__Host-` cookie, which a host on a sibling name cannot set; one it tossed
    /// in under the plain name is not taken for it.
    #[tokio::test]
    async fn on_https_the_attempts_cookie_is_this_hosts_alone() {
        let (app, jf) = jellyfin().await;
        let mut https = HeaderMap::new();
        https.insert("x-forwarded-proto", "https".parse().unwrap());
        let (_, v, set) = read(start(State(app.clone()), at("192.168.1.10"), https).await).await;
        assert!(set[0].starts_with("__Host-finstats_quick=") && set[0].contains("Secure") && set[0].contains("Path=/;"), "{set:?}");
        jf.approved.store(true, Ordering::SeqCst);
        let pair = set[0].split(';').next().unwrap();
        let mut tossed = HeaderMap::new();
        tossed.insert("cookie", pair.trim_start_matches("__Host-").parse().unwrap());
        assert_eq!(poll(&app, "192.168.1.10", &tossed, v["id"].as_str().unwrap()).await.0, 404);
        let mut own = HeaderMap::new();
        own.insert("cookie", pair.parse().unwrap());
        assert_eq!(poll(&app, "192.168.1.10", &own, v["id"].as_str().unwrap()).await.0, 200);
    }

    #[tokio::test]
    async fn a_browser_has_one_attempt_and_a_new_code_takes_the_old_ones_place() {
        let (app, _) = jellyfin().await;
        let (first, h) = begin(&app, "192.168.1.10").await;
        let (status, _, _) = read(start(State(app.clone()), at("192.168.1.10"), h.clone()).await).await;
        assert_eq!(status, 200);
        assert_eq!(app.quick_connect.pending(), 1);
        assert_eq!(poll(&app, "192.168.1.10", &h, &first).await.0, 404);
    }

    #[tokio::test]
    async fn somebody_who_may_not_use_finstats_is_refused_as_after_a_password() {
        let (app, jf) = jellyfin().await;
        *jf.user.lock().unwrap() = json!({ "Id": "b", "Name": "bob", "Policy": { "IsAdministrator": false } });
        jf.approved.store(true, Ordering::SeqCst);
        let (id, h) = begin(&app, "192.168.1.10").await;
        let (status, v, set) = poll(&app, "192.168.1.10", &h, &id).await;
        assert_eq!((status, set.len()), (403, 0), "{v}");
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 404, "refused once, the code is spent");
        // Kept to the home network by Jellyfin, from outside it.
        *jf.user.lock().unwrap() = json!({ "Id": "a", "Name": "alice", "Policy": { "IsAdministrator": true, "EnableRemoteAccess": false } });
        let (id, h) = begin(&app, "203.0.113.7").await;
        assert_eq!(poll(&app, "203.0.113.7", &h, &id).await.0, 403);
        let (id, h) = begin(&app, "192.168.1.10").await;
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 200, "and at home");
        eventually("whatever FinStats says, Jellyfin's session ends", async || jf.count("/Sessions/Logout") == 3).await;
    }

    /// Jellyfin makes the session when the code is approved and hands out what it knew of the person then: a users read
    /// since is newer, so the sign-in gives way to it as of the last time nobody had approved the code.
    #[tokio::test]
    async fn what_jellyfin_said_at_the_approval_gives_way_to_a_users_read_since() {
        let (app, jf) = jellyfin().await;
        let (id, h) = begin(&app, "192.168.1.10").await;
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.1["state"], "waiting");
        jf.approved.store(true, Ordering::SeqCst);
        // Approved, and then disabled; the browser asks only now.
        let uid = crate::db::norm_id("a1b2c3d4-0000-0000-0000-000000000001");
        app.db.call({ let uid = uid.clone(); move |c| Ok(c.execute("INSERT INTO users(id, name, is_admin, is_disabled, updated_at) VALUES (?1, 'alice', 1, 1, ?2)", crate::db::rusqlite::params![uid, crate::db::now()])?) }).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        poll(&app, "192.168.1.10", &h, &id).await;
        let disabled: bool = app.db.call(move |c| Ok(c.query_row("SELECT is_disabled FROM users WHERE id = ?1", [uid], |r| r.get(0))?)).await.unwrap();
        assert!(disabled, "the older word undid the newer one");
    }

    #[tokio::test]
    async fn off_in_jellyfin_is_not_offered_and_gives_no_code() {
        let (app, jf) = jellyfin().await;
        jf.on.store(false, Ordering::SeqCst);
        assert_eq!(offered(State(app.clone())).await.unwrap().0, json!({ "enabled": false }));
        let (status, v, _) = read(start(State(app.clone()), at("192.168.1.10"), HeaderMap::new()).await).await;
        assert_eq!(status, 409, "{v}");
        assert_eq!(jf.count("/QuickConnect/Initiate"), 0, "known to be off, Jellyfin is not asked for a code");
        // Switched off since it was last asked: the refused code says so, to everybody after too.
        let (app, jf) = jellyfin().await;
        let (id, h) = begin(&app, "192.168.1.11").await;
        assert_eq!(offered(State(app.clone())).await.unwrap().0, json!({ "enabled": true }));
        jf.on.store(false, Ordering::SeqCst);
        assert_eq!(read(start(State(app.clone()), at("192.168.1.10"), HeaderMap::new()).await).await.0, 409);
        assert_eq!(offered(State(app.clone())).await.unwrap().0, json!({ "enabled": false }));
        assert_eq!(poll(&app, "192.168.1.11", &h, &id).await.0, 409, "and a code under way ends");
        assert_eq!(app.quick_connect.pending(), 0);
    }

    #[tokio::test]
    async fn before_finstats_is_set_up_there_is_nothing_to_connect_to() {
        let app = crate::state::test_app();
        assert_eq!(offered(State(app.clone())).await.unwrap_err().0, StatusCode::CONFLICT);
        assert_eq!(read(start(State(app.clone()), at("192.168.1.10"), HeaderMap::new()).await).await.0, 409);
        assert_eq!(poll(&app, "192.168.1.10", &HeaderMap::new(), "x").await.0, 409);
    }

    #[tokio::test]
    async fn a_jellyfin_that_cannot_answer_is_a_502_without_its_words_and_the_code_lives_on() {
        let (app, jf) = jellyfin().await;
        let (id, h) = begin(&app, "192.168.1.10").await;
        jf.broken.store(500, Ordering::SeqCst);
        let (status, v, _) = poll(&app, "192.168.1.10", &h, &id).await;
        assert_eq!(status, 502);
        assert!(!v.to_string().contains("upstream") && !v.to_string().contains(SECRET), "{v}");
        assert_eq!(read(start(State(app.clone()), at("192.168.1.11"), HeaderMap::new()).await).await.0, 502);
        jf.broken.store(0, Ordering::SeqCst);
        jf.approved.store(true, Ordering::SeqCst);
        let_a_second_pass(&app);
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 200);
        assert_eq!(app.quick_connect.pending(), 0, "and the code Jellyfin never gave holds no place");
    }

    /// However many ask whether it is offered, Jellyfin is asked once, on or off or not answering.
    #[tokio::test]
    async fn a_crowd_at_the_sign_in_page_is_one_question_to_jellyfin() {
        for broken in [0, 500] {
            let (app, jf) = jellyfin().await;
            jf.held.store(true, Ordering::SeqCst);
            jf.broken.store(broken, Ordering::SeqCst);
            // The first one's question is with Jellyfin, which has not answered, when the rest arrive.
            let first = tokio::spawn(offered(State(app.clone())));
            eventually("Jellyfin is asked", async || jf.count("/QuickConnect/Enabled") == 1).await;
            let rest: Vec<_> = (0..39).map(|_| tokio::spawn(offered(State(app.clone())))).collect();
            tokio::task::yield_now().await;
            // Somebody who hung up does not take the question with them: asked as part of their request, it ended with it,
            // and the next in line asked Jellyfin again.
            first.abort();
            assert!(first.await.unwrap_err().is_cancelled(), "the first had its answer before it hung up");
            jf.held.store(false, Ordering::SeqCst);
            for one in rest {
                assert_eq!(one.await.unwrap().unwrap().0, json!({ "enabled": broken == 0 }));
            }
            let _ = offered(State(app.clone())).await.unwrap();
            assert_eq!(jf.count("/QuickConnect/Enabled"), 1, "answering {broken}");
        }
    }

    /// One attempt asks Jellyfin once at a time and once a second, however fast and however many at once ask about it.
    #[tokio::test]
    async fn a_storm_of_questions_about_one_code_is_one_a_second_to_jellyfin() {
        let (app, jf) = jellyfin().await;
        jf.slow.store(true, Ordering::SeqCst);
        let (id, h) = begin(&app, "192.168.1.10").await;
        let storm: Vec<_> = (0..50).map(|_| { let (app, h, id) = (app.clone(), h.clone(), id.clone()); tokio::spawn(async move { poll(&app, "192.168.1.10", &h, &id).await }) }).collect();
        for one in storm {
            assert_eq!(one.await.unwrap().1, json!({ "state": "waiting" }));
        }
        assert_eq!(jf.count("/QuickConnect/Connect"), 1);
        // A question Jellyfin takes longer than that over is still the only one under way.
        let_a_second_pass(&app);
        let under_way = { let (app, h, id) = (app.clone(), h.clone(), id.clone()); tokio::spawn(async move { poll(&app, "192.168.1.10", &h, &id).await }) };
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        let_a_second_pass(&app);
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.1["state"], "waiting");
        assert_eq!(under_way.await.unwrap().1["state"], "waiting");
        assert_eq!(jf.count("/QuickConnect/Connect"), 2);
        // A browser that hung up mid-question leaves the attempt to be asked about again.
        let_a_second_pass(&app);
        let cut = { let (app, h, id) = (app.clone(), h.clone(), id.clone()); tokio::spawn(async move { poll(&app, "192.168.1.10", &h, &id).await }) };
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        cut.abort();
        let _ = cut.await;
        let_a_second_pass(&app);
        jf.approved.store(true, Ordering::SeqCst);
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 200);
    }

    /// And its owner may not ask for ever: far more than a page asks in a code's ten minutes, and the attempt is over.
    #[tokio::test]
    async fn one_attempt_is_asked_about_a_bounded_number_of_times() {
        let (app, _) = jellyfin().await;
        let (id, h) = begin(&app, "192.168.1.10").await;
        for _ in 0..super::ASKED_AT_MOST {
            assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 200);
        }
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 404);
        assert_eq!(app.quick_connect.pending(), 0);
    }

    #[tokio::test]
    async fn codes_are_counted_per_address_apart_from_the_passwords() {
        let (app, jf) = jellyfin().await;
        for n in 0..10 {
            let (status, v, set) = read(start(State(app.clone()), at("203.0.113.7"), HeaderMap::new()).await).await;
            assert_eq!(status, 200, "code {n}");
            let mut h = HeaderMap::new();
            h.insert("cookie", set[0].split(';').next().unwrap().parse().unwrap());
            read(give_up(State(app.clone()), h, Path(v["id"].as_str().unwrap().into())).await).await;
        }
        assert_eq!(read(start(State(app.clone()), at("203.0.113.7"), HeaderMap::new()).await).await.0, 429, "the eleventh in five minutes");
        assert_eq!(read(start(State(app.clone()), at("203.0.113.8"), HeaderMap::new()).await).await.0, 200, "another address");
        assert_eq!(jf.count("/QuickConnect/Initiate"), 11);
        assert_eq!(app.login_attempts.lock().unwrap().remembered(), 0, "no password was tried");
        // An id that is nobody's is a guess, and guesses are counted the same.
        for _ in 0..10 {
            assert_eq!(poll(&app, "203.0.113.9", &HeaderMap::new(), "guess").await.0, 404);
        }
        assert_eq!(poll(&app, "203.0.113.9", &HeaderMap::new(), "guess").await.0, 429);
        assert_eq!(read(start(State(app.clone()), at("203.0.113.9"), HeaderMap::new()).await).await.0, 429);
    }

    /// A sign-in that worked gives its own start back, as a password's does: a household behind one address is not stopped
    /// by its own success.
    #[tokio::test]
    async fn a_sign_in_that_worked_is_not_counted() {
        let (app, jf) = jellyfin().await;
        jf.approved.store(true, Ordering::SeqCst);
        for _ in 0..12 {
            let (id, h) = begin(&app, "192.168.1.10").await;
            assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 200);
        }
    }

    #[tokio::test]
    async fn only_so_many_codes_wait_at_once_and_nobodys_is_dropped_for_another() {
        let (app, jf) = jellyfin().await;
        let (first, h) = begin(&app, "203.0.113.7").await;
        for _ in 1..PENDING_PER_ADDRESS {
            begin(&app, "203.0.113.7").await;
        }
        assert_eq!(read(start(State(app.clone()), at("203.0.113.7"), HeaderMap::new()).await).await.0, 429, "one address");
        for n in 0..PENDING - PENDING_PER_ADDRESS {
            begin(&app, &format!("198.51.100.{n}")).await;
        }
        let asked = jf.count("/QuickConnect/Initiate");
        assert_eq!(asked, PENDING);
        assert_eq!(read(start(State(app.clone()), at("192.0.2.1"), HeaderMap::new()).await).await.0, 429, "the whole server");
        assert_eq!(jf.count("/QuickConnect/Initiate"), asked);
        assert_eq!(poll(&app, "203.0.113.7", &h, &first).await.0, 200, "the oldest still waits");
        // One household's IPv6 is a /64, and one network's a /48 of 65,536 of them.
        let (app, _) = jellyfin().await;
        for n in 0..SITE {
            begin_v6(&app, &format!("[2001:db8:1:{n:x}::1]:5000")).await.unwrap();
        }
        assert_eq!(begin_v6(&app, "[2001:db8:1:ffff::1]:5000").await.unwrap_err(), 429);
        begin_v6(&app, "[2001:db8:2::1]:5000").await.unwrap();
    }
    const SITE: usize = super::PENDING_PER_SITE;

    async fn begin_v6(app: &App, peer: &str) -> Result<(), u16> {
        let (status, ..) = read(start(State(app.clone()), ConnectInfo(peer.parse().unwrap()), HeaderMap::new()).await).await;
        if status == 200 { Ok(()) } else { Err(status) }
    }

    #[tokio::test]
    async fn a_code_ends_when_it_does_in_jellyfin() {
        let (app, jf) = jellyfin().await;
        let (id, h) = begin(&app, "192.168.1.10").await;
        app.quick_connect.age(std::time::Duration::from_secs(599));
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 200);
        app.quick_connect.age(std::time::Duration::from_secs(2));
        jf.approved.store(true, Ordering::SeqCst);
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 404);
        assert_eq!(app.quick_connect.pending(), 0, "and holds no place");
    }

    /// FinStats pointed at another Jellyfin meanwhile: the secret goes only to the one that gave it.
    #[tokio::test]
    async fn a_code_from_another_jellyfin_is_over() {
        let (app, _) = jellyfin().await;
        let (id, h) = begin(&app, "192.168.1.10").await;
        let (other, jf) = jellyfin().await;
        let moved = other.config.read().unwrap().clone();
        *app.config.write().unwrap() = moved;
        assert_eq!(poll(&app, "192.168.1.10", &h, &id).await.0, 404);
        assert_eq!(jf.count("/QuickConnect/Connect"), 0);
    }
}
